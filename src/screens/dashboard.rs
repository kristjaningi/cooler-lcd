//! The dashboard, built for reading from across the desk: the clock and
//! date, then a tile each for the CPU and GPU with the temperature as large
//! as fits, the load above it and the last ten minutes of temperatures
//! running along the bottom. Memory and GPU power share the last row. The
//! CPU is drawn in the accent color and the GPU in cyan throughout; a hot
//! one turns its whole tile yellow, then red.

use chrono::{DateTime, Local};
use tiny_skia::Pixmap;

use super::Screen;
use super::sensors::{HISTORY, Readings, Sample, Sensors};
use crate::clock::Stamp;
use crate::draw::{
    Align, EDGE, FLOOR, GAP, Tile, bar, caption_color, fill, fit_size, mix, text_aligned,
    text_width, tile_color,
};
use crate::render::SIZE;
use crate::theme::{Rgb, Theme};

/// A temperature at or above `HOT` takes over the panel; it has to drop
/// below `COOL` before it can again, so hovering at the line doesn't flap.
const HOT: f32 = 85.0;
const COOL: f32 = 75.0;

const RIGHT: f32 = SIZE as f32 - EDGE;
/// Two tiles side by side.
const TILE_W: f32 = (RIGHT - EDGE - GAP) / 2.0;
const PAD: f32 = 18.0;
const CLOCK_SIZE: f32 = 128.0;
const CLOCK_BASELINE: f32 = 98.0;
const DATE_SIZE: f32 = 36.0;
/// The CPU and GPU tiles.
const TEMPS_Y: f32 = 120.0;
const TEMPS_H: f32 = 238.0;
const TEMP_SIZE: f32 = 120.0;
/// The memory and power tiles, under them.
const METERS_Y: f32 = TEMPS_Y + TEMPS_H + GAP;
const METERS_H: f32 = FLOOR - METERS_Y;
const CAPTION_SIZE: f32 = 30.0;
const VALUE_SIZE: f32 = 40.0;
const LOAD_H: f32 = 8.0;
const METER_H: f32 = 12.0;
/// The least the trend spans top to bottom, in °C, so noise stays flat.
const TREND_SPAN: f32 = 14.0;
/// Chart points per history, so it's redrawn when a line visibly moves.
const CHART_STEPS: usize = 60;

/// Everything visible; the screen is redrawn only when this changes.
#[derive(PartialEq)]
struct Content {
    time: String,
    weekday: String,
    date: String,
    /// CPU, then GPU: temperature in °C and load in percent.
    temps: [Option<i32>; 2],
    loads: [Option<u32>; 2],
    mem: Option<u32>,
    /// Watts, and the percentage of the GPU's limit that is.
    power: Option<u32>,
    power_share: Option<u32>,
    /// CPU and GPU temperature history, `CHART_STEPS` buckets old to new.
    chart: [Vec<Option<i32>>; 2],
}

pub struct Dashboard {
    sensors: Sensors,
    content: Option<Content>,
    /// CPU and GPU currently over `HOT` (until they drop below `COOL`).
    hot: [bool; 2],
}

impl Dashboard {
    pub fn new() -> Self {
        Self {
            sensors: Sensors::new(),
            content: None,
            hot: [false; 2],
        }
    }
}

impl Screen for Dashboard {
    fn update(&mut self, now: DateTime<Local>) -> bool {
        let r: Readings = self.sensors.readings();
        let percent = |f: Option<f32>| f.map(|f| (f * 100.0).round() as u32);
        let content = Content {
            time: now.format("%H:%M").to_string(),
            weekday: now.format("%a").to_string().to_uppercase(),
            date: now.format("%-d %b").to_string().to_uppercase(),
            temps: [r.cpu_temp, r.gpu_temp].map(|t| t.map(|t| t.round() as i32)),
            loads: [percent(r.cpu_load), percent(r.gpu_load)],
            mem: percent(r.mem.map(|(used, total)| used as f32 / total.max(1) as f32)),
            power: r.gpu_power.map(|w| w.round() as u32),
            power_share: percent(
                r.gpu_power
                    .zip(r.gpu_power_limit.filter(|&limit| limit > 0.0))
                    .map(|(w, limit)| w / limit),
            ),
            chart: self.sensors.with_history(|h| chart(h, Stamp::now())),
        };
        let changed = self.content.as_ref() != Some(&content);
        self.content = Some(content);
        changed
    }

