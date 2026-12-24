//! Drawing helpers shared by all screens. Pixmaps are always fully opaque,
//! so tiny-skia's premultiplied RGBA is plain RGBA.

pub(crate) mod text_cache;

use ab_glyph::{Font, FontVec, GlyphId, PxScale, ScaleFont, point};
use tiny_skia::{
    FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, Paint, Path, PathBuilder,
    Pixmap, Point, Rect, SpreadMode, Stroke, Transform,
};

use crate::render::SIZE;
use crate::theme::{Rgb, Theme, luma};

/// From the edge of the panel to the tiles, and between tiles.
pub const EDGE: f32 = 16.0;
pub const GAP: f32 = 12.0;
/// The lowest a tile goes, clear of the rotation bar.
pub const FLOOR: f32 = SIZE as f32 - 18.0;
const TILE_R: f32 = 24.0;

/// How far apart in luma a tile may be from the background, and has to be
/// from the captions on it.
const TILE_LIFT: f32 = 0.1;
const CAPTION_CONTRAST: f32 = 0.38;

fn contrast(a: Rgb, b: Rgb) -> f32 {
    (luma(a) - luma(b)).abs()
}

/// The background of a tile: the theme's surface, lifted a little so tiles
/// stand out in themes that keep it close to the background, and toned
/// down in those where it's a color to draw in rather than on.
pub fn tile_color(theme: &Theme) -> Rgb {
    let lifted = mix(theme.surface, theme.foreground, 0.05);
    let lift = contrast(lifted, theme.background).max(f32::EPSILON);
    mix(theme.background, lifted, (TILE_LIFT / lift).min(1.0))
}

/// The color for names and captions: quieter than the values beside them,
/// but as close to the foreground as it takes to be read from a desk away.
pub fn caption_color(theme: &Theme) -> Rgb {
    let tile = tile_color(theme);
    (3..10)
        .map(|step| mix(theme.muted, theme.foreground, step as f32 / 10.0))
        .find(|&c| contrast(c, tile) >= CAPTION_CONTRAST)
        .unwrap_or(theme.foreground)
}

/// The theme's background or foreground, whichever shows best on `color`.
pub fn color_on(theme: &Theme, color: Rgb) -> Rgb {
    if contrast(theme.background, color) >= contrast(theme.foreground, color) {
        theme.background
    } else {
        theme.foreground
    }
}

/// A rounded panel that a group of readings sits on. What's drawn through
/// it (see `fill` and `sparkline`) is cut off at its rounded corners.
pub struct Tile {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    mask: Option<Mask>,
}

impl Tile {
    pub fn new(px: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Rgb) -> Self {
        rounded_rect(px, x, y, w, h, TILE_R, color);
        let mask = rounded_path(x, y, w, h, TILE_R).and_then(|path| {
            let mut mask = Mask::new(px.width(), px.height())?;
            mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
            Some(mask)
        });
        Self { x, y, w, h, mask }
    }

    /// Fills the part of the tile inside this rectangle.
    pub fn fill(&self, px: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, color: Rgb) {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            px.fill_rect(
                rect,
                &paint(color),
                Transform::identity(),
                self.mask.as_ref(),
            );
        }
    }

    /// A line through `points` with the area under it, down to the bottom
    /// of the tile, shaded in its color fading out toward the bottom.
    pub fn sparkline(&self, px: &mut Pixmap, points: &[(f32, f32)], width: f32, color: Rgb) {
        sparkline(
            px,
            points,
            self.y + self.h,
            width,
            color,
            self.mask.as_ref(),
        );
    }
}

pub fn fill(px: &mut Pixmap, color: Rgb) {
    px.fill(tiny_skia::Color::from_rgba8(color.0, color.1, color.2, 255));
}

pub fn rounded_rect(px: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: Rgb) {
    fill_rounded(px, x, y, w, h, r, &paint(color));
}

fn fill_rounded(px: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, paint: &Paint) {
    if let Some(path) = rounded_path(x, y, w, h, r) {
        px.fill_path(&path, paint, FillRule::Winding, Transform::identity(), None);
    }
}

fn rounded_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.min(w / 2.0).min(h / 2.0);
    let (right, bottom) = (x + w, y + h);
    // How far a quarter circle's control points are from its ends.
    let k = r * (1.0 - 0.5523);
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(right - r, y);
    pb.cubic_to(right - k, y, right, y + k, right, y + r);
    pb.line_to(right, bottom - r);
    pb.cubic_to(right, bottom - k, right - k, bottom, right - r, bottom);
    pb.line_to(x + r, bottom);
    pb.cubic_to(x + k, bottom, x, bottom - k, x, bottom - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + k, x + k, y, x + r, y);
    pb.close();
    pb.finish()
}

