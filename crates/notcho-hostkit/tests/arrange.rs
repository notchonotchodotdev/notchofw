//! Where each node of a tree goes (spec §10.5, §10.6): the Mac's `NodeView` and `FlexLayout`
//! steps, measured with a fake whose text is half its font size wide a character.

use notcho_hostkit::arrange::{Arranged, Arranger, Font, Measure, Size, SlotBoxes, metrics};
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::geometry::Rect;
use notcho_hostkit::layout::{Cross, Placement};
use notcho_hostkit::look::look;
use notcho_hostkit::render::RenderNode;
use notcho_protocol::component::{RelativeUnit, TextFormat, TextStyle, TextWeight};
use notcho_protocol::frame::StateFrame;
use notcho_protocol::geometry::DisplayInfo;
use notcho_protocol::tree::{Mode, Slot, validate};
use serde_json::Value;

/// Each character is half the font size wide; a line is the font's line height tall. Wrapped at
/// a width, a text breaks between words, never narrower than its longest word.
struct Fake;

impl Measure for Fake {
    fn text(&self, text: &str, font: &Font, width: Option<f64>, lines: Option<u32>) -> Size {
        let char = font.size / 2.0;
        let whole = text.chars().count() as f64 * char;
        let longest = text
            .split(' ')
            .map(|w| w.chars().count())
            .max()
            .unwrap_or(0) as f64
            * char;
        let wide = width.map_or(whole, |w| whole.min(w.max(longest)));
        let count = if wide > 0.0 {
            (whole / wide).ceil()
        } else {
            1.0
        };
        let count = count.max(1.0).min(f64::from(lines.unwrap_or(u32::MAX)));
        Size::new(wide, count * font.size * font.line_height)
    }

    fn image(&self, src: &str) -> Option<Size> {
        (src == "assets/photo.png").then_some(Size::new(40.0, 30.0))
    }
}

struct Formatter;

impl TextFormatter for Formatter {
    fn format(&self, _: &TextFormat) -> String {
        "1,234".into()
    }

    fn time(&self, _: f64) -> String {
        "12:00".into()
    }

    fn relative(&self, _: i64, _: RelativeUnit) -> String {
        "in 1 hour".into()
    }
}

fn tree(json: &str) -> RenderNode {
    tree_in(Slot::Expanded, json)
}

fn tree_in(slot: Slot, json: &str) -> RenderNode {
    RenderNode::new(
        &validate(slot, json, Mode::Production)
            .unwrap()
            .root
            .unwrap(),
    )
}

const TOP_START: Placement = Placement::new(Cross::Start, Cross::Start);

/// `json` arranged at the top start of a `width` × `height` box at the origin.
fn arranged(json: &str, width: f64, height: f64) -> Arranged {
    let root = tree(json);
    Arranger::new(&Fake, &Formatter, 0.0).arrange(
        &root,
        Rect::new(0.0, 0.0, width, height),
        TOP_START,
        false,
    )
}

fn r(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(x, y, width, height)
}

/// A spacer-free box of a fixed size, as a child.
fn block(width: u32, height: u32) -> String {
    format!(r#"{{"type":"Stack","props":{{"width":{width},"height":{height}}}}}"#)
}

fn frames(a: &Arranged) -> Vec<Rect> {
    a.children.iter().map(|c| c.frame).collect()
}

#[test]
fn a_column_stacks_its_children_at_the_start_as_large_as_they_are() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","props":{{"spacing":4}},"children":[{},{}]}}"#,
            block(10, 5),
            block(20, 6)
        ),
        200.0,
        100.0,
    );
    assert_eq!(a.frame, r(0.0, 0.0, 20.0, 15.0));
    assert_eq!(frames(&a), [r(0.0, 0.0, 10.0, 5.0), r(0.0, 9.0, 20.0, 6.0)]);
}

