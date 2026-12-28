//! The hosting handoff's records and payloads (ADR 0030, spec §15.8).

use notcho_protocol::handoff::{
    DeviceProof, Grants, GuestApp, HandoffHello, HostRecord, Join, LicensePage, NOTCHO_APP,
    Register, Runtime, StorageWrite, Unregister, Yield, is_token,
};
use notcho_protocol::permission::Permission;
use serde_json::{Value, json};

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn record() -> Value {
    json!({ "port": 50123, "token": TOKEN, "runtime": "1.2.0", "abi": 1, "bundleId": "com.example.weather", "pid": 42 })
}

#[test]
fn a_host_record_reads_back_what_the_host_wrote() {
    let read = HostRecord::parse(&record().to_string()).unwrap();
    assert_eq!(
        read,
        HostRecord {
            port: 50123,
            token: TOKEN.into(),
            runtime: "1.2.0".into(),
            abi: 1,
            bundle_id: "com.example.weather".into(),
            pid: 42,
        }
    );
    assert_eq!(
        HostRecord::parse(&serde_json::to_string(&read).unwrap()).unwrap(),
        read
    );
    assert_eq!(read.runtime().unwrap(), Runtime::new("1.2.0", 1).unwrap());
    assert!(!read.is_notcho_app());
}

#[test]
fn a_field_a_newer_runtime_adds_is_ignored() {
    let mut newer = record();
    newer["later"] = json!(true);
    assert!(HostRecord::parse(&newer.to_string()).is_ok());
}

#[test]
fn notcho_app_is_known_by_its_bundle_id() {
    let mut app = record();
    app["bundleId"] = json!(NOTCHO_APP);
    assert!(HostRecord::parse(&app.to_string()).unwrap().is_notcho_app());
    assert_eq!(NOTCHO_APP, "dev.notchonotcho.notcho");
}

#[test]
fn a_host_record_that_isnt_whole_or_in_range_is_refused() {
    let broken = [
        ("port", json!(0)),
        ("port", json!(70000)),
        ("pid", json!(0)),
        ("bundleId", json!("")),
        ("runtime", json!("one")),
        ("token", json!("short")),
        ("token", json!(TOKEN.to_uppercase())),
        ("abi", json!(-1)),
    ];
    for (field, value) in broken {
        let mut bad = record();
        bad[field] = value.clone();
        assert!(
            HostRecord::parse(&bad.to_string()).is_err(),
            "{field}: {value}"
        );
    }
    let mut missing = record();
    missing.as_object_mut().unwrap().remove("token");
    assert!(HostRecord::parse(&missing.to_string()).is_err());
    assert!(
        HostRecord::parse("not json")
            .unwrap_err()
            .starts_with("host.json: ")
    );
}

#[test]
fn a_token_is_64_lowercase_hex_digits() {
    assert!(is_token(TOKEN));
    assert!(!is_token(&TOKEN[1..]));
    assert!(!is_token(&format!("{TOKEN}0")));
    assert!(!is_token(&TOKEN.replace('a', "g")));
    assert!(!is_token(&TOKEN.replace('0', "/")));
    assert!(!is_token(&TOKEN.replace('9', ":")));
    assert!(!is_token(&TOKEN.replace('a', "`")));
}

#[test]
fn a_runtime_needs_a_semver_version() {
    let runtime = Runtime::new("1.4.0-beta.1", 2).unwrap();
    assert_eq!(
        (runtime.version.to_string(), runtime.abi),
        ("1.4.0-beta.1".into(), 2)
    );
    assert!(Runtime::new("1.4", 1).unwrap_err().contains("1.4"));
}

#[test]
fn a_handoff_hello_carries_a_nonce_and_a_proof_never_the_token() {
    let guest: HandoffHello = serde_json::from_value(
        json!({ "versions": [1], "nonce": "n", "proof": "p", "token": TOKEN }),
    )
    .unwrap();
    assert_eq!(guest.nonce.as_deref(), Some("n"));
    assert_eq!(guest.proof.as_deref(), Some("p"));
    let host = HandoffHello {
        versions: vec![1],
        nonce: None,
        proof: Some("q".into()),
    };
    assert_eq!(
        serde_json::to_value(&host).unwrap(),
        json!({ "versions": [1], "proof": "q" })
    );
    let bare = HandoffHello {
        versions: vec![1],
        nonce: None,
        proof: None,
    };
    assert_eq!(
        serde_json::to_value(&bare).unwrap(),
        json!({ "versions": [1] })
    );
}

fn register() -> Value {
    json!({
        "package": "UEsDBA==",
        "grants": ["storage", "notch.alert"],
        "storage": { "count": 3 },
        "app": { "name": "Weather", "bundleId": "com.example.weather", "icon": "iVBORw==" },
        "runtime": "1.1.0",
        "abi": 1,
        "license": "{\"v\":1}",
        "device": { "key": "ed25519:AAAA", "signature": "c2ln" }
    })
}

