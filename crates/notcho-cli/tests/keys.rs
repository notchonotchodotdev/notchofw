//! `notcho keys`, `sign-package` and `feed` (ADR 0031) on a fake keychain, environment and
//! randomness.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::Write;
use std::time::{Duration, SystemTime};

use notcho_cli::{
    DAYS_VAR, KEY_VAR, Keychain, KeychainError, MemoryKeychain, NO_KEY, NO_KEYCHAIN, Outcome,
    PASSPHRASE_VAR, Ports, Signer, export, import, run,
};
use notcho_core::feed::{FeedFile, Release};
use notcho_core::package::read_package_file_and_signature;
use notcho_core::signature::{DeveloperKey, SignatureFile, hash, revoke, rotate, sign};
use notcho_core::trust::Pin;

const MANIFEST: &str = r#"{"schemaVersion":1,"id":"com.example.focus","name":"Focus","version":"1.0.0","category":"widget","presentation":"on-demand","engines":{"notcho":"^1.0.0"}}"#;
const PUBLIC_1: &str = "ed25519:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w";
const SHOWN_1: &str = "public key: ed25519:iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w\nfingerprint: 3475 0f98 bd59 fcfc\n";
/// Seed [1; 32] as the keychain stores it.
const STORED_1: &str = "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE";

/// What the clock says, in seconds since 1970.
const NOW: u64 = 1_000_000_000;

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(NOW)
}

/// The environment, keychain and random bytes a command sees; every random byte is `1`.
struct World {
    keychain: MemoryKeychain,
    env: HashMap<&'static str, String>,
    random_calls: Cell<usize>,
    /// What every random byte is.
    random_byte: Cell<u8>,
}

impl World {
    fn new() -> Self {
        Self {
            keychain: MemoryKeychain::default(),
            env: HashMap::new(),
            random_calls: Cell::new(0),
            random_byte: Cell::new(1),
        }
    }

    fn with_key() -> Self {
        let world = Self::new();
        *world.keychain.secret.borrow_mut() = Some(STORED_1.to_owned());
        world
    }

    fn run(&self, args: &[&str]) -> Outcome {
        run(
            args,
            &Ports {
                keychain: &self.keychain,
                token: &MemoryKeychain::default(),
                env: &|name| self.env.get(name).cloned(),
                random: &|buffer| {
                    self.random_calls.set(self.random_calls.get() + 1);
                    buffer.fill(self.random_byte.get());
                },
                now: &now,
            },
        )
    }
}

fn ok(stdout: &str) -> Outcome {
    Outcome {
        code: 0,
        stdout: stdout.to_owned(),
        stderr: String::new(),
    }
}

fn failed(code: u8, reason: &str) -> Outcome {
    Outcome {
        code,
        stdout: String::new(),
        stderr: format!("notcho: {reason}\n"),
    }
}

/// A package of `files` in a folder whose name has a space.
fn package(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
    let dir = tempfile::Builder::new()
        .prefix("my plugin")
        .tempdir()
        .unwrap();
    let path = dir.path().join("focus 1.0.0.notchoplugin");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    (dir, path.to_str().unwrap().to_owned())
}

fn plugin() -> (tempfile::TempDir, String) {
    package(&[
        ("notcho.json", MANIFEST),
        ("index.js", "export default {};"),
    ])
}

#[test]
fn keys_new_makes_a_key_from_random_bytes_and_stores_it() {
    let world = World::new();
    assert_eq!(world.run(&["keys", "new"]), ok(SHOWN_1));
    assert_eq!(world.keychain.secret.borrow().as_deref(), Some(STORED_1));
    assert_eq!(world.run(&["keys", "show"]), ok(SHOWN_1));
}

#[test]
fn keys_new_never_replaces_a_key() {
    let world = World::with_key();
    assert_eq!(
        world.run(&["keys", "new"]),
        failed(
            1,
            "a key already exists (3475 0f98 bd59 fcfc); notcho keys show prints it"
        )
    );
    assert_eq!(world.random_calls.get(), 0);
}

#[test]
fn keys_show_without_a_key_says_how_to_make_one() {
    assert_eq!(
        World::new().run(&["keys", "show"]),
        failed(1, "no key: create one with notcho keys new")
    );
}

#[test]
fn a_keychain_that_fails_or_holds_no_key_is_reported() {
    let mut world = World::new();
    world.keychain.failing = Some(KeychainError::Failed("locked".to_owned()));
    for args in [&["keys", "show"][..], &["keys", "new"]] {
        assert_eq!(
            world.run(args),
            failed(1, "the keychain's notcho key couldn't be read: locked")
        );
    }
    let world = World::new();
    *world.keychain.secret.borrow_mut() = Some("not a key".to_owned());
    assert_eq!(
        world.run(&["keys", "show"]),
        failed(
            1,
            "the keychain's notcho key couldn't be read: not a notcho key"
        )
    );
}

