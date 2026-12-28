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
    expiry(store).await;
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
        reviewer: true,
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

    profile(store).await;
    domains(store).await;
    github(store).await;
    totp(store).await;
    recovery(store).await;
}

/// Each change writes only its own columns, so two requests changing different things both land.
async fn profile(store: &dyn Store) {
    store
        .set_profile("a2", Some(Some("Bea")), Some(Some("https://bea.example")))
        .await
        .unwrap();
    // A field left out stays; `Some(None)` clears it.
    store.set_profile("a2", None, Some(None)).await.unwrap();
    let a2 = store.account("a2").await.unwrap().unwrap();
    assert_eq!(a2.display_name.as_deref(), Some("Bea"));
    assert_eq!(a2.website, None);
    store.set_profile("a2", Some(None), None).await.unwrap();
    assert_eq!(
        store.account("a2").await.unwrap(),
        Some(account("a2", None, None))
    );
}

async fn domains(store: &dyn Store) {
    store.set_domain("a2", "bea.example", "v1").await.unwrap();
    let a2 = store.account("a2").await.unwrap().unwrap();
    assert_eq!(
        (
            a2.domain.as_deref(),
            a2.domain_token.as_deref(),
            a2.domain_verified
        ),
        (Some("bea.example"), Some("v1"), false)
    );
    // Verifying needs the domain and value the check read: a domain changed meanwhile isn't verified.
    assert!(
        !store
            .verify_domain("a2", "bea.example", "v0")
            .await
            .unwrap()
    );
    assert!(
        !store
            .verify_domain("a2", "other.example", "v1")
            .await
            .unwrap()
    );
    assert!(
        store
            .verify_domain("a2", "bea.example", "v1")
            .await
            .unwrap()
    );
    assert!(store.account("a2").await.unwrap().unwrap().domain_verified);
    // A new domain starts unverified.
    store.set_domain("a2", "bea.example", "v2").await.unwrap();
    assert!(!store.account("a2").await.unwrap().unwrap().domain_verified);

    // a1 verified example.com first: another account can set it but not verify it.
    store.set_domain("a3", "example.com", "v3").await.unwrap();
    assert_eq!(
        store.verify_domain("a3", "example.com", "v3").await,
        Err(StoreError::Conflict)
    );
    assert!(!store.account("a3").await.unwrap().unwrap().domain_verified);
    assert_eq!(
        store
            .insert_account(&Account {
                domain: Some("example.com".to_owned()),
                domain_verified: true,
                ..account("a9", None, None)
            })
            .await,
        Err(StoreError::Conflict)
    );
    // Once a1 moves to another domain, example.com is free.
    store.set_domain("a1", "ada.example", "v4").await.unwrap();
    assert!(
        store
            .verify_domain("a3", "example.com", "v3")
            .await
            .unwrap()
    );
}

async fn github(store: &dyn Store) {
    // a1 has GitHub user 7: its login follows a rename; another GitHub user can't replace it.
    assert!(store.set_github("a1", 7, "ada-renamed").await.unwrap());
    assert!(!store.set_github("a1", 8, "eve").await.unwrap());
    let a1 = store.account("a1").await.unwrap().unwrap();
    assert_eq!(
        (a1.github_id, a1.github_login.as_deref()),
        (Some(7), Some("ada-renamed"))
    );
    // A GitHub user links to one account only.
    assert_eq!(
        store.set_github("a2", 7, "ada").await,
        Err(StoreError::Conflict)
    );
    assert!(store.set_github("a2", 8, "bea").await.unwrap());
    assert_eq!(store.account_by_github(8).await.unwrap().unwrap().id, "a2");
}

