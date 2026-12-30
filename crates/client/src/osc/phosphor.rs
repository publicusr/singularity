//! phosphor: every pass of the beam in the last half second on top of each other. The colour is how often the beam was
//! there. In half blocks, two to a cell, so it is soft rather than dotted.

use super::stream::{Of, RATE};
use super::{Lock, Look, Moment, Pitch, Readout, fit, swing};
use crate::theme::Rgb;
use ratatui::buffer::Buffer;

/// Bass waves across the picture.
const WAVES: f32 = 2.0;
/// Passes of the beam a second, and the most drawn at once (after a slow frame).
const PASSES: f32 = 90.0;
const MOST: usize = 12;
/// Points of the wave a column.
const FINE: usize = 4;
/// Shades between nothing and the brightest: few enough that a glow at rest changes no cell.
const SHADES: usize = 24;
/// Under this share of the brightest, a glow doesn't show.
const FAINT: f32 = 0.12;

pub struct Phosphor {
    lock: Lock,
    pitch: Pitch,
    /// the glow, a row of `w` after another, two rows a cell
    glow: Vec<f32>,
    size: (usize, usize),
    /// the brightest glow, eased: the shades are measured against it
    top: f32,
    peak: f32,
    wave: Vec<f32>,
    next: Vec<f32>,
    /// passes due (a part of one is kept for the next frame)
    due: f32,
    /// how far the resting line has come up (0..1)
    rest: f32,
}

impl Default for Phosphor {
    fn default() -> Self {
        Phosphor { lock: Lock::default(), pitch: Pitch::default(), glow: vec![], size: (0, 0), top: 2.0, peak: 0.6, wave: vec![], next: vec![], due: 0.0, rest: 1.0 }
    }
}

impl Look for Phosphor {
    fn draw(&mut self, buf: &mut Buffer, m: &Moment) -> Readout {
        let (w, h) = (m.plot.width as usize, m.plot.height as usize * 2);
        if self.size != (w, h) {
            self.size = (w, h);
            self.glow = vec![0.0; w * h];
            self.wave = vec![0.0; w * FINE];
            self.next = vec![0.0; w * FINE];
        }
        self.pitch.listen(m);
        let lasts = m.set.persistence.clamp(0.2, 3.0);
        let keep = if m.live { m.fade(lasts) } else { m.keep(0.8) };
        // (what is left of an old glow under any shade is nothing)
        self.glow.iter_mut().for_each(|g| *g = if *g * keep < 0.01 { 0.0 } else { *g * keep });
        if m.live {
            self.due += m.dt * PASSES;
            let n = self.due as usize;
            self.due -= n as f32;
            for k in (0..n.min(MOST)).rev() {
                self.pass(m, k * (RATE / PASSES) as usize);
            }
            self.rest = 0.0;
            self.level(m, lasts);
        } else {
            self.wave.fill(0.0);
            self.rest = (self.rest + m.dt * 4.0).min(1.0);
        }
        self.put(buf, m);
        Readout { left: format!("{WAVES} cycles  ▲ bass  persist {lasts} s"), hz: self.pitch.hz() }
    }
}

impl Phosphor {
    /// One pass of the beam, over the sound that ended `ago` samples back.
    fn pass(&mut self, m: &Moment, ago: usize) {
        let win = (self.pitch.period * WAVES) as usize;
        let bass = m.stream.heard(Of::Bass);
        let Some(end) = bass.len().checked_sub(ago) else { return };
        let Some(at) = self.lock.at(m.stream, &bass[..end], win, 0.84) else { return };
        fit(&m.stream.heard(Of::Soft)[at..at + win], &mut self.next);
        self.wave.iter_mut().zip(&self.next).for_each(|(d, x)| *d = (*d + x) * 0.5);
        self.peak = swing(&self.wave).max(self.peak * 0.9987).max(0.3);
        let (w, h) = self.size;
        let mid = (h - 1) as f32 / 2.0;
        let tall = h as f32 * 0.42 * (0.35 + self.peak * 0.9).min(1.0) / self.peak;
        // a round beam, a little thicker in a tall Pane; a fast one is dimmer
        let beam = 0.85 * (h as f32 / 34.0).max(1.0).sqrt();
        let y = |i: usize| mid - self.wave[i] * tall;
        let last = w * FINE - 1;
        for i in 0..=last {
            let (a, b) = (i.saturating_sub(1), (i + 1).min(last));
            let fast = ((y(b) - y(a)) / (b - a) as f32 / beam * 0.85).abs();
            let bright = 1.0 / (1.0 + 1.6 * fast) / FINE as f32;
            let at = y(i);
            let reach = beam * 2.2;
            let (from, to) = ((at - reach).ceil().max(0.0) as usize, (at + reach).floor().clamp(0.0, (h - 1) as f32) as usize);
            for row in from..=to {
                let d = (row as f32 - at) / beam;
                self.glow[row * w + i / FINE] += (-d * d).exp() * bright;
            }
        }
    }

    /// Ease the top shade to near the brightest glow (a few brighter spots don't count).
    fn level(&mut self, m: &Moment, lasts: f32) {
        // how much one pass adds, times how many show at once: a histogram over a little more than that
        const BINS: usize = 256;
        let full = PASSES * lasts * 1.2;
        let mut bins = [0u32; BINS];
        for g in &self.glow {
            bins[((g / full * BINS as f32) as usize).min(BINS - 1)] += 1;
        }
        let mut over = (self.glow.len() as f32 * 0.012) as i64;
        let bin = bins.iter().rposition(|n| {
            over -= *n as i64;
            over < 0
        });
        let bright = (bin.unwrap_or(0) as f32 + 0.5) / BINS as f32 * full;
        self.top = bright.max(self.top * m.keep(0.98)).max(2.0 * lasts / 0.4);
    }

    fn put(&self, buf: &mut Buffer, m: &Moment) {
        let (w, h) = self.size;
        let shades: [Option<Rgb>; SHADES + 1] = std::array::from_fn(|i| {
            let v = i as f32 / SHADES as f32;
            (v > FAINT).then(|| m.th.ramp_at((v - FAINT) / (1.0 - FAINT)).scale((0.25 + v * 1.2).min(1.0)))
        });
        let line = self.rest;
        let shade = |x: usize, y: usize| {
            let g = (self.glow[y * w + x] / self.top).min(1.0).powf(0.6);
            // the beam at rest: a line, and a faint halo
            let g = match y.abs_diff(h / 2) {
                0 => g.max(line),
                1 => g.max(line * 0.2),
                _ => g,
            };
            shades[(g * SHADES as f32).round() as usize]
        };
        for cy in 0..h / 2 {
            for cx in 0..w {
                let (up, down) = (shade(cx, cy * 2), shade(cx, cy * 2 + 1));
                let Some(cell) = buf.cell_mut((m.plot.x + cx as u16, m.plot.y + cy as u16)) else { continue };
                match (up, down) {
                    (None, None) => {}
                    (Some(a), Some(b)) => _ = cell.set_char('▀').set_fg(a.color()).set_bg(b.color()),
                    (Some(a), None) => _ = cell.set_char('▀').set_fg(a.color()),
                    (None, Some(b)) => _ = cell.set_char('▄').set_fg(b.color()),
                }
            }
        }
    }
}