#[test]
fn a_key_the_keychain_wont_store_is_reported() {
    struct ReadOnly;
    impl Keychain for ReadOnly {
        fn load(&self) -> Result<Option<String>, KeychainError> {
            Ok(None)
        }
        fn save(&self, _: &str) -> Result<(), String> {
            Err("denied".to_owned())
        }
        fn delete(&self) -> Result<bool, String> {
            unreachable!("keys never delete the key")
        }
    }
    let outcome = run(
        &["keys", "new"],
        &Ports {
            keychain: &ReadOnly,
            token: &MemoryKeychain::default(),
            env: &|_| None,
            random: &|buffer| buffer.fill(1),
            now: &now,
        },
    );
    assert_eq!(
        outcome,
        failed(1, "the key couldn't be stored in the keychain: denied")
    );
    assert_eq!(ReadOnly.load(), Ok(None));
}

#[test]
fn keys_export_writes_a_backup_sealed_with_the_passphrase() {
    let mut world = World::with_key();
    world.env.insert(PASSPHRASE_VAR, "correct horse".to_owned());
    let dir = tempfile::Builder::new().prefix("a dir").tempdir().unwrap();
    let file = dir.path().join("key backup.json");
    let file = file.to_str().unwrap();
    assert_eq!(
        world.run(&["keys", "export", file]),
        ok(&format!(
            "wrote {file}, encrypted with NOTCHO_SIGNING_PASSPHRASE\nto sign in CI, set NOTCHO_SIGNING_KEY to its contents and NOTCHO_SIGNING_PASSPHRASE to the passphrase\n"
        ))
    );
    let backup = std::fs::read_to_string(file).unwrap();
    assert!(!backup.contains(STORED_1), "the seed isn't in the clear");
    assert!(backup.contains(PUBLIC_1));
    let signer = import(&backup, "correct horse").unwrap();
    assert_eq!(signer.key.seed(), [1; 32]);
    assert!(signer.rotations.is_empty());
    assert!(!backup.contains("rotations"), "left out when empty");

    // An existing file is never overwritten.
    let again = world.run(&["keys", "export", file]);
    assert_eq!(again.code, 1);
    assert!(
        again.stderr.starts_with(&format!("notcho: {file}: ")),
        "{again:?}"
    );
    assert_eq!(std::fs::read_to_string(file).unwrap(), backup);
}

#[test]
fn keys_export_needs_a_key_and_a_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("backup.json");
    let file = file.to_str().unwrap();
    let mut world = World::new();
    world.env.insert(PASSPHRASE_VAR, "p".to_owned());
    assert_eq!(
        world.run(&["keys", "export", file]),
        failed(1, "no key to export: create one with notcho keys new")
    );
    let mut world = World::with_key();
    world.env.insert(PASSPHRASE_VAR, String::new());
    assert_eq!(
        world.run(&["keys", "export", file]),
        failed(1, "set NOTCHO_SIGNING_PASSPHRASE to the key's passphrase")
    );
    assert!(!std::path::Path::new(file).exists());
}

#[test]
fn a_backup_opens_only_with_its_passphrase_and_intact() {
    let key = DeveloperKey::from_seed([7; 32]);
    let backup = export(&Signer::from(key), "pass", &[2; 16], &[3; 24]);
    let key = DeveloperKey::from_seed([7; 32]);
    assert_eq!(import(&backup, "pass").unwrap().key.seed(), [7; 32]);
    let wrong = "the passphrase is wrong, or the backup is damaged".to_owned();
    assert_eq!(import(&backup, "Pass").err(), Some(wrong.clone()));
    // The public key is authenticated with the seed.
    let other = DeveloperKey::from_seed([8; 32]).public().to_string();
    let swapped = backup.replace(&key.public().to_string(), &other);
    assert_eq!(import(&swapped, "pass").err(), Some(wrong));
    let unreadable = Some("not a notcho key backup".to_owned());
    assert_eq!(import("{}", "pass").err(), unreadable);
    let mut value: serde_json::Value = serde_json::from_str(&backup).unwrap();
    for field in ["salt", "nonce", "sealed"] {
        let mut broken = value.clone();
        broken[field] = "!".into();
        assert_eq!(
            import(&broken.to_string(), "pass").err(),
            unreadable,
            "{field}"
        );
    }
    value["notcho-key"] = 2.into();
    assert_eq!(
        import(&value.to_string(), "pass").err(),
        Some("a version 2 key backup: a newer notcho is needed to read it".to_owned())
    );
}