#[test]
fn a_row_centres_its_children_across() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","props":{{"direction":"row","spacing":2,"align":"center"}},"children":[{},{}]}}"#,
            block(10, 4),
            block(10, 8)
        ),
        200.0,
        100.0,
    );
    assert_eq!(a.frame, r(0.0, 0.0, 22.0, 8.0));
    assert_eq!(
        frames(&a),
        [r(0.0, 2.0, 10.0, 4.0), r(12.0, 0.0, 10.0, 8.0)]
    );
}

#[test]
fn between_spreads_the_children_over_the_whole_offer() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","props":{{"direction":"row","justify":"between"}},"children":[{},{}]}}"#,
            block(10, 4),
            block(10, 4)
        ),
        100.0,
        50.0,
    );
    assert_eq!(a.frame.width, 100.0);
    assert_eq!(frames(&a)[1].x, 90.0);
}

#[test]
fn growing_children_share_the_free_space_and_fill_it() {
    let a = arranged(
        r#"{"type":"Stack","props":{"direction":"row"},"children":[
            {"type":"Stack","props":{"grow":1,"height":4}},
            {"type":"Stack","props":{"grow":3,"height":4}}]}"#,
        100.0,
        50.0,
    );
    assert_eq!(
        frames(&a),
        [r(0.0, 0.0, 25.0, 4.0), r(25.0, 0.0, 75.0, 4.0)]
    );
}

#[test]
fn a_spacer_pushes_the_next_child_to_the_end() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","props":{{"direction":"row"}},"children":[{},{{"type":"Spacer","props":{{"minLength":6}}}},{}]}}"#,
            block(10, 4),
            block(10, 4)
        ),
        100.0,
        50.0,
    );
    assert_eq!(frames(&a)[1], r(10.0, 0.0, 80.0, 0.0));
    assert_eq!(frames(&a)[2].x, 90.0);
}

#[test]
fn a_spacer_keeps_its_minimum_length_and_runs_along_a_column() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","children":[{},{{"type":"Spacer","props":{{"minLength":30}}}}]}}"#,
            block(200, 4)
        ),
        100.0,
        20.0,
    );
    assert_eq!(frames(&a)[1].height, 30.0, "never shorter than its minimum");
    assert_eq!(frames(&a)[1].width, 0.0);
}

#[test]
fn padding_surrounds_a_fixed_width_and_height() {
    let a = arranged(
        r#"{"type":"Stack","props":{"padding":5,"width":30,"height":10,"align":"stretch"},"children":[{"type":"Divider","props":{}}]}"#,
        200.0,
        100.0,
    );
    assert_eq!(a.frame, r(0.0, 0.0, 40.0, 20.0));
    assert_eq!(
        frames(&a),
        [r(5.0, 5.0, 30.0, 1.0)],
        "offered its width, inside the padding"
    );
}

#[test]
fn width_bounds_hold_a_box_without_a_width() {
    let text = |bounds: &str| {
        arranged(
            &format!(r#"{{"type":"Text","props":{{"value":"aaaa aaaa",{bounds}}}}}"#),
            200.0,
            100.0,
        )
        .frame
        .width
    };
    // 9 characters at 7.5 pt.
    assert_eq!(text(r#""minWidth":100"#), 100.0);
    assert_eq!(text(r#""maxWidth":40"#), 40.0, "wrapped at the bound");
}

#[test]
fn an_overlay_places_its_children_by_its_align() {
    let a = arranged(
        &format!(
            r#"{{"type":"Overlay","props":{{"align":"bottomEnd","width":40,"height":20}},"children":[{}]}}"#,
            block(10, 4)
        ),
        200.0,
        100.0,
    );
    assert_eq!(frames(&a), [r(30.0, 16.0, 10.0, 4.0)]);
}

#[test]
fn padding_insets_the_box_children_are_placed_in() {
    let a = arranged(
        &format!(
            r#"{{"type":"Overlay","props":{{"align":"bottomEnd","width":40,"height":20,"padding":5}},"children":[{}]}}"#,
            block(10, 4)
        ),
        200.0,
        100.0,
    );
    assert_eq!(frames(&a), [r(35.0, 21.0, 10.0, 4.0)]);
}

#[test]
fn a_column_places_its_children_across_by_its_align() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","props":{{"align":"end","padding":3}},"children":[{},{}]}}"#,
            block(10, 4),
            block(20, 4)
        ),
        200.0,
        100.0,
    );
    assert_eq!(
        frames(&a),
        [r(13.0, 3.0, 10.0, 4.0), r(3.0, 7.0, 20.0, 4.0)]
    );
}

#[test]
fn an_empty_overlay_takes_no_room() {
    assert_eq!(
        arranged(r#"{"type":"Overlay","props":{}}"#, 200.0, 100.0).frame,
        r(0.0, 0.0, 0.0, 0.0)
    );
}

#[test]
fn stretch_fills_children_without_their_own_width_across() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","props":{{"align":"stretch"}},"children":[{},{{"type":"Divider","props":{{}}}}]}}"#,
            block(50, 4)
        ),
        200.0,
        100.0,
    );
    assert_eq!(frames(&a)[1], r(0.0, 4.0, 200.0, 1.0), "takes the offer");
}

