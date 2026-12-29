//! The automated checks (ADR 0032 §4, step 2; NOT-479). A worker function, [`Listings::run_checks`],
//! takes each `pending` version and build from the store (the queue is their state, so it needs no
//! other infrastructure), checks its quarantined file and records a report with one result per
//! check. A hard failure rejects it at once, with the failures as the reason; anything else goes to
//! a reviewer, since every version gets a human review at launch (ADR 0032, Decisions 5).
//!
//! A package: its size; that it still reads under spec §12.1 and §12.2 and its signature verifies
//! (the upload checked the rest: id, version, linked key); its permissions and network hosts
//! against the last approved version below it (anything new warns), with its `index.js` as a
//! pretty-printed diff against that version's for the reviewer; a static scan of `index.js`
//! ([`scan_code`], which only warns, the sandbox being the boundary); a malware scan; and the
//! known-bad list, by the file's hash and its `index.js`'s. An app build: its size, that it bundles
//! its version's package (when it is a zip; by hash, the package uploaded or, once the version is
//! published, the countersigned one), a malware scan, that its bundle id and version are its
//! manifest's app section's (NOT-532), its code signature through the [`CodeSigning`] port, and
//! the known-bad list.
//!
//! An upload whose quarantined file is gone is rejected, to be uploaded again (NOT-549).
//!
//! Each instance of the service runs the checks; a file is claimed in the store before it is
//! scanned, for [`CLAIM_SECONDS`], so only one instance scans it (NOT-532).

use notcho_core::package::{PackageArchive, ZipArchive, read_package_and_signature};
use notcho_core::signature;
use notcho_protocol::manifest::Manifest;

use super::*;
use crate::ports::{Signing, Verdict};

