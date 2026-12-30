//! ridge: mountain lines. Each is a slice of the locked wave, its crest in the middle; a new one comes to the front
//! every quarter second and the older ones drift back, hidden where a nearer one stands before them.

use super::stream::{Of, RATE};
use super::{Dots, Lock, Look, Moment, Readout, fit, swing};
use super::dots::braille;
use ratatui::buffer::Buffer;
use std::collections::VecDeque;

/// Seconds a line is the front one.
const EVERY: f32 = 8.0 / 30.0;
/// ms of sound in a line.
const MS: f32 = 34.0;

pub struct Ridge {
    lock: Lock,
    /// the front line as it is being shaped, and the finished ones behind it, nearest first
    front: Vec<f32>,
    rows: VecDeque<Vec<f32>>,
    /// how far the lines have drifted towards the next place (0..1), and how fast they do (1: full speed)
    off: f32,
    speed: f32,
    peak: f32,
    next: Vec<f32>,
    dots: Dots,
}

impl Default for Ridge {
    fn default() -> Self {
        Ridge { lock: Lock::default(), front: vec![], rows: VecDeque::new(), off: 0.0, speed: 0.0, peak: 0.6, next: vec![], dots: Dots::default() }
    }
}

impl Look for Ridge {
    fn draw(&mut self, buf: &mut Buffer, m: &Moment) -> Readout {
        let (w, h) = m.dots();
        if self.front.len() != w {
            for r in self.rows.iter_mut().chain([&mut self.front]) {
                let mut wide = vec![0.0; w];
                fit(r, &mut wide);
                *r = wide;
            }
            self.next = vec![0.0; w];
        }
        // lines a hand apart, more of them and further apart in a tall Pane
        let gap = if m.small { 4.0 } else { (h as f32 / 14.0).clamp(4.0, 10.0).round() };
        let deep = (h as f32 / gap) as usize + 2;
        // (a flat land to begin with)
        self.rows.resize_with(deep, || vec![0.0; w]);

        // paused: the drift eases to a stop, and the front line goes flat
        let to = if m.live { 1.0 } else { 0.0 };
        self.speed = to + (self.speed - to) * m.keep(0.75);
        if !m.live && self.speed < 0.02 {
            self.speed = 0.0;
        }
        self.off += self.speed * m.dt / EVERY;
        while self.off >= 1.0 {
            self.off -= 1.0;
            let mut old = self.rows.pop_back().unwrap_or_default();
            old.clone_from(&self.front);
            self.rows.push_front(old);
        }
        let shaped = m.live && self.shape(m);
        let keep = m.keep(0.6);
        if shaped {
            self.front.iter_mut().zip(&self.next).for_each(|(d, x)| *d = *d * keep + x * (1.0 - keep));
        } else {
            self.front.iter_mut().for_each(|d| *d = if *d * keep < 0.004 { 0.0 } else { *d * keep });
        }

        let tall = (h as f32 * 0.36).min(gap * 6.0);
        let base = h as f32 - 2.0;
        // how many places back the furthest line is
        let far = ((base - tall * 0.5) / gap).max(1.0);
        // nearest first: each hides what is behind it, and a cell takes the colour of the nearest line in it
        let mut horizon = vec![h; w];
        let mut taken = vec![None; w / 2 * (h / 4)];
        for (n, row) in std::iter::once(&self.front).chain(&self.rows).enumerate() {
            let back = n as f32 + self.off;
            let depth = back / far;
            if depth > 1.0 {
                break;
            }
            let c = m.th.ramp_at(0.10 + 0.90 * (1.0 - depth).powf(1.1));
            let y0 = base - back * gap;
            self.dots.clear(m.plot);
            let mut last = None;
            for (x, r) in row.iter().enumerate() {
                let y = (y0 - r * tall * (1.0 - 0.25 * depth)).round().clamp(0.0, (h - 1) as f32) as usize;
                let p = last.replace(y).unwrap_or(y);
                let (a, b) = if p < y { (p + 1, y) } else if p > y { (y, p - 1) } else { (y, y) };
                for yy in a..(b + 1).min(horizon[x]) {
                    self.dots.set(x, yy);
                }
                horizon[x] = horizon[x].min(y);
            }
            for (i, cell) in taken.iter_mut().enumerate() {
                let bits = self.dots.cell(i % (w / 2), i / (w / 2));
                if bits != 0 {
                    let (b, _) = cell.get_or_insert((0u8, c));
                    *b |= bits;
                }
            }
        }
        for (i, cell) in taken.iter().enumerate() {
            if let Some((bits, c)) = cell {
                braille(buf, m.plot, i % (w / 2), i / (w / 2), *bits, *c);
            }
        }
        Readout { left: format!("{MS} ms wide  a line every {EVERY:.2} s"), hz: None }
    }
}

impl Ridge {
    /// The wave now as a mountain, into `next`. False: not enough sound yet.
    fn shape(&mut self, m: &Moment) -> bool {
        let win = (MS / 1000.0 * RATE) as usize;
        // its crest may lie this far from the locked stretch's middle
        let near = (0.012 * RATE) as usize;
        let low = m.stream.heard(Of::Low);
        let Some(end) = low.len().checked_sub(near) else { return false };
        let Some(at) = self.lock.at(m.stream, &low[..end], win, m.keep(0.6)) else { return false };
        let from = (at + win / 2).saturating_sub(near);
        let crest = (from..at + win / 2 + near).max_by(|a, b| low[*a].total_cmp(&low[*b])).unwrap_or(from);
        let Some(start) = crest.checked_sub(win / 2) else { return false };
        fit(&m.stream.heard(Of::Wave)[start..(start + win).min(low.len())], &mut self.next);
        self.peak = swing(&self.next).max(self.peak * m.keep(0.996)).max(0.25);
        let tall = (0.35 + self.peak * 0.9).min(1.0) / self.peak;
        let w = self.next.len() as f32;
        for (x, v) in self.next.iter_mut().enumerate() {
            // flat at the sides, rising towards the middle
            let hill = (((x as f32 + 0.5) / w - 0.5) * std::f32::consts::PI).cos().max(0.0).powf(2.2);
            *v = (*v + 0.12 * self.peak).max(0.0) * tall * hill;
        }
        true
    }
}
