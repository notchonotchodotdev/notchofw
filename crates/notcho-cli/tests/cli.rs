//! The `notcho` binary, run as the platform packages ship it.

use std::process::Command;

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
            stderr, "notcho: the native notcho is run by @notcho/cli; commands: --version\n",
            "{args:?}"
        );
    }
}
