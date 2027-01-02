//! The contour Widget (D100): the song as a calm topographic map. The sound is split into seven parts, bass to treble,
//! each a hill with its own place on a plain that never changes; thin lines join the points of equal height, so more
//! sound is more and tighter rings, and quiet leaves a few wide ones. Every fourth line is brighter, as on a map, and a
//! ▲ marks a high hill's top. Paused, the hills sink and the plain is left, exactly still.

use crate::app::App;
use crate::dots::Dots;
use crate::pace::Steps;
use crate::theme::Theme;
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use singularity_proto::{PlayStatus, SpectrumFrame};
use std::time::Instant;

/// The parts the sound is split into.
const PARTS: usize = 7;
/// The spectrum bands the parts share, evenly (the last few hold little but hiss).
const BANDS: usize = 60;

/// One part's hill: where it stands along and across the map (shares of its long and its short side), how wide it is
/// (a share of the short side) and how much it is stretched along the map.
struct Hill {
    along: f32,
    across: f32,
    radius: f32,
    stretch: f32,
}

const fn hill(place: u8, across: f32, radius: f32, stretch: f32) -> Hill {
    Hill { along: (place as f32 + 0.5) / PARTS as f32, across, radius, stretch }
}

/// Bass to treble; neighbours in the sound stand apart on the map.
const HILLS: [Hill; PARTS] = [
    hill(3, 0.55, 0.34, 0.85),
    hill(0, 0.30, 0.27, 0.93),
    hill(5, 0.72, 0.24, 1.24),
    hill(1, 0.25, 0.22, 1.12),
    hill(6, 0.66, 0.19, 0.85),
    hill(2, 0.74, 0.17, 1.04),
    hill(4, 0.32, 0.15, 1.06),
];

/// A part this quiet in a pause has sunk into the plain.
const SUNK: f32 = 0.012;
/// A hill gets its ▲ above the first, and keeps it down to the second, so it doesn't flicker.
const SUMMIT: (f32, f32) = (0.45, 0.35);
/// The longest step the map takes at once.
const LONGEST: f32 = 1.0;

/// The map's state across frames.
#[derive(Default)]
pub struct State {
    steps: Steps,
    /// each part's loudness, eased (0..=1)
    parts: [f32; PARTS],
    /// a beat's lift of the bass hill, fading
    beat: f32,
    /// how far the land has drifted, in seconds of music
    drift: f32,
    summits: [bool; PARTS],
    map: Map,
}

/// Draws the map in `r`, inside its Pane's frame.
pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    let dt = app.contour.steps.next(Instant::now());
    draw_after(buf, r, app, th, dt);
}

/// [`draw`], `dt` seconds after the last step (None: the same map again).
fn draw_after(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme, dt: Option<f32>) {
    if r.width < 4 || r.height < 2 {
        return;
    }
    let playing = matches!(app.playback.status, PlayStatus::Playing | PlayStatus::Buffering);
    let sound = app.meters.frame.as_ref().filter(|f| playing && !f.bands.is_empty());
    let aspect = app.cell_px.map_or(2.0, |(w, h)| (h / w) as f32);
    let State { parts, beat, drift, summits, map, .. } = &mut app.contour;
    let resized = map.fit(r, aspect);
    let moved = dt.is_some_and(|dt| step(parts, beat, drift, sound, dt.min(LONGEST)));
    if resized || moved {
        for (on, a) in summits.iter_mut().zip(*parts) {
            *on = a > if *on { SUMMIT.1 } else { SUMMIT.0 };
        }
        map.survey(parts, *beat, *drift, summits);
    }
    map.put(buf, r, th);
}

/// The hills `dt` seconds on: up fast, down slowly. False at rest, when nothing moved.
fn step(parts: &mut [f32; PARTS], beat: &mut f32, drift: &mut f32, sound: Option<&SpectrumFrame>, dt: f32) -> bool {
    if sound.is_none() && parts.iter().all(|a| *a == 0.0) {
        return false;
    }
    for (k, a) in parts.iter_mut().enumerate() {
        let to = sound.map_or(0.0, |f| part(&f.bands, k));
        *a += (to - *a) * (1.0 - (-dt * if to > *a { 7.0 } else { 1.7 }).exp());
    }
    *beat *= (-dt * 5.0).exp();
    if let Some(f) = sound {
        *drift += dt * (0.25 + 0.5 * f.level as f32 / 255.0);
        if f.beat {
            *beat = 1.0;
        }
    } else if parts.iter().all(|a| *a < SUNK) {
        *parts = [0.0; PARTS];
        *beat = 0.0;
    }
    true
}

/// How loud part `k` of the sound is.
fn part(bands: &[u8], k: usize) -> f32 {
    let n = bands.len().min(BANDS);
    let own = &bands[k * n / PARTS..((k + 1) * n / PARTS).max(k * n / PARTS + 1).min(n)];
    own.iter().map(|b| *b as f32).sum::<f32>() / own.len().max(1) as f32 / 255.0
}