/// The version of the rules below: raise it when one changes, so a report says which it ran.
pub const RULES: u32 = 3;
/// How long an instance's claim on a file it checks lasts; past it, another may check it.
pub const CLAIM_SECONDS: i64 = 15 * 60;
/// The single-app config `notcho build --app` puts beside `Plugins/` (spec §15.8).
const APP_CONFIG: &str = "notcho-app.json";
/// The most of a config or Info.plist that is read.
const MAX_APP_FILE: u64 = 1024 * 1024;
/// Who the automated checks are in the review log.
pub const CHECKS_ACTOR: &str = "checks";
/// More escaped characters (`\x..`, `\u....`) than this reads as obfuscation.
const MAX_ESCAPES: usize = 200;
/// An unbroken run of base64 characters this long reads as an encoded payload.
const ENCODED_RUN: usize = 4096;
/// A script over this many bytes reads as a minified payload.
const MAX_SCRIPT: usize = 1024 * 1024;
/// The schemes a plugin's code can reach the network with.
const SCHEMES: [&str; 4] = ["http", "https", "ws", "wss"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Outcome {
    Pass,
    /// For the reviewer to look at.
    Warn,
    /// Rejects the upload.
    Fail,
}

#[derive(Debug, Serialize)]
struct Check {
    name: &'static str,
    outcome: Outcome,
    detail: String,
}

fn result(name: &'static str, outcome: Outcome, detail: impl Into<String>) -> Check {
    Check {
        name,
        outcome,
        detail: detail.into(),
    }
}

/// A package's permissions and hosts against the last approved version's.
#[derive(Debug, Serialize)]
struct Diff {
    /// The version compared with; none for a first version.
    previous: Option<String>,
    added_permissions: Vec<String>,
    removed_permissions: Vec<String>,
    added_hosts: Vec<String>,
    removed_hosts: Vec<String>,
}

#[derive(Debug, Serialize)]
struct Report {
    rules: u32,
    checks: Vec<Check>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<Diff>,
    /// `index.js` against the last approved version's ([`code_diff`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    code_diff: Option<String>,
}

impl Listings {
    /// Runs the automated checks on every `pending` version, then every `pending` build, oldest
    /// first; how many it moved. One that fails to be checked (the blob store is down) stays
    /// `pending` for the next run, and the first such failure is returned once the rest ran.
    pub async fn run_checks(&self) -> Result<usize> {
        let mut moved = 0;
        let mut failure = None;
        for version in self.ports.store.versions_in(State::Pending).await? {
            tally(self.check_version(&version).await, &mut moved, &mut failure);
        }
        for build in self.ports.store.builds_in(State::Pending).await? {
            tally(self.check_build(&build).await, &mut moved, &mut failure);
        }
        failure.map_or(Ok(moved), Err)
    }

    /// Claims the version (or its build for `os`) for this instance's checks; whether it did.
    async fn claim(&self, listing: &str, version: &str, os: Option<&str>) -> Result<bool> {
        let now = self.ports.clock.now();
        Ok(self
            .ports
            .store
            .claim_check(listing, version, os, now, now + CLAIM_SECONDS)
            .await?)
    }

    async fn check_version(&self, version: &ListingVersion) -> Result<bool> {
        let Some(bytes) = self.ports.blobs.get(&version.blob).await? else {
            return self
                .missing(&version.listing_id, &version.version, None)
                .await;
        };
        if !self
            .claim(&version.listing_id, &version.version, None)
            .await?
        {
            return Ok(false);
        }
        let mut checks = vec![size(bytes.len(), MAX_PACKAGE)];
        let mut diff = None;
        let mut code_changes = None;
        let mut hashes = vec![("the file", signature::hash(&bytes))];
        match read(&bytes) {
            Ok((manifest, code)) => {
                checks.push(result(
                    "package",
                    Outcome::Pass,
                    "reads and its signature verifies",
                ));
                if manifest.license().is_some() {
                    checks.push(license(&manifest));
                }
                let previous = self.previous(version, &manifest).await?;
                let earlier = match &previous {
                    Some((_, v)) => self.code_of(v).await?,
                    None => String::new(),
                };
                code_changes = Some(code_diff(&earlier, &code));
                let (check, found) = permissions(&manifest, previous);
                checks.push(check);
                diff = Some(found);
                hashes.push(("index.js", signature::hash(code.as_bytes())));
                let findings = scan_code(&code, manifest.network_hosts());
                checks.push(if findings.is_empty() {
                    result("scan", Outcome::Pass, "no risky patterns")
                } else {
                    result("scan", Outcome::Warn, findings.join("; "))
                });
            }
            Err(why) => checks.push(result("package", Outcome::Fail, why)),
        }
        checks.push(self.malware(&bytes).await);
        checks.push(self.known_bad(&hashes));
        let report = Report {
            rules: RULES,
            checks,
            diff,
            code_diff: code_changes,
        };
        self.conclude(&version.listing_id, &version.version, None, &report)
            .await
    }

    async fn check_build(&self, build: &AppBuild) -> Result<bool> {
        let os = Some(build.os.as_str());
        let Some(bytes) = self.ports.blobs.get(&build.blob).await? else {
            return self.missing(&build.listing_id, &build.version, os).await;
        };
        if !self.claim(&build.listing_id, &build.version, os).await? {
            return Ok(false);
        }
        let version = self
            .ports
            .store
            .version(&build.listing_id, &build.version)
            .await?
            .ok_or(accounts::Error::NotFound)?;
        let checks = vec![
            size(bytes.len(), MAX_BUILD),
            bundle(&bytes, &version),
            self.malware(&bytes).await,
            app(&bytes, &version),
            self.signature(&build.os, &bytes).await,
            self.known_bad(&[("the file", signature::hash(&bytes))]),
        ];
        let report = Report {
            rules: RULES,
            checks,
            diff: None,
            code_diff: None,
        };
        self.conclude(&build.listing_id, &build.version, Some(&build.os), &report)
            .await
    }

    /// The file at `blob`; one that isn't there is the marketplace's failure, not the upload's.
    pub(super) async fn quarantined(&self, blob: &str) -> Result<Vec<u8>> {
        let found = self.ports.blobs.get(blob).await?;
        Ok(found.ok_or_else(|| accounts::Error::Internal(format!("{blob} is missing")))?)
    }

    /// The latest version below `manifest`'s that a reviewer approved, with its manifest.
    async fn previous(
        &self,
        version: &ListingVersion,
        manifest: &Manifest,
    ) -> Result<Option<(Manifest, ListingVersion)>> {
        let earlier = self.ports.store.versions(&version.listing_id).await?;
        Ok(earlier
            .into_iter()
            .filter(|v| matches!(v.state, State::Approved | State::Published))
            .filter_map(|v| Some((Manifest::parse(&v.manifest).ok()?.0, v)))
            .filter(|(m, _)| m.version() < manifest.version())
            .max_by(|(a, _), (b, _)| a.version().cmp(b.version())))
    }

    /// The `index.js` of an approved version, from its file.
    async fn code_of(&self, version: &ListingVersion) -> Result<String> {
        let bytes = self.quarantined(&version.blob).await?;
        let read = read_package_and_signature(&mut ZipArchive::new(&bytes));
        Ok(read.map(|(package, _)| package.code).unwrap_or_default())
    }

    /// Whether any of `hashes` (what was hashed, and its hash) is on the known-bad list.
    fn known_bad(&self, hashes: &[(&str, String)]) -> Check {
        match hashes
            .iter()
            .find(|(_, h)| self.ports.known_bad.contains(h))
        {
            Some((what, h)) => {
                let detail = format!("{what} is on the known-bad list ({h})");
                result("known-bad", Outcome::Fail, detail)
            }
            None => result("known-bad", Outcome::Pass, "not on the known-bad list"),
        }
    }

    /// The build's code signature, through the port; Linux has none.
    async fn signature(&self, os: &str, bytes: &[u8]) -> Check {
        if os == "linux" {
            return result(
                "signature",
                Outcome::Pass,
                "Linux apps carry no code signature",
            );
        }
        match self.ports.signing.check(os, bytes).await {
            Ok(Signing::Signed(detail)) => result("signature", Outcome::Pass, detail),
            Ok(Signing::Unverified(detail)) => result("signature", Outcome::Warn, detail),
            Err(PortError(why)) => result(
                "signature",
                Outcome::Warn,
                format!("the signature check didn't run ({why}): check it by hand"),
            ),
        }
    }

    async fn malware(&self, bytes: &[u8]) -> Check {
        match self.ports.scanner.scan(bytes).await {
            Ok(Verdict::Clean) => result("malware", Outcome::Pass, "clean"),
            Ok(Verdict::Infected(name)) => {
                result("malware", Outcome::Fail, format!("found {name}"))
            }
            Err(PortError(why)) => result(
                "malware",
                Outcome::Warn,
                format!("the malware scan didn't run ({why}): scan it by hand"),
            ),
        }
    }

    /// Rejects an upload whose quarantined file is gone, rather than fail on it every run.
    async fn missing(&self, listing: &str, version: &str, os: Option<&str>) -> Result<bool> {
        let report = Report {
            rules: RULES,
            checks: vec![result("file", Outcome::Fail, MISSING)],
            diff: None,
            code_diff: None,
        };
        self.conclude(listing, version, os, &report).await
    }

    /// Moves the version (or its build for `os`) on from `pending` with `report`: rejected if a
    /// check failed, in review otherwise.
    async fn conclude(
        &self,
        listing: &str,
        version: &str,
        os: Option<&str>,
        report: &Report,
    ) -> Result<bool> {
        let failed: Vec<String> = report
            .checks
            .iter()
            .filter(|c| c.outcome == Outcome::Fail)
            .map(|c| format!("{}: {}", c.name, c.detail))
            .collect();
        let (to, reason, owner) = if failed.is_empty() {
            (State::InReview, None, None)
        } else {
            let why = format!("automated checks failed: {}", failed.join("; "));
            (State::Rejected, Some(why), self.owner_email(listing).await?)
        };
        let change = Move {
            listing_id: listing.to_owned(),
            version: version.to_owned(),
            os: os.map(str::to_owned),
            from: State::Pending,
            to,
            actor: CHECKS_ACTOR.to_owned(),
            reason,
            at: self.ports.clock.now(),
        };
        let report = serde_json::to_string(report).expect("a report serializes");
        let moved = self.ports.store.transition(&change, Some(&report)).await?;
        if moved && to == State::Rejected {
            self.notify(owner.as_deref(), &change).await;
        }
        Ok(moved)
    }
}

/// Why an upload whose quarantined file is gone is rejected.
pub(super) const MISSING: &str = "the uploaded file is missing; upload it again";

/// Counts a check run's move, or keeps its failure if it is the first.
pub(super) fn tally(checked: Result<bool>, moved: &mut usize, failure: &mut Option<Error>) {
    match checked {
        Ok(done) => *moved += usize::from(done),
        Err(error) => {
            failure.get_or_insert(error);
        }
    }
}

fn size(len: usize, most: usize) -> Check {
    if len > most {
        result("size", Outcome::Fail, format!("over {most} bytes"))
    } else {
        result("size", Outcome::Pass, format!("{len} bytes"))
    }
}

/// `manifest`'s permissions and hosts against those of `previous`, the latest version below it
/// that a reviewer approved; anything new warns.
fn permissions(manifest: &Manifest, previous: Option<(Manifest, ListingVersion)>) -> (Check, Diff) {
    let names = |m: &Manifest| -> (Vec<String>, Vec<String>) {
        let permissions = m.permissions().iter().map(|p| p.as_str().to_owned());
        (permissions.collect(), m.network_hosts().to_vec())
    };
    let (old_permissions, old_hosts) = previous
        .as_ref()
        .map_or_else(Default::default, |(m, _)| names(m));
    let (permissions, hosts) = names(manifest);
    let diff = Diff {
        previous: previous.map(|(_, v)| v.version),
        added_permissions: minus(&permissions, &old_permissions),
        removed_permissions: minus(&old_permissions, &permissions),
        added_hosts: minus(&hosts, &old_hosts),
        removed_hosts: minus(&old_hosts, &hosts),
    };
    let added: Vec<&str> = diff
        .added_permissions
        .iter()
        .chain(&diff.added_hosts)
        .map(String::as_str)
        .collect();
    let check = if added.is_empty() {
        result("permissions", Outcome::Pass, "no new permissions or hosts")
    } else {
        let since = diff.previous.as_ref().map_or_else(
            || "in the first version".to_owned(),
            |p| format!("since {p}"),
        );
        let detail = format!("new {since}: {}", added.join(", "));
        result("permissions", Outcome::Warn, detail)
    };
    (check, diff)
}

/// The known-bad list `MARKET_KNOWN_BAD` names: a SHA-256 in hex a line, with or without
/// `sha256:`, and anything after it on the line a note; blank lines and `#` comments are skipped.
/// As `sha256:<hex>`, lowercase; the error names the first line that isn't one.
pub fn known_bad(text: &str) -> std::result::Result<Vec<String>, String> {
    text.lines()
        .enumerate()
        .map(|(n, line)| (n + 1, line.split_whitespace().next().unwrap_or_default()))
        .filter(|(_, word)| !word.is_empty() && !word.starts_with('#'))
        .map(|(n, word)| {
            let hex = word.strip_prefix("sha256:").unwrap_or(word);
            if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                Ok(format!("sha256:{}", hex.to_ascii_lowercase()))
            } else {
                Err(format!("MARKET_KNOWN_BAD line {n}: not a SHA-256 in hex"))
            }
        })
        .collect()
}

