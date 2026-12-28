//! Settings → Store as the Windows and Linux hosts have it (spec §13.6, §15.6): `NotchoHostKit`'s
//! `StoreSettingsModel`. The core fetches and verifies the marketplace's catalog, searches it and
//! installs from it; this reads what the core reports (`PluginsObserver::store_changed`) and makes
//! rows of it: a search field, the categories, and each listing with its verified badge and its
//! Install or Update button. Only notcho has it, not a standalone app (spec §15.8).

use serde_json::Value;

use crate::app_menu::CoreCommand;
use crate::host_text::{HostText, Message};
use crate::plugin_settings::{PaneAction, Row, RowKind};
use crate::prompts::label;

/// One listing as the core reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct StoreListing {
    pub id: String,
    pub name: String,
    pub summary: Option<String>,
    /// The developer's verified domain.
    pub domain: Option<String>,
    pub rating: Option<f64>,
    pub version: String,
    /// By their manifest names.
    pub permissions: Vec<String>,
    /// `install`, `update` or `installed`.
    pub action: String,
}

/// The store as the core reports it.
#[derive(Debug, Clone, PartialEq)]
pub struct Store {
    /// `closed`, `loading`, `unavailable`, `failed` or `ready`.
    pub state: String,
    /// Why it failed.
    pub error: Option<String>,
    /// The marketplace that verified the listings.
    pub marketplace: Option<String>,
    pub query: String,
    pub category: Option<String>,
    pub categories: Vec<String>,
    pub listings: Vec<StoreListing>,
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key)?.as_str().map(str::to_owned)
}

/// `None` for a missing or `null` value, else its text; `Err` for another kind of value.
fn optional(value: &Value, key: &str) -> Result<Option<String>, ()> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_str().map(|t| Some(t.to_owned())).ok_or(()),
    }
}

fn texts(value: &Value, key: &str) -> Option<Vec<String>> {
    let list = value.get(key)?.as_array()?;
    list.iter().map(|v| v.as_str().map(str::to_owned)).collect()
}

impl StoreListing {
    fn from_json(listing: &Value) -> Option<Self> {
        let rating = match listing.get("rating") {
            None | Some(Value::Null) => None,
            Some(rating) => Some(rating.as_f64()?),
        };
        Some(Self {
            id: text(listing, "id")?,
            name: text(listing, "name")?,
            summary: optional(listing, "summary").ok()?,
            domain: optional(listing, "domain").ok()?,
            rating,
            version: text(listing, "version")?,
            permissions: texts(listing, "permissions")?,
            action: text(listing, "action")?,
        })
    }
}

impl Store {
    /// The core's JSON; `None` when it doesn't parse.
    pub fn parse(json: &str) -> Option<Self> {
        let store: Value = serde_json::from_str(json).ok()?;
        let listings = store.get("listings")?.as_array()?;
        Some(Self {
            state: text(&store, "state")?,
            error: optional(&store, "error").ok()?,
            marketplace: optional(&store, "marketplace").ok()?,
            query: text(&store, "query")?,
            category: optional(&store, "category").ok()?,
            categories: texts(&store, "categories")?,
            listings: listings
                .iter()
                .map(StoreListing::from_json)
                .collect::<Option<_>>()?,
        })
    }

    /// Settings → Store's rows.
    pub fn rows(&self, text: &HostText, rows: &mut Vec<Row>) {
        rows.push(Row::new(
            RowKind::Heading,
            text.say("settings-store"),
            false,
        ));
        match self.state.as_str() {
            "ready" => {}
            "unavailable" => {
                let why = text.say("settings-store-unavailable");
                return rows.push(Row::new(RowKind::Text, why, false));
            }
            "failed" => {
                let why = Message::new("settings-store-failed")
                    .arg("error", self.error.clone().unwrap_or_default());
                rows.push(Row::new(RowKind::Error, text.render(&why), false));
                let again = RowKind::Button(PaneAction::OpenStore);
                return rows.push(Row::new(again, text.say("settings-store-try-again"), true));
            }
            // Closed, loading, or a state this host doesn't know.
            _ => {
                let loading = text.say("settings-store-loading");
                return rows.push(Row::new(RowKind::Text, loading, false));
            }
        }
        rows.push(Row {
            accessible_label: Some(text.say("settings-store-search")),
            ..Row::new(
                RowKind::Field(PaneAction::StoreSearch),
                self.query.clone(),
                false,
            )
        });
        for category in &self.categories {
            let check = RowKind::Check {
                on: self.category.as_ref() == Some(category),
                action: PaneAction::StoreCategory(category.clone()),
            };
            rows.push(Row::new(check, category.clone(), true));
        }
        if self.listings.is_empty() {
            let none = text.say("settings-store-none");
            rows.push(Row::new(RowKind::Text, none, false));
        }
        for listing in &self.listings {
            self.listing_rows(listing, text, rows);
        }
    }

    /// A listing's name, id and version, summary, badges, rating, permissions, and its button.
    fn listing_rows(&self, listing: &StoreListing, text: &HostText, rows: &mut Vec<Row>) {
        let line = |rows: &mut Vec<Row>, words: String| {
            rows.push(Row::new(RowKind::Text, words, true));
        };
        rows.push(Row::new(RowKind::Text, listing.name.clone(), false));
        line(rows, format!("{} {}", listing.id, listing.version));
        if let Some(summary) = &listing.summary {
            line(rows, summary.clone());
        }
        if let Some(marketplace) = &self.marketplace {
            let verified =
                Message::new("settings-store-verified").arg("marketplace", marketplace.as_str());
            line(rows, text.render(&verified));
        }
        if let Some(domain) = &listing.domain {
            let domain = Message::new("settings-store-domain").arg("domain", domain.as_str());
            line(rows, text.render(&domain));
        }
        if let Some(rating) = listing.rating {
            let rating =
                Message::new("settings-store-rating").arg("rating", format!("{rating:.1}"));
            line(rows, text.render(&rating));
        }
        if !listing.permissions.is_empty() {
            let names: Vec<String> = listing.permissions.iter().map(|p| label(p, text)).collect();
            let asks = Message::new("settings-store-asks").arg("permissions", names.join(", "));
            line(rows, text.render(&asks));
        }
        let (button, named) = match listing.action.as_str() {
            "install" => (
                text.say("settings-store-install"),
                Message::new("settings-store-install-named"),
            ),
            "update" => (
                text.say("settings-store-update"),
                Message::new("settings-store-update-named"),
            ),
            _ => return line(rows, text.say("settings-store-installed")),
        };
        let named = named.arg("name", listing.name.as_str());
        rows.push(Row {
            accessible_label: Some(text.render(&named)),
            ..Row::new(
                RowKind::Button(PaneAction::StoreInstall(listing.id.clone())),
                button,
                true,
            )
        });
    }

    /// What pressing a category asks the core: that category, or every one again once it is
    /// the one shown.
    pub fn category(&self, category: &str) -> CoreCommand {
        let chosen = (self.category.as_deref() != Some(category)).then(|| category.to_owned());
        CoreCommand::SearchStore {
            text: self.query.clone(),
            category: chosen,
        }
    }

    /// The search field now has `typed`: the core is asked for it unless it is what it shows.
    pub fn typed(&mut self, typed: &str) -> Option<CoreCommand> {
        if typed == self.query {
            return None;
        }
        self.query = typed.to_owned();
        Some(CoreCommand::SearchStore {
            text: typed.to_owned(),
            category: self.category.clone(),
        })
    }
}
