//! sweep: a strip recorder. The last seconds of music, left above and right below, written by one moving line; the
//! picture itself stands still. Blue where the bass leads, warm where the middle and the hats do.

use super::stream::{Of, RATE};
use super::{Dots, Look, Moment, Readout};
use crate::ui::text;
use ratatui::buffer::Buffer;

/// The strip dims with age in this many steps: were it smooth, every cell would change in every frame, and all of them
/// would go to the terminal each time.
const STEPS: f32 = 24.0;

/// One dot column's worth of sound.
#[derive(Clone, Copy, Default)]
struct Strip {
    /// the peaks, left and right
    peak: [f32; 2],
    /// how much of it is above the bass (0..1)
    tone: f32,
    /// the column's number since the start; None: nothing written here yet
    born: Option<i64>,
}

#[derive(Default)]
pub struct Sweep {
    strips: Vec<Strip>,
    /// the number of the column being written, and how many samples are in it
    at: i64,
    filled: f64,
    peak: [f32; 2],
    /// the energy of the bass and of the rest in it
    low: f32,
    rest: f32,
    /// the columns beats fell in
    marks: Vec<i64>,
    window: f32,
    dots: Dots,
    grid: Dots,
}

impl Look for Sweep {
    fn draw(&mut self, buf: &mut Buffer, m: &Moment) -> Readout {
        let (w, h) = m.dots();
        let window = m.set.window.clamp(3.0, 30.0);
        if self.window != window {
            *self = Sweep { window, ..Default::default() };
        }
        self.resize(w);
        let each = (window * RATE) as f64 / w as f64;
        if m.live {
            self.write(m, each);
            if m.stream.beat() {
                self.marks.retain(|b| self.at - b < w as i64);
                self.marks.push(self.at);
            }
        }
        // the oldest strip is wiped just ahead of the writing line
        let gap = (w / 24).max(2) as i64;
        let shown = |s: &Strip| s.born.filter(|b| self.at - b <= w as i64 - gap);
        let (mid, tall) = (h / 2, h as f32 * 0.47);
        self.dots.clear(m.plot);
        self.grid.clear(m.plot);
        for (x, s) in self.strips.iter().enumerate() {
            if x % 4 == 0 {
                self.grid.set(x, mid);
            }
            if shown(s).is_some() {
                let [up, down] = s.peak.map(|p| (p.powf(1.15) * tall).round() as usize);
                self.dots.column(x, mid.saturating_sub(up), (mid + down).min(h - 1));
            }
        }
        let th = m.th;
        let line = th.border.scale(1.45);
        self.grid.put(buf, m.plot, |_, _| line);
        let age = |b: i64| ((self.at - b) as f32 / w as f32 * STEPS).floor() / STEPS;
        // a colour a cell column: its tone, dimmer the older it is
        let colours: Vec<_> = self
            .strips
            .chunks(2)
            .map(|c| {
                let tone = c.iter().map(|s| s.tone).sum::<f32>() / c.len() as f32;
                let age = c.iter().filter_map(shown).max().map_or(1.0, age);
                th.ramp_at(0.30 + 0.72 * ((tone - 0.25) * 1.5).clamp(0.0, 1.0)).scale(1.0 - 0.62 * age.clamp(0.0, 1.0).powf(0.8))
            })
            .collect();
        self.dots.put(buf, m.plot, |cx, _| colours[cx]);
        let column = |at: i64| m.plot.x + (at.rem_euclid(w as i64) / 2) as u16;
        if m.live {
            for y in m.plot.top()..m.plot.bottom() {
                text(buf, column(self.at), y, 1, "│", th.s(th.ramp_at(1.0).scale(0.8)));
            }
        }
        if !m.small {
            for b in self.marks.iter().filter(|b| self.at - **b <= w as i64 - gap) {
                let c = th.ramp_at(0.55).scale(1.0 - 0.5 * age(*b));
                text(buf, column(*b), m.plot.bottom() - 1, 1, "▴", th.s(c));
            }
        }
        Readout { left: format!("{window} s  L above  R below  ▴ beats"), hz: None }
    }
}

impl Sweep {
    /// Write what was heard since the last frame.
    fn write(&mut self, m: &Moment, each: f64) {
        let of = |of| {
            let v = m.stream.heard(of);
            &v[v.len().saturating_sub(m.stream.fresh())..]
        };
        let sides = of(Of::Left).iter().zip(of(Of::Right));
        for ((l, r), low) in sides.zip(of(Of::Low)) {
            self.peak = [self.peak[0].max(l.abs()), self.peak[1].max(r.abs())];
            self.low += low * low;
            self.rest += ((l + r) / 2.0 - low).powi(2);
            self.filled += 1.0;
            if self.filled >= each {
                self.filled -= each;
                let (low, rest) = (self.low.sqrt(), self.rest.sqrt());
                let x = self.at.rem_euclid(self.strips.len() as i64) as usize;
                self.strips[x] = Strip { peak: self.peak, tone: rest / (low + rest + 1e-6), born: Some(self.at) };
                self.at += 1;
                (self.peak, self.low, self.rest) = ([0.0; 2], 0.0, 0.0);
            }
        }
    }

    /// `w` columns now: what is written stays, stretched or squeezed with the Pane.
    fn resize(&mut self, w: usize) {
        let was = self.strips.len();
        if was == w {
            return;
        }
        let k = w as f64 / was.max(1) as f64;
        let place = |at: i64| (at as f64 * k).round() as i64;
        self.at = place(self.at);
        self.marks.iter_mut().for_each(|b| *b = place(*b));
        let (old, at) = (std::mem::take(&mut self.strips), self.at);
        self.strips = (0..w)
            .map(|x| {
                let Some(s) = old.get((x as f64 / k) as usize) else { return Strip::default() };
                // (the column with this place on the strip that was written last)
                Strip { born: s.born.map(|_| at - 1 - (at - 1 - x as i64).rem_euclid(w as i64)), ..*s }
            })
            .collect();
    }
}
