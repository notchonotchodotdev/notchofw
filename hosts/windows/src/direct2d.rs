//! The trees and the notch drawn with Direct2D and DirectWrite (ADR 0025): notcho-hostkit's
//! `paint` steps carried out on a device context, its text measured for `arrange`, and the
//! expanded panel's shadow. Raw system calls only; what to draw and where is decided by
//! notcho-hostkit (`Arranger`, `Painter`). The shell draws into the island windows with it, and
//! the render snapshot test into a bitmap.

use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::TAU;

use notcho_hostkit::arrange::{Font, Measure, Size};
use notcho_hostkit::geometry::{Point, Rect};
use notcho_hostkit::paint::{Layer, Op, Rgba, fitted};
use notcho_protocol::component::{ImageFit, TextWeight};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F,
    D2D1_COMPOSITE_MODE_SOURCE_OVER, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    CLSID_D2D1Shadow, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_ARC_SIZE_SMALL, D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_ROUND,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_LINE_JOIN_ROUND, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_PROPERTY_TYPE_FLOAT,
    D2D1_PROPERTY_TYPE_VECTOR4, D2D1_ROUNDED_RECT, D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION,
    D2D1_SHADOW_PROP_COLOR, D2D1_STROKE_STYLE_PROPERTIES1, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    ID2D1Bitmap, ID2D1Brush, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, ID2D1Geometry,
    ID2D1Image, ID2D1RenderTarget, ID2D1StrokeStyle1,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_LINE_SPACING_METHOD_UNIFORM,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_READING_DIRECTION_LEFT_TO_RIGHT,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS,
    DWRITE_TEXT_RANGE, DWRITE_TRIMMING, DWRITE_TRIMMING_GRANULARITY_CHARACTER,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory, IDWriteFactory,
    IDWriteInlineObject, IDWriteTextFormat, IDWriteTextLayout,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{HSTRING, Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

use crate::icons;

/// The system's UI font.
const FAMILY: &str = "Segoe UI";

/// DirectWrite's fonts and text layouts, and the context that records the shadow's shape.
pub struct Canvas {
    factory: ID2D1Factory1,
    write: IDWriteFactory,
    recorder: ID2D1DeviceContext,
    /// One text format per font, size and direction drawn so far.
    formats: RefCell<HashMap<(String, u32, i32, bool), IDWriteTextFormat>>,
}

impl Canvas {
    pub fn new(factory: &ID2D1Factory1, device: &ID2D1Device) -> Result<Self> {
        // SAFETY: COM calls on this thread.
        unsafe {
            Ok(Self {
                factory: factory.clone(),
                write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                recorder: device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?,
                formats: RefCell::new(HashMap::new()),
            })
        }
    }

    fn format(
        &self,
        family: &str,
        size: f64,
        weight: TextWeight,
        right_to_left: bool,
    ) -> Result<IDWriteTextFormat> {
        let weight = match weight {
            TextWeight::Regular => DWRITE_FONT_WEIGHT_NORMAL,
            TextWeight::Medium => DWRITE_FONT_WEIGHT_MEDIUM,
            TextWeight::Semibold => DWRITE_FONT_WEIGHT_SEMI_BOLD,
            TextWeight::Bold => DWRITE_FONT_WEIGHT_BOLD,
        };
        let key = (
            family.to_owned(),
            size.to_bits() as u32 ^ (size.to_bits() >> 32) as u32,
            weight.0,
            right_to_left,
        );
        if let Some(format) = self.formats.borrow().get(&key) {
            return Ok(format.clone());
        }
        // SAFETY: COM calls on this thread.
        let format = unsafe {
            let format = self.write.CreateTextFormat(
                &HSTRING::from(family),
                None,
                DWRITE_FONT_WEIGHT(weight.0),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size as f32,
                &HSTRING::from(""),
            )?;
            format.SetReadingDirection(if right_to_left {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
            format
        };
        self.formats.borrow_mut().insert(key, format.clone());
        Ok(format)
    }

    /// `text` laid out in `font`, `width` wide (unbounded when `None`), wrapped unless `wrap` is
    /// off, at most `height` tall, its lines `line_height` apart.
    fn layout(
        &self,
        text: &str,
        font: &Font,
        width: Option<f64>,
        height: Option<f64>,
        wrap: bool,
        right_to_left: bool,
    ) -> Result<IDWriteTextLayout> {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let format = self.format(FAMILY, font.size, font.weight, right_to_left)?;
        // SAFETY: COM calls on this thread; `utf16` outlives the call that copies it.
        unsafe {
            let layout = self.write.CreateTextLayout(
                &utf16,
                &format,
                width.map_or(f32::MAX, |w| w.max(0.0) as f32),
                height.map_or(f32::MAX, |h| h.max(0.0) as f32),
            )?;
            layout.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })?;
            let line = (font.size * font.line_height) as f32;
            layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, line * 0.8)?;
            if font.tabular {
                let typography = self.write.CreateTypography()?;
                typography.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })?;
                layout.SetTypography(
                    &typography,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: utf16.len() as u32,
                    },
                )?;
            }
            Ok(layout)
        }
    }

    /// The size of `text` in `font`, as `arrange` asks for it; nothing when DirectWrite fails.
    pub fn text_size(
        &self,
        text: &str,
        font: &Font,
        width: Option<f64>,
        lines: Option<u32>,
    ) -> Size {
        let line = font.size * font.line_height;
        let height = lines.map(|l| f64::from(l) * line);
        let measured = self
            .layout(text, font, width, height, width.is_some(), false)
            .and_then(|layout| {
                let mut metrics = DWRITE_TEXT_METRICS::default();
                // SAFETY: COM calls on this thread; `metrics` outlives the call.
                unsafe {
                    layout.GetMetrics(&mut metrics)?;
                    // Offered no width: its longest word, as CSS's min-content.
                    let least = if width == Some(0.0) {
                        f64::from(layout.DetermineMinWidth()?)
                    } else {
                        0.0
                    };
                    let wide = f64::from(metrics.widthIncludingTrailingWhitespace).max(least);
                    let tall = f64::from(metrics.lineCount) * line;
                    Ok(Size::new(wide, height.map_or(tall, |h| tall.min(h))))
                }
            });
        measured.unwrap_or_default()
    }

    /// Carries out `ops` on `dc`, whose transform puts points where they go; `image` is a
    /// plugin's bitmap from `src`, if it arrived.
    pub fn draw(
        &self,
        dc: &ID2D1DeviceContext,
        ops: &[Op],
        image: &dyn Fn(&str) -> Option<ID2D1Bitmap>,
    ) -> Result<()> {
        // SAFETY: COM calls on this thread, between the target's BeginDraw and EndDraw.
        unsafe {
            for op in ops {
                match op {
                    Op::Begin(layer) => self.push(dc, layer)?,
                    Op::End => dc.PopLayer(),
                    Op::Fill {
                        rect,
                        radius,
                        color,
                    } => {
                        let brush = solid(dc, *color)?;
                        if *radius > 0.0 {
                            dc.FillRoundedRectangle(&rounded(*rect, *radius), &brush);
                        } else {
                            dc.FillRectangle(&d2d_rect(*rect), &brush);
                        }
                    }
                    Op::Stroke {
                        rect,
                        radius,
                        width,
                        color,
                    } => {
                        dc.DrawRoundedRectangle(
                            &rounded(*rect, *radius),
                            &solid(dc, *color)?,
                            *width as f32,
                            None,
                        );
                    }
                    Op::Text {
                        rect,
                        text,
                        font,
                        color,
                        lines,
                        right_to_left,
                        marquee,
                    } => {
                        let brush = solid(dc, *color)?;
                        let options =
                            D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
                        match marquee {
                            Some(scroll) => {
                                // As wide as the text, as paint measured it: a right-to-left
                                // layout puts its text at its right edge, and in one
                                // `f32::MAX` wide that is off any screen, where its own
                                // metrics lose all precision.
                                let wide = self.text_size(text, font, None, Some(1)).width;
                                let layout = self.layout(
                                    text,
                                    font,
                                    Some(wide),
                                    None,
                                    false,
                                    *right_to_left,
                                )?;
                                dc.PushAxisAlignedClip(
                                    &d2d_rect(*rect),
                                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                                );
                                for x in
                                    [rect.x + scroll.shift, rect.x + scroll.shift + scroll.copy]
                                {
                                    dc.DrawTextLayout(vector(x, rect.y), &layout, &brush, options);
                                }
                                dc.PopAxisAlignedClip();
                            }
                            None => {
                                let height =
                                    lines.map(|l| f64::from(l) * font.size * font.line_height);
                                let layout = self.layout(
                                    text,
                                    font,
                                    Some(rect.width),
                                    height.or(Some(rect.height)),
                                    true,
                                    *right_to_left,
                                )?;
                                self.ellipsis(&layout)?;
                                dc.DrawTextLayout(vector(rect.x, rect.y), &layout, &brush, options);
                            }
                        }
                    }
                    Op::Icon { rect, name, color } => {
                        let Some(glyph) = icons::glyph(name) else {
                            continue;
                        };
                        let format =
                            self.format(icons::FONT, rect.height, TextWeight::Regular, false)?;
                        format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                        format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                        let utf16: Vec<u16> = glyph.encode_utf16(&mut [0; 2]).to_vec();
                        let layout = self.write.CreateTextLayout(
                            &utf16,
                            &format,
                            rect.width as f32,
                            rect.height as f32,
                        )?;
                        dc.DrawTextLayout(
                            vector(rect.x, rect.y),
                            &layout,
                            &solid(dc, *color)?,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                    Op::Image {
                        rect,
                        src,
                        fit,
                        radius,
                    } => {
                        let Some(bitmap) = image(src) else { continue };
                        self.image(dc, &bitmap, *rect, *fit, *radius)?;
                    }
                    Op::Path {
                        points,
                        closed,
                        fill,
                        stroke,
                    } => {
                        let path = self.path(points, *closed)?;
                        if let Some(color) = fill {
                            dc.FillGeometry(&path, &solid(dc, *color)?, None);
                        }
                        if let Some((width, color)) = stroke {
                            dc.DrawGeometry(
                                &path,
                                &solid(dc, *color)?,
                                *width as f32,
                                &self.round()?,
                            );
                        }
                    }
                    Op::Arc {
                        rect,
                        from,
                        to,
                        width,
                        color,
                    } => {
                        let brush = solid(dc, *color)?;
                        if to - from >= 1.0 {
                            let ellipse = D2D1_ELLIPSE {
                                point: point(Point::new(
                                    rect.x + rect.width / 2.0,
                                    rect.y + rect.height / 2.0,
                                )),
                                radiusX: (rect.width / 2.0) as f32,
                                radiusY: (rect.height / 2.0) as f32,
                            };
                            dc.DrawEllipse(&ellipse, &brush, *width as f32, None);
                        } else if to > from {
                            dc.DrawGeometry(
                                &self.arc(*rect, *from, *to)?,
                                &brush,
                                *width as f32,
                                &self.round()?,
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A layer for `layer`: its opacity, its rounded clip and its shimmer's mask.
    fn push(&self, dc: &ID2D1DeviceContext, layer: &Layer) -> Result<()> {
        // SAFETY: COM calls on this thread, inside the target's BeginDraw.
        unsafe {
            let mask: Option<ID2D1Geometry> = match layer.clip {
                Some((rect, radius)) => Some(
                    self.factory
                        .CreateRoundedRectangleGeometry(&rounded(rect, radius))?
                        .cast()?,
                ),
                None => None,
            };
            let shimmer: Option<ID2D1Brush> = match layer.shimmer {
                Some((rect, offset)) => {
                    let stops = [(0.4, 1.0), (0.5, 0.4), (0.6, 1.0)].map(|(position, alpha)| {
                        D2D1_GRADIENT_STOP {
                            position,
                            color: D2D1_COLOR_F {
                                r: 0.0,
                                g: 0.0,
                                b: 0.0,
                                a: alpha,
                            },
                        }
                    });
                    let target: ID2D1RenderTarget = dc.cast()?;
                    let stops = target.CreateGradientStopCollection(
                        &stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    )?;
                    let left = rect.x + offset * rect.width;
                    let properties = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: point(Point::new(left, rect.y)),
                        endPoint: point(Point::new(left + 3.0 * rect.width, rect.y)),
                    };
                    Some(
                        dc.CreateLinearGradientBrush(&properties, None, &stops)?
                            .cast()?,
                    )
                }
                None => None,
            };
            let parameters = D2D1_LAYER_PARAMETERS1 {
                contentBounds: D2D_RECT_F {
                    left: f32::MIN,
                    top: f32::MIN,
                    right: f32::MAX,
                    bottom: f32::MAX,
                },
                geometricMask: std::mem::ManuallyDrop::new(mask),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: layer.opacity as f32,
                opacityBrush: std::mem::ManuallyDrop::new(shimmer),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            dc.PushLayer(&parameters, None);
            // The layer holds its own references; these are dropped here.
            drop(std::mem::ManuallyDrop::into_inner(parameters.geometricMask));
            drop(std::mem::ManuallyDrop::into_inner(parameters.opacityBrush));
        }
        Ok(())
    }

    /// Cut lines that don't fit with an ellipsis.
    fn ellipsis(&self, layout: &IDWriteTextLayout) -> Result<()> {
        // SAFETY: COM calls on this thread.
        unsafe {
            let sign: IDWriteInlineObject = self.write.CreateEllipsisTrimmingSign(layout)?;
            let trimming = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            layout.SetTrimming(&trimming, &sign)
        }
    }

    /// `bitmap` fitted into `rect` (`contain` letterboxes, `cover` crops), its corners rounded.
    fn image(
        &self,
        dc: &ID2D1DeviceContext,
        bitmap: &ID2D1Bitmap,
        rect: Rect,
        fit: ImageFit,
        radius: f64,
    ) -> Result<()> {
        // SAFETY: COM calls on this thread, inside the target's BeginDraw.
        unsafe {
            let D2D_SIZE_F { width, height } = bitmap.GetSize();
            let to = fitted(rect, (f64::from(width), f64::from(height)), fit);
            self.push(
                dc,
                &Layer {
                    opacity: 1.0,
                    clip: Some((rect, radius)),
                    shimmer: None,
                },
            )?;
            dc.DrawBitmap(
                bitmap,
                Some(&d2d_rect(to)),
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            dc.PopLayer();
        }
        Ok(())
    }

    fn path(&self, points: &[Point], closed: bool) -> Result<ID2D1Geometry> {
        // SAFETY: COM calls on this thread.
        unsafe {
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            if let Some((first, rest)) = points.split_first() {
                sink.BeginFigure(
                    vector(first.x, first.y),
                    if closed {
                        D2D1_FIGURE_BEGIN_FILLED
                    } else {
                        D2D1_FIGURE_BEGIN_HOLLOW
                    },
                );
                for p in rest {
                    sink.AddLine(vector(p.x, p.y));
                }
                sink.EndFigure(if closed {
                    D2D1_FIGURE_END_CLOSED
                } else {
                    D2D1_FIGURE_END_OPEN
                });
            }
            sink.Close()?;
            path.cast()
        }
    }

    /// The arc of the circle in `rect` from `from` to `to` turns, clockwise from the top.
    fn arc(&self, rect: Rect, from: f64, to: f64) -> Result<ID2D1Geometry> {
        let (cx, cy, r) = (
            rect.x + rect.width / 2.0,
            rect.y + rect.height / 2.0,
            rect.width / 2.0,
        );
        let at = |turn: f64| vector(cx + r * (TAU * turn).sin(), cy - r * (TAU * turn).cos());
        // SAFETY: COM calls on this thread.
        unsafe {
            let path = self.factory.CreatePathGeometry()?;
            let sink = path.Open()?;
            sink.BeginFigure(at(from), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: at(to),
                size: D2D_SIZE_F {
                    width: r as f32,
                    height: r as f32,
                },
                rotationAngle: 0.0,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if to - from > 0.5 {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            path.cast()
        }
    }

    fn round(&self) -> Result<ID2D1StrokeStyle1> {
        let properties = D2D1_STROKE_STYLE_PROPERTIES1 {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            ..Default::default()
        };
        // SAFETY: a COM call on this thread.
        unsafe { self.factory.CreateStrokeStyle(&properties, None) }
    }

    /// The expanded panel's shadow under `shape` (spec §9.1): black at `opacity`, blurred by
    /// `radius` points as SwiftUI's `shadow(radius:)` does (a Gaussian of half that deviation).
    pub fn shadow(
        &self,
        dc: &ID2D1DeviceContext,
        shape: &ID2D1Geometry,
        radius: f64,
        opacity: f64,
    ) -> Result<()> {
        // SAFETY: COM calls on this thread; the recorder draws only into its command list.
        unsafe {
            let list = self.recorder.CreateCommandList()?;
            self.recorder.SetTarget(&list);
            self.recorder.BeginDraw();
            self.recorder
                .FillGeometry(shape, &solid(&self.recorder, [0.0, 0.0, 0.0, 1.0])?, None);
            self.recorder.EndDraw(None, None)?;
            self.recorder.SetTarget(None::<&ID2D1Image>);
            list.Close()?;
            let effect = dc.CreateEffect(&CLSID_D2D1Shadow)?;
            effect.SetInput(0, &list, true);
            let deviation = (radius / 2.0) as f32;
            effect.SetValue(
                D2D1_SHADOW_PROP_BLUR_STANDARD_DEVIATION.0 as u32,
                D2D1_PROPERTY_TYPE_FLOAT,
                &deviation.to_ne_bytes(),
            )?;
            let color: Vec<u8> = [0.0f32, 0.0, 0.0, opacity as f32]
                .iter()
                .flat_map(|c| c.to_ne_bytes())
                .collect();
            effect.SetValue(
                D2D1_SHADOW_PROP_COLOR.0 as u32,
                D2D1_PROPERTY_TYPE_VECTOR4,
                &color,
            )?;
            dc.DrawImage(
                &effect.GetOutput()?,
                None,
                None,
                D2D1_INTERPOLATION_MODE_LINEAR,
                D2D1_COMPOSITE_MODE_SOURCE_OVER,
            );
        }
        Ok(())
    }
}

impl Canvas {
    /// A plugin's image as a bitmap: `width` × `height` premultiplied BGRA pixels
    /// (`premultiplied_bgra`), one a point.
    pub fn bitmap(&self, width: u32, height: u32, bgra: &[u8]) -> Result<ID2D1Bitmap> {
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        // SAFETY: a COM call on this thread; `bgra` holds `height` rows of `width` pixels.
        unsafe {
            self.recorder
                .CreateBitmap(
                    D2D_SIZE_U { width, height },
                    Some(bgra.as_ptr().cast()),
                    width * 4,
                    &properties,
                )?
                .cast()
        }
    }
}

/// Clips what follows to `rect` until `PopAxisAlignedClip`.
pub fn push_clip(dc: &ID2D1DeviceContext, rect: Rect) {
    // SAFETY: a COM call on this thread, inside the target's BeginDraw.
    unsafe { dc.PushAxisAlignedClip(&d2d_rect(rect), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
}

/// `Canvas` measuring for `arrange`, with the sizes of the images that arrived.
pub struct Measurer<'a> {
    pub canvas: &'a Canvas,
    pub images: &'a dyn Fn(&str) -> Option<Size>,
}

impl Measure for Measurer<'_> {
    fn text(&self, text: &str, font: &Font, width: Option<f64>, lines: Option<u32>) -> Size {
        self.canvas.text_size(text, font, width, lines)
    }

    fn image(&self, src: &str) -> Option<Size> {
        (self.images)(src)
    }
}

/// A brush of `color`.
pub fn solid(dc: &ID2D1DeviceContext, [r, g, b, a]: Rgba) -> Result<ID2D1Brush> {
    let color = D2D1_COLOR_F {
        r: r as f32,
        g: g as f32,
        b: b as f32,
        a: a as f32,
    };
    // SAFETY: a COM call on this thread.
    unsafe { dc.CreateSolidColorBrush(&color, None)?.cast() }
}

fn vector(x: f64, y: f64) -> Vector2 {
    Vector2 {
        x: x as f32,
        y: y as f32,
    }
}

fn point(p: Point) -> Vector2 {
    vector(p.x, p.y)
}

fn d2d_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.x as f32,
        top: r.y as f32,
        right: r.max_x() as f32,
        bottom: r.max_y() as f32,
    }
}

fn rounded(r: Rect, radius: f64) -> D2D1_ROUNDED_RECT {
    D2D1_ROUNDED_RECT {
        rect: d2d_rect(r),
        radiusX: radius as f32,
        radiusY: radius as f32,
    }
}

/// A point transform: `scale` pixels a point, then moved by the surface's offset.
pub fn transform(scale: f64, x: f32, y: f32) -> Matrix3x2 {
    Matrix3x2::scale(scale as f32, scale as f32) * Matrix3x2::translation(x, y)
}
