//! What to draw for an arranged tree (spec §10.5), as a list of platform-neutral drawing steps that
//! Direct2D (Windows) and cairo (Linux) both carry out: each component's look, decided here so the
//! hosts only draw. Colours are resolved (`palette`); a node's opacity, rounded clip and animation
//! go on a layer around it, as SwiftUI's modifiers do on the Mac.

use notcho_protocol::component::{
    AnimationHint, ButtonVariant, Color, Component, ImageFit, ImageSrc, SliderProps,
};

use crate::arrange::{Arranged, Font, Measure, metrics};
use crate::date_text::{TextFormatter, date_text, until_next_tick};
use crate::geometry::{Point, Rect};
use crate::look::NotchColor;
use crate::render::RenderNode;
use crate::sparkline;

/// Red, green, blue and alpha, 0–1.
pub type Rgba = [f64; 4];

/// One drawing step, in the arranged tree's coordinates.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Everything until the matching `End` is drawn as one layer.
    Begin(Layer),
    End,
    /// A rounded rect filled; `radius` is at most half the shorter side.
    Fill {
        rect: Rect,
        radius: f64,
        color: Rgba,
    },
    /// A rounded rect's outline, `width` wide and centred on it.
    Stroke {
        rect: Rect,
        radius: f64,
        width: f64,
        color: Rgba,
    },
    /// A text drawn in `rect` from its top left: wrapped at its width and cut to `lines` with an
    /// ellipsis, unless it scrolls (`marquee`), when it is one unwrapped line moved by `shift`
    /// and drawn again `copy` further along, clipped to `rect`.
    Text {
        rect: Rect,
        text: String,
        font: Font,
        color: Rgba,
        lines: Option<u32>,
        right_to_left: bool,
        marquee: Option<Scroll>,
    },
    /// An icon from the curated set, filling `rect`.
    Icon {
        rect: Rect,
        name: String,
        color: Rgba,
    },
    /// A plugin's image from `src`, fitted into `rect` and clipped to its corners.
    Image {
        rect: Rect,
        src: String,
        fit: ImageFit,
        radius: f64,
    },
    /// A polygon: filled when `fill`, stroked with round caps and joins when `stroke`.
    Path {
        points: Vec<Point>,
        closed: bool,
        fill: Option<Rgba>,
        stroke: Option<(f64, Rgba)>,
    },
    /// An arc of the circle inscribed in `rect`, from `from` to `to` turns clockwise from the
    /// top, `width` wide with round caps.
    Arc {
        rect: Rect,
        from: f64,
        to: f64,
        width: f64,
        color: Rgba,
    },
}

/// How a layer draws what it holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub opacity: f64,
    /// A rounded rect it is clipped to.
    pub clip: Option<(Rect, f64)>,
    /// A shimmer's mask: three times `rect`'s width, opaque but for a band dimmed to 40 % in its
    /// middle (from 40 % to 60 % of its width), its left edge `offset` widths from `rect`'s left.
    pub shimmer: Option<(Rect, f64)>,
}

/// A scrolling text's place (`Text.marquee`): its left edge `shift` points right of the box's
/// (negative to the left), its copy `copy` points after it in the direction it reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroll {
    pub shift: f64,
    pub copy: f64,
}

/// The steps for one tree, and whether any of them moves with time.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Painting {
    pub ops: Vec<Op>,
    /// Draw it again on every frame: an animation, a spinner or a marquee is moving.
    pub moving: bool,
    /// Seconds until a `DateText` shows something else, so the host draws again then
    /// (`until_next_tick`); `None` when none will.
    pub tick: Option<f64>,
}

/// The space a marquee leaves before its copy (spec §10.5).
pub const MARQUEE_GAP: f64 = 24.0;
/// How long one loop of an `animation` hint takes, in seconds.
pub const ANIMATION_PERIOD: f64 = 1.5;
/// A dim fill: a placeholder's, a divider's, a secondary button's.
const FAINT: Rgba = [1.0, 1.0, 1.0, 0.12];
/// The track of a switch, a slider and a progress bar that isn't filled.
const TRACK: Rgba = [1.0, 1.0, 1.0, 0.2];
const WHITE: Rgba = [1.0, 1.0, 1.0, 1.0];
/// A control that takes no input is drawn at this opacity, as the Mac dims a disabled one.
const DIMMED: f64 = 0.4;

