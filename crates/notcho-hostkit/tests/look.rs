//! A state frame as a window draws it (spec §9.1, §15.5): `NotchoHostKit`'s `StateFrameTests`
//! and `CompactSlotsTests`.

use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::look::{Border, CompactSlots, NotchColor, look};
use notcho_hostkit::shape::NotchShape;
use notcho_protocol::bridge::Shadow;
use notcho_protocol::component::Color;
use notcho_protocol::frame::{Animation, Spring, StateFrame};
use notcho_protocol::geometry::{DisplayId, DisplayInfo, Rect as WireRect};

fn wire(r: Rect) -> WireRect {
    WireRect::new(r.x, r.y, r.width, r.height).unwrap()
}

/// A 1512 × 982 pt display at `bounds`, with `notch` or the island.
fn display(bounds: Rect, notch: Option<Rect>) -> DisplayInfo {
    DisplayInfo::new(
        DisplayId::new("D").unwrap(),
        wire(bounds),
        2.0,
        notch.map(wire),
        0.0,
        true,
    )
    .unwrap()
}

fn screen() -> DisplayInfo {
    display(Rect::new(0.0, 0.0, 1512.0, 982.0), None)
}

fn state_json(state: &str) -> String {
    match state {
        "expanding" | "expanded" => {
            format!(r#"{{"type":"{state}","value":{{"openedBy":"user","focused":false}}}}"#)
        }
        _ => format!(r#"{{"type":"{state}"}}"#),
    }
}

/// A state frame with `appearance` as the core resolves it (spec §9.1) and fields of its own.
fn frame(state: &str, r: Rect, animation: &str, appearance: &str) -> StateFrame {
    serde_json::from_str(&format!(
        r#"{{"seq":1,"state":{},"display":"D",
            "frame":{{"x":{},"y":{},"width":{},"height":{}}},
            "animation":{animation},
            "appearance":{{"cornerRadius":{{"compact":{{"top":0,"bottom":14}},"expanded":{{"top":0,"bottom":32}}}}{appearance}}}}}"#,
        state_json(state),
        r.x,
        r.y,
        r.width,
        r.height
    ))
    .unwrap()
}