async fn totp(store: &dyn Store) {
    // a2 has no TOTP: setting a secret starts over at step 0.
    assert!(store.set_totp_secret("a2", &[9, 9]).await.unwrap());
    let a2 = store.account("a2").await.unwrap().unwrap();
    assert_eq!(
        (a2.totp_secret, a2.totp_enabled, a2.totp_last_step),
        (Some(vec![9, 9]), false, 0)
    );
    // A step is used only with the secret it was checked against, and only once.
    assert!(!store.use_totp_step("a2", &[1], 5, true).await.unwrap());
    assert!(store.use_totp_step("a2", &[9, 9], 5, true).await.unwrap());
    assert!(!store.use_totp_step("a2", &[9, 9], 5, false).await.unwrap());
    assert!(!store.use_totp_step("a2", &[9, 9], 4, false).await.unwrap());
    let a2 = store.account("a2").await.unwrap().unwrap();
    assert_eq!((a2.totp_enabled, a2.totp_last_step), (true, 5));
    // Using a later step for a step-up check leaves TOTP on.
    assert!(store.use_totp_step("a2", &[9, 9], 6, false).await.unwrap());
    let a2 = store.account("a2").await.unwrap().unwrap();
    assert_eq!((a2.totp_enabled, a2.totp_last_step), (true, 6));
    // TOTP on: its secret can't be replaced.
    assert!(!store.set_totp_secret("a2", &[1]).await.unwrap());

    // Two requests with the same code at the same time: exactly one uses the step.
    let (first, second) = futures_join(
        store.use_totp_step("a2", &[9, 9], 7, false),
        store.use_totp_step("a2", &[9, 9], 7, false),
    )
    .await;
    assert_eq!(
        [first.unwrap(), second.unwrap()]
            .iter()
            .filter(|won| **won)
            .count(),
        1
    );
}

async fn recovery(store: &dyn Store) {
    store
        .insert_account(&account("r1", None, None))
        .await
        .unwrap();
    store
        .insert_account(&account("r2", None, None))
        .await
        .unwrap();
    for id in ["r1", "r2"] {
        assert!(store.set_totp_secret(id, &[4]).await.unwrap());
        assert!(store.use_totp_step(id, &[4], 1, true).await.unwrap());
    }
    let codes = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
    store
        .set_recovery_codes("r1", &codes(&["h1", "h2", "h3"]))
        .await
        .unwrap();
    store
        .set_recovery_codes("r2", &codes(&["h4"]))
        .await
        .unwrap();
    // New codes replace the old ones.
    store
        .set_recovery_codes("r1", &codes(&["h5", "h6", "h7"]))
        .await
        .unwrap();
    for (id, owner) in [("rt1", "r1"), ("rt2", "r1"), ("rt3", "r2")] {
        let mut kept = token(id, owner, &format!("{id}-hash"), 1);
        kept.expires_at = None;
        store.insert_token(&kept).await.unwrap();
    }
    let tokens = async |id: &str| -> Vec<String> {
        let mut ids: Vec<String> = store
            .tokens(id)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        ids.sort();
        ids
    };
    assert!(!store.reset_totp("r1", "h1", "rt1").await.unwrap());
    // Another account's code, or none, resets nothing.
    assert!(!store.reset_totp("r1", "h4", "rt1").await.unwrap());
    assert!(!store.reset_totp("r1", "", "rt1").await.unwrap());
    assert!(store.account("r1").await.unwrap().unwrap().totp_enabled);
    // A refused code ends no token.
    assert_eq!(tokens("r1").await, ["rt1", "rt2"]);
    // A code turns TOTP off and clears its secret; the account's other codes go with it, and
    // its tokens but the one kept.
    assert!(store.reset_totp("r1", "h5", "rt1").await.unwrap());
    let r1 = store.account("r1").await.unwrap().unwrap();
    assert_eq!(
        (r1.totp_secret, r1.totp_enabled, r1.totp_last_step),
        (None, false, 0)
    );
    assert_eq!(tokens("r1").await, ["rt1"]);
    assert_eq!(tokens("r2").await, ["rt3"]);
    assert!(!store.reset_totp("r1", "h5", "rt1").await.unwrap());
    assert!(!store.reset_totp("r1", "h6", "rt1").await.unwrap());
    // r2's TOTP and codes stay.
    assert!(store.account("r2").await.unwrap().unwrap().totp_enabled);

    // Two requests with the same code at the same time: exactly one uses it.
    let (first, second) = futures_join(
        store.reset_totp("r2", "h4", ""),
        store.reset_totp("r2", "h4", ""),
    )
    .await;
    assert_eq!(
        [first.unwrap(), second.unwrap()]
            .iter()
            .filter(|won| **won)
            .count(),
        1
    );
    assert!(!store.account("r2").await.unwrap().unwrap().totp_enabled);
}

