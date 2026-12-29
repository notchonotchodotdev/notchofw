//! `SignatureShape` (NOT-532): what can be told of an app build's code signature in pure Rust, on
//! any OS: whether a macOS app has one (and a stapled notarization ticket) and whether a Windows
//! executable carries an Authenticode signature. Neither chain is verified.
#![cfg(not(loom))]

mod support;

use notcho_marketplace::ports::{CodeSigning, Signing};
use notcho_marketplace::signing::SignatureShape;
use support::packages::zip_bytes;

async fn check(os: &str, bytes: &[u8]) -> Signing {
    SignatureShape.check(os, bytes).await.unwrap()
}

fn signed(detail: &str) -> Signing {
    Signing::Signed(detail.to_owned())
}

fn unverified(detail: &str) -> Signing {
    Signing::Unverified(detail.to_owned())
}

#[tokio::test]
async fn a_macos_app_is_signed_when_it_has_its_code_signature() {
    let app = |files: &[&str]| {
        let all: Vec<(&str, &[u8])> = files.iter().map(|f| (*f, b"x".as_slice())).collect();
        zip_bytes(&all)
    };
    let main = "Focus.app/Contents/MacOS/Focus";
    let signature = "Focus.app/Contents/_CodeSignature/CodeResources";
    let ticket = "Focus.app/Contents/CodeResources";
    assert_eq!(
        check("macos", &app(&[main, signature, ticket])).await,
        signed(
            "Focus.app has a code signature and a stapled notarization ticket; their \
             certificate chain isn't verified here"
        )
    );
    assert_eq!(
        check("macos", &app(&[main, signature])).await,
        signed(
            "Focus.app has a code signature but no stapled notarization ticket; its certificate \
             chain isn't verified here"
        )
    );
    // A helper app's signature inside it isn't the app's.
    let helper = "Focus.app/Contents/Helpers/Updater.app/Contents/_CodeSignature/CodeResources";
    assert_eq!(
        check("macos", &app(&[main, helper])).await,
        unverified("Focus.app has no code signature (Contents/_CodeSignature)")
    );
    assert_eq!(
        check("macos", &app(&["Focus/focus"])).await,
        unverified("no .app in the zip")
    );
    assert_eq!(
        check("macos", b"a disk image").await,
        unverified("not a zip: check its signature by hand")
    );
}

/// A minimal PE image whose security directory points at a `WIN_CERTIFICATE`.
#[derive(Clone, Copy)]
struct Pe {
    magic: u16,
    /// `NumberOfRvaAndSizes`.
    directories: u32,
    revision: u16,
    kind: u16,
    /// The certificate's own length, and the directory's size.
    length: u32,
    size: u32,
    /// Bytes added to the directory's offset.
    shift: u32,
}

const PE32_PLUS: Pe = Pe {
    magic: 0x20b,
    directories: 16,
    revision: 0x0200,
    kind: 0x0002,
    length: 16,
    size: 16,
    shift: 0,
};

fn image(pe: Pe) -> Vec<u8> {
    let mut bytes = vec![0; 0x40];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3c..0x40].copy_from_slice(&0x40_u32.to_le_bytes());
    bytes.extend(b"PE\0\0");
    bytes.extend([0; 20]);
    let at = if pe.magic == 0x10b { 96 } else { 112 };
    let mut optional = vec![0; at + 16 * 8];
    optional[..2].copy_from_slice(&pe.magic.to_le_bytes());
    optional[at - 4..at].copy_from_slice(&pe.directories.to_le_bytes());
    let offset = u32::try_from(bytes.len() + optional.len()).unwrap();
    optional[at + 32..at + 36].copy_from_slice(&(offset + pe.shift).to_le_bytes());
    optional[at + 36..at + 40].copy_from_slice(&pe.size.to_le_bytes());
    bytes.extend(optional);
    bytes.extend(pe.length.to_le_bytes());
    bytes.extend(pe.revision.to_le_bytes());
    bytes.extend(pe.kind.to_le_bytes());
    bytes.extend([0; 8]);
    bytes
}

async fn windows(exe: &[u8]) -> Signing {
    check("windows", &zip_bytes(&[("Focus/Focus.exe", exe)])).await
}

