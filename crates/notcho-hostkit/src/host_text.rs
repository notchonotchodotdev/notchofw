//! The Windows and Linux hosts' own text (spec §15.6): a Fluent catalog, `locales/en/host.ftl`,
//! rendered as the core's messages are (ADR 0021), in the first of the user's languages it has,
//! English the source and the fallback, its arguments isolated. 1.0 ships English only.

use notcho_core::l10n::Catalog;
pub use notcho_core::l10n::Message;

/// Every catalog the hosts ship, by language; English first.
pub const LOCALES: &[(&str, &str)] = &[("en", include_str!("../locales/en/host.ftl"))];

pub struct HostText(Catalog);

impl HostText {
    /// The text in the first of `languages` (BCP 47, the first preferred first) the hosts have.
    pub fn new(languages: &[String]) -> Self {
        Self(Catalog::with_locales(LOCALES, languages))
    }

    /// The message `id`, which has no arguments.
    pub fn say(&self, id: &'static str) -> String {
        self.0.render(&Message::new(id))
    }

    pub fn render(&self, message: &Message) -> String {
        self.0.render(message)
    }
}