#[test]
fn sign_package_prints_notcho_sig_for_the_keychains_key() {
    let (_dir, file) = plugin();
    let outcome = World::with_key().run(&["sign-package", &file]);
    assert_eq!((outcome.code, outcome.stderr.as_str()), (0, ""));
    let sig: serde_json::Value = serde_json::from_str(&outcome.stdout).unwrap();
    assert_eq!(sig["v"], 1);
    assert_eq!(sig["statement"]["plugin"], "com.example.focus");
    assert_eq!(sig["statement"]["version"], "1.0.0");
    assert_eq!(sig["statement"]["developer"], PUBLIC_1);
}

#[test]
fn sign_package_prefers_an_exported_key_in_the_environment() {
    let (_dir, file) = plugin();
    let mut world = World::with_key();
    let ci = DeveloperKey::from_seed([5; 32]);
    world
        .env
        .insert(KEY_VAR, export(&Signer::from(ci), "ci", &[2; 16], &[3; 24]));
    let ci = DeveloperKey::from_seed([5; 32]);
    world.env.insert(PASSPHRASE_VAR, "ci".to_owned());
    let outcome = world.run(&["sign-package", &file]);
    let sig: serde_json::Value = serde_json::from_str(&outcome.stdout).unwrap();
    assert_eq!(sig["statement"]["developer"], ci.public().to_string());

    world.env.insert(PASSPHRASE_VAR, "wrong".to_owned());
    assert_eq!(
        world.run(&["sign-package", &file]),
        failed(
            1,
            "NOTCHO_SIGNING_KEY: the passphrase is wrong, or the backup is damaged"
        )
    );
    world.env.remove(PASSPHRASE_VAR);
    assert_eq!(
        world.run(&["sign-package", &file]),
        failed(1, "set NOTCHO_SIGNING_PASSPHRASE to the key's passphrase")
    );
}

#[test]
fn sign_package_without_a_key_exits_3() {
    let (_dir, file) = plugin();
    let mut world = World::new();
    world.env.insert(KEY_VAR, String::new());
    assert_eq!(
        world.run(&["sign-package", &file]),
        failed(
            NO_KEY,
            "no signing key: create one with notcho keys new, or set NOTCHO_SIGNING_KEY"
        )
    );
    world.keychain.failing = Some(KeychainError::Failed("locked".to_owned()));
    assert_eq!(
        world.run(&["sign-package", &file]),
        failed(1, "the keychain's notcho key couldn't be read: locked")
    );
}

#[test]
fn sign_package_refuses_what_the_core_refuses() {
    let world = World::with_key();
    let (_dir, file) = package(&[("notcho.json", MANIFEST)]);
    assert_eq!(
        world.run(&["sign-package", &file]),
        failed(1, "the package has no index.js")
    );
    let (_dir, file) = package(&[("notcho.json", "{}"), ("index.js", "")]);
    let outcome = world.run(&["sign-package", &file]);
    assert!(
        outcome.stderr.starts_with("notcho: notcho.json: "),
        "{outcome:?}"
    );
}

