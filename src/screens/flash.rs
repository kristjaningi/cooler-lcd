//! A message sent with `cooler-lcd flash TEXT` (from a script or a
//! keybinding), shown in large type for one rotation.

use ab_glyph::FontVec;
use chrono::{DateTime, Local};
use tiny_skia::Pixmap;

use super::Screen;
use crate::draw::{EDGE, FLOOR, Tile, color_on, ellipsize, fill, text, wrap};
use crate::render::SIZE;
use crate::theme::{Rgb, Theme};

const WIDTH: f32 = SIZE as f32 - 2.0 * 40.0;
/// The tallest the message, and any icon, can be.
const HEIGHT: f32 = 380.0;
const ICON_SIZE: f32 = 120.0;
const ICON_H: f32 = 116.0;
/// Text sizes to try, largest first, until the message fits in `MAX_LINES`.
const SIZES: [f32; 6] = [84.0, 68.0, 54.0, 44.0, 36.0, 30.0];
const MAX_LINES: usize = 6;
const LINE_SPACING: f32 = 1.1;
/// Above this size, a word too long for a line means a smaller size rather
/// than breaking it.
const WHOLE_BELOW: f32 = 36.0;

pub struct Flash {
    message: String,
    color: Option<Rgb>,
    icon: Option<String>,
    drawn: bool,
}

impl Flash {
    pub fn new(message: String, color: Option<Rgb>, icon: Option<String>) -> Self {
        Self {
            message,
            color,
            icon,
            drawn: false,
        }
    }
}

impl Screen for Flash {
    fn update(&mut self, _now: DateTime<Local>) -> bool {
        !std::mem::replace(&mut self.drawn, true)
    }

    fn draw(&self, px: &mut Pixmap, theme: &Theme) {
        fill(px, theme.background);
        let accent = self.color.unwrap_or(theme.accent);
        // Solid color, to be noticed from the corner of an eye.
        let (w, h) = (SIZE as f32 - 2.0 * EDGE, FLOOR - EDGE);
        Tile::new(px, EDGE, EDGE, w, h, accent);
        let ink = color_on(theme, accent);

        let icon_h = if self.icon.is_some() { ICON_H } else { 0.0 };
        let (size, lines) = fit(&theme.font, &self.message, icon_h);
        let line_h = size * LINE_SPACING;
        let block = lines.len() as f32 * line_h + icon_h;
        let c = SIZE as f32 / 2.0;
        let mut top = EDGE + (h - block) / 2.0;
        if let Some(icon) = &self.icon {
            text(px, &theme.font, icon, ICON_SIZE, c, top + 84.0, ink);
            top += icon_h;
        }
        for (i, line) in lines.iter().enumerate() {
            let baseline = top + i as f32 * line_h + size * 0.8;
            text(px, &theme.font, line, size, c, baseline, ink);
        }
    }
}

/// The largest size at which the message wraps into at most `MAX_LINES`,
/// and its lines; the smallest size cuts it off with an ellipsis.
fn fit(font: &FontVec, message: &str, icon_h: f32) -> (f32, Vec<String>) {
    let words = message.split_whitespace().collect::<Vec<_>>().join(" ");
    for size in SIZES {
        let lines = wrap(font, message, size, WIDTH);
        // Large type is for messages whose words fit on a line whole.
        let whole = size <= WHOLE_BELOW || lines.join(" ") == words;
        let height = lines.len() as f32 * size * LINE_SPACING + icon_h;
        if whole && lines.len() <= MAX_LINES && height <= HEIGHT {
            return (size, lines);
        }
    }
    let size = SIZES[SIZES.len() - 1];
    let mut lines = wrap(font, message, size, WIDTH);
    lines.truncate(MAX_LINES);
    if let Some(last) = lines.last_mut() {
        *last = ellipsize(font, &format!("{last}…"), size, WIDTH);
    }
    (size, lines)
}