#[test]
fn a_divider_runs_across_its_stack() {
    let a = arranged(
        &format!(
            r#"{{"type":"Stack","props":{{"direction":"row","align":"stretch"}},"children":[{},{{"type":"Divider","props":{{}}}}]}}"#,
            block(10, 8)
        ),
        200.0,
        100.0,
    );
    assert_eq!(frames(&a)[1], r(10.0, 0.0, 1.0, 100.0));
}

#[test]
fn right_to_left_mirrors_what_the_root_holds_inside_it() {
    let root = tree(&format!(
        r#"{{"type":"Stack","props":{{"direction":"row","padding":2}},"children":[{},{{"type":"Stack","props":{{"direction":"row"}},"children":[{}]}}]}}"#,
        block(10, 4),
        block(20, 4)
    ));
    let a = Arranger::new(&Fake, &Formatter, 0.0).arrange(
        &root,
        r(100.0, 0.0, 200.0, 50.0),
        TOP_START,
        true,
    );
    assert_eq!(
        a.frame,
        r(100.0, 0.0, 34.0, 8.0),
        "the root stays where it was placed"
    );
    assert_eq!(a.content, r(102.0, 2.0, 30.0, 4.0));
    assert_eq!(
        frames(&a),
        [r(122.0, 2.0, 10.0, 4.0), r(102.0, 2.0, 20.0, 4.0)]
    );
    assert_eq!(
        frames(&a.children[1]),
        [r(102.0, 2.0, 20.0, 4.0)],
        "deeper too"
    );
}