/// The map as drawn. Heights are worked out on a coarse grid and joined up in between.
#[derive(Default)]
struct Map {
    /// what it was made for
    size: (u16, u16),
    aspect: f32,
    /// grid points across and down, and the dots between two of them
    grid: (usize, usize),
    every: usize,
    /// taller than wide: the hills stand in a column instead of a row
    tall: bool,
    /// the map's long side over its short side
    long: f32,
    /// each grid point's place (along, across), bent a little so that no hill is round
    places: Vec<(f32, f32)>,
    /// the same, swayed
    swayed: Vec<(f32, f32)>,
    /// how far apart grid points are, across and down
    spacing: (f32, f32),
    /// each grid point's height on the plain, and now
    plain: Vec<f32>,
    heights: Vec<f32>,
    /// the height between two lines
    interval: f32,
    /// the row of dots being joined up and the one under it, as the number of the line below each dot
    row: Vec<i16>,
    under: Vec<i16>,
    lines: Dots,
    /// each cell's brightness (its brightest line's)
    tones: Vec<f32>,
    /// the cells with a ▲
    summits: Vec<(u16, u16)>,
}

impl Map {
    /// Make it the size of `r`; whether it wasn't.
    fn fit(&mut self, r: Rect, aspect: f32) -> bool {
        if self.size == (r.width, r.height) && self.aspect == aspect {
            return false;
        }
        (self.size, self.aspect) = ((r.width, r.height), aspect);
        let (w, h) = (r.width as usize * 2, r.height as usize * 4);
        // (a dot is half a cell wide and a quarter of one tall)
        let (wide, high) = (w as f32 * 2.0 / aspect, h as f32);
        let short = wide.min(high);
        self.tall = high > wide;
        self.long = wide.max(high) / short;
        self.every = if short <= 48.0 { 1 } else { 2 };
        self.interval = if short <= 48.0 { 0.42 } else { 0.15 };
        self.grid = (w / self.every + 2, h / self.every + 2);
        let n = self.every as f32;
        self.spacing = (n * 2.0 / aspect / short, n / short);
        self.places.clear();
        self.plain.clear();
        for gy in 0..self.grid.1 {
            for gx in 0..self.grid.0 {
                let (x, y) = (gx as f32 * self.spacing.0, gy as f32 * self.spacing.1);
                let (x, y) = if self.tall { (y, x) } else { (x, y) };
                self.places.push((x + 0.03 * (11.0 * y + 4.0 * x + 4.41).sin(), y + 0.03 * (9.0 * x - 5.0 * y + 2.35).sin()));
                self.plain.push(0.42 + 0.34 * (2.3 * x + 2.58).sin() * (3.1 * y + 3.52).sin() + 0.22 * (4.7 * x + 2.0 * y + 4.43).sin() * (5.3 * y + 5.74).cos());
            }
        }
        true
    }

    /// Raise the hills on the plain and draw the lines.
    fn survey(&mut self, parts: &[f32; PARTS], beat: f32, drift: f32, summits: &[bool; PARTS]) {
        self.raise(parts, beat, drift);
        self.trace();
        self.summits.clear();
        if self.size.1 >= 10 {
            for (k, _) in summits.iter().enumerate().filter(|(_, on)| **on) {
                self.summits.extend(self.top(k, drift));
            }
        }
    }

    /// Where hill `k` stands now.
    fn stands(&self, k: usize, drift: f32) -> (f32, f32) {
        let (h, k) = (&HILLS[k], k as f32);
        (h.along * self.long + 0.05 * (0.5 * drift + 1.7 * k).sin(), h.across + 0.05 * (0.43 * drift + 2.3 * k).cos())
    }

    fn raise(&mut self, parts: &[f32; PARTS], beat: f32, drift: f32) {
        self.heights.clone_from(&self.plain);
        if parts.iter().all(|a| *a == 0.0) {
            return;
        }
        self.sway(drift);
        for (k, a) in parts.iter().enumerate().filter(|(_, a)| **a > 0.0) {
            let (along, across) = self.stands(k, drift);
            let tall = a.powf(1.4) * (1.25 + if k == 0 { 0.25 * beat } else { 0.0 });
            let radius = HILLS[k].radius * (0.8 + 0.35 * a);
            let (nx, ny) = (1.0 / (radius * HILLS[k].stretch), 1.0 / radius);
            for (z, (x, y)) in self.heights.iter_mut().zip(&self.swayed) {
                let (dx, dy) = ((x - along) * nx, (y - across) * ny);
                let d = dx * dx + dy * dy;
                // (further out it's under a thousandth)
                if d < 7.0 {
                    *z += tall * (-d).exp();
                }
            }
        }
    }

