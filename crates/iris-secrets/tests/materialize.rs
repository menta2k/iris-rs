//! T029 [US3] — `write_key_file` materializes a decrypted secret ONLY to the
//! local file (0600) and never surfaces plaintext through its return value or an
//! error. Round-trips an encrypted DKIM-style key and asserts file + perms.

use iris_secrets::{write_key_file, Cipher};

fn cipher() -> Cipher {
    Cipher::from_bytes(&[9u8; 32]).unwrap()
}

#[test]
fn materializes_decrypted_key_to_a_0600_file() {
    let c = cipher();
    let secret = "-----BEGIN PRIVATE KEY-----\nMIIabc\n-----END PRIVATE KEY-----\n";
    let token = c.encrypt_str(secret).unwrap();

    let dir = std::env::temp_dir().join(format!("iris-mat-{}-{}", std::process::id(), line!()));
    let path = dir.join("s1.example.com.key");
    write_key_file(&c, &token, &path).expect("materialize");

    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        on_disk, secret,
        "the local file holds exactly the decrypted key"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "key file must be 0600");
    }

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn undecryptable_token_errors_without_leaking_plaintext() {
    let c = cipher();
    let dir = std::env::temp_dir().join(format!("iris-mat-{}-{}", std::process::id(), line!()));
    let path = dir.join("bad.key");
    // A token encrypted under a DIFFERENT key cannot be decrypted here.
    let other = Cipher::from_bytes(&[1u8; 32]).unwrap();
    let token = other.encrypt_str("super-secret-key-bytes").unwrap();

    let err = write_key_file(&c, &token, &path).unwrap_err();
    let msg = format!("{err}");
    assert!(
        !msg.contains("super-secret-key-bytes"),
        "error must not leak plaintext: {msg}"
    );
    assert!(!path.exists(), "no key file is written on failure");
    std::fs::remove_dir_all(&dir).ok();
}
