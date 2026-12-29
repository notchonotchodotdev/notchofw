//! What pure Rust can tell of an app build's code signature, on any OS (NOT-532): a macOS app's
//! `Contents/_CodeSignature` and stapled notarization ticket (`Contents/CodeResources`), and a
//! Windows executable's Authenticode certificate (the PE security directory holding a revision 2
//! PKCS #7 `WIN_CERTIFICATE`). Only their presence and shape: validating Apple's Developer ID and
//! notarization, or Authenticode's certificate chain and timestamp, needs Apple's and Microsoft's
//! tools, which a verifier behind the same port can run.

use std::io::{Cursor, Read};

use notcho_core::package::{PackageArchive, ZipArchive};

use crate::listings::MAX_BUILD;
use crate::ports::{BoxFuture, CodeSigning, PortError, Signing};

/// The `WIN_CERTIFICATE` revision and type of an Authenticode signature.
const WIN_CERT_REVISION_2: u16 = 0x0200;
const WIN_CERT_TYPE_PKCS_SIGNED_DATA: u16 = 0x0002;
/// The security directory's index in the PE data directories.
const SECURITY_DIRECTORY: usize = 4;
/// How much of an executable is read for its headers.
const HEAD: u64 = 4096;
/// How far an executable may be compressed before it is taken for a zip bomb and not inflated.
const MAX_RATIO: u64 = 100;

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
            let size = entries[index].size;
            if size > MAX_BUILD as u64
                || size > entries[index].compressed_size.saturating_mul(MAX_RATIO)
            {
                return Signing::Unverified(format!(
                    "{exe} is too large or too compressed to check here: check its signature by \
                     hand"
                ));
            }
            if authenticode(bytes, index, size) {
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

/// Whether executable `index` of the zip `bytes`, of `size` bytes, has a security directory
/// holding an Authenticode `WIN_CERTIFICATE` that fits in it and in the file. It is inflated as a
/// stream, kept only for its headers and the certificate's own 8-byte header, and never past
/// `size`.
fn authenticode(bytes: &[u8], index: usize, size: u64) -> bool {
    let u16_at =
        |data: &[u8], at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |data: &[u8], at: usize| {
        let bytes = data.get(at..at + 4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    };
    let check = || -> Option<bool> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
        let mut image = archive.by_index(index).ok()?;
        let mut head = Vec::new();
        (&mut image).take(HEAD).read_to_end(&mut head).ok()?;
        let header = u32_at(&head, 0x3c)?;
        let optional = header + 24;
        let directories = match u16_at(&head, optional)? {
            0x10b => optional + 96,
            0x20b => optional + 112,
            _ => return None,
        };
        let security = directories + SECURITY_DIRECTORY * 8;
        let (offset, length) = (u32_at(&head, security)?, u32_at(&head, security + 4)?);
        let shaped = head.starts_with(b"MZ")
            && head.get(header..header + 4)? == b"PE\0\0"
            && u32_at(&head, directories - 4)? > SECURITY_DIRECTORY
            && (offset + length) as u64 <= size;
        if !shaped {
            return None;
        }
        // The certificate's header: what the head holds of it, then the rest from the stream.
        let mut certificate: Vec<u8> = head.iter().skip(offset).take(8).copied().collect();
        let skip = (offset as u64).saturating_sub(head.len() as u64);
        std::io::copy(&mut (&mut image).take(skip), &mut std::io::sink()).ok()?;
        (&mut image).take(8).read_to_end(&mut certificate).ok()?;
        Some(
            (8..=length).contains(&u32_at(&certificate, 0)?)
                && u16_at(&certificate, 4)? == WIN_CERT_REVISION_2
                && u16_at(&certificate, 6)? == WIN_CERT_TYPE_PKCS_SIGNED_DATA,
        )
    };
    check() == Some(true)
}