/// Paints arranged trees.
pub struct Painter<'a> {
    pub measure: &'a dyn Measure,
    pub formatter: &'a dyn TextFormatter,
    /// The time a `DateText` shows, epoch seconds.
    pub now: f64,
    /// Seconds since the tree was first drawn, which animations count from; 0 draws them at their
    /// start, as snapshots do.
    pub elapsed: f64,
    /// Reduce Motion: everything that moves holds still.
    pub reduce_motion: bool,
    pub right_to_left: bool,
}

impl Painter<'_> {
    pub fn paint(&self, root: &RenderNode, arranged: &Arranged) -> Painting {
        let mut painting = Painting::default();
        self.node(root, arranged, &mut painting);
        painting
    }

    fn node(&self, node: &RenderNode, a: &Arranged, out: &mut Painting) {
        if matches!(node.component, Component::MenuItem(_)) {
            return;
        }
        let style = &node.style;
        let radius = rounded(a.frame, style.radius);
        let hint = match &node.component {
            Component::Stack(s) => s.animation,
            Component::Icon(i) => i.animation,
            _ => AnimationHint::None,
        };
        let animates = hint != AnimationHint::None && !self.reduce_motion;
        out.moving |= animates;
        let t = if animates { self.elapsed } else { 0.0 };
        let pulse = if animates && hint == AnimationHint::Pulse {
            0.7 + 0.3 * (std::f64::consts::TAU * t / ANIMATION_PERIOD).cos()
        } else {
            1.0
        };
        let dimmed = node.is_control()
            && !matches!(node.component, Component::Pressable(_))
            && !node.is_enabled();
        let layer = Layer {
            opacity: style.opacity * pulse * if dimmed { DIMMED } else { 1.0 },
            clip: (style.clips() || overflows(node, a)).then_some((a.frame, radius)),
            shimmer: (animates && hint == AnimationHint::Shimmer)
                .then(|| (a.frame, -2.0 + 2.0 * (t / ANIMATION_PERIOD).fract())),
        };
        let layered = layer.opacity < 1.0 || layer.clip.is_some() || layer.shimmer.is_some();
        if layered {
            out.ops.push(Op::Begin(layer));
        }
        if let Some(background) = &style.background {
            out.ops.push(Op::Fill {
                rect: a.frame,
                radius,
                color: background.components(1.0),
            });
        }
        self.component(node, a.content, out);
        for (child, arranged) in node.children.iter().zip(&a.children) {
            self.node(child, arranged, out);
        }
        if let Some(border) = &style.border {
            out.ops.push(stroke_inside(
                a.frame,
                radius,
                border.width,
                border.color.components(1.0),
            ));
        }
        if layered {
            out.ops.push(Op::End);
        }
    }

    fn component(&self, node: &RenderNode, r: Rect, out: &mut Painting) {
        match &node.component {
            Component::Text(text) => {
                let font = Font::text(text.style, text.weight, text.tabular_digits);
                let content = text
                    .value
                    .clone()
                    .or_else(|| text.format.as_ref().map(|f| self.formatter.format(f)))
                    .unwrap_or_default();
                let marquee = text.marquee.and_then(|m| {
                    let width = self.measure.text(&content, &font, None, Some(1)).width;
                    // Under Reduce Motion it is still, cut with an ellipsis.
                    if width <= r.width || self.reduce_motion {
                        return None;
                    }
                    out.moving = true;
                    let moved =
                        ((self.elapsed - m.delay).max(0.0) * m.speed) % (width + MARQUEE_GAP);
                    // Right to left it starts at the right, its end at the box's right edge.
                    let (toward, start) = if self.right_to_left {
                        (1.0, r.width - width)
                    } else {
                        (-1.0, 0.0)
                    };
                    Some(Scroll {
                        shift: start + toward * moved,
                        copy: -toward * (width + MARQUEE_GAP),
                    })
                });
                let lines = if text.marquee.is_some() {
                    Some(1)
                } else {
                    text.lines.map(|l| l.get())
                };
                out.ops
                    .push(self.text(r, content, font, text.color.as_ref(), lines, marquee));
            }
            Component::DateText(text) => {
                let font = Font::text(text.text_style, text.weight, text.tabular_digits);
                let content = date_text(text, self.now, self.formatter);
                if let Some(next) = until_next_tick(text, self.now) {
                    out.tick = Some(out.tick.map_or(next, |t| t.min(next)));
                }
                out.ops
                    .push(self.text(r, content, font, text.color.as_ref(), None, None));
            }
            Component::Icon(icon) => out.ops.push(Op::Icon {
                rect: r,
                name: icon.name.as_str().to_owned(),
                color: color(icon.color.as_ref(), "primary"),
            }),
            Component::Image(image) => {
                let (ImageSrc::Package(src) | ImageSrc::Remote(src)) = &image.src;
                let radius = rounded(r, image.radius);
                out.ops.push(match self.measure.image(src) {
                    Some(_) => Op::Image {
                        rect: r,
                        src: src.clone(),
                        fit: image.fit,
                        radius,
                    },
                    None => Op::Fill {
                        rect: r,
                        radius,
                        color: FAINT,
                    },
                });
            }
            Component::Button(button) => {
                let label = match button.variant {
                    ButtonVariant::Primary => WHITE,
                    ButtonVariant::Destructive => color(button.color.as_ref(), "red"),
                    ButtonVariant::Secondary | ButtonVariant::Plain => {
                        color(button.color.as_ref(), "primary")
                    }
                };
                let fill = match button.variant {
                    ButtonVariant::Primary => Some(color(button.color.as_ref(), "accent")),
                    ButtonVariant::Secondary | ButtonVariant::Destructive => Some(FAINT),
                    ButtonVariant::Plain => None,
                };
                self.labelled(
                    r,
                    button.label.as_deref(),
                    button.icon.as_ref().map(|i| i.as_str().to_owned()),
                    fill,
                    label,
                    out,
                );
            }
            Component::Menu(menu) => self.labelled(
                r,
                menu.label.as_deref(),
                menu.icon.as_ref().map(|i| i.as_str().to_owned()),
                Some(FAINT),
                color(None, "primary"),
                out,
            ),
            Component::Toggle(toggle) => {
                let (width, height) = metrics::SWITCH;
                let label = self
                    .measure
                    .text(&toggle.label, &Font::CONTROL, None, Some(1));
                let text = Rect::new(
                    r.x,
                    r.y + (r.height - label.height) / 2.0,
                    label.width,
                    label.height,
                );
                out.ops.push(self.text(
                    text,
                    toggle.label.clone(),
                    Font::CONTROL,
                    None,
                    Some(1),
                    None,
                ));
                // A toggle is as tall as its switch, which is taller than its label's line.
                let track = Rect::new(r.max_x() - width, r.y, width, height);
                let on = toggle.value;
                out.ops.push(Op::Fill {
                    rect: track,
                    radius: height / 2.0,
                    color: if on { color(None, "accent") } else { TRACK },
                });
                let knob = height - 4.0;
                let x = if on {
                    track.max_x() - 2.0 - knob
                } else {
                    track.x + 2.0
                };
                out.ops
                    .push(circle(Rect::new(x, track.y + 2.0, knob, knob), WHITE));
            }
            Component::Slider(slider) => self.slider(slider, r, out),
            Component::TextField(field) => {
                out.ops.push(Op::Fill {
                    rect: r,
                    radius: metrics::BUTTON_RADIUS,
                    color: [1.0, 1.0, 1.0, 0.08],
                });
                out.ops
                    .push(stroke_inside(r, metrics::BUTTON_RADIUS, 1.0, TRACK));
                let (shown, tint) = match (field.value.is_empty(), &field.placeholder) {
                    (true, Some(placeholder)) => (placeholder.clone(), "secondary"),
                    _ => (field.value.clone(), "primary"),
                };
                let line = self
                    .measure
                    .text(&shown, &Font::CONTROL, None, Some(1))
                    .height;
                out.ops.push(Op::Text {
                    rect: field_text(r, line),
                    text: shown,
                    font: Font::CONTROL,
                    color: color(None, tint),
                    lines: Some(1),
                    right_to_left: self.right_to_left,
                    marquee: None,
                });
            }
            Component::ProgressBar(bar) => {
                let tint = color(bar.color.as_ref(), "accent");
                let radius = r.height / 2.0;
                out.ops.push(Op::Fill {
                    rect: r,
                    radius,
                    color: color(None, "tertiary"),
                });
                let (start, share) = match bar.value {
                    Some(value) => (0.0, value.clamp(0.0, 1.0)),
                    // An indeterminate bar slides a quarter along its track and back each second.
                    None => {
                        out.moving |= !self.reduce_motion;
                        let t = if self.reduce_motion {
                            0.0
                        } else {
                            self.elapsed % 2.0
                        };
                        let there = 1.0 - (t - 1.0).abs();
                        (there * 0.75, 0.25)
                    }
                };
                let filled = Rect::new(r.x + start * r.width, r.y, share * r.width, r.height);
                out.ops.push(Op::Fill {
                    rect: filled,
                    radius: radius.min(filled.width / 2.0),
                    color: tint,
                });
            }
            Component::ProgressRing(ring) => {
                let tint = color(ring.color.as_ref(), "accent");
                let inset = ring.line_width / 2.0;
                let rect = Rect::new(
                    r.x + inset,
                    r.y + inset,
                    (r.width - ring.line_width).max(0.0),
                    (r.height - ring.line_width).max(0.0),
                );
                let [red, green, blue, alpha] = tint;
                out.ops.push(Op::Arc {
                    rect,
                    from: 0.0,
                    to: 1.0,
                    width: ring.line_width,
                    color: [red, green, blue, alpha * 0.25],
                });
                let (turn, arc) = match ring.value {
                    Some(value) => (0.0, value.clamp(0.0, 1.0)),
                    // An indeterminate ring spins a quarter arc once a second.
                    None => {
                        out.moving |= !self.reduce_motion;
                        (
                            if self.reduce_motion {
                                0.0
                            } else {
                                self.elapsed.fract()
                            },
                            0.25,
                        )
                    }
                };
                out.ops.push(Op::Arc {
                    rect,
                    from: turn,
                    to: turn + arc,
                    width: ring.line_width,
                    color: tint,
                });
            }
            Component::Divider(_) => out.ops.push(Op::Fill {
                rect: r,
                radius: 0.0,
                color: FAINT,
            }),
            Component::Sparkline(s) => {
                let tint = color(s.color.as_ref(), "accent");
                let at = |p: Point| Point::new(r.x + p.x * r.width, r.y + p.y * r.height);
                let area = sparkline::area(s);
                if !area.is_empty() {
                    let [red, green, blue, alpha] = tint;
                    out.ops.push(Op::Path {
                        points: area.into_iter().map(at).collect(),
                        closed: true,
                        fill: Some([red, green, blue, alpha * 0.25]),
                        stroke: None,
                    });
                }
                for bar in sparkline::bars(s) {
                    out.ops.push(Op::Fill {
                        rect: Rect::new(
                            r.x + bar.x * r.width,
                            r.y + bar.y * r.height,
                            bar.width * r.width,
                            bar.height * r.height,
                        ),
                        radius: 0.0,
                        color: tint,
                    });
                }
                let points = sparkline::points(s);
                if !points.is_empty() {
                    out.ops.push(Op::Path {
                        points: points.into_iter().map(at).collect(),
                        closed: false,
                        fill: None,
                        stroke: Some((s.line_width, tint)),
                    });
                }
            }
            Component::Stack(_)
            | Component::Overlay(_)
            | Component::Spacer(_)
            | Component::List(_)
            | Component::Pressable(_)
            | Component::MenuItem(_) => {}
        }
    }

    fn text(
        &self,
        rect: Rect,
        text: String,
        font: Font,
        tint: Option<&Color>,
        lines: Option<u32>,
        marquee: Option<Scroll>,
    ) -> Op {
        Op::Text {
            rect,
            text,
            font,
            color: color(tint, "primary"),
            lines,
            right_to_left: self.right_to_left,
            marquee,
        }
    }

    /// A button's or menu's look: its fill, then its icon and label centred in it.
    fn labelled(
        &self,
        r: Rect,
        label: Option<&str>,
        icon: Option<String>,
        fill: Option<Rgba>,
        tint: Rgba,
        out: &mut Painting,
    ) {
        if let Some(fill) = fill {
            out.ops.push(Op::Fill {
                rect: r,
                radius: rounded(r, metrics::BUTTON_RADIUS),
                color: fill,
            });
        }
        let text = label.map(|l| (l, self.measure.text(l, &Font::CONTROL, None, Some(1))));
        let side = metrics::LABEL_ICON;
        let gap = if text.is_some() && icon.is_some() {
            metrics::LABEL_GAP
        } else {
            0.0
        };
        let width = text.map_or(0.0, |(_, s)| s.width) + icon.as_ref().map_or(0.0, |_| side) + gap;
        let mut x = r.x + (r.width - width) / 2.0;
        // The icon leads, so it is on the right in a right-to-left language.
        let mirrored = |x: f64, w: f64| {
            if self.right_to_left {
                2.0 * r.x + r.width - x - w
            } else {
                x
            }
        };
        if let Some(name) = icon {
            let rect = Rect::new(mirrored(x, side), r.y + (r.height - side) / 2.0, side, side);
            out.ops.push(Op::Icon {
                rect,
                name,
                color: tint,
            });
            x += side + gap;
        }
        if let Some((label, size)) = text {
            out.ops.push(Op::Text {
                rect: Rect::new(
                    mirrored(x, size.width),
                    r.y + (r.height - size.height) / 2.0,
                    size.width,
                    size.height,
                ),
                text: label.to_owned(),
                font: Font::CONTROL,
                color: tint,
                lines: Some(1),
                right_to_left: self.right_to_left,
                marquee: None,
            });
        }
    }

    /// A track, filled up to the value in the slider's tint, and a knob at the value; the minimum
    /// is at the start, so on the right in a right-to-left language.
    fn slider(&self, slider: &SliderProps, r: Rect, out: &mut Painting) {
        let knob = metrics::SLIDER_KNOB;
        let span = slider.max - slider.min;
        let fraction = ((slider.value - slider.min) / span).clamp(0.0, 1.0);
        let track = Rect::new(
            r.x + knob / 2.0,
            r.y + r.height / 2.0 - 2.0,
            (r.width - knob).max(0.0),
            4.0,
        );
        let along = if self.right_to_left {
            1.0 - fraction
        } else {
            fraction
        };
        let at = track.x + along * track.width;
        out.ops.push(Op::Fill {
            rect: track,
            radius: 2.0,
            color: TRACK,
        });
        let filled = if self.right_to_left {
            Rect::new(at, track.y, track.max_x() - at, 4.0)
        } else {
            Rect::new(track.x, track.y, at - track.x, 4.0)
        };
        out.ops.push(Op::Fill {
            rect: filled,
            radius: 2.0,
            color: color(slider.color.as_ref(), "accent"),
        });
        out.ops.push(circle(
            Rect::new(at - knob / 2.0, r.y + (r.height - knob) / 2.0, knob, knob),
            WHITE,
        ));
    }
}

