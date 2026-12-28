//! What pure Rust can tell of an app build's code signature, on any OS (NOT-532): a macOS app's
//! `Contents/_CodeSignature` and stapled notarization ticket (`Contents/CodeResources`), and a
//! Windows executable's Authenticode certificate (the PE security directory holding a revision 2
//! PKCS #7 `WIN_CERTIFICATE`). Only their presence and shape: validating Apple's Developer ID and
//! notarization, or Authenticode's certificate chain and timestamp, needs Apple's and Microsoft's
//! tools, which a verifier behind the same port can run.

use notcho_core::package::{PackageArchive, ZipArchive};

use crate::listings::MAX_BUILD;
use crate::ports::{BoxFuture, CodeSigning, PortError, Signing};

/// The `WIN_CERTIFICATE` revision and type of an Authenticode signature.
const WIN_CERT_REVISION_2: u16 = 0x0200;
const WIN_CERT_TYPE_PKCS_SIGNED_DATA: u16 = 0x0002;
/// The security directory's index in the PE data directories.
const SECURITY_DIRECTORY: usize = 4;

pub struct SignatureShape;

impl CodeSigning for SignatureShape {
    fn check<'a>(
        &'a self,
        os: &'a str,
        bytes: &'a [u8],
    ) -> BoxFuture<'a, Result<Signing, PortError>> {
        Box::pin(std::future::ready(Ok(shape(os, bytes))))
    }
}

fn shape(os: &str, bytes: &[u8]) -> Signing {
    if os != "macos" && os != "windows" {
        return Signing::Unverified(format!("{os} builds have no signature check"));
    }
    let mut zip = ZipArchive::new(bytes);
    let Ok(entries) = zip.entries() else {
        return Signing::Unverified("not a zip: check its signature by hand".to_owned());
    };
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    match os {
        "macos" => macos(&names),
        _ => {
            let Some((index, exe)) = names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.to_ascii_lowercase().ends_with(".exe"))
                .min_by_key(|(_, n)| n.matches('/').count())
            else {
                return Signing::Unverified("no .exe in the zip".to_owned());
            };
            let image = zip.read(index, MAX_BUILD as u64).unwrap_or_default();
            if authenticode(&image) {
                Signing::Signed(format!(
                    "{exe} has an Authenticode signature; its certificate chain isn't verified here"
                ))
            } else {
                Signing::Unverified(format!("{exe} has no Authenticode signature"))
            }
        }
    }
}

/// The app at the top of the zip: signed if it has `Contents/_CodeSignature/CodeResources`.
fn macos(names: &[&str]) -> Signing {
    let Some(app) = names
        .iter()
        .filter_map(|n| n.split('/').next())
        .find(|top| top.ends_with(".app"))
    else {
        return Signing::Unverified("no .app in the zip".to_owned());
    };
    let has = |path: &str| names.contains(&format!("{app}/Contents/{path}").as_str());
    if !has("_CodeSignature/CodeResources") {
        return Signing::Unverified(format!(
            "{app} has no code signature (Contents/_CodeSignature)"
        ));
    }
    Signing::Signed(if has("CodeResources") {
        format!(
            "{app} has a code signature and a stapled notarization ticket; their certificate \
             chain isn't verified here"
        )
    } else {
        format!(
            "{app} has a code signature but no stapled notarization ticket; its certificate \
             chain isn't verified here"
        )
    })
}

/// Whether a PE image's security directory holds an Authenticode `WIN_CERTIFICATE` that fits in
/// it and in the file.
fn authenticode(image: &[u8]) -> bool {
    let u16_at = |at: usize| Some(u16::from_le_bytes(image.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| {
        let bytes = image.get(at..at + 4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    };
    let check = || -> Option<bool> {
        let header = u32_at(0x3c)?;
        let optional = header + 24;
        let directories = match u16_at(optional)? {
            0x10b => optional + 96,
            0x20b => optional + 112,
            _ => return None,
        };
        let security = directories + SECURITY_DIRECTORY * 8;
        let (offset, size) = (u32_at(security)?, u32_at(security + 4)?);
        let length = u32_at(offset)?;
        Some(
            image.starts_with(b"MZ")
                && image.get(header..header + 4)? == b"PE\0\0"
                && u32_at(directories - 4)? > SECURITY_DIRECTORY
                && (8..=size).contains(&length)
                && image.len() >= offset + size
                && u16_at(offset + 4)? == WIN_CERT_REVISION_2
                && u16_at(offset + 6)? == WIN_CERT_TYPE_PKCS_SIGNED_DATA,
        )
    };
    check() == Some(true)
}