#[test]
fn text_wraps_where_its_box_is_narrower_and_stops_at_its_lines() {
    let text = |props: &str, width: f64| {
        arranged(
            &format!(r#"{{"type":"Text","props":{{"value":"aaaa bbbb cccc",{props}}}}}"#),
            width,
            100.0,
        )
        .frame
    };
    // 14 characters of 15 pt body text: 105 pt wide, 19.5 pt a line.
    assert_eq!(text(r#""style":"body""#, 200.0), r(0.0, 0.0, 105.0, 19.5));
    assert_eq!(text(r#""style":"body""#, 40.0), r(0.0, 0.0, 40.0, 58.5));
    assert_eq!(text(r#""lines":2"#, 40.0), r(0.0, 0.0, 40.0, 39.0));
}

#[test]
fn a_marquee_is_one_line_no_wider_than_offered() {
    let a = arranged(
        r#"{"type":"Text","props":{"value":"aaaa bbbb cccc","marquee":true}}"#,
        40.0,
        100.0,
    );
    assert_eq!(a.frame, r(0.0, 0.0, 40.0, 19.5));
    let fits = arranged(
        r#"{"type":"Text","props":{"value":"ab","marquee":true}}"#,
        40.0,
        100.0,
    );
    assert_eq!(fits.frame.width, 15.0);
}

#[test]
fn text_styles_take_the_simulators_sizes_and_the_nodes_weight() {
    let font = Font::text(TextStyle::Headline, TextWeight::Bold, true);
    assert_eq!(
        (font.size, font.line_height, font.weight, font.tabular),
        (15.0, 1.3, TextWeight::Bold, true)
    );
    let sizes = [
        (TextStyle::LargeTitle, 26.0, 1.2),
        (TextStyle::Title, 22.0, 1.2),
        (TextStyle::Body, 15.0, 1.3),
        (TextStyle::Callout, 14.0, 1.3),
        (TextStyle::Subheadline, 13.0, 1.3),
        (TextStyle::Footnote, 12.0, 1.3),
        (TextStyle::Caption, 11.0, 1.3),
    ];
    for (style, size, line) in sizes {
        let font = Font::text(style, TextWeight::Regular, false);
        assert_eq!((font.size, font.line_height), (size, line), "{style:?}");
    }
}

#[test]
fn formatted_and_date_text_measure_what_they_show() {
    let root = tree(r#"{"type":"Text","props":{"format":{"number":{"value":1234}}}}"#);
    let arranger = Arranger::new(&Fake, &Formatter, 0.0);
    assert_eq!(arranger.text(&root), Some("1,234".into()));
    let a = arranged(
        r#"{"type":"Text","props":{"format":{"number":{"value":1234}}}}"#,
        200.0,
        50.0,
    );
    assert_eq!(a.frame.width, 37.5);
    let clock = arranged(
        r#"{"type":"DateText","props":{"style":"clock"}}"#,
        200.0,
        50.0,
    );
    assert_eq!(clock.frame.width, 37.5, "12:00");
    assert_eq!(
        arranger.text(&tree(r#"{"type":"Divider","props":{}}"#)),
        None
    );
}

#[test]
fn controls_without_a_width_take_what_they_are_offered() {
    for (component, height) in [
        ("Slider", metrics::SLIDER_HEIGHT),
        ("TextField", metrics::FIELD_HEIGHT),
        ("ProgressBar", metrics::BAR_HEIGHT),
    ] {
        let props = match component {
            "Slider" => r#"{"value":1,"min":0,"max":2}"#,
            "TextField" => r#"{"value":""}"#,
            _ => "{}",
        };
        let json = format!(r#"{{"type":"{component}","props":{props}}}"#);
        assert_eq!(
            arranged(&json, 150.0, 50.0).frame,
            r(0.0, 0.0, 150.0, height),
            "{component}"
        );
        let row =
            format!(r#"{{"type":"Stack","props":{{"direction":"row"}},"children":[{json}]}}"#);
        let root = tree(&row);
        let ideal = Arranger::new(&Fake, &Formatter, 0.0).arrange(
            &root.children[0],
            r(0.0, 0.0, 150.0, 50.0),
            TOP_START,
            false,
        );
        assert_eq!(ideal.frame.width, 150.0);
    }
}

#[test]
fn a_column_offered_no_height_gives_controls_their_ideal_width_in_a_list() {
    let a = arranged(
        r#"{"type":"List","props":{},"children":[{"type":"Text","props":{"value":"ab"}},{"type":"Divider","props":{}}]}"#,
        150.0,
        10.0,
    );
    assert_eq!(
        a.frame,
        r(0.0, 0.0, 150.0, 10.0),
        "fills its width, no taller than offered"
    );
    assert_eq!(frames(&a)[1], r(0.0, 19.5, 150.0, 1.0));
}

#[test]
fn buttons_and_menus_are_their_label_and_icon_inset() {
    let size = |json: &str| arranged(json, 300.0, 100.0).frame;
    // "Go": 2 × 6.5 pt wide, 13 × 1.3 pt tall.
    let line = 13.0 * 1.3;
    assert_eq!(
        size(r#"{"type":"Button","props":{"label":"Go"}}"#),
        r(0.0, 0.0, 33.0, line + 8.0)
    );
    assert_eq!(
        size(r#"{"type":"Button","props":{"label":"Go","icon":"play"}}"#),
        r(0.0, 0.0, 51.0, line + 8.0)
    );
    assert_eq!(
        size(r#"{"type":"Button","props":{"icon":"play"}}"#),
        r(0.0, 0.0, 34.0, 22.0)
    );
    assert_eq!(
        size(r#"{"type":"Button","props":{"label":"Go","variant":"plain"}}"#),
        r(0.0, 0.0, 13.0, line)
    );
    assert_eq!(
        size(
            r#"{"type":"Menu","props":{"label":"Go"},"children":[{"type":"MenuItem","props":{"label":"A"}}]}"#
        ),
        r(0.0, 0.0, 33.0, line + 8.0)
    );
}

#[test]
fn a_menus_items_take_no_room_in_the_tree() {
    let a = arranged(
        r#"{"type":"Menu","props":{"label":"Go"},"children":[{"type":"MenuItem","props":{"label":"A"}}]}"#,
        300.0,
        100.0,
    );
    assert_eq!(a.children, [Arranged::default()]);
}

#[test]
fn a_toggle_is_its_label_and_its_switch() {
    let a = arranged(
        r#"{"type":"Toggle","props":{"value":true,"label":"Wifi"}}"#,
        300.0,
        100.0,
    );
    assert_eq!(a.frame, r(0.0, 0.0, 26.0 + 8.0 + 36.0, 20.0));
}

#[test]
fn icons_and_rings_are_their_size() {
    assert_eq!(
        arranged(
            r#"{"type":"Icon","props":{"name":"play","size":12}}"#,
            100.0,
            100.0
        )
        .frame,
        r(0.0, 0.0, 12.0, 12.0)
    );
    assert_eq!(
        arranged(
            r#"{"type":"ProgressRing","props":{"size":30}}"#,
            100.0,
            100.0
        )
        .frame,
        r(0.0, 0.0, 30.0, 30.0)
    );
}

#[test]
fn an_image_takes_its_pixels_size_or_its_box() {
    let size = |json: &str| arranged(json, 100.0, 80.0).frame;
    assert_eq!(
        size(r#"{"type":"Image","props":{"src":"assets/photo.png"}}"#),
        r(0.0, 0.0, 40.0, 30.0)
    );
    assert_eq!(
        size(r#"{"type":"Image","props":{"src":"assets/none.png"}}"#),
        r(0.0, 0.0, 0.0, 0.0),
        "nothing yet"
    );
    assert_eq!(
        size(r#"{"type":"Image","props":{"src":"assets/none.png","width":20}}"#),
        r(0.0, 0.0, 20.0, 80.0),
        "a sized placeholder takes the offer"
    );
    assert_eq!(
        size(r#"{"type":"Image","props":{"src":"assets/photo.png","height":20}}"#),
        r(0.0, 0.0, 100.0, 20.0)
    );
}

#[test]
fn a_sparkline_is_64_by_20_unless_sized() {
    let size = |props: &str| {
        arranged(
            &format!(r#"{{"type":"Sparkline","props":{{"values":[1]{props}}}}}"#),
            100.0,
            80.0,
        )
        .frame
    };
    assert_eq!(size(""), r(0.0, 0.0, 64.0, 20.0));
    assert_eq!(size(r#","width":30"#), r(0.0, 0.0, 30.0, 20.0));
    assert_eq!(size(r#","height":30"#), r(0.0, 0.0, 64.0, 30.0));
    let row = tree(
        r#"{"type":"Stack","props":{"direction":"row","align":"center"},"children":[{"type":"Sparkline","props":{"values":[1],"height":5}}]}"#,
    );
    let a = Arranger::new(&Fake, &Formatter, 0.0).arrange(
        &row,
        r(0.0, 0.0, 300.0, 50.0),
        TOP_START,
        false,
    );
    assert_eq!(frames(&a)[0].width, 64.0);
}

#[test]
fn a_pressable_lays_out_its_children_as_a_default_stack() {
    let a = arranged(
        &format!(
            r#"{{"type":"Pressable","props":{{}},"handlers":{{"onPress":"h1"}},"children":[{},{}]}}"#,
            block(10, 4),
            block(10, 4)
        ),
        100.0,
        100.0,
    );
    assert_eq!(frames(&a), [r(0.0, 0.0, 10.0, 4.0), r(0.0, 4.0, 10.0, 4.0)]);
}

#[test]
fn a_growing_child_fills_the_height_of_a_column() {
    let a = arranged(
        r#"{"type":"Stack","props":{"height":60},"children":[{"type":"Stack","props":{"grow":1,"width":4}}]}"#,
        100.0,
        100.0,
    );
    assert_eq!(frames(&a), [r(0.0, 0.0, 4.0, 60.0)]);
}

/// The compact slots beside the notch and the expanded slot inset in the shape, display-local.
#[test]
fn slot_boxes_follow_the_shape() {
    let frame: StateFrame = serde_json::from_str(
        r#"{"seq":1,"state":{"type":"expanded","value":{"openedBy":"user","focused":false}},"display":"A","frame":{"x":500,"y":0,"width":400,"height":200},
            "animation":{"type":"none"},"appearance":{}}"#,
    )
    .unwrap();
    let display: DisplayInfo = serde_json::from_str(
        r#"{"id":"A","bounds":{"x":0,"y":0,"width":1400,"height":900},"menuBarHeight":24,"notch":null,"scale":2,"isBuiltin":false}"#,
    )
    .unwrap();
    let boxes = SlotBoxes::new(&look(&frame, &display).unwrap());
    assert_eq!(boxes.expanded, r(524.0, 16.0, 352.0, 168.0));
    assert_eq!(boxes.compact_leading, r(512.0, 0.0, 88.0, 32.0));
    assert_eq!(boxes.compact_trailing, r(800.0, 0.0, 88.0, 32.0));
    assert_eq!(
        SlotBoxes::COMPACT_LEADING,
        Placement::new(Cross::Start, Cross::Center)
    );
    assert_eq!(
        SlotBoxes::COMPACT_TRAILING,
        Placement::new(Cross::End, Cross::Center)
    );
    assert_eq!(SlotBoxes::expanded_placement(false), TOP_START);
    assert_eq!(
        SlotBoxes::expanded_placement(true),
        Placement::new(Cross::End, Cross::Start)
    );
}

#[test]
fn a_shape_smaller_than_the_insets_leaves_an_empty_expanded_box() {
    let frame: StateFrame = serde_json::from_str(
        r#"{"seq":1,"state":{"type":"idle"},"display":"A","frame":{"x":0,"y":0,"width":40,"height":20},
            "animation":{"type":"none"},"appearance":{}}"#,
    )
    .unwrap();
    let display: DisplayInfo = serde_json::from_str(
        r#"{"id":"A","bounds":{"x":0,"y":0,"width":1400,"height":900},"menuBarHeight":24,"notch":null,"scale":2,"isBuiltin":false}"#,
    )
    .unwrap();
    let boxes = SlotBoxes::new(&look(&frame, &display).unwrap());
    assert_eq!((boxes.expanded.width, boxes.expanded.height), (0.0, 0.0));
}

/// Each corpus root fills an offer wider than it needs exactly when the corpus says so
/// (docs/parity.md), as the Mac's `corpusRootFillsAsExpected` checks `NodeView`.
#[test]
fn each_corpus_root_fills_as_the_corpus_expects() {
    let corpus: Vec<Value> = serde_json::from_str(include_str!(
        "../../notcho-protocol/tests/fixtures/render-corpus.json"
    ))
    .unwrap();
    for case in corpus {
        let name = case["name"].as_str().unwrap();
        let slot = *Slot::ALL
            .iter()
            .find(|s| s.name() == case["slot"].as_str().unwrap())
            .unwrap();
        let root = tree_in(slot, &case["tree"].to_string());
        let a = Arranger::new(&Fake, &Formatter, 0.0).arrange(
            &root,
            r(0.0, 0.0, 1000.0, 120.0),
            TOP_START,
            false,
        );
        let fills = (a.frame.width == 1000.0).then_some("width");
        assert_eq!(
            fills,
            case["expect"]["fills"].as_str(),
            "{name}: {:?}",
            a.frame
        );
    }
}
