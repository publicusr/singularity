//! Sand on a plate that sounds (D110, a trial): fine grains lying in one of four even figures, loosened by the music's
//! loudness. They stream to the next figure on a click or `a`, and now and then by themselves while music plays. Paused,
//! every grain comes to rest; with nothing playing it is a still lattice.
//!
//! On the pixel tier the grains are one small picture, a texel each (the terminal scales it up); in cells the figure is
//! a thin braille line with the loose grains around it.

use crate::app::{App, Hit};
use crate::dots;
use crate::pace::Steps;
use crate::theme::{Rgb, Theme};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use singularity_proto::PlayStatus;
use std::f32::consts::PI;
use std::time::Instant;

/// Its Visual's id on the pixel tier (the hole is 1, the idle takeover 2, glow 3, karaoke's ball 4).
const SAND_ID: u32 = 5;
/// Rings in diamonds, rings in squares, stars, a lattice: the sum of two standing waves (how often each goes up and
/// across, and its sign).
const FIGURES: [(f32, f32, f32); 4] = [(4.0, 8.0, 1.0), (2.0, 6.0, 1.0), (2.0, 6.0, -1.0), (0.0, 4.0, 1.0)];
const LATTICE: usize = 3;
/// How long the grains take to the next figure, and how long music plays before they go by themselves, in seconds.
const TURN: f32 = 1.4;
const STAYS: f32 = 45.0;
/// No step is longer than this, in seconds.
const LONGEST: f32 = 0.1;

#[derive(Default)]
pub struct State {
    steps: Steps,
    /// columns, rows, whether in pixels, and a picture's texels
    of: (u16, u16, bool, u32, u32),
    figure: usize,
    /// nothing plays: the lattice
    idle: bool,
    grains: Vec<Grain>,
    /// the figure's own line, in braille dots (the cell tier)
    line: Vec<(u16, u16)>,
    /// how far the grains are on their way to the next figure, 0..1
    turn: Option<f32>,
    /// music since the last turn
    stayed: f32,
    /// how restless the grains are
    stir: f32,
    dice: Dice,
    /// the colours the picture on screen was drawn in
    colours: Option<(Rgb, Rgb)>,
}

/// One grain: places are in plate heights, from the plate's middle across and its top down.
struct Grain {
    from: (f32, f32),
    home: (f32, f32),
    /// where it has been shaken to, from its place
    off: (f32, f32),
    /// the loudness that loosens it, its place on the Theme's ramp, and how late it sets off on a turn
    loose: f32,
    shade: f32,
    late: f32,
}

/// Cheap random numbers (xorshift): thousands a step.
struct Dice(u32);

impl Default for Dice {
    fn default() -> Dice {
        Dice(0x9e37_79b9)
    }
}

impl Dice {
    /// 0..1
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
    /// About a bell curve, most of it within ±1.
    fn bell(&mut self) -> f32 {
        (self.roll() + self.roll() + self.roll() - 1.5) * 2.0
    }
}

/// The plate's swing at `x`, `y` in figure `k`, and which way it grows.
fn swing(k: usize, x: f32, y: f32) -> (f32, f32, f32) {
    let (n, m, s) = FIGURES[k];
    let ((snx, cnx), (smy, cmy)) = ((n * PI * x).sin_cos(), (m * PI * y).sin_cos());
    let ((smx, cmx), (sny, cny)) = ((m * PI * x).sin_cos(), (n * PI * y).sin_cos());
    (cnx * cmy + s * cmx * cny, -PI * (n * snx * cmy + s * m * smx * cny), -PI * (m * cnx * smy + s * n * cmx * sny))
}

/// Where a grain dropped at `p` comes to lie: on the nearest line that doesn't swing.
fn settle(k: usize, p: (f32, f32)) -> (f32, f32) {
    let (mut x, mut y) = (p.0 + 0.5, p.1);
    for _ in 0..18 {
        let (v, gx, gy) = swing(k, x, y);
        let f = v / (gx * gx + gy * gy + 3.0) * 0.55;
        (x, y) = (x - f * gx, y - f * gy);
    }
    (x - 0.5, y)
}

impl State {
    /// A plate for `of`, its grains lying in the figure.
    fn lay(&mut self, of: (u16, u16, bool, u32, u32)) {
        self.of = of;
        self.turn = None;
        let (cols, rows) = (of.0 as f32, of.1 as f32);
        if rows < 10.0 && self.figure != LATTICE {
            self.figure = 1;
        }
        let wide = if of.2 { of.3 as f32 / of.4 as f32 } else { cols * 2.0 / (rows * 4.0) };
        let n = if of.2 { (of.3 * of.4) as f32 / 8.5 } else { cols * rows * 3.0 };
        let mut dice = Dice::default();
        self.grains = (0..(n as usize).clamp(400, 26_000))
            .map(|_| {
                let at = settle(self.figure, ((dice.roll() - 0.5) * (wide + 0.2), dice.roll() * 1.1 - 0.05));
                let home = (at.0 + dice.bell() * 0.0025, at.1 + dice.bell() * 0.0025);
                let shade = if dice.roll() < 0.1 { 0.85 } else { 0.3 + 0.32 * dice.roll() };
                Grain { from: home, home, off: (0.0, 0.0), loose: dice.roll(), shade, late: dice.roll() * 0.7 }
            })
            .collect();
        self.dice = dice;
        self.trace();
    }

