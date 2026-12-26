//! The Windows and Linux hosts' own text (spec §15.6, ADR 0021): a Fluent catalog, English the
//! source and the fallback, its arguments isolated; and kept whole: every id the hosts use has an
//! English entry, and every entry is used.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use notcho_hostkit::host_text::{HostText, LOCALES, Message};

const ISOLATED: fn(&str) -> String = |text| format!("\u{2068}{text}\u{2069}");

#[test]
fn a_message_renders_in_english_with_its_arguments_isolated() {
    let text = HostText::new(&["en-CA".to_owned()]);
    assert_eq!(text.say("menu-settings"), "Settings…");
    let about = text.render(&Message::new("about-version").arg("version", "1.0.0"));
    assert_eq!(about, format!("Version {}", ISOLATED("1.0.0")));
}

#[test]
fn a_language_without_a_catalog_falls_back_to_english() {
    for languages in [vec!["fr-FR".to_owned(), "de".to_owned()], Vec::new()] {
        assert_eq!(HostText::new(&languages).say("menu-quit"), "Quit notcho");
    }
}

/// The source folders whose code looks host text up.
fn sources() -> Vec<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut folders: Vec<PathBuf> = [
        "crates/notcho-hostkit/src",
        "hosts/windows/src",
        "hosts/linux/src",
    ]
    .iter()
    .map(|f| root.join(f))
    .collect();
    let mut found = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                found.push(fs::read_to_string(&path).unwrap());
            }
        }
    }
    found
}

/// The ids `code` looks up: `say("…")` and `Message::new("…")`.
fn used_ids(code: &str) -> BTreeSet<String> {
    ["say(\"", "Message::new(\""]
        .iter()
        .flat_map(|call| code.match_indices(call))
        .map(|(at, call)| {
            let rest = &code[at + call.len()..];
            rest[..rest.find('"').unwrap()].to_owned()
        })
        .collect()
}

#[test]
fn every_id_the_hosts_use_has_an_english_entry_and_every_entry_is_used() {
    let catalog: BTreeSet<String> = LOCALES[0]
        .1
        .lines()
        .filter(|line| line.starts_with(|c: char| c.is_ascii_lowercase()))
        .filter_map(|line| line.split_once(" =").map(|(id, _)| id.to_owned()))
        .collect();
    let used: BTreeSet<String> = sources().iter().flat_map(|code| used_ids(code)).collect();
    assert_eq!(LOCALES[0].0, "en");
    assert_eq!(used, catalog);
}
