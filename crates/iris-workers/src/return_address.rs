//! The secret for signed return addresses on this node (spec 026): the file that KumoMTA
//! signs with, and recognising the bounces that come back.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use iris_core::return_address::SIGNATURE_LEN;
use iris_core::{
    ConfigSnapshot, DomainError, DomainResult, ReturnAddressSecretRepository, SecretMaterializer,
    VerpKey,
};
use iris_secrets::{write_key_file, Cipher};

/// Writes the secret to the file that the policy names. The first node that needs it makes it.
// Holds a `Cipher` (key material) which deliberately does not implement Debug.
#[allow(missing_debug_implementations)]
pub struct ReturnAddressMaterializer {
    secrets: Arc<dyn ReturnAddressSecretRepository>,
    cipher: Cipher,
}

impl ReturnAddressMaterializer {
    #[must_use]
    pub fn new(secrets: Arc<dyn ReturnAddressSecretRepository>, cipher: Cipher) -> Self {
        Self { secrets, cipher }
    }
}

fn new_secret() -> String {
    let bytes: [u8; 32] = rand::random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[async_trait]
impl SecretMaterializer for ReturnAddressMaterializer {
    async fn materialize(&self, snapshot: &ConfigSnapshot) -> DomainResult<()> {
        let path = &snapshot.global.verp.key_path;
        if path.is_empty() {
            return Ok(());
        }
        let secret = match self.secrets.get().await? {
            Some(secret) => secret,
            None => {
                let candidate = self.cipher.encrypt(new_secret().as_bytes())?;
                self.secrets.get_or_insert(&candidate).await?
            }
        };
        write_key_file(&self.cipher, &secret, Path::new(path))
    }
}

struct Stored {
    secrets: Arc<dyn ReturnAddressSecretRepository>,
    cipher: Cipher,
    /// It never changes once it exists.
    key: OnceLock<VerpKey>,
}

/// Recognises return addresses that were signed with the secret of the cluster or with the
/// one from the environment of this node.
#[derive(Clone, Default)]
pub struct ReturnAddressKeys {
    configured: Option<VerpKey>,
    stored: Option<Arc<Stored>>,
}

impl std::fmt::Debug for ReturnAddressKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReturnAddressKeys").finish_non_exhaustive()
    }
}

impl ReturnAddressKeys {
    #[must_use]
    pub fn configured(key: Option<VerpKey>) -> Self {
        Self {
            configured: key,
            stored: None,
        }
    }

    /// Also use the secret of the cluster, as soon as there is one.
    #[must_use]
    pub fn with_stored(
        self,
        secrets: Arc<dyn ReturnAddressSecretRepository>,
        cipher: Cipher,
    ) -> Self {
        let stored = Stored {
            secrets,
            cipher,
            key: OnceLock::new(),
        };
        Self {
            stored: Some(Arc::new(stored)),
            ..self
        }
    }

    /// The message that `address` belongs to. `None` unless it was signed here.
    ///
    /// # Errors
    /// If the secret cannot be read, because then nobody can tell.
    pub async fn message_id(&self, address: &str) -> DomainResult<Option<String>> {
        if !address.starts_with("b+") {
            return Ok(None);
        }
        if let Some(id) = self.configured.as_ref().and_then(|k| k.message_id(address)) {
            return Ok(Some(id));
        }
        let key = match &self.stored {
            Some(stored) => stored.key().await?,
            None => None,
        };
        Ok(key.and_then(|k| k.message_id(address)))
    }
}

impl Stored {
    async fn key(&self) -> DomainResult<Option<&VerpKey>> {
        if let Some(key) = self.key.get() {
            return Ok(Some(key));
        }
        let Some(encrypted) = self.secrets.get().await? else {
            return Ok(None);
        };
        let secret = String::from_utf8(self.cipher.decrypt(&encrypted)?)
            .map_err(|_| DomainError::internal("the secret for return addresses is damaged"))?;
        let key = VerpKey::new(secret, usize::from(SIGNATURE_LEN));
        Ok(Some(self.key.get_or_init(|| key)))
    }
}
