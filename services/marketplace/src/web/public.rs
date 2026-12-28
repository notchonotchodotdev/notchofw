//! The public pages: the catalog, with its kind and category filters, and a listing's page.

use std::fmt::Write as _;

use axum::extract::Path;
use serde::Deserialize;
use serde_json::Value;

use super::*;
use crate::community::{ListingPage, REVIEWS_PAGE, RatingView};
use crate::listings::{Kind, PAGE_SIZE, Search, VersionView};

#[derive(Deserialize)]
pub(super) struct CatalogQuery {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    category: String,
    page: Option<String>,
}

/// The catalog: listings with a published version, by name, a page at a time.
pub(super) async fn catalog(
    State(town): Town,
    Q(query): Q<CatalogQuery>,
) -> Result<Response, Failure> {
    let kind = match query.kind.as_str() {
        "" => None,
        text => Some(Kind::parse(text).ok_or_else(|| invalid("kind", "use plugin or app"))?),
    };
    let category = query.category.trim();
    let page = page_number(query.page.as_deref())?;
    let search = Search {
        kind,
        category: (!category.is_empty()).then(|| category.to_owned()),
        page,
    };
    let found = town.listings().search(&search).await?;
    let page = page.unwrap_or(1);

    let selected = |k: Kind| if kind == Some(k) { " selected" } else { "" };
    let mut main = format!(
        "<h1>Plugins and apps for notcho</h1>\n\
         <form class=\"filters\" method=\"get\" action=\"/\">\n\
         <label for=\"kind\">Kind</label>\n<select id=\"kind\" name=\"kind\">\n\
         <option value=\"\">Any</option>\n<option value=\"plugin\"{}>Plugins</option>\n\
         <option value=\"app\"{}>Apps</option>\n</select>\n\
         <label for=\"category\">Category</label>\n\
         <input id=\"category\" name=\"category\" value=\"{}\">\n\
         <button type=\"submit\">Filter</button>\n</form>\n",
        selected(Kind::Plugin),
        selected(Kind::App),
        esc(category)
    );
    if found.is_empty() {
        main.push_str("<p>Nothing found.</p>\n");
    }
    main.push_str("<ul class=\"listings\">\n");
    for listing in &found {
        let _ = writeln!(
            main,
            "<li><a href=\"/listings/{}\">{}</a> <span class=\"kind\">{}</span><p>{}</p></li>",
            esc(&listing.id),
            esc(&listing.name),
            kind_name(listing.kind),
            esc(&listing.summary)
        );
    }
    main.push_str("</ul>\n<nav aria-label=\"Pages\">\n");
    let link = |page: i64| {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        if let Some(kind) = kind {
            query.append_pair("kind", kind.as_str());
        }
        if !category.is_empty() {
            query.append_pair("category", category);
        }
        query.append_pair("page", &page.to_string());
        esc(&format!("/?{}", query.finish()))
    };
    if page > 1 {
        let _ = writeln!(main, "<a href=\"{}\">Previous page</a>", link(page - 1));
    }
    if i64::try_from(found.len()) == Ok(PAGE_SIZE) {
        let _ = writeln!(main, "<a href=\"{}\">Next page</a>", link(page + 1));
    }
    main.push_str("</nav>");
    Ok(page_of("Catalog", &main))
}

fn page_of(title: &str, main: &str) -> Response {
    super::page(StatusCode::OK, title, main)
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Plugin => "Plugin",
        Kind::App => "App",
        Kind::Both => "Plugin and app",
    }
}

/// A build's system, as people name it; uploads take only these three.
pub(super) fn system_name(os: &str) -> &'static str {
    match os {
        "macos" => "macOS",
        "windows" => "Windows",
        _ => "Linux",
    }
}

#[derive(Deserialize)]
pub(super) struct ReviewsQuery {
    page: Option<String>,
}

/// A listing's page: what it is, who made it, what it may do, where to get it and its reviews.
pub(super) async fn listing(
    State(town): Town,
    Path(id): Path<String>,
    Q(query): Q<ReviewsQuery>,
) -> Result<Response, Failure> {
    let page = page_number(query.page.as_deref())?;
    let shown = town.listing(&id).await?;
    let reviews = town.reviews(&id, page).await?;
    let mut main = header(&shown);
    let listing = &shown.listing;
    for paragraph in listing.description.split("\n\n") {
        let paragraph = paragraph.trim();
        if !paragraph.is_empty() {
            let _ = writeln!(main, "<p>{}</p>", esc(paragraph));
        }
    }
    if !listing.screenshots.is_empty() {
        main.push_str("<h2>Screenshots</h2>\n<ul class=\"screenshots\">\n");
        for (n, src) in listing.screenshots.iter().enumerate() {
            let _ = writeln!(
                main,
                "<li><img src=\"{}\" alt=\"Screenshot {} of {}\" loading=\"lazy\"></li>",
                esc(src),
                n + 1,
                esc(&listing.name)
            );
        }
        main.push_str("</ul>\n");
    }
    main.push_str(&latest(listing.versions.first()));
    if !listing.versions.is_empty() {
        main.push_str("<h2>Versions</h2>\n<ul class=\"versions\">\n");
        for version in &listing.versions {
            let _ = writeln!(main, "<li>{}</li>", esc(&version.version));
        }
        main.push_str("</ul>\n");
    }
    main.push_str(&links(listing));
    main.push_str(&reviews_of(&id, &reviews, page.unwrap_or(1)));
    Ok(page_of(&listing.name, &main))
}