    fn alerts(&mut self, _now: DateTime<Local>) -> Vec<String> {
        let (cpu, gpu) = self.sensors.temps();
        for (hot, temp) in self.hot.iter_mut().zip([cpu, gpu]) {
            *hot = hot_now(*hot, temp);
        }
        ["CPU", "GPU"]
            .into_iter()
            .zip(self.hot)
            .filter(|(_, hot)| *hot)
            .map(|(label, _)| format!("{label} over {HOT:.0}°"))
            .collect()
    }

    fn loading(&self) -> bool {
        !self.sensors.ready()
    }

    fn draw(&self, px: &mut Pixmap, theme: &Theme) {
        let Some(c) = &self.content else { return };
        fill(px, theme.background);

        // Clock on the left, the date stacked on the right.
        let mut put = |s: &str, size, x, baseline, color, align| {
            text_aligned(px, &theme.font, s, size, x, baseline, color, align);
        };
        let (left, right) = (EDGE - 2.0, RIGHT - 4.0);
        // Measured with zeros, so it stays the same size as the time changes.
        let room = right - left - text_width(&theme.font, &c.date, DATE_SIZE) - 20.0;
        let clock = fit_size(&theme.font, "00:00", CLOCK_SIZE, room);
        let ink = theme.foreground;
        put(&c.time, clock, left, CLOCK_BASELINE, ink, Align::Left);
        let above = CLOCK_BASELINE - 46.0;
        put(
            &c.weekday,
            DATE_SIZE,
            right,
            above,
            theme.accent,
            Align::Right,
        );
        put(
            &c.date,
            DATE_SIZE,
            right,
            CLOCK_BASELINE,
            caption_color(theme),
            Align::Right,
        );

        let second = EDGE + TILE_W + GAP;
        for (i, (x, label, color)) in [(EDGE, "CPU", theme.accent), (second, "GPU", theme.cyan)]
            .into_iter()
            .enumerate()
        {
            draw_temp(
                px,
                theme,
                x,
                label,
                color,
                c.temps[i],
                c.loads[i],
                &c.chart[i],
            );
        }
        let quiet = caption_color(theme);
        let mem = c.mem.map(|m| format!("{m}%"));
        draw_meter(px, theme, EDGE, "RAM", mem, c.mem, quiet);
        let power = c.power.map(|w| format!("{w}W"));
        draw_meter(px, theme, second, "POWER", power, c.power_share, theme.cyan);
    }
}

/// A processor's tile: its name and load along the top, the temperature
/// under them, and the trend behind the lower part, out to the edges.
#[allow(clippy::too_many_arguments)]
fn draw_temp(
    px: &mut Pixmap,
    theme: &Theme,
    x: f32,
    label: &str,
    color: Rgb,
    temp: Option<i32>,
    load: Option<u32>,
    trend: &[Option<i32>],
) {
    let warm = temp.and_then(|t| warning(theme, t));
    let color = warm.unwrap_or(color);
    let base = tile_color(theme);
    let base = warm.map_or(base, |w| mix(base, w, 0.2));
    let tile = Tile::new(px, x, TEMPS_Y, TILE_W, TEMPS_H, base);
    let (left, right) = (x + PAD, x + TILE_W - PAD);

    let floor = TEMPS_Y + TEMPS_H;
    let points = trend_points(trend, x, x + TILE_W, floor - 70.0, floor - 14.0);
    tile.sparkline(px, &points, 4.0, color);

    let mut put = |s: &str, size, x, baseline, color, align| {
        text_aligned(px, &theme.font, s, size, x, baseline, color, align);
    };
    let caption_y = TEMPS_Y + 36.0;
    let quiet = caption_color(theme);
    put(label, CAPTION_SIZE, left, caption_y, quiet, Align::Left);
    let share = load.map_or("--".into(), |l| format!("{l}%"));
    let ink = theme.foreground;
    put(&share, CAPTION_SIZE, right, caption_y, ink, Align::Right);

    let value = temp.map_or("--".into(), |t| format!("{t}°"));
    let size = fit_size(&theme.font, &value, TEMP_SIZE, right - left + 8.0);
    let baseline = TEMPS_Y + 142.0;
    let ink = if warm.is_some() { color } else { ink };
    put(&value, size, left - 4.0, baseline, ink, Align::Left);

    bar(
        px,
        left,
        TEMPS_Y + 50.0,
        right - left,
        LOAD_H,
        load.unwrap_or(0) as f32 / 100.0,
        color,
        mix(base, theme.foreground, 0.1),
    );
}

