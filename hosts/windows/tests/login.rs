//! Launch at login (spec §15.6): a value under the user's Run key, named for the app's id, that
//! starts its executable.

use std::path::Path;

use notcho_windows::{RUN_KEY, run_command, starts_exe};

#[test]
fn the_run_value_starts_the_executable_quoted() {
    let exe = Path::new(r"C:\Users\me\AppData\Local\Programs\my apps\Weather.exe");
    assert_eq!(
        run_command(exe),
        r#""C:\Users\me\AppData\Local\Programs\my apps\Weather.exe""#
    );
    assert_eq!(RUN_KEY, r"Software\Microsoft\Windows\CurrentVersion\Run");
}

#[test]
fn launch_at_login_is_on_only_while_the_value_starts_this_executable() {
    let exe = Path::new(r"C:\Program Files\notcho\notcho.exe");
    assert!(starts_exe(r#""C:\Program Files\notcho\notcho.exe""#, exe));
    // Windows paths ignore case.
    assert!(starts_exe(r#""c:\PROGRAM FILES\NOTCHO\NOTCHO.EXE""#, exe));
    // Another copy, a moved install, the path unquoted, or nothing.
    assert!(!starts_exe(r#""D:\old\notcho.exe""#, exe));
    assert!(!starts_exe(r"C:\Program Files\notcho\notcho.exe", exe));
    assert!(!starts_exe("", exe));
}
