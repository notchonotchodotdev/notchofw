//! The `notcho` binary, run as the platform packages ship it.

use std::io::Write;
use std::process::{Command, Stdio};

fn notcho(args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_notcho"))
        .args(args)
        .output()
        .expect("the binary runs");
    (
        output.status.code().expect("an exit code"),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn prints_its_version() {
    let (code, stdout, stderr) = notcho(&["--version"]);
    assert_eq!(code, 0);
    assert_eq!(stdout, format!("notcho {}\n", env!("CARGO_PKG_VERSION")));
    assert_eq!(stderr, "");
}

#[test]
fn refuses_a_missing_or_unknown_command_with_exit_2() {
    for args in [
        &[][..],
        &["nope"][..],
        &["--nope", "x"][..],
        &["verify-package"][..],
        &["verify-package", "a", "b"][..],
        &["app-info"][..],
        &["app-info", "a", "b"][..],
        &["keys"][..],
        &["keys", "spin"][..],
        &["sign-package"][..],
    ] {
        let (code, stdout, stderr) = notcho(args);
        assert_eq!(code, 2, "{args:?}");
        assert_eq!(stdout, "");
        assert_eq!(stderr, format!("{}\n", notcho_cli::USAGE), "{args:?}");
    }
}

#[test]
fn serves_the_test_host_on_stdio() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_notcho"))
        .arg("test-host")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("the binary runs");
    // A line that isn't a message: the host answers with an error and keeps serving.
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(b"not json\n")
        .expect("written");
    let output = child.wait_with_output().expect("it exits");
    assert!(!output.stdout.is_empty(), "it answered");
}

const MANIFEST: &str = r#"{"schemaVersion":1,"id":"com.example.focus","name":"Focus","version":"1.0.0","category":"widget","presentation":"on-demand","engines":{"notcho":"^1.0.0"}}"#;

/// A `.notchoplugin` holding `files`, in a folder whose name has a space.
fn package(files: &[(&str, &str)]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::Builder::new()
        .prefix("my plugin")
        .tempdir()
        .expect("a temp dir");
    let path = dir.path().join("com.example.focus 1.0.0.notchoplugin");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).expect("created"));
    for (name, text) in files {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .expect("an entry");
        zip.write_all(text.as_bytes()).expect("written");
    }
    zip.finish().expect("finished");
    (dir, path)
}

fn verify(path: &std::path::Path) -> (i32, String, String) {
    notcho(&["verify-package", path.to_str().expect("a UTF-8 path")])
}

#[test]
fn verifies_a_package_the_core_reads() {
    let (_dir, path) = package(&[
        ("notcho.json", MANIFEST),
        ("index.js", "export default {};"),
    ]);
    assert_eq!(verify(&path), (0, "unsigned\n".into(), String::new()));
}

#[test]
fn refuses_a_package_the_core_refuses_with_its_reason() {
    let (_dir, path) = package(&[("notcho.json", MANIFEST)]);
    assert_eq!(
        verify(&path),
        (
            1,
            String::new(),
            "notcho: the package has no index.js\n".into()
        )
    );
    let (_dir, path) = package(&[
        ("notcho.json", MANIFEST),
        ("index.js", ""),
        ("notes.txt", ""),
    ]);
    let (code, _, stderr) = verify(&path);
    assert_eq!(
        (code, stderr.starts_with("notcho: notes.txt is not allowed")),
        (1, true),
        "{stderr}"
    );
}

#[test]
fn refuses_a_manifest_the_core_refuses_with_the_field() {
    let (_dir, path) = package(&[("notcho.json", r#"{"schemaVersion":1}"#), ("index.js", "")]);
    let (code, stdout, stderr) = verify(&path);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert!(stderr.starts_with("notcho: notcho.json: "), "{stderr}");
}

#[test]
fn refuses_a_file_that_is_missing_or_not_a_zip() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let missing = dir.path().join("gone.notchoplugin");
    let (code, _, stderr) = verify(&missing);
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with(&format!("notcho: {}: ", missing.display())),
        "{stderr}"
    );
    let text = dir.path().join("text.notchoplugin");
    std::fs::write(&text, "not a zip").expect("written");
    let (code, _, stderr) = verify(&text);
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("notcho: not a valid package: "),
        "{stderr}"
    );
}