/// Whether a paid package requires a notcho that checks its license (ADR 0033 §4), as
/// `notcho validate` warns.
fn license(manifest: &Manifest) -> Check {
    if !manifest.allows_hosts_before_licenses() {
        return result("license", Outcome::Pass, "requires notcho 1.0.0 or later");
    }
    let detail = format!(
        "engines.notcho `{}` allows notcho older than 1.0.0, which runs a paid plugin without \
         checking its license: require ^1.0.0 or later",
        manifest.engines()
    );
    result("license", Outcome::Fail, detail)
}

/// The package's manifest and code, if it reads under §12.1 and §12.2 and its signature verifies;
/// why not, otherwise.
fn read(bytes: &[u8]) -> std::result::Result<(Manifest, String), String> {
    let refused = |why: String| format!("the package was refused: {why}");
    let (package, signed) = read_package_and_signature(&mut ZipArchive::new(bytes))
        .map_err(|e| refused(e.to_string()))?;
    let (manifest, _) = Manifest::parse(&package.manifest).map_err(|e| refused(e.to_string()))?;
    let signed = signed.ok_or_else(|| "the package isn't signed".to_owned())?;
    signature::verify(&package, &signed, &[])
        .map_err(|e| format!("the signature doesn't verify: {e}"))?;
    Ok((manifest, package.code))
}