    /// The land sways slowly under the hills, so the lines are never quite still while the music plays.
    fn sway(&mut self, drift: f32) {
        let along = |across: f32| 0.06 * (5.0 * across + 0.96 + 0.30 * drift).sin();
        let across = |along: f32| 0.06 * (4.0 * along + 0.68 - 0.24 * drift).sin();
        let (gw, _) = self.grid;
        let (dx, dy) = self.spacing;
        // by column and by row: a map taller than wide lies on its side
        let columns: Vec<f32> = (0..gw).map(|gx| if self.tall { along(gx as f32 * dx) } else { across(gx as f32 * dx) }).collect();
        self.swayed.clear();
        for (gy, places) in self.places.chunks(gw).enumerate() {
            let row = if self.tall { across(gy as f32 * dy) } else { along(gy as f32 * dy) };
            self.swayed.extend(places.iter().zip(&columns).map(|((x, y), column)| if self.tall { (x + column, y + row) } else { (x + row, y + column) }));
        }
    }

    /// The lines: a dot wherever the land on its right or below it is on another step.
    fn trace(&mut self) {
        let (w, h) = (self.size.0 as usize * 2, self.size.1 as usize * 4);
        self.lines.clear(Rect::new(0, 0, self.size.0, self.size.1));
        self.tones.clear();
        self.tones.resize(self.size.0 as usize * self.size.1 as usize, 0.0);
        let mut row = std::mem::take(&mut self.row);
        let mut under = std::mem::take(&mut self.under);
        self.levels(0, w, &mut row);
        for y in 0..h {
            self.levels(y + 1, w, &mut under);
            for x in 0..w {
                let here = row[x];
                let level = if row[x + 1] != here {
                    here.max(row[x + 1])
                } else if under[x] != here {
                    here.max(under[x])
                } else {
                    continue;
                };
                self.lines.set(x, y);
                let tone = self.tone(level);
                let cell = &mut self.tones[y / 4 * self.size.0 as usize + x / 2];
                *cell = cell.max(tone);
            }
            std::mem::swap(&mut row, &mut under);
        }
        (self.row, self.under) = (row, under);
    }

    /// The step each dot of row `y` is on, one dot more than fits.
    fn levels(&self, y: usize, w: usize, out: &mut Vec<i16>) {
        let (gw, n) = (self.grid.0, self.every);
        let at = y / n * gw;
        let (a, b) = (&self.heights[at..at + gw], &self.heights[at + gw..at + 2 * gw]);
        let t = (y % n) as f32 / n as f32;
        out.clear();
        out.extend((0..=w).map(|x| {
            let (g, s) = (x / n, (x % n) as f32 / n as f32);
            let z = |i: usize| a[i] + (b[i] - a[i]) * t;
            ((z(g) * (1.0 - s) + z(g + 1) * s) / self.interval).floor() as i16
        }));
    }

    /// How bright line `level` is: brighter with the height, every fourth one twice as bright as the ones between.
    fn tone(&self, level: i16) -> f32 {
        let t = (0.10 + level as f32 * self.interval * 0.58).clamp(0.0, 1.0);
        if level % 4 == 0 { t } else { t * 0.55 }
    }

    /// The cell hill `k`'s top is in, if it has one of its own (not on the way up to a higher neighbour).
    fn top(&self, k: usize, drift: f32) -> Option<(u16, u16)> {
        let (along, across) = self.stands(k, drift);
        let (x, y) = if self.tall { (across, along) } else { (along, across) };
        let (gx, gy) = ((x / self.spacing.0) as i32, (y / self.spacing.1) as i32);
        let reach = 12 / self.every as i32;
        let (gw, gh) = (self.grid.0 as i32, self.grid.1 as i32);
        let near = |c: i32, n: i32| (c - reach).max(0)..=(c + reach).min(n - 1);
        let at = |x: i32, y: i32| self.heights[(y * gw + x) as usize];
        let (x, y) = near(gy, gh).flat_map(|y| near(gx, gw).map(move |x| (x, y))).max_by(|a, b| at(a.0, a.1).total_cmp(&at(b.0, b.1)))?;
        let inside = |c: i32, r: std::ops::RangeInclusive<i32>| c > *r.start() && c < *r.end();
        let cell = ((x as usize * self.every / 2) as u16, (y as usize * self.every / 4) as u16);
        (inside(x, near(gx, gw)) && inside(y, near(gy, gh)) && cell.0 < self.size.0 && cell.1 < self.size.1).then_some(cell)
    }

    fn put(&self, buf: &mut Buffer, r: Rect, th: &Theme) {
        self.lines.put(buf, r, |cx, cy| th.ramp_at(self.tones[cy * r.width as usize + cx]));
        for (x, y) in &self.summits {
            text(buf, r.x + x, r.y + y, 1, "▲", th.s(th.ramp_at(1.0)));
        }
    }
}

#[cfg(test)]
mod tests;