fn plain(state: &str, r: Rect) -> StateFrame {
    frame(state, r, r#"{"type":"none"}"#, "")
}

/// The defaults a 14" MacBook Pro shows (notch 206 × 32 at x 653) and a 1512 pt wide display
/// without one (the 200 × 32 island at x 656), each with an 80 pt slot either side when compact.
#[test]
fn each_state_draws_its_frame_with_its_radii() {
    for (compact, peek, expanded) in [
        (
            Rect::new(573.0, 0.0, 366.0, 32.0),
            Rect::new(569.0, 0.0, 374.0, 36.0),
            Rect::new(516.0, 0.0, 480.0, 200.0),
        ),
        (
            Rect::new(576.0, 0.0, 360.0, 32.0),
            Rect::new(572.0, 0.0, 368.0, 36.0),
            Rect::new(516.0, 0.0, 480.0, 200.0),
        ),
    ] {
        for (state, r, bottom) in [
            ("idle", compact, 14.0),
            ("peek", peek, 14.0),
            ("collapsing", compact, 14.0),
            ("expanding", expanded, 32.0),
            ("expanded", expanded, 32.0),
        ] {
            let look = look(&plain(state, r), &screen()).unwrap();
            assert_eq!(look.shape, NotchShape::new(r, 0.0, bottom), "{state}");
            assert!(
                look.shape.contains(Point::new(r.x + 0.5, r.y + 0.5)),
                "square top corners"
            );
            assert!(
                !look.shape.contains(Point::new(r.x + 1.0, r.max_y() - 1.0)),
                "rounded bottom-left"
            );
        }
    }
}

#[test]
fn the_shape_is_drawn_local_to_its_display() {
    let on = display(Rect::new(1512.0, -98.0, 1920.0, 1080.0), None);
    let look = look(&plain("idle", Rect::new(2085.0, -98.0, 360.0, 32.0)), &on).unwrap();
    assert_eq!(look.shape.frame(), Rect::new(573.0, 0.0, 360.0, 32.0));
}

/// The compact slots are placed beside the display's notch, or the island where it has none.
#[test]
fn the_compact_slots_are_beside_the_displays_notch() {
    let state = plain("idle", Rect::new(533.0, 0.0, 446.0, 32.0));
    let notch = Rect::new(653.0, 0.0, 206.0, 32.0);
    let notched = look(
        &state,
        &display(Rect::new(0.0, 0.0, 1512.0, 982.0), Some(notch)),
    )
    .unwrap();
    assert_eq!(
        notched.compact_slots,
        CompactSlots::new(Rect::new(533.0, 0.0, 446.0, 32.0), Some(notch))
    );
    assert_eq!(notched.compact_slots.leading.width, 108.0);
    let island = look(&state, &screen()).unwrap();
    assert_eq!(
        island.compact_slots.leading.width, 111.0,
        "the island is centred in the shape"
    );
}

#[test]
fn a_hidden_notch_draws_nothing() {
    assert!(
        look(
            &plain("hidden", Rect::new(0.0, 0.0, 200.0, 32.0)),
            &screen()
        )
        .is_none()
    );
}

/// The core always sets these; without them a frame draws black, with no border or shadow.
#[test]
fn the_look_comes_from_the_appearance() {
    let r = Rect::new(0.0, 0.0, 480.0, 200.0);
    let styled = frame(
        "expanding",
        r,
        r#"{"type":"none"}"#,
        r##","background":"#1C1C1E","border":{"width":1,"color":"accent"},"shadow":{"radius":20,"opacity":0.5}"##,
    );
    let styled = look(&styled, &screen()).unwrap();
    let grey = f64::from(0x1C_u8) / 255.0;
    let blue = f64::from(0x1E_u8) / 255.0;
    assert_eq!(
        styled.background,
        NotchColor::Rgba {
            red: grey,
            green: grey,
            blue,
            alpha: 1.0
        }
    );
    assert_eq!(
        styled.border,
        Some(Border {
            width: 1.0,
            color: NotchColor::Named("accent".into())
        })
    );
    assert_eq!(
        styled.shadow,
        Some(Shadow {
            radius: 20.0,
            opacity: 0.5
        })
    );
    let bare = look(&plain("expanded", r), &screen()).unwrap();
    assert_eq!(
        bare.background,
        NotchColor::Rgba {
            red: 0.0,
            green: 0.0,
            blue: 0.0,
            alpha: 1.0
        }
    );
    assert_eq!(bare.border, None);
    assert_eq!(bare.shadow, None);
}

/// A frame without radii (a core that left them out) draws square corners.
#[test]
fn missing_radii_are_square() {
    let state: StateFrame = serde_json::from_str(
        r#"{"seq":1,"state":{"type":"idle"},"display":"D",
            "frame":{"x":0,"y":0,"width":200,"height":32},"animation":{"type":"none"},
            "appearance":{"cornerRadius":{"compact":{}}}}"#,
    )
    .unwrap();
    let shape = look(&state, &screen()).unwrap().shape;
    assert_eq!((shape.top(), shape.bottom()), (0.0, 0.0));
}

/// The appearance's shadow is for the expanded panel only.
#[test]
fn the_compact_shapes_cast_no_shadow() {
    for state in ["idle", "peek", "collapsing"] {
        let state = frame(
            state,
            Rect::new(0.0, 0.0, 200.0, 32.0),
            r#"{"type":"none"}"#,
            r#","shadow":{"radius":20,"opacity":0.5}"#,
        );
        assert_eq!(look(&state, &screen()).unwrap().shadow, None);
    }
}