fn header(shown: &ListingPage) -> String {
    let listing = &shown.listing;
    let mut html = String::from("<header class=\"listing\">\n");
    if let Some(icon) = &listing.icon {
        let _ = writeln!(html, "<img class=\"icon\" src=\"{}\" alt=\"\">", esc(icon));
    }
    let _ = writeln!(
        html,
        "<h1>{}</h1>\n<p>{}</p>",
        esc(&listing.name),
        esc(&listing.summary)
    );
    let developer = listing
        .developer
        .name
        .as_deref()
        .map_or_else(|| "an unnamed developer".to_owned(), esc);
    let _ = write!(html, "<p>By {developer}");
    if let Some(domain) = &listing.developer.verified_domain {
        let _ = write!(
            html,
            " <span class=\"badge\">Verified domain: {}</span>",
            esc(domain)
        );
    }
    html.push_str("</p>\n");
    match shown.rating.average {
        Some(average) => {
            let _ = writeln!(
                html,
                "<p>Rated {average:.1} out of 5 stars. Ratings: {}.</p>",
                shown.rating.count
            );
        }
        None => html.push_str("<p>No ratings yet.</p>\n"),
    }
    html.push_str("</header>\n");
    html
}

/// Where to get the newest version, and what it may do.
fn latest(version: Option<&VersionView>) -> String {
    let Some(version) = version else {
        return "<p>No version is published yet.</p>\n".to_owned();
    };
    let mut html = String::from("<h2>Get it</h2>\n<ul class=\"downloads\">\n");
    // Published files have a `url`, and a listing's page shows only those.
    let package = version
        .url
        .iter()
        .map(|url| (url, "Download for notcho".to_owned()));
    let builds = version.builds.iter().filter_map(|build| {
        let os = system_name(&build.os);
        let text = format!("Download the {os} app ({})", esc(&build.file));
        Some((build.url.as_ref()?, text))
    });
    for (url, text) in package.chain(builds) {
        let _ = writeln!(html, "<li><a href=\"{}\">{text}</a></li>", esc(url));
    }
    html.push_str("</ul>\n<h2>Permissions</h2>\n");
    let asked: Vec<&str> = version.manifest["permissions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if asked.is_empty() {
        html.push_str("<p>It asks for no permissions.</p>\n");
    } else {
        html.push_str("<ul class=\"permissions\">\n");
        for permission in asked {
            let _ = writeln!(
                html,
                "<li>{}</li>",
                esc(&permission_words(permission, version))
            );
        }
        html.push_str("</ul>\n");
    }
    html
}

/// What a permission lets a plugin do, as the host's prompt says it
/// (`crates/notcho-hostkit/locales/en/host.ftl`); a name from a newer notcho stays as it is.
fn permission_words(permission: &str, version: &VersionView) -> String {
    match permission {
        "notch.alert" => "Show alerts in the notch".to_owned(),
        "storage" => "Keep its own data".to_owned(),
        "network" => {
            let hosts: Vec<&str> = version.manifest["network"]["hosts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            format!("Use the network: {}", hosts.join(", "))
        }
        "clipboard.read" => "Read the clipboard".to_owned(),
        "clipboard.write" => "Write to the clipboard".to_owned(),
        "openUrl" => "Open links".to_owned(),
        other => other.to_owned(),
    }
}

fn links(listing: &crate::listings::ListingView) -> String {
    let all = [
        ("Website", &listing.homepage),
        ("Source", &listing.source),
        ("Support", &listing.support),
    ];
    let mut html = String::new();
    for (name, url) in all {
        if let Some(url) = url {
            let _ = writeln!(html, "<li><a href=\"{}\">{name}</a></li>", esc(url));
        }
    }
    if html.is_empty() {
        html
    } else {
        format!("<h2>Links</h2>\n<ul class=\"links\">\n{html}</ul>\n")
    }
}

fn reviews_of(id: &str, reviews: &[RatingView], page: i64) -> String {
    let mut html = String::from("<h2>Reviews</h2>\n");
    if reviews.is_empty() {
        html.push_str("<p>No reviews yet.</p>\n");
        return html;
    }
    html.push_str("<ul class=\"reviews\">\n");
    for review in reviews {
        let author = review.author.as_deref().unwrap_or("Anonymous");
        let _ = write!(
            html,
            "<li><p class=\"stars\">{} out of 5 stars</p><p class=\"author\">{}</p><p>{}</p>",
            review.stars,
            esc(author),
            esc(&review.text)
        );
        if let Some(reply) = &review.reply {
            let _ = write!(
                html,
                "<p class=\"reply\">Reply from the developer: {}</p>",
                esc(&reply.text)
            );
        }
        html.push_str("</li>\n");
    }
    html.push_str("</ul>\n");
    if i64::try_from(reviews.len()) == Ok(REVIEWS_PAGE) {
        let _ = writeln!(
            html,
            "<a href=\"/listings/{}?page={}\">More reviews</a>",
            esc(id),
            page + 1
        );
    }
    html
}
