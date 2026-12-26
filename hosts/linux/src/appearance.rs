//! The system's appearance on Linux (spec §15.5, ADR 0026): the Settings portal's
//! `org.freedesktop.appearance`, GTK's animations switch, and the locale from the environment.

use notcho_hostkit::render::right_to_left;
use notcho_protocol::bridge::ColorScheme;
use notcho_protocol::event::Appearance;

/// The Settings portal's namespace for the appearance.
pub const NAMESPACE: &str = "org.freedesktop.appearance";

/// The Settings portal's appearance values, each `None` while unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PortalAppearance {
    /// 0 no preference, 1 dark, 2 light.
    pub color_scheme: Option<u32>,
    /// 0 no preference, 1 higher.
    pub contrast: Option<u32>,
    /// 0 no preference, 1 reduced (xdg-desktop-portal 1.21).
    pub reduced_motion: Option<u32>,
}

impl PortalAppearance {
    /// A setting the portal read or changed, `None` when it isn't a number: whether it is one of
    /// these.
    pub fn set(&mut self, namespace: &str, key: &str, value: Option<u32>) -> bool {
        let field = match (namespace, key) {
            (NAMESPACE, "color-scheme") => &mut self.color_scheme,
            (NAMESPACE, "contrast") => &mut self.contrast,
            (NAMESPACE, "reduced-motion") => &mut self.reduced_motion,
            _ => return false,
        };
        *field = value;
        true
    }
}

/// The appearance to send: the portal's values, Reduce Motion also when GTK's animations are off
/// (GNOME's switch before the portal had one), and the locale and languages from `env`.
pub fn appearance(
    portal: &PortalAppearance,
    animations: bool,
    env: impl Fn(&str) -> Option<String>,
) -> Appearance {
    let languages = languages(&env);
    Appearance {
        reduce_motion: portal.reduced_motion == Some(1) || !animations,
        increase_contrast: portal.contrast == Some(1),
        locale: locale(&env),
        right_to_left: right_to_left(languages.first().map(String::as_str)),
        languages,
        color_scheme: if portal.color_scheme == Some(1) {
            ColorScheme::Dark
        } else {
            ColorScheme::Light
        },
    }
}

/// The formats' locale as BCP 47 (`en-CA`): POSIX's `LC_ALL`, else `LC_TIME`, else `LANG`;
/// `en` for C or none.
pub fn locale(env: impl Fn(&str) -> Option<String>) -> String {
    posix(&env, "LC_TIME")
        .and_then(|l| bcp47(&l))
        .unwrap_or_else(|| "en".to_owned())
}

/// The user's languages, first preferred first: gettext's `LANGUAGE` list, else the messages
/// locale; `en` when none is left.
pub fn languages(env: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let listed: Vec<String> = env("LANGUAGE")
        .unwrap_or_default()
        .split(':')
        .filter_map(bcp47)
        .collect();
    if !listed.is_empty() {
        return listed;
    }
    let messages = posix(&env, "LC_MESSAGES").and_then(|l| bcp47(&l));
    vec![messages.unwrap_or_else(|| "en".to_owned())]
}

/// The POSIX locale for `category`: `LC_ALL`, else the category's, else `LANG`, the first set.
fn posix(env: impl Fn(&str) -> Option<String>, category: &str) -> Option<String> {
    ["LC_ALL", category, "LANG"]
        .into_iter()
        .filter_map(&env)
        .find(|l| !l.is_empty())
}

/// `en_CA.UTF-8@euro` as `en-CA`; `None` for C, POSIX or nothing.
fn bcp47(posix: &str) -> Option<String> {
    let tag = posix.split(['.', '@']).next().unwrap_or_default();
    (!matches!(tag, "" | "C" | "POSIX")).then(|| tag.replace('_', "-"))
}
