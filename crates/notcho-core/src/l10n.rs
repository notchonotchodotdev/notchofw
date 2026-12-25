//! The core's user-facing messages (ADR 0021): each has a stable id and named arguments, rendered
//! from the Fluent catalog of the first of the user's languages the core has, English the source
//! and the fallback. Text the core doesn't own (names, ids, errors from plugins or the OS, paths)
//! is an argument, isolated and never translated. The wire carries the rendered text.

use std::sync::{Arc, LazyLock, RwLock};

use fluent_bundle::concurrent::FluentBundle;
use fluent_bundle::{FluentArgs, FluentResource, FluentValue};
use unic_langid::LanguageIdentifier;

/// Every catalog the core ships, by language; English first.
pub const LOCALES: &[(&str, &str)] = &[("en", include_str!("../locales/en/core.ftl"))];

/// A message to render: its catalog id and named arguments.
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    id: &'static str,
    args: Vec<(&'static str, Arg)>,
}

/// A message's argument: text inserted as it is, a number (plurals select on it), or another
/// message, rendered in the same language.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Text(String),
    Number(u64),
    Message(Message),
}

impl From<String> for Arg {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&str> for Arg {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<u64> for Arg {
    fn from(number: u64) -> Self {
        Self::Number(number)
    }
}

impl From<Message> for Arg {
    fn from(message: Message) -> Self {
        Self::Message(message)
    }
}

impl Message {
    #[must_use]
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            args: Vec::new(),
        }
    }

    #[must_use]
    pub fn arg(mut self, name: &'static str, value: impl Into<Arg>) -> Self {
        self.args.push((name, value.into()));
        self
    }
}

type Bundle = FluentBundle<FluentResource>;

/// The bundles messages are looked up in, in order: the chosen language's, then English's.
pub struct Catalog {
    language: &'static str,
    bundles: Vec<Bundle>,
}

impl Catalog {
    /// The catalog of the first of `languages` (BCP 47 tags, the first preferred first) that
    /// `locales` has, matched by its language subtag, with English (`locales`' first) behind it.
    #[must_use]
    pub fn with_locales(locales: &[(&'static str, &str)], languages: &[String]) -> Self {
        let chosen = languages
            .iter()
            .find_map(|tag| {
                let language = tag.split(['-', '_']).next().unwrap_or_default();
                locales
                    .iter()
                    .find(|(have, _)| have.eq_ignore_ascii_case(language))
            })
            .unwrap_or(&locales[0]);
        let mut bundles = vec![bundle(chosen.0, chosen.1, true)];
        if chosen.0 != locales[0].0 {
            bundles.push(bundle(locales[0].0, locales[0].1, true));
        }
        Self {
            language: chosen.0,
            bundles,
        }
    }

    /// English `source` without isolation marks: the text of log lines and developer output.
    #[must_use]
    pub fn plain(source: &str) -> Self {
        Self {
            language: "en",
            bundles: vec![bundle("en", source, false)],
        }
    }

    /// The language messages render in.
    #[must_use]
    pub fn language(&self) -> &'static str {
        self.language
    }

    /// `message` in the first bundle that has it; its id if none has (the catalog check keeps
    /// every id the core uses in English).
    #[must_use]
    pub fn render(&self, message: &Message) -> String {
        let found = self.bundles.iter().find_map(|bundle| {
            let pattern = bundle.get_message(message.id)?.value()?;
            Some((bundle, pattern))
        });
        let Some((bundle, pattern)) = found else {
            return message.id.to_owned();
        };
        let mut args = FluentArgs::new();
        for (name, value) in &message.args {
            let value = match value {
                Arg::Text(text) => FluentValue::from(text.as_str()),
                Arg::Number(number) => FluentValue::from(*number),
                Arg::Message(inner) => FluentValue::from(self.render(inner)),
            };
            args.set(*name, value);
        }
        // A missing argument renders as its name; the core's tests render every message.
        let mut errors = Vec::new();
        bundle
            .format_pattern(pattern, Some(&args), &mut errors)
            .into_owned()
    }
}

fn bundle(language: &str, source: &str, isolating: bool) -> Bundle {
    let id: LanguageIdentifier = language
        .parse()
        .expect("a catalog's language is a BCP 47 tag");
    let resource = FluentResource::try_new(source.to_owned())
        .unwrap_or_else(|_| panic!("a catalog that doesn't parse: {language}"));
    let mut bundle = Bundle::new_concurrent(vec![id]);
    bundle.set_use_isolating(isolating);
    bundle
        .add_resource(resource)
        .expect("a catalog's ids are distinct");
    bundle
}

/// Plain English until a host passes the user's languages: the developer tools (the test host,
/// the simulator) never do, so plugin developers read and match their notices as plain text.
static CURRENT: LazyLock<RwLock<Arc<Catalog>>> =
    LazyLock::new(|| RwLock::new(Arc::new(Catalog::plain(LOCALES[0].1))));

static ENGLISH: LazyLock<Catalog> = LazyLock::new(|| Catalog::plain(LOCALES[0].1));

/// Renders messages in the first of `languages` the core has from now on: the host's preferred
/// languages, passed as it starts the core. A change applies from the next start.
pub fn use_languages(languages: &[String]) {
    let catalog = Arc::new(Catalog::with_locales(LOCALES, languages));
    *CURRENT.write().expect("nothing panics holding the catalog") = catalog;
}

/// `message` in the user's language, for a notice or a `CoreError`.
#[must_use]
pub fn render(message: &Message) -> String {
    let catalog = Arc::clone(&CURRENT.read().expect("nothing panics holding the catalog"));
    catalog.render(message)
}

/// `message` in plain English, for logs and developers.
#[must_use]
pub fn english(message: &Message) -> String {
    ENGLISH.render(message)
}

/// The CLDR plural category of `n` in `locale` (BCP 47), for plugins' message catalogs, whose
/// sandbox has no `Intl` (spec §11.2): `zero`, `one`, `two`, `few`, `many` or `other`. A tag that
/// doesn't parse, a language without rules, or a number that isn't finite is `other`.
#[must_use]
pub fn plural_category(locale: &str, n: f64) -> &'static str {
    use intl_pluralrules::{PluralCategory, PluralRuleType, PluralRules};
    let category = (n.is_finite())
        .then(|| locale.parse::<LanguageIdentifier>().ok())
        .flatten()
        .and_then(|id| {
            // The rules are by language: `en-CA` reads `en`'s.
            let language = LanguageIdentifier::from_parts(id.language, None, None, &[]);
            PluralRules::create(id, PluralRuleType::CARDINAL)
                .or_else(|_| PluralRules::create(language, PluralRuleType::CARDINAL))
                .ok()
        })
        .and_then(|rules| rules.select(n).ok());
    match category {
        Some(PluralCategory::ZERO) => "zero",
        Some(PluralCategory::ONE) => "one",
        Some(PluralCategory::TWO) => "two",
        Some(PluralCategory::FEW) => "few",
        Some(PluralCategory::MANY) => "many",
        _ => "other",
    }
}