/// Why an app build doesn't bundle `version`'s package, if [`bundle`] fails it.
pub(super) fn unbundled(bytes: &[u8], version: &ListingVersion) -> Option<String> {
    let check = bundle(bytes, version);
    (check.outcome == Outcome::Fail).then_some(check.detail)
}

/// Whether an app build bundles its version's package, by its hash (`version.sha256`: the one
/// uploaded, or the countersigned one once the version is published), as `notcho build --app`
/// lays it out (`…/Plugins/<id>-<version>.notchoplugin`, spec §15.8). Only a zip can be looked
/// into; a disk image is left to the reviewer.
fn bundle(bytes: &[u8], version: &ListingVersion) -> Check {
    let name = format!("{}-{}.notchoplugin", version.listing_id, version.version);
    let path = format!("Plugins/{name}");
    let mut zip = ZipArchive::new(bytes);
    let Ok(entries) = zip.entries() else {
        let detail = format!("not a zip: check by hand that it bundles {name}");
        return result("bundle", Outcome::Warn, detail);
    };
    let bundled: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            e.name
                .strip_suffix(&path)
                .is_some_and(|folder| folder.is_empty() || folder.ends_with('/'))
        })
        .map(|(index, _)| index)
        .collect();
    if bundled.is_empty() {
        return result("bundle", Outcome::Fail, format!("has no {path}"));
    }
    let most = MAX_PACKAGE as u64 + 1;
    let same = bundled.into_iter().all(|index| {
        zip.read(index, most)
            .is_ok_and(|b| signature::hash(&b) == version.sha256)
    });
    if same {
        let detail = format!("bundles {name}, {}", version.sha256);
        result("bundle", Outcome::Pass, detail)
    } else {
        let detail = format!(
            "{name} isn't {}, the package of {}",
            version.sha256, version.version
        );
        result("bundle", Outcome::Fail, detail)
    }
}

