//! ring: the locked wave bent into a circle, a whole number of bass waves, so its ends meet. Left and right together
//! are the outer ring, their difference the inner one (a still circle for a mono song). A beat sends a faint ring out.

use super::dots::Dots;
use super::stream::{Of, RATE};
use super::{Lock, Look, Moment, Pitch, Readout, fit, swing};
use ratatui::buffer::Buffer;
use std::f32::consts::TAU;

/// Bass waves round the circle.
const WAVES: f32 = 3.0;
/// Points the wave is kept in, and the stretch in which its end runs over into its start.
const N: usize = 360;
const SEAM: usize = 40;
/// Seconds a beat's ring lives.
const ECHO: f32 = 16.0 / 30.0;

pub struct Ring {
    lock: Lock,
    pitch: Pitch,
    mid: Vec<f32>,
    side: Vec<f32>,
    /// the beats' rings: how old, and the wave they left with
    echoes: Vec<(f32, Vec<f32>)>,
    /// the directions the circle is drawn in
    round: Vec<(f32, f32)>,
    dots: Dots,
}

impl Default for Ring {
    fn default() -> Self {
        Ring { lock: Lock::default(), pitch: Pitch::default(), mid: vec![0.0; N], side: vec![0.0; N], echoes: vec![], round: vec![], dots: Dots::default() }
    }
}

impl Look for Ring {
    fn draw(&mut self, buf: &mut Buffer, m: &Moment) -> Readout {
        let (w, h) = m.dots();
        // a dot is as tall as wide in cells twice as tall as wide; wider or narrower cells keep the circle round
        let squeeze = m.aspect / 2.0;
        let r = (h as f32).min(w as f32 / squeeze) / 2.0 - 1.0;
        let points = ((r * 11.0) as usize).max(N);
        if self.round.len() != points {
            // from the top, clockwise
            self.round = (0..points).map(|i| (i as f32 / points as f32 * TAU - TAU / 4.0).sin_cos()).map(|(s, c)| (c * squeeze, s)).collect();
        }
        self.pitch.listen(m);
        self.echoes.iter_mut().for_each(|e| e.0 += m.dt);
        self.echoes.retain(|e| e.0 < ECHO);
        let win = (self.pitch.period * WAVES * (N + SEAM) as f32 / N as f32) as usize;
        let at = if m.live { self.lock.at(m.stream, m.stream.heard(Of::Bass), win, m.keep(0.6)) } else { None };
        match at {
            Some(at) => {
                let keep = m.fade(m.set.average.clamp(0.0, 0.3));
                for (kept, of) in [(&mut self.mid, Of::Wave), (&mut self.side, Of::Side)] {
                    let new = closed(&m.stream.heard(of)[at..at + win]);
                    kept.iter_mut().zip(&new).for_each(|(d, x)| *d = *d * keep + x * (1.0 - keep));
                }
                if m.stream.beat() {
                    self.echoes.push((0.0, self.mid.clone()));
                }
            }
            None => {
                let keep = m.keep(0.5);
                for v in [&mut self.mid, &mut self.side] {
                    v.iter_mut().for_each(|d| *d *= keep);
                    if swing(v) < 0.005 {
                        v.fill(0.0);
                    }
                }
            }
        }
        let th = m.th;
        for (age, wave) in &self.echoes {
            let t = age / ECHO;
            curve(&mut self.dots, m, &self.round, wave, |v| r * (0.66 + 0.30 * t + 0.32 * (1.0 - t) * v));
            self.dots.put(buf, m.plot, |_, _| th.ramp_at(0.28 * (1.0 - t)).scale(1.0 - 0.55 * t));
        }
        curve(&mut self.dots, m, &self.round, &self.side, |v| r * (0.30 + 0.42 * (v * 1.6).clamp(-0.6, 0.6)));
        self.dots.put(buf, m.plot, |_, _| th.ramp_at(0.42));
        curve(&mut self.dots, m, &self.round, &self.mid, |v| r * (0.66 + 0.32 * v.clamp(-1.0, 1.0)));
        self.dots.put(buf, m.plot, |_, _| th.ramp_at(0.96));
        Readout { left: format!("{WAVES} cycles  ○ mid  ◦ side"), hz: self.pitch.hz() }
    }
}

/// `v` round the circle: its run-over blended into its start, its middle at 0, and smoothed a little.
fn closed(v: &[f32]) -> Vec<f32> {
    let mut a = [0.0f32; N + SEAM];
    fit(v, &mut a);
    for i in 0..SEAM {
        let t = i as f32 / (SEAM - 1) as f32;
        a[i] = a[N + i] * (1.0 - t) + a[i] * t;
    }
    let mean = a[..N].iter().sum::<f32>() / N as f32;
    const REACH: usize = 9;
    let bell: [f32; 2 * REACH + 1] = std::array::from_fn(|i| (-((i as f32 - REACH as f32) / 3.0).powi(2)).exp());
    let all: f32 = bell.iter().sum();
    (0..N).map(|i| bell.iter().enumerate().map(|(k, b)| b * a[(i + N + k - REACH) % N]).sum::<f32>() / all - mean).collect()
}

/// The dots of a closed line, `far` from the centre (in dots) for each value of `wave`.
fn curve(d: &mut Dots, m: &Moment, round: &[(f32, f32)], wave: &[f32], far: impl Fn(f32) -> f32) {
    let (w, h) = m.dots();
    d.clear(m.plot);
    for (i, (x, y)) in round.iter().enumerate() {
        let p = i as f32 / round.len() as f32 * N as f32;
        let k = p as usize % N;
        let v = wave[k] + (wave[(k + 1) % N] - wave[k]) * p.fract();
        let r = far(v);
        let (x, y) = ((w - 1) as f32 / 2.0 + r * x, (h - 1) as f32 / 2.0 + r * y);
        // (rounded as a whole: a dot just outside the picture isn't drawn at its edge)
        if x > -0.5 && y > -0.5 {
            d.set(x.round() as usize, y.round() as usize);
        }
    }
}

/// The wave a whole circle is drawn from never needs more sound than this.
const _: () = assert!(WAVES * RATE / 36.0 * 1.2 < RATE);