#[test]
fn verify_package_checks_the_signature_and_names_its_key() {
    let (dir, file) = plugin();
    let world = World::with_key();
    assert_eq!(world.run(&["verify-package", &file]), ok("unsigned\n"));
    let sig = world.run(&["sign-package", &file]).stdout;

    let signed = dir.path().join("signed.notchoplugin");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&signed).unwrap());
    for (name, text) in [
        ("notcho.json", MANIFEST),
        ("index.js", "export default {};"),
        ("notcho.sig", sig.as_str()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    assert_eq!(
        world.run(&["verify-package", signed.to_str().unwrap()]),
        ok(&format!("signed by 3475 0f98 bd59 fcfc ({PUBLIC_1})\n"))
    );

    let (_dir, tampered) = package(&[
        ("notcho.json", MANIFEST),
        ("index.js", "export default {evil: 1};"),
        ("notcho.sig", &sig),
    ]);
    assert_eq!(
        world.run(&["verify-package", &tampered]),
        failed(
            1,
            "not a validly signed package: index.js changed after the package was signed"
        )
    );
}

#[test]
fn the_memory_keychain_keeps_a_secret_or_fails_as_told() {
    let keychain = MemoryKeychain::default();
    assert_eq!(keychain.load(), Ok(None));
    keychain.save("s").unwrap();
    assert_eq!(keychain.load(), Ok(Some("s".to_owned())));
    let failing = MemoryKeychain {
        failing: Some(KeychainError::Unreachable("no Secret Service".to_owned())),
        ..MemoryKeychain::default()
    };
    assert_eq!(failing.save("s"), Err("no Secret Service".to_owned()));
    assert_eq!(
        failing.load(),
        Err(KeychainError::Unreachable("no Secret Service".to_owned()))
    );
}

/// A keychain no store answers for (a locked or absent Secret Service) may still hold the pinned key.
fn unreachable() -> World {
    let mut world = World::new();
    world.keychain.failing = Some(KeychainError::Unreachable("no Secret Service".to_owned()));
    world
}

#[test]
fn keys_never_take_an_unreachable_keychain_for_one_without_a_key() {
    let mut world = unreachable();
    let (_dir, file) = plugin();
    let backup = format!("{file}.key");
    world.env.insert(PASSPHRASE_VAR, "pass".to_owned());
    for args in [
        &["keys", "new"][..],
        &["keys", "show"],
        &["keys", "export", &backup],
    ] {
        assert_eq!(
            world.run(args),
            failed(
                1,
                "the keychain's notcho key couldn't be read: no Secret Service"
            )
        );
    }
    assert_eq!(world.random_calls.get(), 0);
    assert!(!std::path::Path::new(&backup).exists());
}

#[test]
fn sign_package_says_an_unreachable_keychain_left_the_package_unsigned() {
    let (_dir, file) = plugin();
    assert_eq!(
        unreachable().run(&["sign-package", &file]),
        failed(
            NO_KEYCHAIN,
            "the keychain's notcho key couldn't be read: no Secret Service; \
             a key in it can't sign: unlock the keychain, or set NOTCHO_SIGNING_KEY"
        )
    );
}

#[test]
fn keychain_errors_read_as_their_reason() {
    assert_eq!(
        KeychainError::Failed("locked".to_owned()).to_string(),
        "locked"
    );
    assert_eq!(
        KeychainError::Unreachable("gone".to_owned()).to_string(),
        "gone"
    );
}

// ---- keys import ---------------------------------------------------------------------------------

#[test]
fn keys_import_stores_a_backup_in_the_keychain() {
    let dir = tempfile::Builder::new().prefix("a dir").tempdir().unwrap();
    let file = dir.path().join("key backup.json");
    std::fs::write(
        &file,
        export(
            &Signer::from(DeveloperKey::from_seed([1; 32])),
            "pass",
            &[2; 16],
            &[3; 24],
        ),
    )
    .unwrap();
    let file = file.to_str().unwrap();
    let mut world = World::new();
    world.env.insert(PASSPHRASE_VAR, "pass".to_owned());
    assert_eq!(world.run(&["keys", "import", file]), ok(SHOWN_1));
    assert_eq!(world.keychain.secret.borrow().as_deref(), Some(STORED_1));

    assert_eq!(
        world.run(&["keys", "import", file]),
        failed(
            1,
            "a key already exists (3475 0f98 bd59 fcfc); notcho keys show prints it"
        ),
        "never over a key"
    );
}

#[test]
fn keys_import_needs_a_readable_backup_and_its_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("backup.json");
    std::fs::write(
        &file,
        export(
            &Signer::from(DeveloperKey::from_seed([1; 32])),
            "pass",
            &[2; 16],
            &[3; 24],
        ),
    )
    .unwrap();
    let file = file.to_str().unwrap();
    let mut world = World::new();
    assert_eq!(
        world.run(&["keys", "import", file]),
        failed(1, "set NOTCHO_SIGNING_PASSPHRASE to the key's passphrase")
    );
    world.env.insert(PASSPHRASE_VAR, "wrong".to_owned());
    assert_eq!(
        world.run(&["keys", "import", file]),
        failed(
            1,
            &format!("{file}: the passphrase is wrong, or the backup is damaged")
        )
    );
    let missing = dir.path().join("missing.json");
    let missing = missing.to_str().unwrap();
    assert!(
        world
            .run(&["keys", "import", missing])
            .stderr
            .starts_with(&format!("notcho: {missing}: "))
    );
    assert_eq!(*world.keychain.secret.borrow(), None);
}

// ---- feed ----------------------------------------------------------------------------------------

const URL: &str = "https://example.com/focus";

/// The plugin at `version`, signed by key `n` unless `None`, in its own folder.
fn signed_plugin(id: &str, version: &str, n: Option<u8>) -> (tempfile::TempDir, String) {
    let manifest = MANIFEST
        .replace("com.example.focus", id)
        .replace("\"1.0.0\"", &format!("\"{version}\""));
    let files = [
        ("notcho.json", manifest.as_str()),
        ("index.js", "export default {};"),
    ];
    let (dir, path) = package(&files);
    let Some(n) = n else { return (dir, path) };
    let (read, _) =
        read_package_file_and_signature(&mut std::fs::File::open(&path).unwrap()).unwrap();
    let sig = sign(&read, id, version, &DeveloperKey::from_seed([n; 32])).to_json();
    let mut with_sig = files.to_vec();
    with_sig.push(("notcho.sig", &sig));
    let (_signed_dir, signed) = package(&with_sig);
    std::fs::copy(&signed, &path).unwrap();
    (dir, path)
}

