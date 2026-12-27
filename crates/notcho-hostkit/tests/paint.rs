//! What the Windows and Linux renderers draw for each component (spec §10.5): the steps `paint`
//! decides, over trees arranged with the fake measure of `arrange`'s tests.

use notcho_hostkit::arrange::{Arranger, Font, Measure, Size};
use notcho_hostkit::date_text::TextFormatter;
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::layout::{Cross, Placement};
use notcho_hostkit::paint::{Layer, Op, Painter, Painting, Scroll};
use notcho_hostkit::render::RenderNode;
use notcho_protocol::component::{ImageFit, RelativeUnit, TextFormat, TextStyle, TextWeight};
use notcho_protocol::tree::{Mode, Slot, validate};

struct Fake;

impl Measure for Fake {
    fn text(&self, text: &str, font: &Font, _: Option<f64>, _: Option<u32>) -> Size {
        Size::new(text.chars().count() as f64 * font.size / 2.0, font.size)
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
        "soon".into()
    }
}

#[derive(Clone, Copy, Default)]
struct Options {
    elapsed: f64,
    reduce_motion: bool,
    right_to_left: bool,
}

fn painted_with(json: &str, width: f64, height: f64, o: Options) -> Painting {
    let root = RenderNode::new(
        &validate(Slot::Expanded, json, Mode::Production)
            .unwrap()
            .root
            .unwrap(),
    );
    let arranged = Arranger::new(&Fake, &Formatter, 0.0).arrange(
        &root,
        Rect::new(0.0, 0.0, width, height),
        Placement::new(Cross::Start, Cross::Start),
        o.right_to_left,
    );
    Painter {
        measure: &Fake,
        formatter: &Formatter,
        now: 0.0,
        elapsed: o.elapsed,
        reduce_motion: o.reduce_motion,
        right_to_left: o.right_to_left,
    }
    .paint(&root, &arranged)
}

fn painted(json: &str) -> Painting {
    painted_with(json, 200.0, 100.0, Options::default())
}

fn ops(json: &str) -> Vec<Op> {
    painted(json).ops
}

fn r(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(x, y, width, height)
}

const PRIMARY: [f64; 4] = [1.0, 1.0, 1.0, 0.92];
const ACCENT: [f64; 4] = [10.0 / 255.0, 132.0 / 255.0, 1.0, 1.0];
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];
const FAINT: [f64; 4] = [1.0, 1.0, 1.0, 0.12];
const TRACK: [f64; 4] = [1.0, 1.0, 1.0, 0.2];