/// A horizontal meter: a pill-shaped `track`, filled from the left for
/// `fraction` (0..=1) of it.
#[allow(clippy::too_many_arguments)]
pub fn bar(px: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, fraction: f32, color: Rgb, track: Rgb) {
    rounded_rect(px, x, y, w, h, h / 2.0, track);
    if fraction > 0.0 {
        // Never narrower than the bar is tall, so the ends stay round.
        let filled = (fraction.min(1.0) * w).max(h);
        rounded_rect(px, x, y, filled, h, h / 2.0, color);
    }
}

/// An arc of the circle of radius `r` around (`cx`, `cy`), starting at
/// `start` degrees (0 is three o'clock, 90 is six) and running clockwise for
/// `sweep` degrees, stroked `width` wide with round ends.
#[allow(clippy::too_many_arguments)]
pub fn arc(
    px: &mut Pixmap,
    cx: f32,
    cy: f32,
    r: f32,
    start: f32,
    sweep: f32,
    width: f32,
    color: Rgb,
) {
    if sweep <= 0.0 {
        return;
    }
    let steps = (sweep / 2.0).ceil().max(1.0) as usize;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = (start + sweep * i as f32 / steps as f32).to_radians();
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    let Some(path) = pb.finish() else { return };
    stroke(px, &path, width, color, None);
}

