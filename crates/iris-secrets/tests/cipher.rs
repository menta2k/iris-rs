//! T015 tests: round-trip, wrong-key failure, tamper failure, fail-closed key loading.

use iris_core::ErrorKind;
use iris_secrets::Cipher;

const KEY_A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const KEY_B: &str = "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

#[test]
fn round_trip() {
    let c = Cipher::from_hex_key(KEY_A).unwrap();
    let token = c.encrypt_str("hunter2").unwrap();
    assert_ne!(token, "hunter2", "ciphertext must not equal plaintext");
    assert_eq!(c.decrypt_str(&token).unwrap(), "hunter2");
}

#[test]
fn nonce_is_random_per_encryption() {
    let c = Cipher::from_hex_key(KEY_A).unwrap();
    let a = c.encrypt_str("same").unwrap();
    let b = c.encrypt_str("same").unwrap();
    assert_ne!(
        a, b,
        "same plaintext must produce different tokens (random nonce)"
    );
}

#[test]
fn wrong_key_fails_to_decrypt() {
    let enc = Cipher::from_hex_key(KEY_A).unwrap();
    let dec = Cipher::from_hex_key(KEY_B).unwrap();
    let token = enc.encrypt_str("secret").unwrap();
    let err = dec.decrypt(&token).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Internal);
}

#[test]
fn tampered_ciphertext_fails() {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;

    let c = Cipher::from_hex_key(KEY_A).unwrap();
    let token = c.encrypt_str("secret").unwrap();
    // Decode, flip a byte in the ciphertext body (past the 12-byte nonce), re-encode.
    let mut raw = B64.decode(&token).unwrap();
    let idx = raw.len() - 1;
    raw[idx] ^= 0xFF;
    let tampered = B64.encode(raw);
    assert!(c.decrypt(&tampered).is_err());
}

#[test]
fn bad_key_length_rejected() {
    assert!(Cipher::from_hex_key("deadbeef").is_err());
    assert!(Cipher::from_bytes(&[0u8; 16]).is_err());
}

#[test]
fn from_env_fail_closed_when_missing() {
    // A variable we guarantee is unset.
    let err = Cipher::from_env("IRIS_TEST_DEFINITELY_UNSET_KEY_VAR").unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Validation);
}

#[test]
fn decrypt_rejects_non_base64_and_short_tokens() {
    let c = Cipher::from_hex_key(KEY_A).unwrap();
    // Not valid base64 at all.
    assert!(c.decrypt("!!! not base64 !!!").is_err());
    // Valid base64 but far too short to contain a 12-byte nonce + tag.
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;
    let short = B64.encode([1u8, 2, 3]);
    assert!(c.decrypt(&short).is_err());
}

#[test]
fn from_env_success_reads_hex_key() {
    // SAFETY: single-threaded test; set + read our own unique var.
    std::env::set_var("IRIS_TEST_CIPHER_KEY_OK", KEY_A);
    let c = Cipher::from_env("IRIS_TEST_CIPHER_KEY_OK").expect("load from env");
    let token = c.encrypt_str("envsecret").unwrap();
    assert_eq!(c.decrypt_str(&token).unwrap(), "envsecret");
    std::env::remove_var("IRIS_TEST_CIPHER_KEY_OK");
}