#[tokio::test]
async fn a_windows_executable_is_signed_when_it_carries_an_authenticode_certificate() {
    let yes = signed(
        "Focus/Focus.exe has an Authenticode signature; its certificate chain isn't verified here",
    );
    let no = unverified("Focus/Focus.exe has no Authenticode signature");
    assert_eq!(windows(&image(PE32_PLUS)).await, yes);
    let pe32 = Pe {
        magic: 0x10b,
        ..PE32_PLUS
    };
    assert_eq!(windows(&image(pe32)).await, yes);
    // The certificate may fill its directory exactly or leave padding.
    let padded = Pe {
        size: 24,
        ..PE32_PLUS
    };
    let mut bytes = image(padded);
    bytes.extend([0; 8]);
    assert_eq!(windows(&bytes).await, yes);
    let smallest = Pe {
        length: 8,
        size: 8,
        ..PE32_PLUS
    };
    assert_eq!(windows(&image(smallest)).await, yes);

    for pe in [
        // Not a PE32 or PE32+ image.
        Pe {
            magic: 0x107,
            ..PE32_PLUS
        },
        // No security directory.
        Pe {
            directories: 4,
            ..PE32_PLUS
        },
        Pe {
            size: 0,
            ..PE32_PLUS
        },
        Pe {
            size: 7,
            length: 7,
            ..PE32_PLUS
        },
        // A certificate that isn't revision 2 PKCS #7 signed data.
        Pe {
            revision: 0x0100,
            ..PE32_PLUS
        },
        Pe {
            kind: 0x0001,
            ..PE32_PLUS
        },
        // A certificate longer than its directory, or a directory past the end of the file.
        Pe {
            length: 17,
            ..PE32_PLUS
        },
        Pe {
            length: 7,
            ..PE32_PLUS
        },
        Pe {
            shift: 1,
            ..PE32_PLUS
        },
    ] {
        assert_eq!(windows(&image(pe)).await, no);
    }
    let mut not_mz = image(PE32_PLUS);
    not_mz[0] = b'X';
    assert_eq!(windows(&not_mz).await, no);
    let mut not_pe = image(PE32_PLUS);
    not_pe[0x41] = b'X';
    assert_eq!(windows(&not_pe).await, no);
    // Cut short anywhere.
    let whole = image(PE32_PLUS);
    for len in [0, 1, 0x3d, 0x42, 0x60, whole.len() - 1] {
        assert_eq!(windows(&whole[..len]).await, no, "{len}");
    }
}

#[tokio::test]
async fn the_apps_own_executable_is_the_one_checked() {
    // The shallowest .exe, whatever its case.
    let build = zip_bytes(&[
        ("Focus/tools/helper.exe", &image(PE32_PLUS)),
        ("Focus/Focus.EXE", b"MZ"),
    ]);
    assert_eq!(
        check("windows", &build).await,
        unverified("Focus/Focus.EXE has no Authenticode signature")
    );
    assert_eq!(
        check("windows", &zip_bytes(&[("Focus/focus", b"x")])).await,
        unverified("no .exe in the zip")
    );
    assert_eq!(
        check("windows", b"an installer").await,
        unverified("not a zip: check its signature by hand")
    );
}

#[tokio::test]
async fn other_systems_have_no_signature_check() {
    assert_eq!(
        check("linux", b"x").await,
        unverified("linux builds have no signature check")
    );
}

/// `len` pseudo-random bytes, which don't compress.
fn noise(len: usize) -> Vec<u8> {
    let mut x: u32 = 1;
    (0..len)
        .map(|_| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (x >> 16) as u8
        })
        .collect()
}

#[tokio::test]
async fn a_certificate_at_the_end_of_a_large_executable_is_found() {
    // Authenticode's certificate table follows the image, megabytes past its headers.
    let pad = 1 << 20;
    let mut exe = image(Pe {
        shift: pad,
        ..PE32_PLUS
    });
    let certificate = exe.split_off(exe.len() - 16);
    exe.extend(noise(pad as usize));
    exe.extend(certificate);
    assert_eq!(
        windows(&exe).await,
        signed(
            "Focus/Focus.exe has an Authenticode signature; its certificate chain isn't verified \
             here"
        )
    );
}

#[tokio::test]
async fn an_executable_too_large_or_too_compressed_isnt_inflated() {
    let refused = unverified(
        "Focus/Focus.exe is too large or too compressed to check here: check its signature by \
         hand",
    );
    // Megabytes of zeros: compressed over 100 to 1, as a zip bomb is.
    let mut bomb = image(PE32_PLUS);
    bomb.extend(vec![0; 8 << 20]);
    assert_eq!(windows(&bomb).await, refused);
    // Declared larger than a build may be, though compressed under 100 to 1, or compressed over
    // 100 to 1; at either limit it is still read.
    let unsigned = unverified("Focus/Focus.exe has no Authenticode signature");
    for (len, declared, expected) in [
        (3 << 20, |_| 200 << 20, &unsigned),
        (3 << 20, |_| (200 << 20) + 1, &refused),
        (1 << 20, |compressed| compressed * 100, &unsigned),
        (1 << 20, |compressed| compressed * 100 + 1, &refused),
    ] as [(usize, fn(u32) -> u32, &Signing); 4]
    {
        let mut zip = zip_bytes(&[("Focus/Focus.exe", &noise(len))]);
        let central = (zip.windows(4)).position(|w| w == b"PK\x01\x02").unwrap();
        let compressed = u32::from_le_bytes(zip[central + 20..central + 24].try_into().unwrap());
        let size = declared(compressed).to_le_bytes();
        zip[central + 24..central + 28].copy_from_slice(&size);
        assert_eq!(&check("windows", &zip).await, expected, "{len} {size:?}");
    }
}