    /// The figure's line in braille dots, a dot wide: where the swing changes its sign.
    fn trace(&mut self) {
        self.line.clear();
        if self.of.2 {
            return;
        }
        let (w, h) = (self.of.0 * 2, self.of.1 * 4);
        let v = |x: i32, y: i32| swing(self.figure, (x as f32 + 0.5 - w as f32 / 2.0) / h as f32 + 0.5, (y as f32 + 0.5) / h as f32);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let (here, gx, gy) = v(x, y);
                let (dx, dy) = if gx.abs() > gy.abs() { (1, 0) } else { (0, 1) };
                let (a, b) = (v(x + dx, y + dy).0, v(x - dx, y - dy).0);
                if here * a <= 0.0 && here.abs() <= a.abs() || here * b < 0.0 && here.abs() < b.abs() {
                    self.line.push((x as u16, y as u16));
                }
            }
        }
    }

    /// Off to figure `k`.
    fn go(&mut self, k: usize) {
        (self.figure, self.stayed) = (k, 0.0);
        let t = self.turn;
        for g in &mut self.grains {
            // (from where it is, mid-turn too)
            g.from = g.at(t);
            let near = (g.from.0 + self.dice.bell() * 0.02, g.from.1 + self.dice.bell() * 0.02);
            g.home = settle(k, near);
        }
        self.turn = Some(0.0);
        self.trace();
    }

    /// The figure after this one; a small plate keeps to the two simplest.
    fn next(&mut self) {
        let k = if self.of.1 < 10 { if self.figure == 1 { LATTICE } else { 1 } } else { (self.figure + 1) % FIGURES.len() };
        self.go(k);
    }

    /// `dt` seconds on, with the music this loud (None: nothing to hear). False when every grain lies still.
    fn step(&mut self, loud: Option<f32>, dt: f32) -> bool {
        let to = loud.map_or(0.0, |l| 0.04 + 0.36 * l * l);
        self.stir += (to - self.stir) * (1.0 - (-dt * if to > self.stir { 9.0 } else { 3.0 }).exp());
        if loud.is_some() {
            self.stayed += dt;
            if self.stayed > STAYS && self.turn.is_none() {
                self.next();
            }
        } else if self.stir < 0.004 {
            self.stir = 0.0;
        }
        let mut moving = self.turn.is_some() || self.stir > 0.0;
        if let Some(t) = self.turn {
            self.turn = Some(t + dt / TURN).filter(|t| *t < 1.0);
            if self.turn.is_none() {
                self.grains.iter_mut().for_each(|g| g.from = g.home);
            }
        }
        // a turn shakes them loose too
        let stir = self.stir + self.turn.map_or(0.0, |t| 1.4 * t * (1.0 - t)) * 0.5;
        let (back, kick) = ((-dt * 5.0).exp(), (0.012 + 0.10 * stir) * (dt * 30.0).sqrt());
        for g in &mut self.grains {
            if g.loose < stir * 0.9 {
                g.off = (g.off.0 * back + self.dice.bell() * kick * 0.4, g.off.1 * back + self.dice.bell() * kick * 0.4);
                moving = true;
            } else if g.off != (0.0, 0.0) {
                g.off = (g.off.0 * back, g.off.1 * back);
                if g.off.0.abs() + g.off.1.abs() < 0.001 {
                    g.off = (0.0, 0.0);
                }
                moving = true;
            }
        }
        moving
    }
}

impl Grain {
    fn at(&self, turn: Option<f32>) -> (f32, f32) {
        let k = turn.map_or(1.0, |t| (t * 1.7 - self.late).clamp(0.0, 1.0));
        let k = k * k * (3.0 - 2.0 * k);
        (self.from.0 + (self.home.0 - self.from.0) * k + self.off.0, self.from.1 + (self.home.1 - self.from.1) * k + self.off.1)
    }
    fn is_loose(&self) -> bool {
        self.off.0.abs() + self.off.1.abs() > 0.008
    }
}

impl App {
    /// The next figure (a click on the plate, or `a` in its Pane).
    pub(crate) fn sand_next(&mut self) {
        if self.playback.item.is_some() && !self.sand.grains.is_empty() {
            self.sand.next();
        }
    }
}

pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    let dt = app.sand.steps.next(Instant::now());
    draw_after(buf, r, app, th, dt);
    app.hit(r, Hit::Sand);
}

/// [`draw`], `dt` seconds after the last step (None: the same picture again).
fn draw_after(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme, dt: Option<f32>) {
    if r.width < 4 || r.height < 2 {
        return;
    }
    let playing = matches!(app.playback.status, PlayStatus::Playing | PlayStatus::Buffering);
    let loud = app.meters.frame.as_ref().filter(|_| playing).map(|f| f.level as f32 / 255.0);
    let px = app.pixel_tier_for(r);
    let of = match px {
        Some((cw, ch)) => {
            // a grain is a tenth of a cell tall, two pixels on most screens
            let grain = (ch / 10.0).max(1.0);
            (r.width, r.height, true, (r.width as f64 * cw / grain).round().max(8.0) as u32, (r.height as f64 * ch / grain).round().max(8.0) as u32)
        }
        None => (r.width, r.height, false, 0, 0),
    };
    let idle = app.playback.item.is_none() && loud.is_none();
    let s = &mut app.sand;
    let mut fresh = s.of != of;
    if idle != s.idle {
        // nothing plays: the lattice, at once; the first song after it: the first figure
        (s.idle, s.figure, s.stayed, fresh) = (idle, if idle { LATTICE } else { 0 }, 0.0, true);
    }
    if fresh {
        s.lay(of);
        s.stir = 0.0;
    }
    let moved = dt.is_some_and(|dt| s.step(loud, dt.min(LONGEST)));
    if px.is_none() {
        return cells(buf, r, s, th);
    }
    let colours = Some((th.ramp_at(0.3), th.ramp_at(0.85)));
    let same = !fresh && !moved && s.colours == colours;
    s.colours = colours;
    let Some(k) = app.kitty.as_mut() else { return };
    k.keep_under_stills(SAND_ID);
    if !(same && k.keep(SAND_ID, r)) {
        k.frame(SAND_ID, r, of.3, of.4, std::sync::Arc::new(picture(s, th)));
    }
    app.under_image(buf, r, th);
}

/// The grains as a picture, a texel each.
fn picture(s: &State, th: &Theme) -> Vec<u8> {
    let (w, h) = (s.of.3 as usize, s.of.4 as usize);
    let mut out = [th.bg.0, th.bg.1, th.bg.2, 255].repeat(w * h);
    // (a few shades are enough, and quicker than the ramp for every grain)
    let shades: Vec<Rgb> = (0..32).map(|i| th.ramp_at(i as f32 / 31.0)).collect();
    for loose in [true, false] {
        for g in s.grains.iter().filter(|g| g.is_loose() == loose) {
            let p = g.at(s.turn);
            let (x, y) = (p.0 * h as f32 + w as f32 / 2.0, p.1 * h as f32);
            if x < 0.0 || y < 0.0 || x as usize >= w || y as usize >= h {
                continue;
            }
            let c = shades[((if loose { g.shade * 0.62 } else { g.shade }) * 31.0) as usize];
            let i = (y as usize * w + x as usize) * 4;
            out[i..i + 3].copy_from_slice(&[c.0, c.1, c.2]);
        }
    }
    out
}

