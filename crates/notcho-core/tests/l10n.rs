//! The core's message catalog (ADR 0021): ids rendered in the user's first language the core has,
//! English the fallback, text the core doesn't own isolated.

use notcho_core::l10n::{self, Catalog, Message};

const EN: &str = "
greeting = hello { $name }
crashed = { $plugin } crashed { $count ->
    [one] once
   *[other] { $count } times
}
wrapped = not installed: { $error }
english-only = only in English
";
const FR: &str = "
greeting = bonjour { $name }
wrapped = pas installé : { $error }
";
const LOCALES: &[(&str, &str)] = &[("en", EN), ("fr", FR)];

fn catalog(languages: &[&str]) -> Catalog {
    let languages: Vec<String> = languages.iter().map(|&l| l.to_owned()).collect();
    Catalog::with_locales(LOCALES, &languages)
}

fn greeting() -> Message {
    Message::new("greeting").arg("name", "Ada")
}

#[test]
fn english_renders_its_named_arguments_isolated() {
    assert_eq!(
        catalog(&["en"]).render(&greeting()),
        "hello \u{2068}Ada\u{2069}"
    );
}

#[test]
fn the_first_preferred_language_the_core_has_is_used() {
    let picked = catalog(&["de", "fr-CA", "en"]);
    assert_eq!(picked.language(), "fr");
    assert_eq!(picked.render(&greeting()), "bonjour \u{2068}Ada\u{2069}");
}

#[test]
fn a_tag_matches_by_its_language_whatever_its_case_or_separator() {
    assert_eq!(catalog(&["FR_ca"]).language(), "fr");
    assert_eq!(catalog(&["en-US"]).language(), "en");
}

#[test]
fn no_language_the_core_has_falls_back_to_english() {
    assert_eq!(catalog(&["de", "ja"]).language(), "en");
    assert_eq!(catalog(&[]).language(), "en");
    assert_eq!(catalog(&[""]).language(), "en");
}

#[test]
fn a_message_missing_from_the_language_renders_in_english() {
    let french = catalog(&["fr"]);
    assert_eq!(
        french.render(&Message::new("english-only")),
        "only in English"
    );
}

#[test]
fn an_unknown_id_renders_as_the_id_rather_than_failing() {
    assert_eq!(catalog(&["fr"]).render(&Message::new("nowhere")), "nowhere");
}

#[test]
fn a_message_argument_is_rendered_in_the_same_language() {
    let message = Message::new("wrapped").arg("error", greeting());
    assert_eq!(
        catalog(&["fr"]).render(&message),
        "pas installé : \u{2068}bonjour \u{2068}Ada\u{2069}\u{2069}"
    );
}

#[test]
fn a_number_argument_selects_the_plural() {
    let crashed = |count: u64| {
        Message::new("crashed")
            .arg("plugin", "p")
            .arg("count", count)
    };
    let en = catalog(&["en"]);
    // A plain English rendering shows the choice without the marks around each placeable.
    let plain = Catalog::plain(EN);
    assert_eq!(plain.render(&crashed(1)), "p crashed once");
    assert_eq!(plain.render(&crashed(4)), "p crashed 4 times");
    assert!(en.render(&crashed(4)).contains("4\u{2069} times"));
}

#[test]
fn plain_english_has_no_isolation_marks_for_logs_and_developers() {
    let message = Message::new("wrapped").arg("error", greeting());
    assert_eq!(
        Catalog::plain(EN).render(&message),
        "not installed: hello Ada"
    );
}

#[test]
fn the_core_renders_in_the_languages_the_host_set() {
    // The core ships English only (1.0), so every preference renders it.
    l10n::use_languages(&["fr".to_owned(), "en-GB".to_owned()]);
    let message = Message::new("plugin-suspended").arg("plugin", "p");
    assert_eq!(
        l10n::render(&message),
        "\u{2068}p\u{2069} was suspended: it ran over its CPU time 3 times in a minute"
    );
    assert_eq!(
        l10n::english(&message),
        "p was suspended: it ran over its CPU time 3 times in a minute"
    );
}

#[test]
fn every_shipped_catalog_parses_and_english_is_first() {
    assert_eq!(l10n::LOCALES[0].0, "en");
    for (language, source) in l10n::LOCALES {
        let catalog = Catalog::with_locales(&[(language, source)], &[(*language).to_owned()]);
        assert_eq!(catalog.language(), *language);
    }
}

#[test]
#[should_panic(expected = "a catalog that doesn't parse")]
fn a_catalog_that_doesnt_parse_fails_loudly_in_tests() {
    let _ = Catalog::with_locales(&[("en", "= nothing")], &[]);
}