/// A small tile with one reading and, when it's known how much of the most
/// it can be that is, a bar under it.
fn draw_meter(
    px: &mut Pixmap,
    theme: &Theme,
    x: f32,
    label: &str,
    value: Option<String>,
    percent: Option<u32>,
    color: Rgb,
) {
    let base = tile_color(theme);
    Tile::new(px, x, METERS_Y, TILE_W, METERS_H, base);
    let (left, right) = (x + PAD, x + TILE_W - PAD);
    let baseline = METERS_Y + 48.0;
    let mut put = |s: &str, size, x, color, align| {
        text_aligned(px, &theme.font, s, size, x, baseline, color, align);
    };
    put(label, CAPTION_SIZE, left, caption_color(theme), Align::Left);
    let value = value.unwrap_or("--".into());
    put(&value, VALUE_SIZE, right, theme.foreground, Align::Right);
    bar(
        px,
        left,
        METERS_Y + METERS_H - 16.0 - METER_H,
        right - left,
        METER_H,
        percent.unwrap_or(0) as f32 / 100.0,
        color,
        mix(base, theme.foreground, 0.1),
    );
}

/// The color a temperature is shown in when it's high enough to notice.
fn warning(theme: &Theme, t: i32) -> Option<Rgb> {
    match t {
        80.. => Some(theme.red),
        70.. => Some(theme.yellow),
        _ => None,
    }
}

/// Whether a sensor counts as hot, given whether it did a moment ago. A
/// missing reading clears it.
fn hot_now(was_hot: bool, temp: Option<f32>) -> bool {
    match temp {
        Some(t) if t >= HOT => true,
        Some(t) if was_hot => t >= COOL,
        _ => false,
    }
}

/// Where a temperature history runs between `left` and `right`, its middle
/// halfway from `top` to `floor`, on a scale of its own.
fn trend_points(
    series: &[Option<i32>],
    left: f32,
    right: f32,
    top: f32,
    floor: f32,
) -> Vec<(f32, f32)> {
    let known = || series.iter().flatten().copied();
    let (Some(lo), Some(hi)) = (known().min(), known().max()) else {
        return Vec::new();
    };
    let mid = (lo + hi) as f32 / 2.0;
    let span = ((hi - lo) as f32).max(TREND_SPAN);
    let step = (right - left) / (series.len().max(2) - 1) as f32;
    series
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let f = ((*t)? as f32 - mid) / span + 0.5;
            Some((left + step * i as f32, floor - f * (floor - top)))
        })
        .collect()
}

/// The history in `CHART_STEPS` buckets across the last `HISTORY`, each the
/// latest reading in it, rounded to whole degrees.
fn chart(history: &std::collections::VecDeque<Sample>, now: Stamp) -> [Vec<Option<i32>>; 2] {
    let mut out = [vec![None; CHART_STEPS], vec![None; CHART_STEPS]];
    let span = HISTORY.as_secs_f32();
    for &(at, cpu, gpu) in history {
        let age = now.saturating_duration_since(at).as_secs_f32();
        let i = ((1.0 - age / span) * (CHART_STEPS - 1) as f32).round();
        if i < 0.0 {
            continue;
        }
        let i = i as usize;
        out[0][i] = cpu.map(|t| t.round() as i32).or(out[0][i]);
        out[1][i] = gpu.map(|t| t.round() as i32).or(out[1][i]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn hot_has_hysteresis() {
        assert!(!hot_now(false, Some(84.0)));
        assert!(hot_now(false, Some(85.0)));
        assert!(hot_now(true, Some(80.0)), "stays hot until it cools");
        assert!(!hot_now(true, Some(74.0)));
        assert!(!hot_now(true, None));
    }

    #[test]
    fn charts_history_by_age() {
        // Ahead of the clock, so the samples before it can't predate boot.
        let now = Stamp::now() + HISTORY * 2;
        let ago = |age: Duration| now.checked_sub(age).unwrap();
        let history = [
            (ago(HISTORY), Some(40.0), None),
            (ago(HISTORY / 2), Some(50.4), Some(60.0)),
            (now, Some(70.0), Some(65.0)),
        ]
        .into_iter()
        .collect();
        let [cpu, gpu] = chart(&history, now);
        assert_eq!(cpu[0], Some(40));
        assert_eq!(cpu[CHART_STEPS / 2], Some(50));
        assert_eq!(cpu[CHART_STEPS - 1], Some(70));
        assert_eq!(gpu[0], None);
        assert_eq!(cpu.iter().flatten().count(), 3);
        // Too old to show.
        let old = [(ago(HISTORY + Duration::from_secs(30)), Some(1.0), None)]
            .into_iter()
            .collect();
        assert!(chart(&old, now)[0].iter().all(Option::is_none));
    }
}
