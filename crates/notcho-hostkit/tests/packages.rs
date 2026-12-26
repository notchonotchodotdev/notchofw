//! The plugin packages the user opens (spec §15.6, `NotchoHostKit`'s `PackageOpener`): a file that
//! isn't a `.notchoplugin`, or one the core refuses at once, is an error notice naming the file.

use std::path::Path;

use notcho_hostkit::host_text::HostText;
use notcho_hostkit::packages::{is_package, not_a_package, not_installed};

const ISOLATED: fn(&str) -> String = |text| format!("\u{2068}{text}\u{2069}");

#[test]
fn a_package_is_a_notchoplugin_in_any_case() {
    assert!(is_package(Path::new("C:\\Downloads\\focus.notchoplugin")));
    assert!(is_package(Path::new("/tmp/My Plugin.NotchoPlugin")));
    assert!(!is_package(Path::new("/tmp/focus.zip")));
    assert!(!is_package(Path::new("/tmp/notchoplugin")), "no extension");
    assert!(!is_package(Path::new("/tmp/focus.notchoplugin.zip")));
}

#[test]
fn a_file_that_isn_t_a_package_is_an_error_naming_it() {
    let text = HostText::new(&[]);
    let notice = not_a_package(Path::new("/tmp/notes.txt"), &text);
    assert_eq!(notice.title, "notcho error");
    assert_eq!(
        notice.body,
        format!(
            "“{}” couldn't be installed: {}",
            ISOLATED("notes.txt"),
            ISOLATED("it isn't a notcho plugin (.notchoplugin).")
        )
    );
}

#[test]
fn a_package_the_core_refuses_says_why() {
    let text = HostText::new(&[]);
    let notice = not_installed(Path::new("/tmp/a.notchoplugin"), "it is too large", &text);
    assert_eq!(notice.title, "notcho error");
    assert_eq!(
        notice.body,
        format!(
            "“{}” couldn't be installed: {}",
            ISOLATED("a.notchoplugin"),
            ISOLATED("it is too large")
        )
    );
    let root = not_installed(Path::new("/"), "no", &text);
    assert!(
        root.body.starts_with(&format!("“{}”", ISOLATED("/"))),
        "no file name: the path"
    );
}