#[test]
fn feed_writes_the_signed_feed_of_the_packages() {
    let (_a, first) = signed_plugin("com.example.focus", "1.0.0", Some(1));
    let (_b, second) = signed_plugin("com.example.focus", "1.1.0", Some(1));
    let out = tempfile::tempdir().unwrap();
    let feed = out.path().join("feed.json");
    let feed = feed.to_str().unwrap();
    let outcome = World::with_key().run(&["feed", feed, URL, &first, &second]);
    assert_eq!(
        outcome,
        ok(&format!(
            "wrote {feed}: 2 version(s) of com.example.focus, signed by 3475 0f98 bd59 fcfc, expiring in 30 days\nupload the packages to {URL} and the feed to the URL in notcho.json's updates; write and upload the feed again before it expires\n"
        ))
    );
    let file = FeedFile::parse(&std::fs::read(feed).unwrap()).unwrap();
    assert_eq!(file.feed["expires"], NOW + 30 * 86_400);
    let pin = Pin::Key(DeveloperKey::from_seed([1; 32]).public());
    let releases = file.verify("com.example.focus", &pin, &[], now()).unwrap();
    let bytes = std::fs::read(&first).unwrap();
    assert_eq!(
        releases[0],
        Release {
            version: "1.0.0".into(),
            notcho: "^1.0.0".into(),
            url: format!("{URL}/focus%201.0.0.notchoplugin"),
            sha256: hash(&bytes),
            size: bytes.len() as u64,
        }
    );
    assert_eq!(releases[1].version, "1.1.0");
}

#[test]
fn feed_expires_after_the_days_the_environment_gives() {
    let (_a, focus) = signed_plugin("com.example.focus", "1.0.0", Some(1));
    let out = tempfile::tempdir().unwrap();
    let feed = out.path().join("feed.json");
    let feed = feed.to_str().unwrap();
    for (days, expires) in [("1", NOW + 86_400), ("365", NOW + 365 * 86_400)] {
        let mut world = World::with_key();
        world.env.insert(DAYS_VAR, days.to_owned());
        let outcome = world.run(&["feed", feed, URL, &focus]);
        assert!(
            outcome.stdout.contains(&format!("expiring in {days} days")),
            "{outcome:?}"
        );
        let file = FeedFile::parse(&std::fs::read(feed).unwrap()).unwrap();
        assert_eq!(file.feed["expires"], expires);
    }
    std::fs::remove_file(feed).unwrap();
    for days in ["0", "366", "30.5", "a month", "-1"] {
        let mut world = World::with_key();
        world.env.insert(DAYS_VAR, days.to_owned());
        assert_eq!(
            world.run(&["feed", feed, URL, &focus]),
            failed(
                1,
                &format!("NOTCHO_FEED_DAYS is {days}, not a number of days from 1 to 365")
            )
        );
    }
    assert!(!std::path::Path::new(feed).exists(), "nothing written");
}

#[test]
fn feed_takes_only_one_plugin_s_packages_signed_by_the_key() {
    let world = World::with_key();
    let out = tempfile::tempdir().unwrap();
    let feed = out.path().join("feed.json");
    let feed = feed.to_str().unwrap();
    let (_a, focus) = signed_plugin("com.example.focus", "1.0.0", Some(1));
    for (n, why) in [(None, "unsigned"), (Some(2), "by another key")] {
        let (_dir, other) = signed_plugin("com.example.focus", "1.1.0", n);
        assert_eq!(
            world.run(&["feed", feed, URL, &other]),
            failed(
                1,
                &format!(
                    "{other} isn't signed by your key (3475 0f98 bd59 fcfc): pack it with the key first"
                )
            ),
            "{why}"
        );
    }
    let (_c, timer) = signed_plugin("com.example.timer", "1.0.0", Some(1));
    assert_eq!(
        world.run(&["feed", feed, URL, &focus, &timer]),
        failed(
            1,
            &format!(
                "{timer} is com.example.timer, not com.example.focus: a feed lists one plugin"
            )
        )
    );
    for base in ["http://example.com/", "https://10.0.0.1/", "not a url"] {
        assert_eq!(
            world.run(&["feed", feed, base, &focus]),
            failed(1, &format!("{base} is not an https URL with a host name"))
        );
    }
    assert!(!std::path::Path::new(feed).exists(), "nothing written");
}