/// `notcho app-info` on a manifest file holding `text`, in a folder whose name has a space.
fn app_info(text: &str) -> (i32, String, String) {
    let dir = tempfile::Builder::new()
        .prefix("my plugin")
        .tempdir()
        .expect("a temp dir");
    let path = dir.path().join("notcho.json");
    std::fs::write(&path, text).expect("written");
    notcho(&["app-info", path.to_str().expect("a UTF-8 path")])
}

#[test]
fn prints_the_app_with_its_defaults_from_the_plugin() {
    let manifest = MANIFEST.replace(
        r#""version":"1.0.0""#,
        r#""version":"1.2.0-beta.1","author":"Ann""#,
    );
    assert_eq!(
        app_info(&manifest),
        (
            0,
            r#"{"name":"Focus","bundleId":"com.example.focus","icon":null,"version":"1.2.0","copyright":"Copyright © Ann","category":"utilities","minimumSystemVersion":"14.0","updates":null}"#.to_owned() + "\n",
            String::new()
        )
    );
}

#[test]
fn prints_the_app_section_as_written() {
    let manifest = MANIFEST.replace(
        r#""category":"widget""#,
        r#""category":"widget","app":{"name":"Focus Pro","bundleId":"com.example.FocusPro","icon":"assets/icon.png","version":"2.0.0","copyright":"© Ann","category":"developer-tools","minimumSystemVersion":"15","updates":{"feedUrl":"https://example.com/appcast.xml","publicKey":"J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U="}}"#,
    );
    assert_eq!(
        app_info(&manifest),
        (
            0,
            r#"{"name":"Focus Pro","bundleId":"com.example.FocusPro","icon":"assets/icon.png","version":"2.0.0","copyright":"© Ann","category":"developer-tools","minimumSystemVersion":"15","updates":{"feedUrl":"https://example.com/appcast.xml","publicKey":"J9Hb4hMebM/q1U9sSv22uRo2sfvDzOIi+QXQH9+th2U="}}"#.to_owned() + "\n",
            String::new()
        )
    );
}

#[test]
fn refuses_a_manifest_it_cant_read_for_the_app() {
    let (code, stdout, stderr) = app_info(r#"{"schemaVersion":1}"#);
    assert_eq!((code, stdout.as_str()), (1, ""));
    assert!(stderr.starts_with("notcho: notcho.json: "), "{stderr}");
    let (code, _, stderr) = notcho(&["app-info", "/nowhere/notcho.json"]);
    assert_eq!(code, 1);
    assert!(
        stderr.starts_with("notcho: /nowhere/notcho.json: "),
        "{stderr}"
    );
}

#[test]
fn signs_with_an_exported_key_from_the_environment_and_verifies_it() {
    let (dir, path) = package(&[
        ("notcho.json", MANIFEST),
        ("index.js", "export default {};"),
    ]);
    let key = || notcho_core::signature::DeveloperKey::from_seed([1; 32]);
    let backup = notcho_cli::export(&key().into(), "ci secret", &[2; 16], &[3; 24]);
    let output = Command::new(env!("CARGO_BIN_EXE_notcho"))
        .args(["sign-package", path.to_str().expect("a UTF-8 path")])
        .env(notcho_cli::KEY_VAR, backup)
        .env(notcho_cli::PASSPHRASE_VAR, "ci secret")
        .output()
        .expect("the binary runs");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let signature = String::from_utf8(output.stdout).expect("UTF-8");

    let signed = dir.path().join("signed.notchoplugin");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&signed).expect("created"));
    for (name, text) in [
        ("notcho.json", MANIFEST),
        ("index.js", "export default {};"),
        ("notcho.sig", signature.as_str()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .expect("an entry");
        zip.write_all(text.as_bytes()).expect("written");
    }
    zip.finish().expect("finished");
    assert_eq!(
        verify(&signed),
        (
            0,
            format!(
                "signed by {} ({})\n",
                key().public().fingerprint(),
                key().public()
            ),
            String::new()
        )
    );
}