/// Whether an app build is its version's app: the single-app config beside `Plugins/` names the
/// package and the manifest app section's bundle id and version (its defaults applied,
/// `Manifest::app`), and so does a macOS app's XML Info.plist (`CFBundleIdentifier`,
/// `CFBundleShortVersionString`). A disk image, a binary Info.plist or a manifest that doesn't
/// read is left to the reviewer.
fn app(bytes: &[u8], version: &ListingVersion) -> Check {
    let warn = |detail: String| result("app", Outcome::Warn, detail);
    let Ok((manifest, _)) = Manifest::parse(&version.manifest) else {
        return warn(
            "the version's manifest doesn't read: check its bundle id and version by hand".into(),
        );
    };
    let want = manifest.app();
    let mut zip = ZipArchive::new(bytes);
    let Ok(entries) = zip.entries() else {
        let (id, v) = (&want.bundle_id, &want.version);
        return warn(format!("not a zip: check by hand that it is {id} {v}"));
    };
    let Some((index, folder)) = entries.iter().enumerate().find_map(|(index, e)| {
        let folder = e.name.strip_suffix(APP_CONFIG)?;
        (folder.is_empty() || folder.ends_with('/')).then(|| (index, folder.to_owned()))
    }) else {
        return result("app", Outcome::Fail, format!("has no {APP_CONFIG}"));
    };
    let plugin = format!(
        "Plugins/{}-{}.notchoplugin",
        version.listing_id, version.version
    );
    let config = zip
        .read(index, MAX_APP_FILE)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let Some(config) = config else {
        return result("app", Outcome::Fail, format!("{APP_CONFIG} doesn't read"));
    };
    let text = |value: &Value| value.as_str().unwrap_or("none").to_owned();
    let mut wrong: Vec<String> = [
        ("plugin", text(&config["plugin"]), plugin.as_str()),
        (
            "bundle id",
            text(&config["app"]["bundleId"]),
            &want.bundle_id,
        ),
        ("version", text(&config["app"]["version"]), &want.version),
    ]
    .into_iter()
    .filter(|(_, is, should)| is != should)
    .map(|(what, is, should)| format!("{APP_CONFIG}'s {what} is {is}, not {should}"))
    .collect();
    let mut binary = false;
    if let Some(contents) = folder.strip_suffix("Resources/") {
        let path = format!("{contents}Info.plist");
        let found = entries.iter().position(|e| e.name == path);
        match found.and_then(|i| zip.read(i, MAX_APP_FILE).ok()) {
            None => wrong.push(format!("has no {path}")),
            Some(plist) if plist.starts_with(b"bplist") => binary = true,
            Some(plist) => {
                let plist = String::from_utf8_lossy(&plist);
                for (key, should) in [
                    ("CFBundleIdentifier", &want.bundle_id),
                    ("CFBundleShortVersionString", &want.version),
                ] {
                    let is = plist_string(&plist, key).unwrap_or("none");
                    if is != should {
                        wrong.push(format!("Info.plist's {key} is {is}, not {should}"));
                    }
                }
            }
        }
    }
    if !wrong.is_empty() {
        result("app", Outcome::Fail, wrong.join("; "))
    } else if binary {
        warn("Info.plist is binary: check its bundle id and version by hand".into())
    } else {
        let detail = format!("bundle id {}, version {}", want.bundle_id, want.version);
        result("app", Outcome::Pass, detail)
    }
}

