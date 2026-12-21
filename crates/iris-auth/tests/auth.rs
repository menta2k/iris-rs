//! T024 — password, TOTP, and session primitives.

use std::time::Duration;

use iris_auth::{hash_password, session, totp, verify_password, SessionClaims};

#[test]
fn password_hash_and_verify() {
    let hash = hash_password("correct horse battery staple").unwrap();
    assert!(
        hash.starts_with("$argon2"),
        "PHC string expected, got {hash}"
    );
    assert!(verify_password("correct horse battery staple", &hash).unwrap());
    assert!(!verify_password("wrong", &hash).unwrap());
}

#[test]
fn totp_secret_verifies_current_code() {
    let secret = totp::generate_secret();
    let code = totp::current_code(&secret).unwrap();
    assert!(totp::verify(&secret, &code).unwrap());
    assert!(!totp::verify(&secret, "000000").unwrap() || code == "000000");
    let uri = totp::provisioning_uri(&secret, "iris-rs", "admin@example.com");
    assert!(uri.starts_with("otpauth://totp/"));
    assert!(uri.contains(&format!("secret={secret}")));
}

#[test]
fn session_round_trip() {
    let secret = "a-very-long-session-signing-secret";
    let claims = SessionClaims::new(
        "user-1",
        "admin@example.com",
        vec!["owner".into()],
        vec!["*".into()],
        true,
        Duration::from_secs(3600),
    );
    let token = session::issue(secret, &claims).unwrap();
    let decoded = session::verify(secret, &token).unwrap();
    assert_eq!(decoded.sub, "user-1");
    assert!(decoded.mfa);
    assert_eq!(decoded.perms, vec!["*".to_string()]);
}

#[test]
fn session_rejects_wrong_secret() {
    let claims = SessionClaims::new(
        "u",
        "e@x.com",
        vec![],
        vec![],
        false,
        Duration::from_secs(60),
    );
    let token = session::issue("secret-a", &claims).unwrap();
    assert!(session::verify("secret-b", &token).is_err());
}

#[test]
fn session_rejects_expired() {
    // TTL of zero → exp == iat == now; decode should treat it as expired.
    let claims = SessionClaims::new(
        "u",
        "e@x.com",
        vec![],
        vec![],
        false,
        Duration::from_secs(0),
    );
    let token = session::issue("secret", &claims).unwrap();
    // jsonwebtoken allows a small leeway by default; force-expire by backdating.
    let mut expired = claims;
    expired.exp = 1; // 1970
    let token_expired = session::issue("secret", &expired).unwrap();
    assert!(session::verify("secret", &token_expired).is_err());
    let _ = token; // the zero-ttl token may or may not be within leeway; not asserted
}