fn texts(ops: &[Op]) -> Vec<String> {
    ops.iter()
        .filter_map(|op| match op {
            Op::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_plain_stack_draws_nothing_and_holds_still() {
    assert_eq!(
        painted(r#"{"type":"Stack","props":{}}"#),
        Painting::default()
    );
}

#[test]
fn a_box_fills_its_padding_box_and_draws_its_border_inside() {
    let ops = ops(
        r#"{"type":"Stack","props":{"width":40,"height":20,"padding":2,"background":"white","borderWidth":2,"borderColor":"red"}}"#,
    );
    assert_eq!(
        ops,
        [
            Op::Fill {
                rect: r(0.0, 0.0, 44.0, 24.0),
                radius: 0.0,
                color: WHITE
            },
            Op::Stroke {
                rect: r(1.0, 1.0, 42.0, 22.0),
                radius: 0.0,
                width: 2.0,
                color: [1.0, 69.0 / 255.0, 58.0 / 255.0, 1.0]
            },
        ]
    );
}

#[test]
fn a_rounded_border_follows_the_corners_inside() {
    let ops =
        ops(r#"{"type":"Stack","props":{"width":40,"height":30,"radius":10,"borderWidth":2}}"#);
    assert!(
        matches!(&ops[1], Op::Stroke { rect, radius, .. } if *rect == r(1.0, 1.0, 38.0, 28.0) && *radius == 9.0)
    );
}

#[test]
fn a_rounded_box_clips_what_it_holds_to_its_corners_a_large_radius_a_capsule() {
    let ops = ops(
        r#"{"type":"Stack","props":{"width":40,"height":20,"radius":100,"background":"black"}}"#,
    );
    let frame = r(0.0, 0.0, 40.0, 20.0);
    assert_eq!(
        ops[0],
        Op::Begin(Layer {
            opacity: 1.0,
            clip: Some((frame, 10.0)),
            shimmer: None
        })
    );
    assert_eq!(
        ops[1],
        Op::Fill {
            rect: frame,
            radius: 10.0,
            color: [0.0, 0.0, 0.0, 1.0]
        }
    );
    assert_eq!(ops[2], Op::End);
}

#[test]
fn opacity_fades_the_node_and_what_it_holds() {
    let ops = ops(
        r#"{"type":"Stack","props":{"opacity":0.5},"children":[{"type":"Icon","props":{"name":"play"}}]}"#,
    );
    assert_eq!(
        ops[0],
        Op::Begin(Layer {
            opacity: 0.5,
            clip: None,
            shimmer: None
        })
    );
    assert!(matches!(ops[1], Op::Icon { .. }));
    assert_eq!(ops[2], Op::End);
}

#[test]
fn a_pulse_fades_to_40_percent_halfway_and_back() {
    let json = r#"{"type":"Icon","props":{"name":"play","animation":"pulse"}}"#;
    let at = |elapsed: f64| {
        let p = painted_with(
            json,
            100.0,
            100.0,
            Options {
                elapsed,
                ..Options::default()
            },
        );
        assert!(p.moving);
        p.ops
    };
    assert_eq!(at(0.0).len(), 1, "at its start it looks as if it had none");
    let Op::Begin(layer) = &at(0.25)[0] else {
        panic!()
    };
    assert!((layer.opacity - 0.85).abs() < 1e-9, "eased as a cosine");
    let Op::Begin(layer) = &at(0.75)[0] else {
        panic!()
    };
    assert!((layer.opacity - 0.4).abs() < 1e-9);
    let still = painted_with(
        json,
        100.0,
        100.0,
        Options {
            elapsed: 0.75,
            reduce_motion: true,
            ..Options::default()
        },
    );
    assert!(!still.moving);
    assert_eq!(still.ops.len(), 1, "still under Reduce Motion");
}

#[test]
fn a_shimmer_sweeps_its_mask_left_to_right_each_loop() {
    let json = r#"{"type":"Stack","props":{"width":10,"height":10,"animation":"shimmer"}}"#;
    let mask = |elapsed: f64, right_to_left: bool| {
        let p = painted_with(
            json,
            100.0,
            100.0,
            Options {
                elapsed,
                right_to_left,
                ..Options::default()
            },
        );
        match &p.ops[0] {
            Op::Begin(Layer {
                shimmer: Some((_, offset)),
                ..
            }) => *offset,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(mask(0.0, false), -2.0);
    let p = painted_with(
        json,
        100.0,
        100.0,
        Options {
            elapsed: 0.75,
            ..Options::default()
        },
    );
    assert!(
        matches!(&p.ops[0], Op::Begin(Layer { opacity, .. }) if *opacity == 1.0),
        "a shimmer doesn't fade"
    );
    assert_eq!(mask(0.75, false), -1.0);
    assert_eq!(mask(0.75, true), -1.0, "left to right in every language");
    assert_eq!(mask(1.5, false), -2.0);
}

#[test]
fn text_draws_in_its_colour_and_lines() {
    let ops = ops(
        r#"{"type":"Text","props":{"value":"Hi","style":"title","weight":"bold","lines":2,"color":"red"}}"#,
    );
    assert_eq!(
        ops,
        [Op::Text {
            rect: r(0.0, 0.0, 22.0, 22.0),
            text: "Hi".into(),
            font: Font::text(TextStyle::Title, TextWeight::Bold, false),
            color: [1.0, 69.0 / 255.0, 58.0 / 255.0, 1.0],
            lines: Some(2),
            right_to_left: false,
            marquee: None,
        }]
    );
    assert_eq!(
        texts(&self::ops(
            r#"{"type":"Text","props":{"format":{"number":{"value":1}}}}"#
        )),
        ["1,234"]
    );
}

#[test]
fn a_date_text_shows_the_time() {
    let ops = ops(r#"{"type":"DateText","props":{"style":"clock"}}"#);
    let Op::Text {
        text, font, color, ..
    } = &ops[0]
    else {
        panic!()
    };
    assert_eq!(
        (text.as_str(), font.tabular, *color),
        ("12:00", true, PRIMARY)
    );
}

#[test]
fn the_next_tick_is_the_soonest_date_text_change() {
    let at = |json: &str, now: f64| {
        let root = RenderNode::new(
            &validate(Slot::Expanded, json, Mode::Production)
                .unwrap()
                .root
                .unwrap(),
        );
        let arranged = Arranger::new(&Fake, &Formatter, now).arrange(
            &root,
            Rect::new(0.0, 0.0, 200.0, 100.0),
            Placement::new(Cross::Start, Cross::Start),
            false,
        );
        Painter {
            measure: &Fake,
            formatter: &Formatter,
            now,
            elapsed: 0.0,
            reduce_motion: false,
            right_to_left: false,
        }
        .paint(&root, &arranged)
        .tick
    };
    let clock = r#"{"type":"DateText","props":{"style":"clock"}}"#;
    assert_eq!(at(clock, 10.25), Some(0.75));
    let two = r#"{"type":"Stack","props":{},"children":[{"type":"DateText","props":{"style":"clock"}},{"type":"DateText","props":{"style":"timer","date":0}}]}"#;
    assert_eq!(at(two, 10.5), Some(0.5), "both on the second");
    assert_eq!(
        at(
            r#"{"type":"DateText","props":{"style":"time","date":0}}"#,
            10.5
        ),
        None
    );
    assert_eq!(at(r#"{"type":"Text","props":{"value":"a"}}"#, 10.5), None);
}

#[test]
fn a_marquee_that_fits_holds_still() {
    let p = painted_with(
        r#"{"type":"Text","props":{"value":"ab","marquee":true}}"#,
        100.0,
        50.0,
        Options {
            elapsed: 5.0,
            ..Options::default()
        },
    );
    assert!(!p.moving);
    let Op::Text { marquee, lines, .. } = &p.ops[0] else {
        panic!()
    };
    assert_eq!((*marquee, *lines), (None, Some(1)));
}

#[test]
fn a_marquee_that_overflows_waits_then_moves_toward_its_start_and_loops() {
    // 20 characters of 15 pt: 150 pt in a 100 pt box; the copy 174 pt along.
    let json = r#"{"type":"Text","props":{"value":"aaaaaaaaaaaaaaaaaaaa","marquee":{"speed":10,"delay":1}}}"#;
    let scroll = |elapsed: f64, right_to_left: bool| {
        let p = painted_with(
            json,
            100.0,
            50.0,
            Options {
                elapsed,
                right_to_left,
                ..Options::default()
            },
        );
        assert!(p.moving);
        match &p.ops[0] {
            Op::Text {
                marquee: Some(s), ..
            } => *s,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(
        scroll(0.5, false),
        Scroll {
            shift: -0.0,
            copy: 174.0
        },
        "waiting"
    );
    assert_eq!(
        scroll(3.0, false),
        Scroll {
            shift: -20.0,
            copy: 174.0
        }
    );
    assert_eq!(scroll(1.0 + 17.4 + 2.0, false).shift, -20.0, "looped");
    assert_eq!(
        scroll(0.5, true).shift,
        -50.0,
        "right to left, it starts at the right: its end at the box's right edge"
    );
    assert_eq!(
        scroll(3.0, true),
        Scroll {
            shift: -30.0,
            copy: -174.0
        },
        "toward the right"
    );
    let still = painted_with(
        json,
        100.0,
        50.0,
        Options {
            elapsed: 3.0,
            reduce_motion: true,
            ..Options::default()
        },
    );
    assert!(!still.moving);
    let Op::Text { marquee, .. } = &still.ops[0] else {
        panic!()
    };
    assert_eq!(*marquee, None, "cut with an ellipsis under Reduce Motion");
}

#[test]
fn an_icon_draws_its_name_in_its_colour() {
    assert_eq!(
        ops(r#"{"type":"Icon","props":{"name":"star","size":12,"color":"blue"}}"#),
        [Op::Icon {
            rect: r(0.0, 0.0, 12.0, 12.0),
            name: "star".into(),
            color: ACCENT
        }]
    );
}

#[test]
fn an_image_draws_its_pixels_or_a_placeholder() {
    assert_eq!(
        ops(r#"{"type":"Image","props":{"src":"assets/photo.png","fit":"cover","radius":4}}"#),
        [Op::Image {
            rect: r(0.0, 0.0, 40.0, 30.0),
            src: "assets/photo.png".into(),
            fit: ImageFit::Cover,
            radius: 4.0
        }]
    );
    assert_eq!(
        ops(
            r#"{"type":"Image","props":{"src":"assets/later.png","width":20,"height":10,"radius":50}}"#
        ),
        [Op::Fill {
            rect: r(0.0, 0.0, 20.0, 10.0),
            radius: 5.0,
            color: FAINT
        }]
    );
}

#[test]
fn buttons_draw_their_variant() {
    let button = |props: &str| {
        ops(&format!(
            r#"{{"type":"Button","props":{{"label":"Go",{props}}},"handlers":{{"onPress":"h"}}}}"#
        ))
    };
    let primary = button(r#""variant":"primary""#);
    assert_eq!(
        primary[0],
        Op::Fill {
            rect: r(0.0, 0.0, 33.0, 21.0),
            radius: 6.0,
            color: ACCENT
        }
    );
    assert!(
        matches!(&primary[1], Op::Text { color, rect, .. } if *color == WHITE && *rect == r(10.0, 4.0, 13.0, 13.0))
    );
    let tinted = button(r#""variant":"primary","color":"green""#);
    assert!(matches!(&tinted[0], Op::Fill { color, .. } if color[1] > 0.8));
    let secondary = button(r#""color":"green""#);
    assert!(matches!(&secondary[0], Op::Fill { color, .. } if *color == FAINT));
    assert!(
        matches!(&secondary[1], Op::Text { color, .. } if color[1] > 0.8),
        "the tint colours the label"
    );
    let destructive = button(r#""variant":"destructive""#);
    assert!(matches!(&destructive[1], Op::Text { color, .. } if color[0] == 1.0 && color[1] < 0.3));
    let plain = button(r#""variant":"plain""#);
    assert!(
        matches!(&plain[0], Op::Text { color, .. } if *color == PRIMARY),
        "no fill"
    );
}

#[test]
fn a_button_leads_with_its_icon_on_the_start_side() {
    let json =
        r#"{"type":"Button","props":{"label":"Go","icon":"play"},"handlers":{"onPress":"h"}}"#;
    let ops = painted_with(json, 200.0, 100.0, Options::default()).ops;
    assert!(matches!(&ops[1], Op::Icon { rect, .. } if rect.x == 10.0));
    assert!(matches!(&ops[2], Op::Text { rect, .. } if rect.x == 28.0));
    let mirrored = painted_with(
        json,
        200.0,
        100.0,
        Options {
            right_to_left: true,
            ..Options::default()
        },
    )
    .ops;
    assert!(matches!(&mirrored[1], Op::Icon { rect, .. } if rect.x == 27.0));
    assert!(matches!(&mirrored[2], Op::Text { rect, .. } if rect.x == 10.0));
    let icon = ops_of(r#"{"type":"Button","props":{"icon":"play"},"handlers":{"onPress":"h"}}"#);
    assert!(matches!(&icon[1], Op::Icon { rect, .. } if *rect == r(10.0, 4.0, 14.0, 14.0)));
}

fn ops_of(json: &str) -> Vec<Op> {
    ops(json)
}

#[test]
fn a_control_that_takes_no_input_is_dimmed_but_a_pressable_isnt() {
    let ops = ops(r#"{"type":"Button","props":{"label":"Go"}}"#);
    assert_eq!(
        ops[0],
        Op::Begin(Layer {
            opacity: 0.4,
            clip: None,
            shimmer: None
        })
    );
    let pressable = self::ops(
        r#"{"type":"Pressable","props":{"disabled":true},"children":[{"type":"Icon","props":{"name":"play"}}]}"#,
    );
    assert!(matches!(pressable[0], Op::Icon { .. }));
}

#[test]
fn a_menu_is_a_secondary_button_and_its_items_draw_nothing_here() {
    let ops = ops(
        r#"{"type":"Menu","props":{"label":"More","icon":"menu"},"children":[{"type":"MenuItem","props":{"label":"A"},"handlers":{"onSelect":"h"}}]}"#,
    );
    assert!(matches!(&ops[0], Op::Fill { color, .. } if *color == FAINT));
    assert!(matches!(&ops[1], Op::Icon { name, .. } if name == "menu"));
    assert_eq!(texts(&ops), ["More"]);
    assert_eq!(ops.len(), 3);
}

#[test]
fn a_toggle_draws_its_label_and_its_switch() {
    let toggle = |value: bool| {
        ops(&format!(
            r#"{{"type":"Toggle","props":{{"value":{value},"label":"On"}},"handlers":{{"onChange":"h"}}}}"#
        ))
    };
    let on = toggle(true);
    assert!(matches!(&on[0], Op::Text { rect, .. } if *rect == r(0.0, 3.5, 13.0, 13.0)));
    assert_eq!(
        on[1],
        Op::Fill {
            rect: r(21.0, 0.0, 36.0, 20.0),
            radius: 10.0,
            color: ACCENT
        }
    );
    assert_eq!(
        on[2],
        Op::Fill {
            rect: r(39.0, 2.0, 16.0, 16.0),
            radius: 8.0,
            color: WHITE
        }
    );
    let off = toggle(false);
    assert!(matches!(&off[1], Op::Fill { color, .. } if *color == TRACK));
    assert_eq!(
        off[2],
        Op::Fill {
            rect: r(23.0, 2.0, 16.0, 16.0),
            radius: 8.0,
            color: WHITE
        }
    );
}

#[test]
fn a_slider_fills_its_track_to_the_value_from_its_start() {
    let json = r#"{"type":"Slider","props":{"value":30,"min":10,"max":90,"color":"blue"},"handlers":{"onChange":"h"}}"#;
    let ops = painted_with(json, 116.0, 50.0, Options::default()).ops;
    assert_eq!(
        ops[0],
        Op::Fill {
            rect: r(8.0, 8.0, 100.0, 4.0),
            radius: 2.0,
            color: TRACK
        }
    );
    assert_eq!(
        ops[1],
        Op::Fill {
            rect: r(8.0, 8.0, 25.0, 4.0),
            radius: 2.0,
            color: ACCENT
        }
    );
    assert_eq!(
        ops[2],
        Op::Fill {
            rect: r(25.0, 2.0, 16.0, 16.0),
            radius: 8.0,
            color: WHITE
        }
    );
    let mirrored = painted_with(
        json,
        116.0,
        50.0,
        Options {
            right_to_left: true,
            ..Options::default()
        },
    )
    .ops;
    assert_eq!(
        mirrored[1],
        Op::Fill {
            rect: r(83.0, 8.0, 25.0, 4.0),
            radius: 2.0,
            color: ACCENT
        }
    );
    assert_eq!(
        mirrored[2],
        Op::Fill {
            rect: r(75.0, 2.0, 16.0, 16.0),
            radius: 8.0,
            color: WHITE
        }
    );
}

#[test]
fn a_text_field_shows_its_value_or_its_placeholder() {
    let field = |value: &str, placeholder: &str| {
        ops(&format!(
            r#"{{"type":"TextField","props":{{"value":"{value}"{placeholder}}},"handlers":{{"onChange":"h"}}}}"#
        ))
    };
    let empty = field("", r#","placeholder":"Name""#);
    assert!(matches!(&empty[0], Op::Fill { rect, .. } if *rect == r(0.0, 0.0, 200.0, 24.0)));
    assert!(
        matches!(&empty[1], Op::Stroke { rect, width, .. } if *rect == r(0.5, 0.5, 199.0, 23.0) && *width == 1.0)
    );
    assert!(
        matches!(&empty[2], Op::Text { text, color, rect, .. } if text == "Name" && color[3] == 0.6 && *rect == r(6.0, 5.5, 188.0, 13.0))
    );
    assert!(
        matches!(&field("Ada", r#","placeholder":"Name""#)[2], Op::Text { text, color, .. } if text == "Ada" && *color == PRIMARY)
    );
    assert!(matches!(&field("", "")[2], Op::Text { text, .. } if text.is_empty()));
}

#[test]
fn a_progress_bar_fills_its_share() {
    let ops = ops(r#"{"type":"ProgressBar","props":{"value":0.5,"width":100}}"#);
    assert_eq!(
        ops[0],
        Op::Fill {
            rect: r(0.0, 0.0, 100.0, 6.0),
            radius: 3.0,
            color: [235.0 / 255.0, 235.0 / 255.0, 245.0 / 255.0, 0.3]
        }
    );
    assert_eq!(
        ops[1],
        Op::Fill {
            rect: r(0.0, 0.0, 50.0, 6.0),
            radius: 3.0,
            color: ACCENT
        }
    );
    let empty = self::ops(r#"{"type":"ProgressBar","props":{"value":0,"width":100}}"#);
    assert_eq!(
        empty[1],
        Op::Fill {
            rect: r(0.0, 0.0, 0.0, 6.0),
            radius: 0.0,
            color: ACCENT
        }
    );
    let sliver = self::ops(r#"{"type":"ProgressBar","props":{"value":0.25,"width":16}}"#);
    assert_eq!(
        sliver[1],
        Op::Fill {
            rect: r(0.0, 0.0, 4.0, 6.0),
            radius: 2.0,
            color: ACCENT
        },
        "a capsule"
    );
}

#[test]
fn an_indeterminate_bar_slides_a_quarter_along_and_back() {
    let json = r#"{"type":"ProgressBar","props":{"width":100}}"#;
    let at = |elapsed: f64, reduce_motion: bool| {
        let p = painted_with(
            json,
            200.0,
            50.0,
            Options {
                elapsed,
                reduce_motion,
                ..Options::default()
            },
        );
        assert_eq!(p.moving, !reduce_motion);
        match p.ops[1] {
            Op::Fill { rect, .. } => (rect.x, rect.width),
            _ => panic!(),
        }
    };
    assert_eq!(at(0.0, false), (0.0, 25.0));
    assert_eq!(at(1.0, false), (75.0, 25.0));
    assert_eq!(at(1.5, false), (37.5, 25.0));
    assert_eq!(at(1.5, true), (0.0, 25.0));
}

#[test]
fn a_ring_draws_its_track_and_its_arc_from_the_top() {
    let ops = ops(r#"{"type":"ProgressRing","props":{"value":0.4,"size":20,"lineWidth":4}}"#);
    let rect = r(2.0, 2.0, 16.0, 16.0);
    assert_eq!(
        ops[0],
        Op::Arc {
            rect,
            from: 0.0,
            to: 1.0,
            width: 4.0,
            color: [ACCENT[0], ACCENT[1], ACCENT[2], 0.25]
        }
    );
    assert_eq!(
        ops[1],
        Op::Arc {
            rect,
            from: 0.0,
            to: 0.4,
            width: 4.0,
            color: ACCENT
        }
    );
}

#[test]
fn an_indeterminate_ring_spins_a_quarter_arc() {
    let json = r#"{"type":"ProgressRing","props":{}}"#;
    let arc = |elapsed: f64, reduce_motion: bool| {
        let p = painted_with(
            json,
            200.0,
            50.0,
            Options {
                elapsed,
                reduce_motion,
                ..Options::default()
            },
        );
        assert_eq!(p.moving, !reduce_motion);
        match p.ops[1] {
            Op::Arc { from, to, .. } => (from, to),
            _ => panic!(),
        }
    };
    assert_eq!(arc(2.25, false), (0.25, 0.5));
    assert_eq!(arc(2.25, true), (0.0, 0.25));
}

#[test]
fn a_divider_is_a_faint_line() {
    assert_eq!(
        ops(r#"{"type":"Stack","props":{"width":50},"children":[{"type":"Divider","props":{}}]}"#),
        [Op::Fill {
            rect: r(0.0, 0.0, 50.0, 1.0),
            radius: 0.0,
            color: FAINT
        }]
    );
}

#[test]
fn a_sparkline_draws_its_area_and_line_scaled_to_its_box() {
    let ops = ops(
        r#"{"type":"Sparkline","props":{"values":[0,10],"fill":true,"lineWidth":2,"color":"blue"}}"#,
    );
    assert_eq!(
        ops,
        [
            Op::Path {
                points: vec![
                    Point::new(0.0, 20.0),
                    Point::new(0.0, 20.0),
                    Point::new(64.0, 0.0),
                    Point::new(64.0, 20.0)
                ],
                closed: true,
                fill: Some([ACCENT[0], ACCENT[1], ACCENT[2], 0.25]),
                stroke: None,
            },
            Op::Path {
                points: vec![Point::new(0.0, 20.0), Point::new(64.0, 0.0)],
                closed: false,
                fill: None,
                stroke: Some((2.0, ACCENT))
            },
        ]
    );
}

#[test]
fn sparkline_bars_are_filled_and_none_draws_nothing() {
    let ops = ops(
        r#"{"type":"Sparkline","props":{"values":[0,10],"kind":"bar","width":10,"height":10}}"#,
    );
    assert_eq!(
        ops,
        [
            Op::Fill {
                rect: r(0.5, 10.0, 4.0, 0.0),
                radius: 0.0,
                color: ACCENT
            },
            Op::Fill {
                rect: r(5.5, 0.0, 4.0, 10.0),
                radius: 0.0,
                color: ACCENT
            },
        ]
    );
    assert!(self::ops(r#"{"type":"Sparkline","props":{"values":[]}}"#).is_empty());
}

#[test]
fn a_sparkline_runs_left_to_right_in_a_right_to_left_language() {
    let p = painted_with(
        r#"{"type":"Sparkline","props":{"values":[0,10]}}"#,
        200.0,
        50.0,
        Options {
            right_to_left: true,
            ..Options::default()
        },
    );
    assert!(matches!(&p.ops[0], Op::Path { points, .. } if points[0].x < points[1].x));
}

#[test]
fn children_draw_after_their_parent_in_order() {
    let ops = ops(
        r#"{"type":"Overlay","props":{"background":"black"},"children":[{"type":"Icon","props":{"name":"play"}},{"type":"Spacer","props":{}},{"type":"List","props":{},"children":[{"type":"Icon","props":{"name":"stop"}}]}]}"#,
    );
    let names: Vec<_> = ops
        .iter()
        .map(|op| match op {
            Op::Fill { .. } => "fill",
            Op::Icon { name, .. } => name.as_str(),
            _ => "other",
        })
        .collect();
    assert_eq!(names, ["fill", "play", "stop"]);
}

#[test]
fn contain_fits_the_pixels_inside_and_cover_fills_the_box_both_centred() {
    use notcho_hostkit::paint::fitted;
    let r = |x, y, w, h| Rect::new(x, y, w, h);
    let image = r(0.0, 0.0, 100.0, 50.0);
    assert_eq!(
        fitted(image, (20.0, 20.0), ImageFit::Contain),
        r(25.0, 0.0, 50.0, 50.0)
    );
    assert_eq!(
        fitted(image, (20.0, 20.0), ImageFit::Cover),
        r(0.0, -25.0, 100.0, 100.0)
    );
    assert_eq!(
        fitted(image, (40.0, 10.0), ImageFit::Contain),
        r(0.0, 12.5, 100.0, 25.0)
    );
    assert_eq!(fitted(image, (0.0, 10.0), ImageFit::Cover), image);
    assert_eq!(fitted(image, (10.0, 0.0), ImageFit::Cover), image);
}

#[test]
fn a_list_clips_rows_taller_than_it_and_leaves_rows_that_fit_alone() {
    let row = r#"{"type":"Text","props":{"value":"Row"}}"#;
    let list = |height: u32| {
        format!(r#"{{"type":"List","props":{{"height":{height}}},"children":[{row},{row},{row}]}}"#)
    };
    let tall = ops(&list(20));
    assert_eq!(
        tall[0],
        Op::Begin(Layer {
            opacity: 1.0,
            clip: Some((r(0.0, 0.0, 200.0, 20.0), 0.0)),
            shimmer: None
        })
    );
    assert_eq!(tall.last(), Some(&Op::End));
    assert!(
        !ops(&list(90)).iter().any(|op| matches!(op, Op::Begin(_))),
        "its rows fit"
    );
}
