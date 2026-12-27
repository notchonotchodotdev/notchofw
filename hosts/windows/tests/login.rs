//! Launch at login (spec §15.6): a value under the user's Run key, named for the app's id, that
//! starts its executable.

use std::path::Path;

use notcho_windows::{RUN_KEY, run_command};

#[test]
fn the_run_value_starts_the_executable_quoted() {
    let exe = Path::new(r"C:\Users\me\AppData\Local\Programs\my apps\Weather.exe");
    assert_eq!(
        run_command(exe),
        r#""C:\Users\me\AppData\Local\Programs\my apps\Weather.exe""#
    );
    assert_eq!(RUN_KEY, r"Software\Microsoft\Windows\CurrentVersion\Run");
}
