//! Launch at login (spec §15.6) behind the `LoginItem` port: the Windows Run key, tested here with
//! a fake.

use std::cell::Cell;
use std::io;

use notcho_hostkit::host_text::HostText;
use notcho_hostkit::login::{LoginItem, switch};

/// The OS's record: on or off, and whether changing it fails.
#[derive(Default)]
struct Fake {
    on: Cell<bool>,
    fails: bool,
}

impl LoginItem for Fake {
    fn is_on(&self) -> bool {
        self.on.get()
    }
    fn set(&self, on: bool) -> io::Result<()> {
        if self.fails {
            return Err(io::Error::other("access denied"));
        }
        self.on.set(on);
        Ok(())
    }
}

#[test]
fn switching_turns_it_on_then_off() {
    let (item, text) = (Fake::default(), HostText::new(&[]));
    assert_eq!(switch(&item, &text), None);
    assert!(item.is_on());
    assert_eq!(switch(&item, &text), None);
    assert!(!item.is_on());
}

#[test]
fn a_change_the_os_refuses_says_why_and_changes_nothing() {
    let item = Fake {
        fails: true,
        ..Fake::default()
    };
    assert_eq!(
        switch(&item, &HostText::new(&[])),
        Some("Launch at login couldn't be changed: \u{2068}access denied\u{2069}".to_owned())
    );
    assert!(!item.is_on());
}