/// In cells: the figure's line, and the grains that are off it.
fn cells(buf: &mut Buffer, r: Rect, s: &State, th: &Theme) {
    let (w, h) = (r.width as usize, r.height as usize);
    // the dots, and whether the line goes through
    let mut grid = vec![(0u8, false); w * h];
    for g in s.grains.iter().filter(|g| s.turn.is_some() || g.is_loose()) {
        let p = g.at(s.turn);
        let (x, y) = (p.0 * h as f32 * 4.0 + w as f32, p.1 * h as f32 * 4.0);
        if x >= 0.0 && y >= 0.0 && (x as usize) < w * 2 && (y as usize) < h * 4 {
            grid[y as usize / 4 * w + x as usize / 2].0 |= dots::bit(x as usize % 2, y as usize);
        }
    }
    if s.turn.is_none() {
        for (x, y) in &s.line {
            let c = &mut grid[*y as usize / 4 * w + *x as usize / 2];
            *c = (c.0 | dots::bit(*x as usize % 2, *y as usize), true);
        }
    }
    let (line, loose) = (th.ramp_at(0.5), th.ramp_at(0.3));
    for (i, (bits, on)) in grid.into_iter().enumerate().filter(|(_, c)| c.0 != 0) {
        dots::braille(buf, r, i % w, i / w, bits, if on { line } else { loose });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use singularity_proto::{Item, SpectrumFrame};

    fn app(pictures: bool) -> App {
        let mut a = App::new(None);
        a.playback.item = Some(Item { uri: "spotify:track:1".into(), name: "Song".into(), duration_ms: 200_000, ..Default::default() });
        if pictures {
            a.kitty = Some(crate::gfx::Kitty::new(false));
            a.cell_px = Some((10.0, 20.0));
        }
        a
    }

    fn drawn(a: &mut App, w: u16, h: u16, dt: Option<f32>) -> Buffer {
        let r = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(r);
        let th = a.theme.clone();
        draw_after(&mut buf, r, a, &th, dt);
        buf
    }

    fn play(a: &mut App, level: u8) {
        a.playback.status = PlayStatus::Playing;
        a.meters.push(SpectrumFrame { bands: vec![level; 64], level, ..Default::default() });
    }

    const FRAME: Option<f32> = Some(1.0 / 30.0);

    #[test]
    fn loudness_loosens_the_grains_and_paused_they_come_exactly_to_rest() {
        for pictures in [false, true] {
            let mut a = app(pictures);
            let still = drawn(&mut a, 46, 16, FRAME);
            let loose = |a: &App| a.sand.grains.iter().filter(|g| g.is_loose()).count() * 100 / a.sand.grains.len();
            assert_eq!(loose(&a), 0, "nothing plays yet");
            play(&mut a, 60);
            (0..60).for_each(|_| drop(drawn(&mut a, 46, 16, FRAME)));
            let quiet = loose(&a);
            play(&mut a, 250);
            (0..60).for_each(|_| drop(drawn(&mut a, 46, 16, FRAME)));
            assert!(loose(&a) > quiet + 10, "{quiet} % then {} %", loose(&a));
            a.playback.status = PlayStatus::Paused;
            (0..90).for_each(|_| drop(drawn(&mut a, 46, 16, FRAME)));
            assert!(!a.sand.step(None, 1.0 / 30.0), "three seconds on, nothing moves");
            assert_eq!(drawn(&mut a, 46, 16, FRAME), still, "the same figure as before");
        }
    }

    /// Playing on another device: nothing is heard here, so nothing moves.
    #[test]
    fn without_a_sound_it_is_still() {
        let mut a = app(false);
        a.playback.status = PlayStatus::Playing;
        let first = drawn(&mut a, 46, 16, FRAME);
        (0..30).for_each(|_| assert_eq!(drawn(&mut a, 46, 16, FRAME), first));
    }

    #[test]
    fn a_turn_goes_through_every_figure_and_idle_is_the_lattice() {
        let mut a = app(false);
        drawn(&mut a, 46, 16, FRAME);
        for to in [1, 2, 3, 0] {
            a.sand_next();
            assert_eq!(a.sand.figure, to);
            (0..50).for_each(|_| drop(drawn(&mut a, 46, 16, FRAME)));
            assert!(a.sand.turn.is_none());
            // they lie on its lines
            let on = a.sand.grains.iter().filter(|g| swing(to, g.home.0 + 0.5, g.home.1).0.abs() < 0.15).count();
            assert!(on * 100 / a.sand.grains.len() > 90, "figure {to}: {on} of {}", a.sand.grains.len());
        }
        a.playback.item = None;
        drawn(&mut a, 46, 16, FRAME);
        assert_eq!((a.sand.figure, a.sand.turn), (LATTICE, None));
        a.sand_next();
        assert_eq!(a.sand.figure, LATTICE, "nothing plays: it stays");
        a.playback.item = app(false).playback.item;
        drawn(&mut a, 46, 16, FRAME);
        assert_eq!(a.sand.figure, 0);
        // a small one keeps to the two simplest
        drawn(&mut a, 22, 6, FRAME);
        assert_eq!(a.sand.figure, 1);
        a.sand_next();
        assert_eq!(a.sand.figure, LATTICE);
    }

    /// Time to step and draw a frame: `cargo test --release -p singularity sand_cpu -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn sand_cpu() {
        for pictures in [true, false] {
            for (w, h) in [(22, 6), (46, 16), (90, 34), (200, 60)] {
                let mut a = app(pictures);
                let mut each: Vec<f64> = (0..600)
                    .map(|_| {
                        play(&mut a, 180);
                        let t = Instant::now();
                        drawn(&mut a, w, h, FRAME);
                        let took = t.elapsed().as_secs_f64() * 1e6;
                        if let Some(k) = a.kitty.as_mut() {
                            k.flush(&mut std::io::sink()).unwrap();
                        }
                        took
                    })
                    .collect();
                each.sort_by(f64::total_cmp);
                println!("{} {w}×{h}: {} grains, median {:.0} µs, 99th {:.0} µs a frame", if pictures { "pictures" } else { "cells" }, a.sand.grains.len(), each[300], each[594]);
            }
        }
    }
}
