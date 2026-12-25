//! When a plugin the app bundles is installed (spec §15.6).

use notcho_core::bundled::{is_new, wanted};
use notcho_protocol::manifest::Version;

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

#[test]
fn a_version_is_new_until_it_or_a_later_one_was_offered() {
    assert!(is_new(&v("1.0.0"), None));
    assert!(is_new(&v("1.1.0"), Some(&v("1.0.0"))));
    assert!(!is_new(&v("1.0.0"), Some(&v("1.0.0"))), "offered once");
    assert!(
        !is_new(&v("1.0.0"), Some(&v("1.1.0"))),
        "an older app offers nothing"
    );
}

#[test]
fn the_first_version_offered_is_installed_unless_it_is_installed_already() {
    assert!(wanted(None, None, &v("1.0.0")));
    assert!(
        wanted(None, Some(&v("0.9.0")), &v("1.0.0")),
        "an older one the user installed is updated"
    );
    assert!(!wanted(None, Some(&v("1.0.0")), &v("1.0.0")));
    assert!(
        !wanted(None, Some(&v("2.0.0")), &v("1.0.0")),
        "a newer one the user installed isn't downgraded"
    );
}

#[test]
fn a_later_version_updates_one_still_installed_but_never_reinstalls_one_the_user_removed() {
    let offered = Some(v("1.0.0"));
    assert!(wanted(offered.as_ref(), Some(&v("1.0.0")), &v("1.1.0")));
    assert!(
        !wanted(offered.as_ref(), None, &v("1.1.0")),
        "uninstalled after it was offered"
    );
    assert!(!wanted(offered.as_ref(), Some(&v("1.2.0")), &v("1.1.0")));
}