/// A protocol colour, or the named `default` when there is none.
/// Where a `TextField` whose box is `content` draws its text, a `line` high.
pub fn field_text(content: Rect, line: f64) -> Rect {
    let inset = metrics::FIELD_INSET;
    Rect::new(
        content.x + inset,
        content.y + (content.height - line) / 2.0,
        (content.width - 2.0 * inset).max(0.0),
        line,
    )
}

fn color(c: Option<&Color>, default: &str) -> Rgba {
    c.map_or_else(|| NotchColor::Named(default.into()), NotchColor::from)
        .components(1.0)
}

/// `radius` held at half `rect`'s shorter side: above it, a capsule.
fn rounded(rect: Rect, radius: f64) -> f64 {
    radius.min(rect.width.min(rect.height) / 2.0).max(0.0)
}

fn circle(rect: Rect, color: Rgba) -> Op {
    Op::Fill {
        rect,
        radius: rect.width / 2.0,
        color,
    }
}

/// A border drawn inside `rect` (spec §10.5): its outline inset by half its width.
fn stroke_inside(rect: Rect, radius: f64, width: f64, color: Rgba) -> Op {
    let half = width / 2.0;
    Op::Stroke {
        rect: Rect::new(
            rect.x + half,
            rect.y + half,
            (rect.width - width).max(0.0),
            (rect.height - width).max(0.0),
        ),
        radius: (radius - half).max(0.0),
        width,
        color,
    }
}

/// Where an image's `pixels` (its width and height) go in an `Op::Image`'s `rect`: `contain`
/// scales them to fit inside, `cover` to fill it (the op's clip crops them), both centred, as CSS's
/// `object-fit`. An image without pixels fills the rect.
pub fn fitted(rect: Rect, pixels: (f64, f64), fit: ImageFit) -> Rect {
    let (width, height) = pixels;
    if width <= 0.0 || height <= 0.0 {
        return rect;
    }
    let (x, y) = (rect.width / width, rect.height / height);
    let scale = match fit {
        ImageFit::Contain => x.min(y),
        ImageFit::Cover => x.max(y),
    };
    let (w, h) = (width * scale, height * scale);
    Rect::new(
        rect.x + (rect.width - w) / 2.0,
        rect.y + (rect.height - h) / 2.0,
        w,
        h,
    )
}

/// A `List` whose rows reach outside it, scrolled or not, which it clips.
fn overflows(node: &RenderNode, a: &Arranged) -> bool {
    matches!(node.component, Component::List(_))
        && a.children
            .iter()
            .any(|c| c.frame.y < a.content.y || c.frame.max_y() > a.content.max_y())
}