#[test]
fn the_frame_says_how_to_move_there() {
    for (animation, motion) in [
        (r#"{"type":"none"}"#, Animation::None),
        (
            r#"{"type":"spring","value":{"response":0.38,"dampingFraction":0.82}}"#,
            Animation::Spring(Spring::new(0.38, 0.82)),
        ),
        (r#"{"type":"crossFade"}"#, Animation::CrossFade),
    ] {
        let state = frame("idle", Rect::new(0.0, 0.0, 200.0, 32.0), animation, "");
        assert_eq!(look(&state, &screen()).unwrap().motion, motion);
    }
}

#[test]
fn colours_are_hex_or_named() {
    let rgba = |red, green, blue, alpha| NotchColor::Rgba {
        red,
        green,
        blue,
        alpha,
    };
    for (color, expected) in [
        (Color::Hex("#FFF".into()), rgba(1.0, 1.0, 1.0, 1.0)),
        (
            Color::Hex("#ff000080".into()),
            rgba(1.0, 0.0, 0.0, 128.0 / 255.0),
        ),
        (Color::Hex("#00Ff00".into()), rgba(0.0, 1.0, 0.0, 1.0)),
        (
            Color::Hex("#123".into()),
            rgba(17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 1.0),
        ),
        (
            Color::Hex("#11223344".into()),
            rgba(17.0 / 255.0, 34.0 / 255.0, 51.0 / 255.0, 68.0 / 255.0),
        ),
        (
            Color::Hex("#0f08".into()),
            NotchColor::Named("#0f08".into()),
        ),
        (
            Color::Hex("#GG0000".into()),
            NotchColor::Named("#GG0000".into()),
        ),
        (Color::Hex("0F0".into()), NotchColor::Named("0F0".into())),
        (
            Color::Named("accent".into()),
            NotchColor::Named("accent".into()),
        ),
    ] {
        assert_eq!(NotchColor::from(&color), expected, "{color:?}");
    }
}

/// What a window fills with, at a layer's opacity: a semantic colour draws black until the hosts
/// map them to system colours.
#[test]
fn a_colour_is_drawn_as_its_components_at_an_opacity() {
    let red = NotchColor::Rgba {
        red: 1.0,
        green: 0.25,
        blue: 0.5,
        alpha: 0.5,
    };
    assert_eq!(red.components(0.5), [1.0, 0.25, 0.5, 0.25]);
    assert_eq!(red.components(1.0), [1.0, 0.25, 0.5, 0.5]);
    assert_eq!(
        NotchColor::Named("accent".into()).components(0.5),
        [0.0, 0.0, 0.0, 0.5]
    );
}

// The compact slots (spec §9.1).

/// A 14" MacBook Pro's notch, display-local: 206 × 32 pt at x 653.
fn notch() -> Rect {
    Rect::new(653.0, 0.0, 206.0, 32.0)
}

/// At the largest compact width, 120 pt a side, each tree gets the slot less the 12 pt inset
/// from the shape's outer edge, beside the notch and as tall as it.
#[test]
fn at_the_maximum_width_each_slot_is_beside_the_notch_and_as_tall_as_it() {
    let shape = Rect::new(653.0 - 120.0, 0.0, 206.0 + 240.0, 32.0);
    let slots = CompactSlots::new(shape, Some(notch()));
    assert_eq!(slots.leading, Rect::new(12.0, 0.0, 108.0, 32.0));
    assert_eq!(slots.trailing, Rect::new(326.0, 0.0, 108.0, 32.0));
}

/// Peek grows the shape 4 pt sideways and down; the trees stay as tall as the notch.
#[test]
fn at_peek_the_slots_widen_but_stay_as_tall_as_the_notch() {
    let shape = Rect::new(653.0 - 84.0, 0.0, 206.0 + 168.0, 36.0);
    let slots = CompactSlots::new(shape, Some(notch()));
    assert_eq!(slots.leading, Rect::new(12.0, 0.0, 72.0, 32.0));
    assert_eq!(slots.trailing, Rect::new(290.0, 0.0, 72.0, 32.0));
}

/// On a display without a notch the shape is the 200 × 32 pt island with a slot either side.
#[test]
fn on_an_island_the_slots_are_beside_the_island() {
    let slots = CompactSlots::new(Rect::new(700.0, 0.0, 360.0, 32.0), None);
    assert_eq!(slots.leading, Rect::new(12.0, 0.0, 68.0, 32.0));
    assert_eq!(slots.trailing, Rect::new(280.0, 0.0, 68.0, 32.0));
}

/// A shape cut by the screen's edge, or a slot narrower than the inset, leaves its tree less
/// room or none: what overflows is clipped, never drawn over the notch.
#[test]
fn a_slot_cut_by_the_screen_edge_or_narrower_than_the_inset_overflows_into_nothing() {
    let cut = CompactSlots::new(
        Rect::new(0.0, 0.0, 140.0, 32.0),
        Some(Rect::new(40.0, 0.0, 50.0, 32.0)),
    );
    assert_eq!(cut.leading, Rect::new(12.0, 0.0, 28.0, 32.0));
    let narrow = CompactSlots::new(Rect::new(645.0, 0.0, 222.0, 32.0), Some(notch()));
    assert_eq!(narrow.leading.width, 0.0);
    assert_eq!(narrow.trailing.width, 0.0);
}
