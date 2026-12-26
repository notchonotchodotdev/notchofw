//! Gives notcho.exe the app icon (NOT-517): the PNGs the macOS AppIcon set renders from
//! `assets/brand/notcho-app-icon.svg`, as a compiled resource file `link.exe` takes as an input.

#[path = "src/resources.rs"]
mod resources;

use std::path::Path;

/// The sizes Windows shows, from the small icon (16 px) to Explorer's largest (256 px).
const SIZES: [u32; 5] = [16, 32, 64, 128, 256];

fn main() {
    let set = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../macos/NotchoHost/Assets.xcassets/AppIcon.appiconset");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/resources.rs");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").is_ok_and(|env| env == "msvc");
    if !(windows && msvc) {
        return;
    }
    let pngs: Vec<Vec<u8>> = SIZES
        .iter()
        .map(|size| {
            let path = set.join(format!("icon_{size}.png"));
            println!("cargo:rerun-if-changed={}", path.display());
            std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        })
        .collect();
    let images: Vec<&[u8]> = pngs.iter().map(Vec::as_slice).collect();
    let res = Path::new(&std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("icon.res");
    std::fs::write(&res, resources::icon_res(&images)).expect("the icon resource is written");
    // Only the app's executable: link.exe compiles a `.res` input into its resources.
    println!("cargo:rustc-link-arg-bins={}", res.display());
}
