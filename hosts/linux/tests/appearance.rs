//! The system's appearance on Linux (spec §15.5, ADR 0026): the Settings portal's
//! `org.freedesktop.appearance`, GTK's animations switch, and the locale from the environment.

use std::collections::HashMap;

use notcho_linux::appearance::{PortalAppearance, appearance, languages, locale};
use notcho_protocol::bridge::ColorScheme;

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |k| vars.get(k).cloned()
}

#[test]
fn the_portal_s_appearance_settings_are_kept_and_others_ignored() {
    let mut p = PortalAppearance::default();
    assert!(p.set("org.freedesktop.appearance", "color-scheme", Some(1)));
    assert!(p.set("org.freedesktop.appearance", "contrast", Some(1)));
    assert!(p.set("org.freedesktop.appearance", "reduced-motion", Some(1)));
    assert!(!p.set("org.freedesktop.appearance", "accent-color", Some(1)));
    assert!(!p.set("org.gnome.desktop.interface", "contrast", Some(0)));
    assert_eq!(
        p,
        PortalAppearance {
            color_scheme: Some(1),
            contrast: Some(1),
            reduced_motion: Some(1),
        }
    );
    assert!(p.set("org.freedesktop.appearance", "contrast", None));
    assert_eq!(p.contrast, None, "not a number");
}

#[test]
fn the_portal_says_dark_higher_contrast_and_reduced_motion() {
    let on = PortalAppearance {
        color_scheme: Some(1),
        contrast: Some(1),
        reduced_motion: Some(1),
    };
    let a = appearance(&on, true, env(&[]));
    assert!(a.reduce_motion && a.increase_contrast);
    assert_eq!(a.color_scheme, ColorScheme::Dark);
    let light = PortalAppearance {
        color_scheme: Some(2),
        contrast: Some(0),
        reduced_motion: Some(0),
    };
    let a = appearance(&light, true, env(&[]));
    assert!(!a.reduce_motion && !a.increase_contrast);
    assert_eq!(a.color_scheme, ColorScheme::Light, "prefer light");
    let a = appearance(&PortalAppearance::default(), true, env(&[]));
    assert_eq!(
        a.color_scheme,
        ColorScheme::Light,
        "no preference, or no portal"
    );
}

/// GTK's animations switch is GNOME's Reduce Motion, before portals had one.
#[test]
fn animations_off_is_reduce_motion_too() {
    let a = appearance(&PortalAppearance::default(), false, env(&[]));
    assert!(a.reduce_motion);
}

#[test]
fn the_locale_is_the_formats_one_as_bcp_47() {
    assert_eq!(locale(env(&[("LANG", "en_CA.UTF-8")])), "en-CA");
    assert_eq!(
        locale(env(&[("LANG", "en_CA.UTF-8"), ("LC_TIME", "fr_FR.UTF-8")])),
        "fr-FR",
        "dates are what the core formats"
    );
    assert_eq!(
        locale(env(&[("LC_TIME", "fr_FR"), ("LC_ALL", "de_DE.UTF-8@euro")])),
        "de-DE",
        "LC_ALL wins"
    );
    assert_eq!(locale(env(&[("LANG", "C.UTF-8")])), "en", "C is no region");
    assert_eq!(locale(env(&[("LANG", "POSIX"), ("LC_ALL", "")])), "en");
    assert_eq!(locale(env(&[])), "en");
}

#[test]
fn the_languages_come_from_language_else_the_messages_locale() {
    assert_eq!(
        languages(env(&[
            ("LANGUAGE", "pt_BR:pt::en"),
            ("LANG", "de_DE.UTF-8")
        ])),
        ["pt-BR", "pt", "en"]
    );
    assert_eq!(
        languages(env(&[
            ("LANG", "de_DE.UTF-8"),
            ("LC_MESSAGES", "he_IL.UTF-8")
        ])),
        ["he-IL"]
    );
    assert_eq!(
        languages(env(&[("LC_ALL", "ar_EG"), ("LC_MESSAGES", "he_IL")])),
        ["ar-EG"]
    );
    assert_eq!(languages(env(&[("LANGUAGE", "C")])), ["en"], "none left");
    assert_eq!(languages(env(&[])), ["en"]);
}

#[test]
fn rows_run_right_to_left_for_a_right_to_left_first_language() {
    let a = appearance(
        &PortalAppearance::default(),
        true,
        env(&[("LANGUAGE", "he_IL:en"), ("LC_TIME", "en_US.UTF-8")]),
    );
    assert!(a.right_to_left);
    assert_eq!(a.languages, ["he-IL", "en"]);
    assert_eq!(a.locale, "en-US");
    let a = appearance(
        &PortalAppearance::default(),
        true,
        env(&[("LANG", "en_GB")]),
    );
    assert!(!a.right_to_left);
}
