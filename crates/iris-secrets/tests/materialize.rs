//! T029 [US3] — `write_key_file` materializes a decrypted secret ONLY to the
//! local file (0600) and never surfaces plaintext through its return value or an
//! error. Round-trips an encrypted DKIM-style key and asserts file + perms.

use iris_secrets::{write_env_file, write_key_file, Cipher};

fn cipher() -> Cipher {
    Cipher::from_bytes(&[9u8; 32]).unwrap()
}

#[test]
fn materializes_secrets_to_a_0600_env_file() {
    // Spec 004 US4 (T033): per-route webhook signing secrets reach kumod via a 0600
    // EnvironmentFile, never inlined into the (cluster-published) policy. (The VERP
    // key is operator-set env and not materialized by iris — FR-008.)
    let c = cipher();
    let entries = vec![
        (
            "IRIS_WEBHOOK_SECRET_0".to_string(),
            c.encrypt_str("hook0-sekret").unwrap(),
        ),
        (
            "IRIS_WEBHOOK_SECRET_2".to_string(),
            c.encrypt_str("hook2-sekret").unwrap(),
        ),
    ];
    let dir = std::env::temp_dir().join(format!("iris-env-{}-{}", std::process::id(), line!()));
    let path = dir.join("kumod.env");
    write_env_file(&c, &entries, &path).expect("materialize env");

    let on_disk = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        on_disk,
        "IRIS_WEBHOOK_SECRET_0=hook0-sekret\nIRIS_WEBHOOK_SECRET_2=hook2-sekret\n"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "env file must be 0600");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn env_value_with_newline_is_rejected() {
    let c = cipher();
    let dir = std::env::temp_dir().join(format!("iris-env-{}-{}", std::process::id(), line!()));
    let path = dir.join("kumod.env");
    let entries = vec![(
        "IRIS_WEBHOOK_SECRET_0".to_string(),
        c.encrypt_str("a\nb").unwrap(),
    )];
    assert!(
        write_env_file(&c, &entries, &path).is_err(),
        "newline value rejected"
    );
    assert!(!path.exists(), "no env file written on failure");
    std::fs::remove_dir_all(&dir).ok();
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

#[cfg(unix)]
#[test]
fn a_folder_with_a_shared_group_lets_that_group_read_the_key() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::env::temp_dir().join(format!("iris-shared-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let c = cipher();
    let token = c.encrypt(b"key").unwrap();
    // The last one lets everybody write.
    for (folder, key) in [(0o2770, 0o640), (0o770, 0o600), (0o2777, 0o600)] {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(folder)).unwrap();
        let path = dir.join("k.key");
        write_key_file(&c, &token, &path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, key, "{folder:o}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
