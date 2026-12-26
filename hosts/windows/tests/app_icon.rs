//! notcho.exe carries the app icon (NOT-517), which its build script links in as a resource; the
//! resource file itself is tested in the library (`resources`).
#![cfg(all(windows, target_env = "msvc"))]

#[test]
fn the_executable_holds_the_app_icon() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_notcho-windows")).expect("the app is built");
    let icon = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../macos/NotchoHost/Assets.xcassets/AppIcon.appiconset/icon_256.png"
    ))
    .expect("the app icon");
    assert!(exe.windows(icon.len()).any(|window| window == icon));
}
