//! The curated icons as Segoe Fluent Icons glyphs (spec §10.5, ADR 0025).

use notcho_protocol::component::IconName;
use notcho_windows::icons::{FONT, glyph};

#[test]
fn every_curated_icon_has_a_glyph_in_the_fonts_private_area() {
    for name in IconName::NAMES {
        let glyph = glyph(name).unwrap_or_else(|| panic!("{name} has no glyph"));
        assert!(('\u{E700}'..='\u{F8FF}').contains(&glyph), "{name}");
    }
    assert_eq!(FONT, "Segoe Fluent Icons");
}

#[test]
fn icons_map_to_their_glyphs_and_an_unknown_name_to_none() {
    assert_eq!(glyph("play"), Some('\u{F5B0}'));
    assert_eq!(glyph("activity"), Some('\u{E95E}'), "the first");
    assert_eq!(glyph("zap"), Some('\u{E945}'), "the last");
    assert_eq!(glyph("circle-filled"), Some('\u{EA3B}'));
    assert_eq!(glyph("sparkles"), None);
}
