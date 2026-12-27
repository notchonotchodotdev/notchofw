//! The page dots under the open panel (spec §9.2): `NotchoHostKit`'s `PageDots` and the SwiftUI
//! view that draws them, one per page, the visible page's opaque.

use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::host_text::HostText;
use notcho_hostkit::page_dots::PageDots;
use notcho_hostkit::paint::Op;
use notcho_protocol::event::HostEvent;
use notcho_protocol::frame::VisiblePlugins;

fn visible(page: Option<&str>, pages: &[&str]) -> VisiblePlugins {
    VisiblePlugins {
        compact: None,
        page: page.map(Into::into),
        pages: pages.iter().map(|p| (*p).into()).collect(),
    }
}

const PANEL: Rect = Rect {
    x: 100.0,
    y: 0.0,
    width: 300.0,
    height: 200.0,
};

#[test]
fn none_for_a_single_page_none_or_a_page_not_listed() {
    assert!(PageDots::new(&visible(Some("a"), &["a"])).is_none());
    assert!(PageDots::new(&visible(None, &[])).is_none());
    assert!(PageDots::new(&visible(Some("c"), &["a", "b"])).is_none());
    assert!(PageDots::new(&visible(None, &["a", "b"])).is_none());
}

#[test]
fn six_point_dots_six_apart_centred_five_above_the_panels_bottom() {
    let dots = PageDots::new(&visible(Some("b"), &["a", "b", "c"])).unwrap();
    // 3 dots and 2 gaps: 30 pt, centred on the panel's 250.
    assert_eq!(
        dots.rects(PANEL),
        [
            Rect::new(235.0, 189.0, 6.0, 6.0),
            Rect::new(247.0, 189.0, 6.0, 6.0),
            Rect::new(259.0, 189.0, 6.0, 6.0),
        ]
    );
}

#[test]
fn the_visible_pages_dot_is_opaque_the_others_faint() {
    let dots = PageDots::new(&visible(Some("b"), &["a", "b"])).unwrap();
    let alphas: Vec<f64> = dots
        .ops(PANEL)
        .iter()
        .map(|op| match op {
            Op::Fill {
                rect,
                radius,
                color,
            } => {
                assert_eq!(*radius, rect.width / 2.0, "round");
                color[3]
            }
            other => panic!("{other:?}"),
        })
        .collect();
    let primary = notcho_hostkit::palette::named("primary").unwrap()[3];
    assert_eq!(alphas, [primary * 0.35, primary]);
}

#[test]
fn a_clicked_dot_selects_its_page() {
    let dots = PageDots::new(&visible(Some("a"), &["a", "b"])).unwrap();
    let [_, b] = dots.rects(PANEL)[..] else {
        panic!()
    };
    assert_eq!(
        dots.at(PANEL, Point::new(b.x + 1.0, b.y + 1.0)),
        Some(HostEvent::SelectPage { plugin: "b".into() })
    );
    assert_eq!(
        dots.at(PANEL, Point::new(b.x + 7.0, b.y + 1.0)),
        None,
        "beside it"
    );
    assert_eq!(
        dots.at(PANEL, Point::new(b.x - 1.0, b.y + 1.0)),
        None,
        "before it"
    );
    assert_eq!(
        dots.at(PANEL, Point::new(b.x + 1.0, b.y - 1.0)),
        None,
        "above it"
    );
    assert_eq!(
        dots.at(PANEL, Point::new(b.x + 1.0, b.y + 6.0)),
        None,
        "below it"
    );
    assert_eq!(dots.at(PANEL, Point::new(250.0, 100.0)), None);
}

#[test]
fn each_dot_reads_as_its_page_of_all() {
    let dots = PageDots::new(&visible(Some("b"), &["a", "b", "c"])).unwrap();
    assert_eq!(
        dots.label(1, &HostText::new(&[])),
        "Page \u{2068}2\u{2069} of \u{2068}3\u{2069}"
    );
    assert_eq!(dots.current(), 1, "the visible page's");
    let last = PageDots::new(&visible(Some("c"), &["a", "b", "c"])).unwrap();
    assert_eq!(last.current(), 2);
}

/// Where each dot is drawn, its centre selects its page (NOT-525).
#[test]
fn each_dot_s_drawn_centre_selects_its_page() {
    let dots = PageDots::new(&visible(Some("a"), &["a", "b", "c"])).unwrap();
    for (op, page) in dots.ops(PANEL).iter().zip(["a", "b", "c"]) {
        let Op::Fill { rect, .. } = op else { panic!() };
        let centre = Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        assert_eq!(
            dots.at(PANEL, centre),
            Some(HostEvent::SelectPage {
                plugin: page.into()
            })
        );
    }
}

/// The accessible button over dot `i` sits on `rects(panel)[i]`, the box drawn and hit-tested,
/// and pressing it names that dot's page; past the last dot it names none (NOT-525).
#[test]
fn a_dots_button_names_the_page_its_box_selects() {
    let dots = PageDots::new(&visible(Some("a"), &["a", "b", "c"])).unwrap();
    for (i, rect) in dots.rects(PANEL).into_iter().enumerate() {
        let centre = Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        assert_eq!(dots.select(i), dots.at(PANEL, centre));
        assert!(dots.select(i).is_some());
    }
    assert_eq!(dots.select(3), None);
}
