//! Creating and editing a listing, which claims its plugin id.

use super::*;

const MAX_NAME_CHARS: usize = 40;
const MAX_SUMMARY_CHARS: usize = 120;
const MAX_DESCRIPTION_CHARS: usize = 4000;
const MAX_CATEGORIES: usize = 3;
const MAX_CATEGORY_CHARS: usize = 32;
const MAX_SCREENSHOTS: usize = 8;
const MAX_URL_BYTES: usize = 2048;

impl Listings {
    /// Creates the listing `id` (claiming the id) or replaces its metadata.
    pub async fn put_listing(
        &self,
        principal: &Principal,
        id: &str,
        input: &ListingInput,
    ) -> Result<ListingView> {
        notcho_protocol::manifest::check_id(id)
            .map_err(|_| invalid("id", "use a plugin id such as com.example.focus"))?;
        self.market.may_publish(principal, id)?;
        let account = &principal.account.id;
        let now = self.ports.clock.now();
        let mut listing = Listing {
            id: id.to_owned(),
            account_id: account.clone(),
            created_at: now,
            updated_at: now,
            ..read(input)?
        };
        match self.ports.store.listing(id).await? {
            Some(held) if held.account_id != *account => return Err(Error::IdTaken),
            Some(held) => {
                listing.created_at = held.created_at;
                self.ports.store.update_listing(&listing).await?;
            }
            None => {
                self.check_claim(account, id).await?;
                match self.ports.store.insert_listing(&listing).await {
                    Err(StoreError::Conflict) => return Err(Error::IdTaken),
                    other => other?,
                }
            }
        }
        self.view(listing).await
    }

    /// Whether `account` may claim `id`: the most specific domain `id` falls under that an account
    /// verified (`com.example.tools.focus`: `tools.example.com`, then `example.com`) must be one
    /// it verified.
    async fn check_claim(&self, account: &str, id: &str) -> Result<()> {
        let labels: Vec<&str> = id.split('.').collect();
        for count in (2..labels.len()).rev() {
            let domain = labels[..count]
                .iter()
                .rev()
                .copied()
                .collect::<Vec<_>>()
                .join(".");
            let owners = self.ports.store.verified_domain_owners(&domain).await?;
            if owners.iter().any(|owner| owner == account) {
                return Ok(());
            }
            if !owners.is_empty() {
                return Err(Error::IdReserved(domain));
            }
        }
        Ok(())
    }
}

/// `input` checked and trimmed, as a listing without its id, owner and times.
fn read(input: &ListingInput) -> Result<Listing> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS || has_control(name) {
        return Err(invalid("name", "use 1 to 40 characters on one line"));
    }
    let summary = input.summary.trim();
    if summary.is_empty() || summary.chars().count() > MAX_SUMMARY_CHARS || has_control(summary) {
        return Err(invalid("summary", "use 1 to 120 characters on one line"));
    }
    let description = input.description.trim();
    let control = description
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t');
    if description.chars().count() > MAX_DESCRIPTION_CHARS || control {
        return Err(invalid("description", "use at most 4000 characters"));
    }
    let mut categories = input.categories.clone();
    categories.sort();
    categories.dedup();
    let slugs = categories.iter().all(|c| {
        (1..=MAX_CATEGORY_CHARS).contains(&c.len())
            && c.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    });
    if categories.len() != input.categories.len() || categories.len() > MAX_CATEGORIES || !slugs {
        return Err(invalid(
            "categories",
            "use up to 3 different slugs of lowercase letters, digits and -",
        ));
    }
    let screenshots = input
        .screenshots
        .iter()
        .map(|s| https(s).filter(|_| input.screenshots.len() <= MAX_SCREENSHOTS))
        .collect::<Option<Vec<_>>>()
        .ok_or(invalid("screenshots", "use up to 8 https:// addresses"))?;
    Ok(Listing {
        id: String::new(),
        account_id: String::new(),
        kind: input.kind,
        name: name.to_owned(),
        summary: summary.to_owned(),
        description: description.to_owned(),
        categories: input.categories.clone(),
        homepage: link("homepage", input.homepage.as_deref())?,
        source: link("source", input.source.as_deref())?,
        support: link("support", input.support.as_deref())?,
        icon: link("icon", input.icon.as_deref())?,
        screenshots,
        created_at: 0,
        updated_at: 0,
    })
}

fn has_control(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// `text` trimmed, if it is an `https://` URL with a host.
fn https(text: &str) -> Option<String> {
    let text = text.trim();
    let readable = text.len() <= MAX_URL_BYTES
        && url::Url::parse(text).is_ok_and(|url| {
            url.scheme() == "https" && url.host_str().is_some_and(|h| !h.is_empty())
        });
    readable.then(|| text.to_owned())
}

/// An optional link: blank is none, anything else an `https://` URL.
fn link(field: &'static str, text: Option<&str>) -> Result<Option<String>> {
    match text.map(str::trim).filter(|t| !t.is_empty()) {
        None => Ok(None),
        Some(text) => https(text)
            .map(Some)
            .ok_or(invalid(field, "use an https:// address")),
    }
}
