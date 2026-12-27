//! A `List` scrolls its rows when they are taller than the space the panel gives it (spec §10.5),
//! as SwiftUI's `ScrollView` does on the Mac: by the wheel or touchpad over it.

mod common;

use common::{Fake, Words, arranged, tree};
use notcho_hostkit::arrange::Arranged;
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::interact::{control_at, controls};
use notcho_hostkit::paint::{Op, Painter};
use notcho_hostkit::palette;
use notcho_hostkit::render::{Identity, RenderNode};
use notcho_hostkit::scroll::{INDICATOR, Scrolls, reveal};

/// A list of `n` rows, 20 pt each, in the 300 × 100 box, and an inner list `inner` rows tall in
/// its first row when given.
fn list(n: usize) -> String {
    let rows: Vec<String> = (0..n)
        .map(|i| format!(r#"{{"type":"Text","key":"r{i}","props":{{"value":"Row"}}}}"#))
        .collect();
    format!(
        r#"{{"type":"List","props":{{}},"children":[{}]}}"#,
        rows.join(",")
    )
}

struct Shown {
    tree: RenderNode,
    plain: Arranged,
    scrolls: Scrolls,
}

impl Shown {
    fn new(json: &str) -> Self {
        let tree = tree(json);
        let plain = arranged(&tree);
        Self {
            tree,
            plain,
            scrolls: Scrolls::default(),
        }
    }

    /// Where the rows are now.
    fn rows(&mut self) -> Vec<f64> {
        let mut a = self.plain.clone();
        self.scrolls.apply(&self.tree, &mut a);
        a.children.iter().map(|c| c.frame.y).collect()
    }

    fn wheel(&mut self, at: Point, dy: f64) -> bool {
        let mut a = self.plain.clone();
        self.scrolls.apply(&self.tree, &mut a);
        self.scrolls.wheel(&self.tree, &a, at, dy)
    }
}

const ON: Point = Point::new(10.0, 50.0);

#[test]
fn rows_that_fit_dont_scroll() {
    let mut s = Shown::new(&list(3));
    assert!(!s.wheel(ON, 30.0));
    assert_eq!(s.rows(), [0.0, 20.0, 40.0]);
}

#[test]
fn the_wheel_over_a_list_moves_its_rows_held_within_what_overflows() {
    let mut s = Shown::new(&list(8));
    assert_eq!(s.plain.frame.height, 100.0, "the box holds 5 of 8 rows");
    assert!(s.wheel(ON, 30.0));
    assert_eq!(s.rows()[1..3], [-10.0, 10.0]);
    assert!(s.wheel(ON, 100.0));
    assert_eq!(s.rows()[3], 0.0, "stops at the last row");
    assert!(!s.wheel(ON, 5.0), "already at the end");
    assert!(s.wheel(ON, -500.0));
    assert_eq!(s.rows()[0], 0.0, "stops at the first row");
    assert!(!s.wheel(ON, -5.0));
}

#[test]
fn the_wheel_elsewhere_scrolls_nothing() {
    let mut s = Shown::new(&list(8));
    assert!(!s.wheel(Point::new(10.0, 150.0), 30.0), "under the list");
    assert!(!s.wheel(Point::new(310.0, 50.0), 30.0), "beside it");
    assert!(!s.wheel(Point::new(-1.0, 50.0), 30.0), "before it");
    assert!(!s.wheel(Point::new(10.0, -1.0), 30.0), "above it");
}

#[test]
fn rows_scrolled_out_of_sight_take_no_room() {
    let mut s = Shown::new(&list(8));
    s.wheel(ON, 50.0);
    let mut a = s.plain.clone();
    s.scrolls.apply(&s.tree, &mut a);
    assert_eq!(a.children[0].frame.height, 0.0, "row 0 is above the list");
    assert_eq!(a.children[0].frame.y, 0.0);
    assert_eq!(a.children[2].frame.y, -10.0, "row 2 shows in part");
    assert_eq!(a.children[2].frame.height, 20.0);
    assert_eq!(a.children[2].content.y, -10.0, "its content with it");
}

#[test]
fn a_list_that_shrinks_or_goes_keeps_no_more_scroll_than_it_has() {
    let mut s = Shown::new(&list(8));
    s.wheel(ON, 60.0);
    let mut shorter = Shown::new(&list(6));
    shorter.scrolls = s.scrolls;
    assert_eq!(shorter.rows()[2], 20.0, "6 rows overflow by 20");
    let mut fits = Shown::new(&list(2));
    fits.scrolls = shorter.scrolls;
    assert_eq!(fits.rows(), [0.0, 20.0]);
    let mut back = Shown::new(&list(8));
    back.scrolls = fits.scrolls;
    assert_eq!(
        back.rows()[..2],
        [0.0, 20.0],
        "its scroll went with its overflow"
    );
}

#[test]
fn the_innermost_overflowing_list_scrolls() {
    let inner = list(8).replace(r#""props":{}"#, r#""props":{"height":60}"#);
    let mut s = Shown::new(&format!(
        r#"{{"type":"List","props":{{}},"children":[{inner},{}]}}"#,
        r#"{"type":"Text","props":{"value":"After"}}"#
    ));
    assert!(s.wheel(Point::new(10.0, 30.0), 40.0));
    let mut a = s.plain.clone();
    s.scrolls.apply(&s.tree, &mut a);
    assert_eq!(
        a.children[0].children[2].frame.y, 0.0,
        "the inner list moved"
    );
    assert_eq!(a.children[1].frame.y, 60.0, "the outer one fits");
}

#[test]
fn what_a_row_holds_moves_and_folds_away_with_it_and_the_list_clips_it() {
    let row = r#"{"type":"Stack","props":{},"children":[{"type":"Text","props":{"value":"Row"}}]}"#;
    let mut s = Shown::new(&format!(
        r#"{{"type":"List","props":{{}},"children":[{}]}}"#,
        [row; 8].join(",")
    ));
    s.wheel(ON, 30.0);
    let mut a = s.plain.clone();
    s.scrolls.apply(&s.tree, &mut a);
    assert_eq!(a.children[0].children[0].frame.height, 0.0, "out of sight");
    assert_eq!(
        a.children[1].children[0].frame.y, -10.0,
        "moved with its row"
    );
    let painting = Painter {
        measure: &Fake,
        formatter: &Words,
        now: 0.0,
        elapsed: 0.0,
        reduce_motion: false,
        right_to_left: false,
    }
    .paint(&s.tree, &a);
    assert!(
        matches!(&painting.ops[0], Op::Begin(layer) if layer.clip == Some((a.frame, 0.0))),
        "a row reaches above it"
    );
}

#[test]
fn a_list_that_just_fits_leaves_the_wheel_to_the_list_around_it() {
    let inner = list(3).replace(r#""props":{}"#, r#""props":{"height":60}"#);
    let row = r#"{"type":"Text","props":{"value":"Row"}}"#;
    let mut s = Shown::new(&format!(
        r#"{{"type":"List","props":{{}},"children":[{inner},{}]}}"#,
        [row; 4].join(",")
    ));
    assert!(
        s.wheel(Point::new(10.0, 30.0), 20.0),
        "the outer list scrolls"
    );
    assert_eq!(s.rows()[1], 40.0);
}

#[test]
fn only_a_list_scrolls_or_folds_rows_away() {
    let row = r#"{"type":"Text","props":{"value":"Row"}}"#;
    let mut s = Shown::new(&format!(
        r#"{{"type":"Stack","props":{{"height":40}},"children":[{}]}}"#,
        [row; 8].join(",")
    ));
    assert!(!s.wheel(ON, 30.0), "a stack doesn't scroll");
    let mut a = s.plain.clone();
    s.scrolls.apply(&s.tree, &mut a);
    assert_eq!(a, s.plain, "nor folds what overflows it");
}

/// Settings scrolls the control the keyboard reaches into sight (Windows): by nothing while it
/// shows, up to its top above the view, down to its bottom below it, and to its top when it is
/// taller than the view.
#[test]
fn reveal_scrolls_a_control_into_sight() {
    assert_eq!(reveal(10.0, 30.0, 100.0), 0.0, "in sight");
    assert_eq!(reveal(0.0, 100.0, 100.0), 0.0, "filling it");
    assert_eq!(reveal(-20.0, 5.0, 100.0), -20.0, "above");
    assert_eq!(reveal(90.0, 120.0, 100.0), 20.0, "below");
    assert_eq!(reveal(-50.0, 150.0, 100.0), -50.0, "taller, its top");
    assert_eq!(reveal(50.0, 250.0, 100.0), 50.0, "taller, below: its top");
}

fn row(i: usize) -> Identity {
    Identity::Key(format!("r{i}"))
}

impl Shown {
    fn scroll_into_view(&mut self, path: &[Identity]) -> bool {
        let mut a = self.plain.clone();
        self.scrolls.apply(&self.tree, &mut a);
        self.scrolls.scroll_into_view(path)
    }

    fn indicators(&mut self, right_to_left: bool) -> Vec<Op> {
        let mut a = self.plain.clone();
        self.scrolls.apply(&self.tree, &mut a);
        self.scrolls.indicators(right_to_left)
    }
}

#[test]
fn scroll_into_view_shows_a_row_out_of_sight() {
    let mut s = Shown::new(&list(8));
    assert!(!s.scroll_into_view(&[row(2)]), "in sight");
    assert!(s.scroll_into_view(&[row(6)]));
    assert_eq!(s.rows()[6], 80.0, "its bottom at the list's");
    assert!(!s.scroll_into_view(&[row(6)]), "already shown");
    assert!(s.scroll_into_view(&[row(0)]));
    assert_eq!(s.rows()[0], 0.0, "its top at the list's");
}

#[test]
fn scroll_into_view_shows_the_row_holding_a_node_in_every_list_around_it() {
    let inner = list(8).replace(r#""props":{}"#, r#""key":"in","props":{"height":60}"#);
    let rows: Vec<String> = (0..6)
        .map(|i| format!(r#"{{"type":"Text","key":"o{i}","props":{{"value":"Row"}}}}"#))
        .collect();
    let mut s = Shown::new(&format!(
        r#"{{"type":"List","props":{{}},"children":[{},{inner}]}}"#,
        rows.join(",")
    ));
    let held = [Identity::Key("in".into()), row(7)];
    assert!(s.scroll_into_view(&held));
    let mut a = s.plain.clone();
    s.scrolls.apply(&s.tree, &mut a);
    assert_eq!(a.children[6].frame.y, 40.0, "the inner list shows");
    assert_eq!(
        a.children[6].children[7].frame.max_y(),
        a.children[6].frame.max_y(),
        "its last row at its bottom"
    );
    assert!(s.scroll_into_view(&[Identity::Key("in".into()), row(3)]));
    let mut a = s.plain.clone();
    s.scrolls.apply(&s.tree, &mut a);
    assert_eq!(
        a.children[6].children[3].frame.y, a.children[6].frame.y,
        "back up to an inner row: its top at the inner list's"
    );
    assert!(
        !s.scroll_into_view(&[Identity::Key("in".into()), row(5)]),
        "an inner row in sight"
    );
}

#[test]
fn scroll_into_view_moves_nothing_outside_a_list_that_overflows() {
    let mut s = Shown::new(&list(3));
    assert!(!s.scroll_into_view(&[row(2)]), "it fits");
    let mut s = Shown::new(&list(8));
    assert!(!s.scroll_into_view(&[]), "the list itself");
    assert!(!s.scroll_into_view(&[row(99)]), "not its row");
}

#[test]
fn an_overflowing_list_shows_where_it_is_scrolled_at_its_trailing_edge() {
    assert!(Shown::new(&list(3)).indicators(false).is_empty(), "it fits");
    let mut s = Shown::new(&list(8));
    let [r, g, b, a] = palette::named("tertiary").unwrap();
    let bar = |x: f64, y: f64| Op::Fill {
        rect: Rect::new(x, y, INDICATOR, 62.5),
        radius: INDICATOR / 2.0,
        color: [r, g, b, a],
    };
    assert_eq!(
        s.indicators(false),
        [bar(300.0 - 2.0 * INDICATOR, 0.0)],
        "as long as the share in sight, at the top"
    );
    s.wheel(ON, 60.0);
    assert_eq!(
        s.indicators(false),
        [bar(300.0 - 2.0 * INDICATOR, 37.5)],
        "at the end"
    );
    assert_eq!(
        s.indicators(true),
        [bar(INDICATOR, 37.5)],
        "right to left, at the left"
    );
}

/// A list of `n` Buttons, each its own control.
fn buttons(n: usize) -> String {
    let rows: Vec<String> = (0..n)
        .map(|i| format!(r#"{{"type":"Button","key":"b{i}","props":{{"label":"Row"}}}}"#))
        .collect();
    format!(
        r#"{{"type":"List","props":{{}},"children":[{}]}}"#,
        rows.join(",")
    )
}

#[test]
fn a_row_partly_out_of_sight_takes_the_pointer_only_where_it_shows() {
    let mut s = Shown::new(&buttons(8));
    s.wheel(ON, 1000.0);
    let mut a = s.plain.clone();
    s.scrolls.apply(&s.tree, &mut a);
    let partly = a
        .children
        .iter()
        .position(|c| c.frame.height > 0.0 && c.frame.y < a.frame.y)
        .expect("a row cut by the list's top");
    let row = a.children[partly].frame;
    let (cut, shown) = (
        Point::new(row.x + 1.0, row.y + 0.5),
        Point::new(row.x + 1.0, row.max_y() - 0.5),
    );
    assert_eq!(control_at(&s.tree, &a, cut), None, "its clipped part");
    assert_eq!(
        control_at(&s.tree, &a, shown),
        Some(vec![s.tree.children[partly].id.clone()])
    );

    let placed = controls(&s.tree, &a);
    assert_eq!(placed.len(), 8, "every control, in tree order");
    let (path, node, rect, visible) = &placed[partly];
    assert_eq!(path, &vec![s.tree.children[partly].id.clone()]);
    assert_eq!(node.id, s.tree.children[partly].id);
    assert_eq!(*rect, a.children[partly].content);
    assert_eq!(
        *visible,
        Some(Rect::new(
            rect.x,
            a.frame.y,
            rect.width,
            rect.max_y() - a.frame.y
        )),
        "cut to the list"
    );
    assert_eq!(placed[0].3, None, "wholly out of sight");
    let last = placed.last().unwrap();
    assert_eq!(last.3, Some(last.2), "wholly in sight");
}
