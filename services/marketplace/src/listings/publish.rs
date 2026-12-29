//! Countersigning and publishing (ADR 0032 §3, §4 steps 4 and 5; NOT-480). A worker function,
//! [`Listings::run_publish`], run every minute like the checks, takes each `approved` version: it
//! reads the quarantined package again and checks its statement against its files, has the
//! [`Signer`] countersign the statement, writes the countersignature into `notcho.sig` (every
//! other entry is copied as it is, so the developer's signature stays valid) and stores the result
//! at `p/<id>/<version>/<sha256>.notchoplugin`. The version is then `published` with that file's
//! hash, size and path, by [`SIGNER_ACTOR`]. Then each `approved` app build whose version is
//! published: one that bundles another package than the countersigned one is rejected; the rest
//! are copied to `a/<id>/<version>/<os>/<file>` and published. A build whose version was pulled
//! is rejected rather than waited on, and so is a version or build whose quarantined file is
//! gone; a blob store that is down leaves it `approved` for the next run.

use std::io::{Cursor, Write};

use notcho_core::package::{ZipArchive as PackageZip, read_package_and_signature};
use notcho_core::signature::{self, SignatureFile};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use super::checks::{MISSING, tally, unbundled};
use super::*;
use crate::listings::store::Published;

/// Who countersigns and publishes in the review log.
pub const SIGNER_ACTOR: &str = "signer";
const SIGNATURE: &str = "notcho.sig";

impl Listings {
    /// Countersigns and publishes every `approved` version, then publishes every `approved` build
    /// whose version is published, oldest first; how many it moved. One that fails (the blob
    /// store or the signer is down, or its file isn't a package) stays `approved` for the next
    /// run, and the first such failure is returned once the rest ran.
    pub async fn run_publish(&self) -> Result<usize> {
        let mut moved = 0;
        let mut failure = None;
        for version in self.ports.store.versions_in(State::Approved).await? {
            tally(
                self.publish_version(&version).await,
                &mut moved,
                &mut failure,
            );
        }
        for build in self.ports.store.builds_in(State::Approved).await? {
            tally(self.publish_build(&build).await, &mut moved, &mut failure);
        }
        failure.map_or(Ok(moved), Err)
    }

    async fn publish_version(&self, version: &ListingVersion) -> Result<bool> {
        let Some(bytes) = self.ports.blobs.get(&version.blob).await? else {
            return self.gone(&version.listing_id, &version.version, None).await;
        };
        let unusable = |why: String| {
            let name = format!("{} {}", version.listing_id, version.version);
            accounts::Error::Internal(format!("{name} can't be countersigned: {why}"))
        };
        let (package, signed) = read_package_and_signature(&mut PackageZip::new(&bytes))
            .map_err(|e| unusable(e.to_string()))?;
        let signed = signed.ok_or_else(|| unusable("it isn't signed".to_owned()))?;
        let mut file = SignatureFile::parse(&signed).map_err(|e| unusable(e.to_string()))?;
        signature::verify(&package, &signed, &[]).map_err(|e| unusable(e.to_string()))?;
        file.countersignature = Some(self.ports.signer.countersign(&file).await?);
        let bytes = resigned(&bytes, &file.to_json()).map_err(|e| unusable(e.to_string()))?;
        let sha256 = signature::hash(&bytes);
        let hex = &sha256["sha256:".len()..];
        let blob = format!(
            "p/{}/{}/{hex}.notchoplugin",
            version.listing_id, version.version
        );
        self.ports.blobs.put(&blob, &bytes).await?;
        let change = Move {
            listing_id: version.listing_id.clone(),
            version: version.version.clone(),
            os: None,
            from: State::Approved,
            to: State::Published,
            actor: SIGNER_ACTOR.to_owned(),
            reason: Some(format!("countersigned; uploaded as {}", version.sha256)),
            at: self.ports.clock.now(),
        };
        let file = Published {
            sha256,
            size: bytes.len() as i64,
            blob,
        };
        Ok(self.ports.store.publish(&change, &file).await?)
    }

    async fn publish_build(&self, build: &AppBuild) -> Result<bool> {
        let version = self
            .ports
            .store
            .version(&build.listing_id, &build.version)
            .await?
            .ok_or(accounts::Error::NotFound)?;
        let mut change = Move {
            listing_id: build.listing_id.clone(),
            version: build.version.clone(),
            os: Some(build.os.clone()),
            from: State::Approved,
            to: State::Published,
            actor: SIGNER_ACTOR.to_owned(),
            reason: None,
            at: self.ports.clock.now(),
        };
        match version.state {
            State::Published => {}
            State::Approved => return Ok(false),
            // Pulled: it would be read again every run.
            state => {
                change.to = State::Rejected;
                change.reason = Some(format!("its version is {}", state.as_str()));
                return self.reject(&change).await;
            }
        }
        if self.blocked(&build.listing_id, &build.version).await? {
            return Ok(false);
        }
        let Some(bytes) = self.ports.blobs.get(&build.blob).await? else {
            return self
                .gone(&build.listing_id, &build.version, Some(&build.os))
                .await;
        };
        if let Some(why) = unbundled(&bytes, &version) {
            change.to = State::Rejected;
            change.reason = Some(format!(
                "bundle: {why}; build the app again with the published package"
            ));
            return self.reject(&change).await;
        }
        let blob = format!(
            "a/{}/{}/{}/{}",
            build.listing_id, build.version, build.os, build.file
        );
        self.ports.blobs.put(&blob, &bytes).await?;
        let file = Published {
            sha256: build.sha256.clone(),
            size: build.size,
            blob,
        };
        Ok(self.ports.store.publish(&change, &file).await?)
    }

    /// Rejects an approved upload whose quarantined file is gone, rather than fail on it every
    /// run (NOT-550).
    async fn gone(&self, listing: &str, version: &str, os: Option<&str>) -> Result<bool> {
        let change = Move {
            listing_id: listing.to_owned(),
            version: version.to_owned(),
            os: os.map(str::to_owned),
            from: State::Approved,
            to: State::Rejected,
            actor: SIGNER_ACTOR.to_owned(),
            reason: Some(MISSING.to_owned()),
            at: self.ports.clock.now(),
        };
        self.reject(&change).await
    }

    /// Makes the publishing step's rejection `change` and, once it moved (not when another
    /// instance moved it first), mails the developer why (NOT-553).
    async fn reject(&self, change: &Move) -> Result<bool> {
        let owner = self.owner_email(&change.listing_id).await?;
        let moved = self.ports.store.transition(change, None).await?;
        if moved {
            self.notify(owner.as_deref(), change).await;
        }
        Ok(moved)
    }
}

/// The package zip `bytes` with `signature` as its `notcho.sig`; every other entry is copied as
/// it is, compressed bytes and all.
fn resigned(bytes: &[u8], signature: &str) -> zip::result::ZipResult<Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        if entry.name_raw() == SIGNATURE.as_bytes() {
            out.start_file(SIGNATURE, SimpleFileOptions::default())?;
            out.write_all(signature.as_bytes())?;
        } else {
            out.raw_copy_file(entry)?;
        }
    }
    Ok(out.finish()?.into_inner())
}