#[test]
fn feed_refuses_what_it_can_t_read_or_write() {
    let world = World::with_key();
    let out = tempfile::tempdir().unwrap();
    let feed = out.path().join("feed.json");
    let feed = feed.to_str().unwrap();
    let missing = out.path().join("missing.notchoplugin");
    let missing = missing.to_str().unwrap();
    assert!(
        world
            .run(&["feed", feed, URL, missing])
            .stderr
            .starts_with(&format!("notcho: {missing}: "))
    );
    let (_d, junk) = package(&[("notcho.json", "{}")]);
    assert!(
        world
            .run(&["feed", feed, URL, &junk])
            .stderr
            .starts_with(&format!("notcho: {junk}: "))
    );
    let (_e, bad) = package(&[("notcho.json", "{}"), ("index.js", "")]);
    assert!(
        world
            .run(&["feed", feed, URL, &bad])
            .stderr
            .starts_with(&format!("notcho: {bad}: notcho.json: "))
    );
    let (_f, focus) = signed_plugin("com.example.focus", "1.0.0", Some(1));
    // A signature over another version's manifest.
    let (read, _) =
        read_package_file_and_signature(&mut std::fs::File::open(&focus).unwrap()).unwrap();
    let sig = sign(
        &read,
        "com.example.focus",
        "9.9.9",
        &DeveloperKey::from_seed([1; 32]),
    )
    .to_json();
    let (_h, tampered) = package(&[
        ("notcho.json", MANIFEST),
        ("index.js", "export default {};"),
        ("notcho.sig", &sig),
    ]);
    assert!(
        world
            .run(&["feed", feed, URL, &tampered])
            .stderr
            .starts_with(&format!("notcho: {tampered}: "))
    );
    let unwritable = out.path().join("no folder").join("feed.json");
    let unwritable = unwritable.to_str().unwrap();
    assert!(
        world
            .run(&["feed", unwritable, URL, &focus])
            .stderr
            .starts_with(&format!("notcho: {unwritable}: "))
    );
}

#[test]
fn feed_needs_a_key_and_at_least_one_package() {
    let (_dir, focus) = signed_plugin("com.example.focus", "1.0.0", Some(1));
    assert_eq!(
        World::new().run(&["feed", "feed.json", URL, &focus]),
        failed(
            NO_KEY,
            "no signing key: create one with notcho keys new, or set NOTCHO_SIGNING_KEY"
        )
    );
    assert_eq!(
        unreachable().run(&["feed", "feed.json", URL, &focus]),
        failed(
            1,
            "the keychain's notcho key couldn't be read: no Secret Service"
        )
    );
    assert_eq!(World::with_key().run(&["feed", "feed.json", URL]).code, 2);
}

// ---- keys rotate ---------------------------------------------------------------------------------

fn key(n: u8) -> DeveloperKey {
    DeveloperKey::from_seed([n; 32])
}

/// `world`'s key rotated to key `n`.
fn rotated(world: &World, n: u8) -> Outcome {
    world.random_byte.set(n);
    world.run(&["keys", "rotate"])
}

fn signed_by(world: &World) -> SignatureFile {
    let (_dir, file) = plugin();
    let outcome = world.run(&["sign-package", &file]);
    assert_eq!(outcome.code, 0, "{outcome:?}");
    SignatureFile::parse(outcome.stdout.as_bytes()).unwrap()
}

#[test]
fn keys_rotate_makes_a_key_the_old_one_hands_over_to() {
    let world = World::with_key();
    let new = key(2).public();
    assert_eq!(
        rotated(&world, 2),
        ok(&format!(
            "public key: {new}\nfingerprint: {}\nrotated from 3475 0f98 bd59 fcfc: every package and feed you sign from now on carries the rotation, so the app takes them for plugins pinned to an earlier key\nexport the new key (notcho keys export) and replace NOTCHO_SIGNING_KEY in CI: earlier backups hold the old key\n",
            new.fingerprint()
        ))
    );
    assert_eq!(
        world.run(&["keys", "show"]).stdout,
        format!("public key: {new}\nfingerprint: {}\n", new.fingerprint())
    );
    let sig = signed_by(&world);
    assert_eq!(sig.statement["developer"], new.to_string());
    assert_eq!(sig.rotations, [rotate(&key(1), &new)]);

    rotated(&world, 3);
    let sig = signed_by(&world);
    assert_eq!(sig.statement["developer"], key(3).public().to_string());
    assert_eq!(
        sig.rotations,
        [rotate(&key(1), &new), rotate(&key(2), &key(3).public())],
        "the chain grows from the first key"
    );
}