/// Part of a disc around (`cx`, `cy`): from `start` degrees, clockwise for
/// `sweep`, between the radii `inner` and `outer`.
pub fn wedge(
    px: &mut Pixmap,
    (cx, cy): (f32, f32),
    (inner, outer): (f32, f32),
    start: f32,
    sweep: f32,
    color: Rgb,
) {
    let steps = (sweep / 2.0).ceil().max(1.0) as usize;
    let at = |r: f32, i: usize| {
        let a = (start + sweep * i as f32 / steps as f32).to_radians();
        (cx + r * a.cos(), cy + r * a.sin())
    };
    let mut pb = PathBuilder::new();
    let (x, y) = at(inner, 0);
    pb.move_to(x, y);
    for i in 0..=steps {
        let (x, y) = at(outer, i);
        pb.line_to(x, y);
    }
    for i in (0..=steps).rev() {
        let (x, y) = at(inner, i);
        pb.line_to(x, y);
    }
    pb.close();
    if let Some(path) = pb.finish() {
        px.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

/// A circular arrow, the usual sign for a reset: most of a circle of radius
/// `r` around (`cx`, `cy`), stroked `width` wide, with an arrowhead at its
/// end.
pub fn reset_icon(px: &mut Pixmap, cx: f32, cy: f32, r: f32, width: f32, color: Rgb) {
    let (start, sweep) = (-60.0_f32, 290.0_f32);
    arc(px, cx, cy, r, start, sweep, width, color);
    // The arrowhead sits on the circle at the arc's end, pointing along it
    // (clockwise).
    let end = (start + sweep).to_radians();
    let (x, y) = (cx + r * end.cos(), cy + r * end.sin());
    let (tx, ty) = (-end.sin(), end.cos());
    let (nx, ny) = (end.cos(), end.sin());
    let (len, half) = (width * 2.2, width * 1.7);
    let mut pb = PathBuilder::new();
    pb.move_to(x + tx * len, y + ty * len);
    pb.line_to(x + nx * half, y + ny * half);
    pb.line_to(x - nx * half, y - ny * half);
    pb.close();
    if let Some(path) = pb.finish() {
        px.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn sparkline(
    px: &mut Pixmap,
    points: &[(f32, f32)],
    floor: f32,
    width: f32,
    color: Rgb,
    mask: Option<&Mask>,
) {
    let [first, .., last] = points else { return };
    let line = |pb: &mut PathBuilder| {
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
    };
    let mut pb = PathBuilder::new();
    line(&mut pb);
    pb.line_to(last.0, floor);
    pb.line_to(first.0, floor);
    pb.close();
    let top = points.iter().map(|p| p.1).fold(floor, f32::min);
    if let Some(area) = pb.finish() {
        let mut fill = paint(color);
        let c = |a: u8| tiny_skia::Color::from_rgba8(color.0, color.1, color.2, a);
        if let Some(shader) = LinearGradient::new(
            Point::from_xy(0.0, top),
            Point::from_xy(0.0, floor),
            vec![GradientStop::new(0.0, c(110)), GradientStop::new(1.0, c(0))],
            SpreadMode::Pad,
            Transform::identity(),
        ) {
            fill.shader = shader;
        }
        px.fill_path(&area, &fill, FillRule::Winding, Transform::identity(), mask);
    }
    let mut pb = PathBuilder::new();
    line(&mut pb);
    if let Some(path) = pb.finish() {
        stroke(px, &path, width, color, mask);
    }
}

fn stroke(px: &mut Pixmap, path: &Path, width: f32, color: Rgb, mask: Option<&Mask>) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    px.stroke_path(path, &paint(color), &stroke, Transform::identity(), mask);
}

/// `a` blended toward `b` by `t` (0..=1).
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Rgb(m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Draws `s` horizontally centered on `cx` with its baseline at `baseline`.
pub fn text(
    px: &mut Pixmap,
    font: &FontVec,
    s: &str,
    size: f32,
    cx: f32,
    baseline: f32,
    color: Rgb,
) {
    text_aligned(px, font, s, size, cx, baseline, color, Align::Center);
}

/// Draws `s` with its baseline at `baseline`, starting at, centered on or
/// ending at `x` depending on `align`.
#[allow(clippy::too_many_arguments)]
pub fn text_aligned(
    px: &mut Pixmap,
    font: &FontVec,
    s: &str,
    size: f32,
    x: f32,
    baseline: f32,
    color: Rgb,
    align: Align,
) {
    let (glyphs, pen) = layout(font, s, size);
    let left = match align {
        Align::Left => x,
        Align::Center => x - pen / 2.0,
        Align::Right => x - pen,
    };
    let (w, h) = (px.width() as i32, px.height() as i32);
    let data = px.data_mut();
    for (id, offset) in glyphs {
        let glyph = id.with_scale_and_position(size, point(left + offset, baseline));
        let Some(outline) = font.outline_glyph(glyph) else {
            continue;
        };
        let bounds = outline.px_bounds();
        outline.draw(|gx, gy, coverage| {
            let (x, y) = (
                bounds.min.x as i32 + gx as i32,
                bounds.min.y as i32 + gy as i32,
            );
            if x < 0 || y < 0 || x >= w || y >= h {
                return;
            }
            let i = ((y * w + x) * 4) as usize;
            let a = coverage.clamp(0.0, 1.0);
            for (c, target) in [color.0, color.1, color.2].into_iter().enumerate() {
                let dst = data[i + c] as f32;
                data[i + c] = (dst + (target as f32 - dst) * a).round() as u8;
            }
        });
    }
}

/// How wide `s` is when drawn at `size`.
pub fn text_width(font: &FontVec, s: &str, size: f32) -> f32 {
    layout(font, s, size).1
}

/// The largest size up to `max` at which `s` is no wider than `width`.
pub fn fit_size(font: &FontVec, s: &str, max: f32, width: f32) -> f32 {
    max * (width / text_width(font, s, max).max(1.0)).min(1.0)
}

/// Splits `message` into lines no wider than `width` at `size`, breaking between
/// words (and inside a word too long for a line of its own).
pub fn wrap(font: &FontVec, message: &str, size: f32, width: f32) -> Vec<String> {
    let fits = |s: &str| text_width(font, s, size) <= width;
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in message.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if fits(&candidate) {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        for ch in word.chars() {
            line.push(ch);
            if !fits(&line) && line.chars().count() > 1 {
                line.pop();
                lines.push(std::mem::take(&mut line));
                line.push(ch);
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// `s` cut short with an ellipsis where it would run past `width` at
/// `size`; as it is if it fits.
pub fn ellipsize(font: &FontVec, s: &str, size: f32, width: f32) -> String {
    if text_width(font, s, size) <= width {
        return s.to_string();
    }
    let mut out: String = s.to_string();
    while out.pop().is_some() {
        let cut = format!("{}…", out.trim_end());
        if text_width(font, &cut, size) <= width {
            return cut;
        }
    }
    "…".into()
}

/// Each glyph's pen position relative to the start of the line, and the
/// line's total advance.
fn layout(font: &FontVec, s: &str, size: f32) -> (Vec<(GlyphId, f32)>, f32) {
    let scaled = font.as_scaled(PxScale::from(size));
    let mut glyphs = Vec::with_capacity(s.len());
    let mut pen = 0.0;
    let mut prev: Option<GlyphId> = None;
    for c in s.chars() {
        let id = font.glyph_id(c);
        if let Some(p) = prev {
            pen += scaled.kern(p, id);
        }
        glyphs.push((id, pen));
        pen += scaled.h_advance(id);
        prev = Some(id);
    }
    (glyphs, pen)
}

fn paint(color: Rgb) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.0, color.1, color.2, 255);
    paint.anti_alias = true;
    paint
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captions_show_on_tiles_whatever_the_theme() {
        let gray = |v| Rgb(v, v, v);
        // Background, surface, muted and foreground.
        for colors in [
            // Tokyo Night, with a dark muted color.
            [
                Rgb(0x1a, 0x1b, 0x26),
                Rgb(0x24, 0x28, 0x3b),
                Rgb(0x56, 0x5f, 0x89),
                Rgb(0xc0, 0xca, 0xf5),
            ],
            // Omarchy's White, whose surface and muted are the same gray.
            [gray(255), gray(0xc0), gray(0xc0), gray(0)],
            // Surface and background alike.
            [gray(0), gray(0), gray(0x40), gray(255)],
        ] {
            let [background, surface, muted, foreground] = colors;
            let theme = Theme {
                background,
                surface,
                muted,
                foreground,
                ..Theme::fallback()
            };
            let tile = tile_color(&theme);
            assert_ne!(tile, background);
            assert!(contrast(tile, background) <= TILE_LIFT + 0.01);
            assert!(contrast(caption_color(&theme), tile) >= CAPTION_CONTRAST);
        }
    }
}
