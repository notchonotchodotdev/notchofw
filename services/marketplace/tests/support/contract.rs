//! The `Store` contract (spec §3.2, Liskov): the in-memory fake and the Postgres store both pass it.

use notcho_marketplace::store::{
    Account, DeviceGrant, LinkedKey, Secret, SecretKind, Store, StoreError, Token,
};

fn account(id: &str, email: Option<&str>, github: Option<i64>) -> Account {
    Account {
        id: id.to_owned(),
        email: email.map(str::to_owned),
        github_id: github,
        created_at: 1,
        ..Account::default()
    }
}

fn token(id: &str, account: &str, hash: &str, created_at: i64) -> Token {
    Token {
        id: id.to_owned(),
        account_id: account.to_owned(),
        hash: hash.to_owned(),
        scopes: vec![
            "publish:*".to_owned(),
            "publish:com.example.focus".to_owned(),
        ],
        label: "laptop".to_owned(),
        created_at,
        expires_at: Some(99),
    }
}

fn grant(hash: &str, user_code: &str) -> DeviceGrant {
    DeviceGrant {
        code_hash: hash.to_owned(),
        user_code: user_code.to_owned(),
        scopes: vec!["publish:*".to_owned()],
        expires_at: 600,
        poll_every: 5,
        last_poll: 0,
        account_id: None,
        denied: false,
    }
}

/// Runs every rule against a fresh `store`.
pub async fn contract(store: &dyn Store) {
    accounts(store).await;
    secrets(store).await;
    tokens(store).await;
    devices(store).await;
    keys(store).await;
}

async fn accounts(store: &dyn Store) {
    let full = Account {
        id: "a1".to_owned(),
        email: Some("ada@example.com".to_owned()),
        display_name: Some("Ada".to_owned()),
        website: Some("https://ada.example".to_owned()),
        github_id: Some(7),
        github_login: Some("ada".to_owned()),
        domain: Some("example.com".to_owned()),
        domain_token: Some("tok".to_owned()),
        domain_verified: true,
        totp_secret: Some(vec![1, 2, 3]),
        totp_enabled: true,
        totp_last_step: 42,
        created_at: 5,
    };
    store.insert_account(&full).await.unwrap();
    assert_eq!(store.account("a1").await.unwrap(), Some(full.clone()));
    assert_eq!(
        store.account_by_email("ada@example.com").await.unwrap(),
        Some(full.clone())
    );
    assert_eq!(
        store.account_by_github(7).await.unwrap(),
        Some(full.clone())
    );
    assert_eq!(store.account("nobody").await.unwrap(), None);
    assert_eq!(
        store.account_by_email("nobody@example.com").await.unwrap(),
        None
    );
    assert_eq!(store.account_by_github(8).await.unwrap(), None);

    // Ids, emails and GitHub ids are unique; accounts without an email or GitHub id don't clash.
    assert_eq!(
        store.insert_account(&account("a1", None, None)).await,
        Err(StoreError::Conflict)
    );
    assert_eq!(
        store
            .insert_account(&account("a2", Some("ada@example.com"), None))
            .await,
        Err(StoreError::Conflict)
    );
    assert_eq!(
        store.insert_account(&account("a2", None, Some(7))).await,
        Err(StoreError::Conflict)
    );
    store
        .insert_account(&account("a2", None, None))
        .await
        .unwrap();
    store
        .insert_account(&account("a3", None, None))
        .await
        .unwrap();

    // An update replaces every field, and can't take another account's email or GitHub id.
    let bare = account("a1", None, None);
    store.update_account(&bare).await.unwrap();
    assert_eq!(store.account("a1").await.unwrap(), Some(bare));
    store.update_account(&full).await.unwrap();
    assert_eq!(
        store
            .update_account(&account("a2", Some("ada@example.com"), None))
            .await,
        Err(StoreError::Conflict)
    );
    assert_eq!(
        store.update_account(&account("a2", None, Some(7))).await,
        Err(StoreError::Conflict)
    );
    assert_eq!(
        store.account("a2").await.unwrap(),
        Some(account("a2", None, None))
    );
}

