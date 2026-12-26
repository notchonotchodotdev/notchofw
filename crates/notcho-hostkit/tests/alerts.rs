//! Each alert is announced to assistive technology (spec §9.4 item 7, §19): what its page reads,
//! once, as `NotchoHostKit`'s `NotchPanels` tells VoiceOver.

mod common;

use common::Words;
use notcho_hostkit::alerts::Alerts;
use notcho_hostkit::trees::Trees;
use notcho_protocol::frame::StateFrame;

fn state(seq: u64, display: &str, state: &str, page: Option<&str>, by: &str) -> StateFrame {
    let page = page.map_or("null".into(), |p| format!("\"{p}\""));
    serde_json::from_str(&format!(
        r#"{{"seq":{seq},"state":{{"type":"{state}","value":{{"openedBy":"{by}","focused":false}}}},
            "display":"{display}","frame":{{"x":0,"y":0,"width":480,"height":200}},
            "animation":{{"type":"none"}},"appearance":{{}},
            "visible":{{"compact":null,"page":{page}}}}}"#
    ))
    .unwrap()
}

fn collapsing(seq: u64) -> StateFrame {
    serde_json::from_str(&format!(
        r#"{{"seq":{seq},"state":{{"type":"collapsing"}},"display":"B",
            "frame":{{"x":0,"y":0,"width":200,"height":32}},"animation":{{"type":"none"}},
            "appearance":{{}}}}"#
    ))
    .unwrap()
}

fn render(trees: &mut Trees, seq: u64, plugin: &str, slots: &str) {
    let frame =
        format!(r#"{{"seq":{seq},"plugin":"{plugin}","revision":{seq},"slots":{{{slots}}}}}"#);
    trees.apply(&frame).unwrap();
}

fn text(value: &str) -> String {
    format!(r#""expanded":{{"type":"Text","props":{{"value":"{value}"}}}}"#)
}

/// What is announced after each step, in order.
struct Heard {
    alerts: Alerts,
    trees: Trees,
    said: Vec<String>,
}

impl Heard {
    fn new() -> Self {
        Self {
            alerts: Alerts::default(),
            trees: Trees::default(),
            said: Vec::new(),
        }
    }

    fn state(&mut self, frame: StateFrame) {
        self.alerts.state(&frame);
        self.hear();
    }

    fn render(&mut self, seq: u64, plugin: &str, slots: &str) {
        render(&mut self.trees, seq, plugin, slots);
        self.hear();
    }

    fn hear(&mut self) {
        self.said
            .extend(self.alerts.announcement(&self.trees, &Words, 0.0));
    }
}

#[test]
fn an_alert_is_announced_once_with_what_its_page_reads() {
    let mut h = Heard::new();
    h.render(1, "a", &text("Break over"));
    h.state(state(2, "B", "expanding", Some("a"), "alert"));
    h.state(state(3, "E", "expanding", Some("a"), "alert"));
    h.state(state(4, "B", "expanded", Some("a"), "alert"));
    h.render(5, "a", &text("Break over!"));
    assert_eq!(
        h.said,
        ["Break over"],
        "once, on every display, for as long as it shows"
    );
}

#[test]
fn an_alert_whose_page_has_not_drawn_yet_is_announced_when_it_does() {
    let mut h = Heard::new();
    h.state(state(1, "B", "expanding", Some("a"), "alert"));
    h.render(
        2,
        "a",
        r#""compactLeading":{"type":"Text","props":{"value":"12m"}}"#,
    );
    h.render(
        3,
        "a",
        r#""expanded":{"type":"Stack","props":{},"children":[]}"#,
    );
    assert!(h.said.is_empty(), "nothing to read yet");
    h.render(4, "a", &text("Done"));
    assert_eq!(h.said, ["Done"]);
}

#[test]
fn only_alerts_are_announced_each_when_it_shows() {
    let mut h = Heard::new();
    h.render(1, "a", &text("A"));
    h.render(2, "b", &text("B"));
    h.state(state(3, "B", "expanded", Some("a"), "user"));
    assert!(h.said.is_empty(), "the user opened it");
    h.state(collapsing(4));
    h.state(state(5, "B", "expanding", Some("b"), "alert"));
    // Hovered: the user's panel now, not announced again.
    h.state(state(6, "B", "expanded", Some("b"), "user"));
    h.state(collapsing(7));
    h.state(state(8, "B", "expanding", Some("b"), "alert"));
    h.state(state(9, "B", "expanding", Some("a"), "alert"));
    assert_eq!(h.said, ["B", "B", "A"]);
}
