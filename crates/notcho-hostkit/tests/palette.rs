//! The semantic colour names as the notch's dark appearance draws them (spec §10.5): the
//! simulator's stylesheet's values, so the Windows and Linux hosts draw what it does.

use notcho_hostkit::look::NotchColor;
use notcho_hostkit::palette::named;
use notcho_protocol::component::Color;

fn hex(rgb: u32, alpha: f64) -> [f64; 4] {
    let [r, g, b] = [rgb >> 16, rgb >> 8, rgb].map(|c| f64::from(c & 0xFF) / 255.0);
    [r, g, b, alpha]
}

#[test]
fn every_protocol_colour_name_has_a_value() {
    for name in Color::NAMES {
        assert!(named(name).is_some(), "{name}");
    }
}

#[test]
fn the_names_take_the_simulators_dark_values() {
    assert_eq!(named("primary"), Some([1.0, 1.0, 1.0, 0.92]));
    assert_eq!(named("secondary"), Some(hex(0xEBEBF5, 0.6)));
    assert_eq!(named("tertiary"), Some(hex(0xEBEBF5, 0.3)));
    assert_eq!(named("accent"), Some(hex(0x0A84FF, 1.0)));
    assert_eq!(named("red"), Some(hex(0xFF453A, 1.0)));
    assert_eq!(named("orange"), Some(hex(0xFF9F0A, 1.0)));
    assert_eq!(named("yellow"), Some(hex(0xFFD60A, 1.0)));
    assert_eq!(named("green"), Some(hex(0x30D158, 1.0)));
    assert_eq!(named("mint"), Some(hex(0x63E6E2, 1.0)));
    assert_eq!(named("teal"), Some(hex(0x40C8E0, 1.0)));
    assert_eq!(named("cyan"), Some(hex(0x64D2FF, 1.0)));
    assert_eq!(named("blue"), Some(hex(0x0A84FF, 1.0)));
    assert_eq!(named("indigo"), Some(hex(0x5E5CE6, 1.0)));
    assert_eq!(named("purple"), Some(hex(0xBF5AF2, 1.0)));
    assert_eq!(named("pink"), Some(hex(0xFF375F, 1.0)));
    assert_eq!(named("brown"), Some(hex(0xAC8E68, 1.0)));
    assert_eq!(named("gray"), Some(hex(0x8E8E93, 1.0)));
    assert_eq!(named("white"), Some([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(named("black"), Some([0.0, 0.0, 0.0, 1.0]));
}

#[test]
fn an_unknown_name_has_none_and_draws_black() {
    assert_eq!(named("chartreuse"), None);
    assert_eq!(
        NotchColor::Named("chartreuse".into()).components(0.5),
        [0.0, 0.0, 0.0, 0.5]
    );
}

#[test]
fn a_name_draws_its_value_at_an_opacity() {
    let [r, g, b, _] = hex(0xFF453A, 1.0);
    assert_eq!(
        NotchColor::Named("red".into()).components(0.5),
        [r, g, b, 0.5]
    );
    assert_eq!(
        NotchColor::Named("primary".into()).components(0.5),
        [1.0, 1.0, 1.0, 0.46]
    );
}