async fn secrets(store: &dyn Store) {
    let link = Secret {
        kind: SecretKind::SignInLink,
        hash: "h1".to_owned(),
        subject: "ada@example.com".to_owned(),
        expires_at: 900,
    };
    store.put_secret(&link).await.unwrap();
    assert_eq!(store.put_secret(&link).await, Err(StoreError::Conflict));
    // The same hash under another kind is another secret.
    let state = Secret {
        kind: SecretKind::OAuthState,
        subject: String::new(),
        ..link.clone()
    };
    store.put_secret(&state).await.unwrap();
    let challenge = Secret {
        kind: SecretKind::KeyChallenge,
        subject: "a1".to_owned(),
        ..link.clone()
    };
    store.put_secret(&challenge).await.unwrap();

    // Taking a secret removes it: only one caller ever gets it.
    assert_eq!(
        store
            .take_secret(SecretKind::SignInLink, "h1")
            .await
            .unwrap(),
        Some(link)
    );
    assert_eq!(
        store
            .take_secret(SecretKind::SignInLink, "h1")
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .take_secret(SecretKind::OAuthState, "h1")
            .await
            .unwrap(),
        Some(state)
    );
    assert_eq!(
        store
            .take_secret(SecretKind::KeyChallenge, "h1")
            .await
            .unwrap(),
        Some(challenge)
    );
    assert_eq!(
        store
            .take_secret(SecretKind::KeyChallenge, "h2")
            .await
            .unwrap(),
        None
    );
}

async fn tokens(store: &dyn Store) {
    let later = token("t2", "a1", "th2", 20);
    let first = token("t1", "a1", "th1", 10);
    let session = Token {
        scopes: vec!["session".to_owned()],
        expires_at: None,
        ..token("t3", "a2", "th3", 5)
    };
    store.insert_token(&later).await.unwrap();
    store.insert_token(&first).await.unwrap();
    store.insert_token(&session).await.unwrap();
    assert_eq!(
        store.insert_token(&token("t1", "a1", "other", 1)).await,
        Err(StoreError::Conflict)
    );
    assert_eq!(
        store.insert_token(&token("t9", "a1", "th1", 1)).await,
        Err(StoreError::Conflict)
    );

    assert_eq!(store.token("th1").await.unwrap(), Some(first.clone()));
    assert_eq!(store.token("th3").await.unwrap(), Some(session.clone()));
    assert_eq!(store.token("nope").await.unwrap(), None);
    assert_eq!(
        store.tokens("a1").await.unwrap(),
        vec![first.clone(), later.clone()]
    );
    assert_eq!(store.tokens("a3").await.unwrap(), vec![]);

    // Only the owner deletes a token.
    assert!(!store.delete_token("a2", "t1").await.unwrap());
    assert!(store.delete_token("a1", "t1").await.unwrap());
    assert!(!store.delete_token("a1", "t1").await.unwrap());
    assert_eq!(store.token("th1").await.unwrap(), None);
    assert_eq!(store.tokens("a1").await.unwrap(), vec![later]);
}

async fn devices(store: &dyn Store) {
    let pending = grant("d1", "BCDF-GHJK");
    store.insert_device(&pending).await.unwrap();
    assert_eq!(
        store.insert_device(&grant("d1", "LMNP-QRST")).await,
        Err(StoreError::Conflict)
    );
    assert_eq!(
        store.insert_device(&grant("d2", "BCDF-GHJK")).await,
        Err(StoreError::Conflict)
    );
    store
        .insert_device(&grant("d2", "LMNP-QRST"))
        .await
        .unwrap();

    assert_eq!(store.device("d1").await.unwrap(), Some(pending.clone()));
    assert_eq!(
        store.device_by_user_code("BCDF-GHJK").await.unwrap(),
        Some(pending.clone())
    );
    assert_eq!(store.device("d9").await.unwrap(), None);
    assert_eq!(store.device_by_user_code("XXXX-XXXX").await.unwrap(), None);

    let approved = DeviceGrant {
        poll_every: 10,
        last_poll: 7,
        account_id: Some("a1".to_owned()),
        ..pending.clone()
    };
    store.update_device(&approved).await.unwrap();
    assert_eq!(store.device("d1").await.unwrap(), Some(approved));
    let denied = DeviceGrant {
        denied: true,
        ..grant("d2", "LMNP-QRST")
    };
    store.update_device(&denied).await.unwrap();
    assert_eq!(store.device("d2").await.unwrap(), Some(denied));

    assert!(store.delete_device("d1").await.unwrap());
    assert!(!store.delete_device("d1").await.unwrap());
    assert_eq!(store.device("d1").await.unwrap(), None);
}

async fn keys(store: &dyn Store) {
    let newer = LinkedKey {
        key: "ed25519:b".to_owned(),
        account_id: "a1".to_owned(),
        linked_at: 20,
    };
    let older = LinkedKey {
        key: "ed25519:a".to_owned(),
        account_id: "a1".to_owned(),
        linked_at: 10,
    };
    store.insert_key(&newer).await.unwrap();
    store.insert_key(&older).await.unwrap();
    // A key links to one account only.
    let elsewhere = LinkedKey {
        account_id: "a2".to_owned(),
        ..older.clone()
    };
    assert_eq!(
        store.insert_key(&elsewhere).await,
        Err(StoreError::Conflict)
    );
    assert_eq!(store.keys("a1").await.unwrap(), vec![older, newer]);
    assert_eq!(store.keys("a2").await.unwrap(), vec![]);
}