/// Runs both at once (on a multi-threaded runtime, truly in parallel against Postgres).
async fn futures_join<A, B>(a: A, b: B) -> (A::Output, B::Output)
where
    A: std::future::Future + Send,
    B: std::future::Future + Send,
    A::Output: Send,
    B::Output: Send,
{
    tokio::join!(a, b)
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

    // A poll writes only its own columns: it never undoes a decision made meanwhile.
    assert!(store.decide_device("d1", Some("a1")).await.unwrap());
    store.record_poll("d1", 7, 10).await.unwrap();
    let approved = DeviceGrant {
        poll_every: 10,
        last_poll: 7,
        account_id: Some("a1".to_owned()),
        ..pending.clone()
    };
    assert_eq!(store.device("d1").await.unwrap(), Some(approved));
    // A grant is decided once.
    assert!(!store.decide_device("d1", None).await.unwrap());
    assert!(store.decide_device("d2", None).await.unwrap());
    assert!(!store.decide_device("d2", Some("a1")).await.unwrap());
    let denied = DeviceGrant {
        denied: true,
        ..grant("d2", "LMNP-QRST")
    };
    assert_eq!(store.device("d2").await.unwrap(), Some(denied));
    assert!(!store.decide_device("d9", None).await.unwrap());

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

/// Clean-up deletes what expired at `now` (a secret, grant or token expiring at `now` included)
/// and keeps the rest and tokens that never expire.
async fn expiry(store: &dyn Store) {
    let secret = |hash: &str, expires_at| Secret {
        kind: SecretKind::SignInLink,
        hash: hash.to_owned(),
        subject: String::new(),
        expires_at,
    };
    store.put_secret(&secret("old", 100)).await.unwrap();
    store.put_secret(&secret("new", 101)).await.unwrap();
    let mut old = grant("e1", "WXZB-CDFG");
    old.expires_at = 100;
    store.insert_device(&old).await.unwrap();
    let mut new = grant("e2", "WXZB-CDFH");
    new.expires_at = 101;
    store.insert_device(&new).await.unwrap();
    let mut session = token("e3", "a2", "eh3", 1);
    session.expires_at = Some(100);
    store.insert_token(&session).await.unwrap();
    let mut forever = token("e4", "a2", "eh4", 1);
    forever.expires_at = None;
    store.insert_token(&forever).await.unwrap();
    // `tokens`' t2 expired at 99 and goes too; `devices`' d2 (600) stays.
    assert_eq!(store.delete_expired(100).await.unwrap(), 4);
    assert_eq!(store.token("th2").await.unwrap(), None);
    assert_eq!(store.delete_expired(100).await.unwrap(), 0);
    assert_eq!(
        store
            .take_secret(SecretKind::SignInLink, "old")
            .await
            .unwrap(),
        None
    );
    assert!(
        store
            .take_secret(SecretKind::SignInLink, "new")
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(store.device("e1").await.unwrap(), None);
    assert_eq!(store.device("e2").await.unwrap(), Some(new));
    assert_eq!(store.token("eh3").await.unwrap(), None);
    assert_eq!(store.token("eh4").await.unwrap(), Some(forever));
}