#[test]
fn a_rotated_key_s_packages_and_feed_reach_plugins_pinned_to_the_first_key() {
    let world = World::with_key();
    rotated(&world, 2);
    let (_dir, file) = signed_plugin("com.example.focus", "1.1.0", None);
    let sig = world.run(&["sign-package", &file]).stdout;
    let (read, _) =
        read_package_file_and_signature(&mut std::fs::File::open(&file).unwrap()).unwrap();
    let verified = notcho_core::signature::verify(&read, sig.as_bytes(), &[]).unwrap();
    let pin = Pin::Key(key(1).public());
    assert!(notcho_core::trust::check(Some(&verified), &pin, &[]).is_ok());

    let (_a, package) = signed_plugin("com.example.focus", "1.1.0", Some(2));
    let out = tempfile::tempdir().unwrap();
    let feed = out.path().join("feed.json");
    let feed = feed.to_str().unwrap();
    assert_eq!(world.run(&["feed", feed, URL, &package]).code, 0);
    let file = FeedFile::parse(&std::fs::read(feed).unwrap()).unwrap();
    assert_eq!(file.rotations, [rotate(&key(1), &key(2).public())]);
    assert!(file.verify("com.example.focus", &pin, &[], now()).is_ok());
}

#[test]
fn a_rotated_key_s_backup_keeps_its_chain() {
    let mut world = World::with_key();
    rotated(&world, 2);
    world.env.insert(PASSPHRASE_VAR, "pass".to_owned());
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("backup.json");
    let file = file.to_str().unwrap();
    assert_eq!(world.run(&["keys", "export", file]).code, 0);
    let backup = std::fs::read_to_string(file).unwrap();
    let chain = vec![rotate(&key(1), &key(2).public())];
    let signer = import(&backup, "pass").unwrap();
    assert_eq!((signer.key.seed(), &signer.rotations), ([2; 32], &chain));

    // In CI, and imported on another computer.
    let mut ci = World::new();
    ci.env.insert(KEY_VAR, backup);
    ci.env.insert(PASSPHRASE_VAR, "pass".to_owned());
    assert_eq!(signed_by(&ci).rotations, chain);
    let mut other = World::new();
    other.env.insert(PASSPHRASE_VAR, "pass".to_owned());
    assert_eq!(other.run(&["keys", "import", file]).code, 0);
    assert_eq!(signed_by(&other).rotations, chain);
}

#[test]
fn a_chain_that_doesn_t_reach_its_key_doesn_t_read() {
    let mut value: serde_json::Value = {
        let world = World::with_key();
        rotated(&world, 2);
        let secret = world.keychain.secret.borrow().clone().unwrap();
        serde_json::from_str(&secret).unwrap()
    };
    value["rotations"][0] = serde_json::to_value(rotate(&key(1), &key(3).public())).unwrap();
    let world = World::new();
    *world.keychain.secret.borrow_mut() = Some(value.to_string());
    let outcome = world.run(&["keys", "show"]);
    assert_eq!(
        outcome,
        failed(
            1,
            "the keychain's notcho key couldn't be read: its rotations don't lead to it"
        )
    );
    let mut backup: serde_json::Value =
        serde_json::from_str(&export(&Signer::from(key(2)), "pass", &[2; 16], &[3; 24])).unwrap();
    backup["rotations"] = value["rotations"].clone();
    assert_eq!(
        import(&backup.to_string(), "pass").err().as_deref(),
        Some("its rotations don't lead to it")
    );
    for broken in ["{}", r#"{"seed":"!","rotations":[]}"#] {
        *world.keychain.secret.borrow_mut() = Some(broken.to_owned());
        assert_eq!(
            world.run(&["keys", "show"]),
            failed(
                1,
                "the keychain's notcho key couldn't be read: not a notcho key"
            )
        );
    }
}

#[test]
fn keys_rotate_needs_a_key_and_a_keychain_that_stores_the_new_one() {
    assert_eq!(
        rotated(&World::new(), 2),
        failed(1, "no key to rotate: create one with notcho keys new")
    );
    assert_eq!(
        rotated(&unreachable(), 2),
        failed(
            1,
            "the keychain's notcho key couldn't be read: no Secret Service"
        )
    );
    struct Refusing(MemoryKeychain);
    impl Keychain for Refusing {
        fn load(&self) -> Result<Option<String>, KeychainError> {
            self.0.load()
        }
        fn save(&self, _: &str) -> Result<(), String> {
            Err("denied".to_owned())
        }
        fn delete(&self) -> Result<bool, String> {
            unreachable!("keys never delete the key")
        }
    }
    let keychain = Refusing(MemoryKeychain::default());
    *keychain.0.secret.borrow_mut() = Some(STORED_1.to_owned());
    let outcome = run(
        &["keys", "rotate"],
        &Ports {
            keychain: &keychain,
            token: &MemoryKeychain::default(),
            env: &|_| None,
            random: &|buffer| buffer.fill(2),
            now: &now,
        },
    );
    assert_eq!(
        outcome,
        failed(1, "the key couldn't be stored in the keychain: denied")
    );
    assert_eq!(
        keychain.0.secret.borrow().as_deref(),
        Some(STORED_1),
        "the old key stays"
    );
}