#[test]
fn a_register_carries_the_package_grants_storage_app_and_runtime() {
    let read: Register = serde_json::from_value(register()).unwrap();
    assert_eq!(read.package().unwrap(), b"PK\x03\x04");
    assert_eq!(Register::encode(b"PK\x03\x04"), "UEsDBA==");
    assert_eq!(
        read.grants,
        vec![Permission::Storage, Permission::NotchAlert]
    );
    assert_eq!(read.storage["count"], json!(3));
    assert_eq!(
        read.app,
        GuestApp {
            name: "Weather".into(),
            bundle_id: "com.example.weather".into(),
            icon: Some("iVBORw==".into())
        }
    );
    assert_eq!(read.runtime().unwrap(), Runtime::new("1.1.0", 1).unwrap());
    assert_eq!(read.license.as_deref(), Some("{\"v\":1}"), "its token");
    let device = DeviceProof {
        key: "ed25519:AAAA".into(),
        signature: "c2ln".into(),
    };
    assert_eq!(
        read.device,
        Some(device),
        "its device key's proof (NOT-543)"
    );
    assert_eq!(serde_json::to_value(&read).unwrap(), register());
}

#[test]
fn a_register_without_storage_icon_or_license_has_none() {
    let mut bare = register();
    bare.as_object_mut().unwrap().remove("storage");
    bare.as_object_mut().unwrap().remove("license");
    bare.as_object_mut().unwrap().remove("device");
    bare["app"].as_object_mut().unwrap().remove("icon");
    let read: Register = serde_json::from_value(bare).unwrap();
    assert!(read.storage.is_empty());
    assert_eq!(read.license, None);
    assert_eq!(read.device, None, "an older guest proves no device");
    let written = serde_json::to_value(&read).unwrap();
    assert!(written.get("license").is_none());
    assert!(written.get("device").is_none());
    assert_eq!(read.app.icon, None);
    assert!(
        !serde_json::to_value(&read.app)
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("icon")
    );
}

#[test]
fn a_register_whose_package_or_runtime_is_bad_says_so() {
    let mut bad = register();
    bad["package"] = json!("not base64!");
    bad["runtime"] = json!("x");
    let read: Register = serde_json::from_value(bad).unwrap();
    assert!(
        read.package()
            .unwrap_err()
            .starts_with("package is not base64")
    );
    assert!(read.runtime().is_err());
    let mut unknown = register();
    unknown["grants"] = json!(["teleport"]);
    assert!(serde_json::from_value::<Register>(unknown).is_err());
}

#[test]
fn the_other_handoff_payloads_round_trip() {
    let unregister = json!({ "plugin": "com.example.weather" });
    let read: Unregister = serde_json::from_value(unregister.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), unregister);
    let storage = json!({ "plugin": "com.example.weather", "entries": { "a": [1] } });
    let read: StorageWrite = serde_json::from_value(storage.clone()).unwrap();
    assert_eq!(serde_json::to_value(read).unwrap(), storage);
    let grants = json!({ "plugin": "com.example.weather", "granted": ["storage"] });
    let read: Grants = serde_json::from_value(grants.clone()).unwrap();
    assert_eq!(read.granted, vec![Permission::Storage]);
    assert_eq!(read.license, None);
    assert_eq!(serde_json::to_value(read).unwrap(), grants);
    let licensed = json!({ "plugin": "com.example.weather", "granted": [], "license": "{}" });
    let read: Grants = serde_json::from_value(licensed.clone()).unwrap();
    assert_eq!(read.license.as_deref(), Some("{}"));
    assert_eq!(serde_json::to_value(read).unwrap(), licensed);
    let yielded: Yield = serde_json::from_value(json!({})).unwrap();
    assert_eq!(serde_json::to_value(yielded).unwrap(), json!({}));
    let page = json!({ "plugin": "com.example.weather", "restore": true });
    let read: LicensePage = serde_json::from_value(page.clone()).unwrap();
    assert!(read.restore);
    assert_eq!(serde_json::to_value(read).unwrap(), page);
}

#[test]
fn a_join_carries_notcho_apps_name_bundle_id_and_runtime() {
    let join = json!({ "app": { "name": "notcho", "bundleId": NOTCHO_APP }, "runtime": "1.3.0", "abi": 1 });
    let read: Join = serde_json::from_value(join.clone()).unwrap();
    assert_eq!(read.app.name, "notcho");
    assert_eq!(read.runtime().unwrap(), Runtime::new("1.3.0", 1).unwrap());
    assert_eq!(serde_json::to_value(&read).unwrap(), join);
    let mut bad = join;
    bad["runtime"] = json!("x");
    let read: Join = serde_json::from_value(bad).unwrap();
    assert!(read.runtime().is_err());
}
