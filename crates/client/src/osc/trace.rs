//! trace: the classic scope, held still. One steady line on a faint graticule, its old shape an afterglow.

use super::dots::{bit, braille};
use super::stream::{Of, RATE};
use super::{Dots, Lock, Look, Moment, Pitch, Readout, fit, swing};
use crate::theme::Rgb;
use ratatui::buffer::Buffer;

/// An afterglow fainter than this is gone.
const GONE: f32 = 0.22;

pub struct Trace {
    lock: Lock,
    pitch: Pitch,
    /// the averaged line, a value a dot column
    line: Vec<f32>,
    next: Vec<f32>,
    /// how recently the line was at each dot (1: now)
    glow: Vec<f32>,
    now: Dots,
    grid: Dots,
    /// the line's height is measured against this: its largest swing over the last seconds
    peak: f32,
}

impl Default for Trace {
    fn default() -> Self {
        Trace { lock: Lock::default(), pitch: Pitch::default(), line: vec![], next: vec![], glow: vec![], now: Dots::default(), grid: Dots::default(), peak: 0.8 }
    }
}

impl Look for Trace {
    fn draw(&mut self, buf: &mut Buffer, m: &Moment) -> Readout {
        let (w, h) = m.dots();
        if self.line.len() != w || self.glow.len() != w * h {
            self.line.resize(w, 0.0);
            self.next.resize(w, 0.0);
            self.glow.clear();
            self.glow.resize(w * h, 0.0);
        }
        let ms = m.set.timebase.clamp(10.0, 80.0);
        let win = (ms / 1000.0 * RATE) as usize;
        let at = if m.live { self.lock.at(m.stream, m.stream.heard(Of::Low), win, m.keep(0.6)) } else { None };
        if let Some(at) = at {
            fit(&m.stream.heard(Of::Wave)[at..at + win], &mut self.next);
            let keep = m.fade(m.set.average.clamp(0.0, 0.3));
            self.line.iter_mut().zip(&self.next).for_each(|(d, x)| *d = *d * keep + x * (1.0 - keep));
        } else {
            // paused: flat in about 0.2 s
            let keep = m.keep(0.45);
            self.line.iter_mut().for_each(|d| *d *= keep);
        }
        let top = swing(&self.line);
        if !m.live && top < 0.012 {
            self.line.fill(0.0);
        }
        self.peak = top.max(self.peak * m.keep(0.992)).max(0.35);
        let mid = (h - 1) as f32 / 2.0;
        let tall = h as f32 * 0.42 * (0.35 + self.peak * 0.9).min(1.0) / self.peak;
        self.now.clear(m.plot);
        self.now.line(self.line.iter().map(|d| (mid - d * tall).round().clamp(0.0, (h - 1) as f32) as usize));

        graticule(&mut self.grid, m);
        self.grid.put(buf, m.plot, |_, _| m.th.border.scale(1.45));
        let keep = m.keep(0.74);
        self.glow.iter_mut().for_each(|g| *g = if *g * keep > GONE { *g * keep } else { 0.0 });
        for cy in 0..h / 4 {
            // warmest in the middle of the picture, cooler towards its edges
            let c = m.th.ramp_at(1.0 - 0.42 * (((cy as f32 + 0.5) / (h / 4) as f32 - 0.5).abs() * 2.2).min(1.0));
            for cx in 0..w / 2 {
                self.cell(buf, m, (cx, cy), w, c);
            }
        }
        self.pitch.listen(m);
        Readout { left: format!("{} ms/div  ▲ bass  avg {} s", ms / 10.0, m.set.average.clamp(0.0, 0.3)), hz: self.pitch.hz() }
    }
}

impl Trace {
    /// One cell: the line now, else its afterglow.
    fn cell(&mut self, buf: &mut Buffer, m: &Moment, (cx, cy): (usize, usize), w: usize, now: Rgb) {
        let bits = self.now.cell(cx, cy);
        let (mut old, mut warmth) = (0, 0.0f32);
        for y in cy * 4..cy * 4 + 4 {
            for x in cx * 2..cx * 2 + 2 {
                let g = &mut self.glow[y * w + x];
                if bits & bit(x, y) != 0 {
                    *g = 1.0;
                } else if *g > 0.0 {
                    old |= bit(x, y);
                    warmth = warmth.max(*g);
                }
            }
        }
        if bits != 0 {
            braille(buf, m.plot, cx, cy, bits, now);
        } else if old != 0 {
            braille(buf, m.plot, cx, cy, old, m.th.ramp_at(0.02 + 0.30 * warmth));
        }
    }
}

/// The graticule's crossings, ten divisions across and four down (fewer in a small Pane), and the dotted zero line.
fn graticule(d: &mut Dots, m: &Moment) {
    let (w, h) = m.dots();
    let (across, down) = if m.small { (4, 2) } else { (10, 4) };
    d.clear(m.plot);
    let place = |i: usize, n: usize, len: usize| (i as f32 * (len - 1) as f32 / n as f32).round() as usize;
    for i in 0..=down {
        for k in 0..=across {
            d.set(place(k, across, w), place(i, down, h));
        }
    }
    (0..w).step_by(4).for_each(|x| d.set(x, h / 2));
}
