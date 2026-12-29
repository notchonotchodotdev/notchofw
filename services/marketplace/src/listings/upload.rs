//! Uploads (ADR 0032 §4, up to review): a signed plugin package, or an app build of a version.
//! Each is kept in quarantine under its SHA-256, so the bytes at a path never change.

use notcho_core::package::{ZipArchive, read_package_and_signature};
use notcho_core::signature;
use notcho_protocol::manifest::{Manifest, Version};

use super::*;
use crate::community;

const MAX_FILE_BYTES: usize = 128;

impl Listings {
    /// Listing `id` of the request's account, unless it is delisted: it then takes no upload nor
    /// feed (403 `delisted`).
    pub(super) async fn owned_listed(&self, principal: &Principal, id: &str) -> Result<Listing> {
        let listing = self.owned(principal, id).await?;
        if community::delisted(self.ports.store.as_ref(), id).await? {
            return Err(Error::Delisted);
        }
        Ok(listing)
    }

    /// Checks a `.notchoplugin` for listing `id`, keeps it in quarantine and records its version
    /// as `pending`. The package must follow spec §12.1 and §12.2, be this listing's plugin, be
    /// signed by a key linked to the account (or one its rotations reach), and be newer than every
    /// version uploaded before.
    pub async fn upload(
        &self,
        principal: &Principal,
        id: &str,
        bytes: &[u8],
    ) -> Result<VersionView> {
        self.owned_listed(principal, id).await?;
        if bytes.len() > MAX_PACKAGE {
            return Err(Error::TooLarge(MAX_PACKAGE));
        }
        let refused = |why: String| Error::InvalidPackage(why);
        let (package, signed) = read_package_and_signature(&mut ZipArchive::new(bytes))
            .map_err(|e| refused(e.to_string()))?;
        let (manifest, _) =
            Manifest::parse(&package.manifest).map_err(|e| refused(e.to_string()))?;
        if manifest.id() != id {
            return Err(Error::WrongPlugin(manifest.id().to_owned()));
        }
        let verified = signature::verify(&package, &signed.ok_or(Error::Unsigned)?, &[])
            .map_err(|e| refused(e.to_string()))?;
        let linked = self.ports.store.keys(&principal.account.id).await?;
        let linked = |key: &signature::PublicKey| linked.iter().any(|l| l.key == key.to_string());
        if !verified.chain.iter().any(linked) {
            return Err(Error::KeyNotLinked);
        }
        // Checked here so a refused upload isn't kept, and again by the store as it inserts.
        let earlier = self.ports.store.versions(id).await?;
        let version = manifest.version().to_string();
        if !newer(earlier.iter().map(|v| v.version.as_str()), &version) {
            return Err(Error::VersionNotNewer);
        }
        let (sha256, blob) = self.keep(bytes, ".notchoplugin").await?;
        let version = ListingVersion {
            listing_id: id.to_owned(),
            version,
            state: State::Pending,
            sha256,
            size: size(bytes),
            blob,
            developer: verified.developer.to_string(),
            manifest: package.manifest,
            account_id: principal.account.id.clone(),
            created_at: self.ports.clock.now(),
            report: None,
            reason: None,
        };
        match self.ports.store.insert_version(&version).await {
            Err(StoreError::Conflict) => return Err(Error::VersionNotNewer),
            other => other?,
        }
        Ok(self.version_view(version, Vec::new(), false))
    }

    /// Keeps the app build `file` of `version` for `os` in quarantine, `pending`. The automated
    /// checks look inside it.
    pub async fn upload_build(
        &self,
        principal: &Principal,
        id: &str,
        version: &str,
        os: &str,
        file: &str,
        bytes: &[u8],
    ) -> Result<BuildView> {
        let listing = self.owned_listed(principal, id).await?;
        if listing.kind == Kind::Plugin {
            return Err(invalid(
                "kind",
                "make the listing an app to upload app builds",
            ));
        }
        if !OSES.contains(&os) {
            return Err(invalid("os", "use macos, windows or linux"));
        }
        let readable = (1..=MAX_FILE_BYTES).contains(&file.len())
            && !file.starts_with('.')
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if !readable {
            return Err(invalid(
                "file",
                "use a file name of letters, digits, ., _ and -",
            ));
        }
        if bytes.is_empty() {
            return Err(invalid("body", "send the build"));
        }
        if bytes.len() > MAX_BUILD {
            return Err(Error::TooLarge(MAX_BUILD));
        }
        self.ports
            .store
            .version(id, version)
            .await?
            .ok_or(accounts::Error::NotFound)?;
        // Checked before the build is kept; a rejected one is replaced (the store checks again).
        let builds = self.ports.store.builds(id).await?;
        if builds
            .iter()
            .any(|b| b.version == version && b.os == os && b.state != State::Rejected)
        {
            return Err(Error::BuildExists);
        }
        let (sha256, blob) = self.keep(bytes, "").await?;
        let build = AppBuild {
            listing_id: id.to_owned(),
            version: version.to_owned(),
            os: os.to_owned(),
            file: file.to_owned(),
            state: State::Pending,
            sha256,
            size: size(bytes),
            blob,
            created_at: self.ports.clock.now(),
            report: None,
            reason: None,
        };
        match self.ports.store.insert_build(&build).await {
            // shortcut: the kept file stays in quarantine (identical bytes share its path, so
            // deleting it could lose another upload's); sweep unnamed ones once blobs are on R2.
            Err(StoreError::Conflict) => return Err(Error::BuildExists),
            other => other?,
        }
        Ok(self.build_view(build, false))
    }

    /// Stores `bytes` at `quarantine/<hex SHA-256><extension>`; returns `sha256:<hex>` and the path.
    async fn keep(&self, bytes: &[u8], extension: &str) -> Result<(String, String)> {
        let sha256 = signature::hash(bytes);
        let hex = &sha256["sha256:".len()..];
        let blob = format!("quarantine/{hex}{extension}");
        self.ports.blobs.put(&blob, bytes).await?;
        Ok((sha256, blob))
    }
}

/// Whether `version` is above each of `earlier` by semver (one that doesn't read is ignored): an
/// upload must be (ADR 0032 §4). The stores check it as they insert, under the listing's lock.
pub fn newer<'a>(earlier: impl IntoIterator<Item = &'a str>, version: &str) -> bool {
    let Ok(version) = Version::parse(version) else {
        return false;
    };
    earlier
        .into_iter()
        .filter_map(|v| Version::parse(v).ok())
        .all(|v| v < version)
}

/// A length in bytes, as the store keeps it. Uploads are capped far below `i64::MAX`.
fn size(bytes: &[u8]) -> i64 {
    bytes.len() as i64
}
