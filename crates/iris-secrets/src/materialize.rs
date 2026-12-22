//! Local materialization of secret material (spec 003 US3, FR-017/018/019).
//!
//! Secret keys (DKIM private keys) are generated once centrally and stored
//! AES-GCM encrypted in Postgres. Each node decrypts its own copy and writes the
//! key file to the local path its rendered policy references — the plaintext key
//! lives only in that `0600` file, never on the Raft log, Valkey, an inter-node
//! payload, or a log line. This module is the only place plaintext key bytes
//! touch disk.

use std::io::Write as _;
use std::path::Path;

use iris_core::DomainError;

use crate::Cipher;

/// Decrypt `encrypted_token` and write the plaintext key to `path` with `0600`
/// permissions, creating parent directories as needed. The write is atomic
/// (temp file in the same directory + rename) so a concurrent reader never sees a
/// partial key. The decrypted bytes are never logged or returned.
///
/// # Errors
/// Returns a dependency/internal error if decryption fails or the filesystem
/// write/rename/permission change fails.
pub fn write_key_file(
    cipher: &Cipher,
    encrypted_token: &str,
    path: &Path,
) -> Result<(), DomainError> {
    let plaintext = cipher.decrypt(encrypted_token)?;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| DomainError::dependency(format!("create key dir: {e}")))?;
        }
    }

    // Write to a sibling temp file, fix perms, then rename into place.
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty());
    let file_name = path
        .file_name()
        .ok_or_else(|| DomainError::validation("key path has no file name"))?;
    let tmp = match dir {
        Some(d) => d.join(format!(".{}.tmp", file_name.to_string_lossy())),
        None => Path::new(&format!(".{}.tmp", file_name.to_string_lossy())).to_path_buf(),
    };

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&tmp)
        .map_err(|e| DomainError::dependency(format!("open key tmp: {e}")))?;
    f.write_all(&plaintext)
        .map_err(|e| DomainError::dependency(format!("write key: {e}")))?;
    f.sync_all()
        .map_err(|e| DomainError::dependency(format!("sync key: {e}")))?;
    drop(f);

    // Belt-and-suspenders on non-unix / umask interplay: enforce 0600.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| DomainError::dependency(format!("chmod key: {e}")))?;
    }

    std::fs::rename(&tmp, path)
        .map_err(|e| DomainError::dependency(format!("rename key into place: {e}")))?;
    Ok(())
}