/// The `<string>` after `<key>{key}</key>` in an XML property list.
fn plist_string<'a>(plist: &'a str, key: &str) -> Option<&'a str> {
    let after = plist.split_once(&format!("<key>{key}</key>"))?.1;
    let value = after.trim_start().strip_prefix("<string>")?;
    Some(value.split_once("</string>")?.0)
}

/// What in `a` isn't in `b`, in `a`'s order.
fn minus(a: &[String], b: &[String]) -> Vec<String> {
    a.iter().filter(|x| !b.contains(x)).cloned().collect()
}

/// The risky patterns in a plugin's `index.js`, as findings (rules version [`RULES`]). They only
/// warn: the sandbox is the boundary, and this is a reviewer's pointer, kept simple:
///
/// - `eval(` and `Function(` (so `new Function(`), not as the end of a longer name;
/// - `http`, `https`, `ws` and `wss` addresses whose host isn't one of `hosts` (the manifest's
///   `network.hosts`, `*.name` matching any subdomain of `name`); a host built at run time isn't
///   seen;
/// - obfuscation: over 200 `\x` and `\u` escapes, or a run of 4096 base64 characters;
/// - a script over 1 MiB.
#[must_use]
pub fn scan_code(code: &str, hosts: &[String]) -> Vec<String> {
    let mut found = Vec::new();
    if calls(code, "eval(") {
        found.push("calls eval".to_owned());
    }
    if calls(code, "Function(") {
        found.push("builds code with Function".to_owned());
    }
    for host in addressed_hosts(code) {
        let finding = format!("contacts undeclared host {host}");
        if !notcho_core::network::allows(hosts, &host) && !found.contains(&finding) {
            found.push(finding);
        }
    }
    let escapes = code.matches("\\x").count() + code.matches("\\u").count();
    if escapes > MAX_ESCAPES {
        found.push(format!("has {escapes} escaped characters (obfuscated?)"));
    }
    let encoded = |c: char| c.is_ascii_alphanumeric() || "+/=".contains(c);
    let longest = code
        .split(|c: char| !encoded(c))
        .map(str::len)
        .max()
        .unwrap_or_default();
    if longest >= ENCODED_RUN {
        found.push(format!(
            "has a {longest}-character encoded string (obfuscated?)"
        ));
    }
    if code.len() > MAX_SCRIPT {
        found.push(format!("is over {MAX_SCRIPT} bytes"));
    }
    found
}

/// Whether `code` has `call` where it isn't the end of a longer name.
fn calls(code: &str, call: &str) -> bool {
    code.match_indices(call).any(|(at, _)| {
        !code[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$')
    })
}

/// The hosts of the network addresses written out in `code`, lowercase, in order.
fn addressed_hosts(code: &str) -> Vec<String> {
    code.match_indices("://")
        .filter_map(|(at, _)| {
            let scheme = code[..at]
                .rsplit(|c: char| !c.is_ascii_alphabetic())
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let rest = &code[at + 3..];
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-'))
                .unwrap_or(rest.len());
            let host = rest[..end].to_ascii_lowercase();
            let host = host.strip_suffix('.').unwrap_or(&host);
            (SCHEMES.contains(&scheme.as_str()) && !host.is_empty()).then(|| host.to_owned())
        })
        .collect()
}
