//! Role assignments are atomic even when a submitted name is invalid.
use iris_core::{
    repo::{NewUser, UserUpdate},
    ErrorKind, UserRepository,
};
use iris_db::PgUserRepository;
use iris_testkit::TestDb;

fn user(email: &str, roles: &[&str]) -> NewUser {
    NewUser {
        email: email.into(),
        password_hash: "unused".into(),
        enabled: true,
        roles: roles.iter().map(|name| (*name).to_owned()).collect(),
    }
}

#[tokio::test]
async fn role_assignments_require_distinct_known_names_and_preserve_omitted_fields() {
    if !iris_testkit::postgres_available().await {
        return;
    }
    let db = TestDb::new().await;
    let users = PgUserRepository::new(db.pool().clone());
    let original = users
        .create(user("op@example.org", &["operator"]))
        .await
        .unwrap();
    for invalid in [["viewer", "unknown"], ["viewer", "viewer"]] {
        let input = user("new@example.org", &invalid);
        let change = UserUpdate {
            roles: Some(input.roles.clone()),
            enabled: Some(false),
        };
        assert_eq!(
            users.create(input).await.unwrap_err().kind(),
            ErrorKind::Validation
        );
        assert_eq!(users.count().await.unwrap(), 1);
        assert_eq!(
            users.update(original.id, change).await.unwrap_err().kind(),
            ErrorKind::Validation
        );
        let saved = users.get(original.id).await.unwrap().unwrap();
        assert_eq!(saved.roles, original.roles);
        assert!(saved.enabled);
    }
    let saved = users
        .update(
            original.id,
            UserUpdate {
                roles: Some(vec!["viewer".into()]),
                enabled: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(saved.roles, ["viewer"]);
    assert!(saved.enabled);
}

#[tokio::test]
async fn concurrent_demotions_cannot_remove_the_final_owner() {
    if !iris_testkit::postgres_available().await {
        return;
    }
    let db = TestDb::new().await;
    let users = PgUserRepository::new(db.pool().clone());
    let a = users
        .create(user("a@example.org", &["owner"]))
        .await
        .unwrap();
    let b = users
        .create(user("b@example.org", &["owner"]))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        users.update(
            a.id,
            UserUpdate {
                enabled: Some(false),
                roles: None
            }
        ),
        users.update(
            b.id,
            UserUpdate {
                enabled: None,
                roles: Some(vec!["viewer".into()])
            }
        ),
    );
    assert_ne!(a.is_ok(), b.is_ok());
    assert_eq!(
        a.err().or_else(|| b.err()).unwrap().kind(),
        ErrorKind::Conflict
    );
    assert_eq!(users.count_enabled_with_role("owner").await.unwrap(), 1);
}
