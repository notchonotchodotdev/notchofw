//! The catalog check (ADR 0021): every message id the core and its FFI use has an English entry,
//! every entry is used, every other language has only English's ids, and no notice or `CoreError`
//! message is built from a literal sentence outside the catalog.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use notcho_core::l10n::{self, LOCALES, Message};

/// The crates whose code makes the core's user-facing messages.
const CRATES: &[&str] = &["notcho-core", "notcho-devserver", "notcho-ffi"];

fn sources() -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut found = Vec::new();
    let mut folders: Vec<PathBuf> = CRATES.iter().map(|c| crates.join(c).join("src")).collect();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = fs::read_to_string(&path).unwrap();
                found.push((path, production(&text).to_owned()));
            }
        }
    }
    found
}

/// `text` without its unit tests, which may build any notice they like.
fn production(text: &str) -> &str {
    text.find("#[cfg(test)]").map_or(text, |at| &text[..at])
}

/// The ids of a Fluent catalog's messages.
fn catalog_ids(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter(|line| line.starts_with(|c: char| c.is_ascii_lowercase()))
        .filter_map(|line| line.split_once(" =").map(|(id, _)| id.to_owned()))
        .collect()
}

/// The ids `Message::new` is called with in `code`.
fn used_ids(code: &str) -> BTreeSet<String> {
    code.match_indices("Message::new(\"")
        .map(|(at, call)| {
            let rest = &code[at + call.len()..];
            rest[..rest.find('"').unwrap()].to_owned()
        })
        .collect()
}

/// Whether a string literal's text reads as words once its `{…}` placeholders are gone.
fn has_words(literal: &str) -> bool {
    let mut depth = 0;
    literal.chars().any(|c| {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => return depth == 0 && c.is_alphabetic(),
        }
        false
    })
}

/// The string literals in `code`, but for catalog ids and argument names.
fn literals(code: &str) -> Vec<String> {
    let mut code = code.to_owned();
    for reference in ["Message::new(\"", ".arg(\""] {
        while let Some(at) = code.find(reference) {
            let name = at + reference.len();
            let end = name + code[name..].find('"').map_or(0, |end| end + 1);
            code.replace_range(at..end, "");
        }
    }
    code.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The text of the braces that open at or after `from`, matched.
fn braced(code: &str, from: usize) -> &str {
    let start = from + code[from..].find('{').unwrap();
    let mut depth = 0;
    for (at, c) in code[start..].char_indices() {
        depth += match c {
            '{' => 1,
            '}' => -1,
            _ => 0,
        };
        if depth == 0 {
            return &code[start..=start + at];
        }
    }
    &code[start..]
}

/// The literal sentences `code` builds a notice or `CoreError` message from, or passes as a
/// message's argument: each must be in the catalog instead.
fn literal_sentences(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    for constructor in ["HostNotice", "CoreError::"] {
        for (at, name) in code.match_indices(constructor) {
            let after = &code[at + name.len()..];
            let after = after.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
            if !after.trim_start().starts_with('{') {
                continue;
            }
            let body = braced(code, at);
            let Some(message) = body.find("message:").map(|m| &body[m..]) else {
                continue;
            };
            let value = message.split(['\n', ',']).next().unwrap_or_default();
            let value = if value.contains("format!(") {
                &message[..message.find(')').unwrap_or(message.len())]
            } else {
                value
            };
            found.extend(literals(value).into_iter().filter(|l| has_words(l)));
        }
    }
    for (at, call) in code.match_indices(".arg(\"") {
        let rest = &code[at + call.len()..];
        let rest = &rest[rest.find('"').unwrap() + 1..];
        let value = &rest[..rest.find(')').unwrap_or(rest.len())];
        found.extend(literals(value).into_iter().filter(|l| has_words(l)));
    }
    found
}

#[test]
fn every_id_the_core_uses_has_english_and_every_entry_is_used() {
    let english = catalog_ids(LOCALES[0].1);
    let used: BTreeSet<String> = sources()
        .iter()
        .flat_map(|(_, code)| used_ids(code))
        .collect();
    let missing: Vec<_> = used.difference(&english).collect();
    let unused: Vec<_> = english.difference(&used).collect();
    assert!(missing.is_empty(), "ids with no English entry: {missing:?}");
    assert!(
        unused.is_empty(),
        "English entries no code uses: {unused:?}"
    );
}

#[test]
fn every_language_has_only_englishs_ids() {
    let english = catalog_ids(LOCALES[0].1);
    for (language, source) in LOCALES {
        let extra: Vec<_> = catalog_ids(source).difference(&english).cloned().collect();
        assert!(
            extra.is_empty(),
            "{language} has ids English hasn't: {extra:?}"
        );
    }
}

#[test]
fn no_notice_or_core_error_message_is_a_literal_sentence() {
    let found: Vec<String> = sources()
        .iter()
        .flat_map(|(path, code)| {
            literal_sentences(code)
                .into_iter()
                .map(move |l| format!("{}: {l:?}", path.display()))
        })
        .collect();
    assert!(found.is_empty(), "move these to the catalog: {found:#?}");
}

#[test]
fn the_check_finds_literal_sentences_and_lets_placeholders_and_catalog_text_through() {
    let code = r#"
        HostNotice { severity, plugin: None, message: format!("{id} failed: {e}") };
        HostNotice { severity, plugin: None, message: "the core stopped".to_owned() };
        HostNotice { severity, plugin, message: l10n::render(&message) };
        CoreError::InvalidCommand { message: format!("{key}: {e}") };
        CoreError::Developer {
            message: format!(
                "can't listen on {folder}"
            ),
        };
        CoreError::Full;
        Message::new("file-refused").arg("path", path).arg("error", "not a file");
        Message::new("text").arg("text", format!("{name:?}"));
    "#;
    assert_eq!(
        literal_sentences(code),
        [
            "{id} failed: {e}",
            "the core stopped",
            "can't listen on {folder}",
            "not a file"
        ]
    );
    assert_eq!(
        used_ids(code),
        BTreeSet::from(["file-refused".into(), "text".into()])
    );
}

#[test]
fn the_catalogs_ids_are_its_messages_not_its_comments_or_variants() {
    let ids = catalog_ids(
        "# a comment = no\n## Group\n\nhello = hi\ncount = { $n ->\n   *[other] many\n}\n",
    );
    assert_eq!(ids, BTreeSet::from(["count".into(), "hello".into()]));
}

#[test]
fn until_a_host_passes_languages_the_core_renders_plain_english() {
    // No test in this binary sets the languages.
    let message = Message::new("registry-not-installed").arg("plugin", "p");
    assert_eq!(l10n::render(&message), "p isn't installed");
}
