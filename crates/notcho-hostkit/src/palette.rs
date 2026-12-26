//! The semantic colour names (spec §10.5) as the notch draws them: always in the dark appearance,
//! with the simulator's stylesheet's values (`--notcho-*`), so the Windows and Linux hosts draw
//! what it does. macOS maps them to its own system colours.

/// `name`'s red, green, blue and alpha, 0–1; `None` for a name the protocol doesn't have.
pub fn named(name: &str) -> Option<[f64; 4]> {
    let (rgb, alpha) = match name {
        "primary" => (0xFFFFFF, 0.92),
        "secondary" => (0xEBEBF5, 0.6),
        "tertiary" => (0xEBEBF5, 0.3),
        // shortcut: the accent is the Mac's default blue, not the user's Windows or GNOME accent; read the system's when users ask.
        "accent" | "blue" => (0x0A84FF, 1.0),
        "red" => (0xFF453A, 1.0),
        "orange" => (0xFF9F0A, 1.0),
        "yellow" => (0xFFD60A, 1.0),
        "green" => (0x30D158, 1.0),
        "mint" => (0x63E6E2, 1.0),
        "teal" => (0x40C8E0, 1.0),
        "cyan" => (0x64D2FF, 1.0),
        "indigo" => (0x5E5CE6, 1.0),
        "purple" => (0xBF5AF2, 1.0),
        "pink" => (0xFF375F, 1.0),
        "brown" => (0xAC8E68, 1.0),
        "gray" => (0x8E8E93, 1.0),
        "white" => (0xFFFFFF, 1.0),
        "black" => (0x000000, 1.0),
        _ => return None,
    };
    let [red, green, blue] = [rgb >> 16, rgb >> 8, rgb].map(|c: u32| f64::from(c & 0xFF) / 255.0);
    Some([red, green, blue, alpha])
}
