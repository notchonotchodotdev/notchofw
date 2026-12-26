//! Each alert announced to assistive technology (spec §9.4 item 7, §19), as `NotchoHostKit`'s
//! `NotchPanels` tells VoiceOver: once, a state frame opened by an alert naming its page, with what
//! the page's `expanded` tree reads, as soon as it has drawn something to read (the page mounts as
//! the alert opens, §9.5). An alert hovered into the user's panel isn't announced again.

use std::collections::BTreeMap;

use notcho_protocol::frame::StateFrame;
use notcho_protocol::state::{NotchState, OpenedBy};
use notcho_protocol::tree::Slot;

use crate::date_text::TextFormatter;
use crate::trees::Trees;

#[derive(Debug, Default)]
pub struct Alerts {
    /// Each display's page, by its id, while an alert opens or holds its panel.
    pages: BTreeMap<String, String>,
    /// The plugin whose alert shows, and whether it was announced.
    alert: Option<(String, bool)>,
}

impl Alerts {
    /// The core's last state frame for its display.
    pub fn state(&mut self, frame: &StateFrame) {
        let alert = matches!(
            frame.state,
            NotchState::Expanding {
                opened_by: OpenedBy::Alert,
                ..
            } | NotchState::Expanded {
                opened_by: OpenedBy::Alert,
                ..
            }
        );
        match frame.visible.page.clone().filter(|_| alert) {
            Some(page) => self.pages.insert(frame.display.as_str().to_owned(), page),
            None => self.pages.remove(frame.display.as_str()),
        };
    }

    /// What to announce now, after a state or render frame: the showing alert's page as read, the
    /// first time it reads anything.
    pub fn announcement(
        &mut self,
        trees: &Trees,
        formatter: &dyn TextFormatter,
        now: f64,
    ) -> Option<String> {
        let plugin = self.pages.values().next();
        if plugin != self.alert.as_ref().map(|(p, _)| p) {
            self.alert = plugin.map(|p| (p.clone(), false));
        }
        let (plugin, announced) = self.alert.as_mut().filter(|(_, done)| !done)?;
        let text = trees
            .tree(plugin, Slot::Expanded)?
            .spoken_text(formatter, now)?;
        *announced = true;
        Some(text)
    }
}