// ---- keys revoke ---------------------------------------------------------------------------------

/// A feed of com.example.focus signed by key 1, as `notcho feed` writes it.
fn written_feed() -> (tempfile::TempDir, String) {
    let (_package_dir, package) = signed_plugin("com.example.focus", "1.0.0", Some(1));
    let dir = tempfile::Builder::new()
        .prefix("my feeds")
        .tempdir()
        .unwrap();
    let feed = dir.path().join("feed.json").to_str().unwrap().to_owned();
    assert_eq!(
        World::with_key().run(&["feed", &feed, URL, &package]).code,
        0
    );
    (dir, feed)
}

fn read_feed(file: &str) -> FeedFile {
    FeedFile::parse(&std::fs::read(file).unwrap()).unwrap()
}

const REVOKED_AFTER: &str = "upload them again: once the app reads the revocation, it installs nothing the key signed and flags the plugins it signed in Settings\nnothing the key signs installs from now on: to sign with a new key, remove \"notcho signing key\" from the keychain and run notcho keys new; users reinstall your plugins signed with it\n";

#[test]
fn keys_revoke_adds_the_key_s_own_revocation_to_each_feed() {
    let world = World::with_key();
    let ((_a, first), (_b, second)) = (written_feed(), written_feed());
    let before = read_feed(&first);
    assert_eq!(
        world.run(&["keys", "revoke", &first, &second]),
        ok(&format!(
            "revoked 3475 0f98 bd59 fcfc in {first}\nrevoked 3475 0f98 bd59 fcfc in {second}\n{REVOKED_AFTER}"
        ))
    );
    let revocation = revoke(&key(1), &key(1).public());
    for file in [&first, &second] {
        let feed = read_feed(file);
        assert_eq!(feed.revocations, std::slice::from_ref(&revocation));
        assert_eq!(
            (&feed.feed, &feed.signature),
            (&before.feed, &before.signature)
        );
        let pin = Pin::Key(key(1).public());
        assert!(feed.verify("com.example.focus", &pin, &[], now()).is_ok());
        let revoked = [key(1).public()];
        assert!(
            feed.verify("com.example.focus", &pin, &revoked, now())
                .is_err()
        );
    }
    assert!(revocation.verify_by(&key(1).public()));

    // Again: one revocation, and the others a feed carries stay.
    let mut feed = read_feed(&first);
    let market = revoke(&key(9), &key(2).public());
    feed.revocations.insert(0, market.clone());
    std::fs::write(&first, feed.to_json()).unwrap();
    assert_eq!(world.run(&["keys", "revoke", &first]).code, 0);
    assert_eq!(read_feed(&first).revocations, [market, revocation]);
    assert_eq!(world.run(&["keys", "show"]), ok(SHOWN_1), "the key stays");
    assert_eq!(world.random_calls.get(), 0);
}

#[test]
fn keys_revoke_needs_a_key_a_feed_and_feeds_it_can_read_and_write() {
    let (_dir, feed) = written_feed();
    let untouched = std::fs::read(&feed).unwrap();
    assert_eq!(
        World::new().run(&["keys", "revoke", &feed]),
        failed(1, "no key to revoke: create one with notcho keys new")
    );
    assert_eq!(
        unreachable().run(&["keys", "revoke", &feed]),
        failed(
            1,
            "the keychain's notcho key couldn't be read: no Secret Service"
        )
    );
    let world = World::with_key();
    assert_eq!(world.run(&["keys", "revoke"]).code, 2, "no feed");

    // A feed it can't read changes none: not even those before it.
    let missing = format!("{feed}.missing");
    let outcome = world.run(&["keys", "revoke", &feed, &missing]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.stderr.starts_with(&format!("notcho: {missing}: ")),
        "{outcome:?}"
    );
    let (_p, package) = plugin();
    let not_a_feed = world.run(&["keys", "revoke", &feed, &package]);
    assert!(
        not_a_feed
            .stderr
            .starts_with(&format!("notcho: {package}: the update feed")),
        "{not_a_feed:?}"
    );
    assert_eq!(std::fs::read(&feed).unwrap(), untouched);

    let mut readonly = std::fs::metadata(&feed).unwrap().permissions();
    readonly.set_readonly(true);
    std::fs::set_permissions(&feed, readonly).unwrap();
    let outcome = world.run(&["keys", "revoke", &feed]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.stderr.starts_with(&format!("notcho: {feed}: ")),
        "{outcome:?}"
    );
}
