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
    for args in [&[][..], &["nope"][..], &["--nope", "x"][..]] {
        let (code, stdout, stderr) = notcho(args);
        assert_eq!(code, 2, "{args:?}");
        assert_eq!(stdout, "");
        assert_eq!(
            stderr,
            "notcho: the native notcho is run by @notcho/cli; commands: --version, test-host\n",
            "{args:?}"
        );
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
