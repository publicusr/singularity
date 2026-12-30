//! The samples as the oscilloscope reads them: a second or two of the sound with the filtered copies the looks need,
//! read a little behind the newest sample (taps deliver in bursts), and what finds the bass in it: the trigger that
//! holds a picture still ([`Lock`]) and the note it plays ([`Pitch`]).

use singularity_proto::{SCOPE_HOP, SCOPE_RATE, ScopeFrame};
use std::time::{Duration, Instant};

pub const RATE: f32 = SCOPE_RATE as f32;
/// How much is kept (samples): more than any look reads at once at a frame a second.
const KEPT: usize = SCOPE_RATE as usize * 3 / 2;
/// How far behind the newest sample is read: a frame and a half, so a burst a little late leaves no gap.
const BEHIND: f64 = SCOPE_HOP as f64 * 1.5;
/// A beat is a jump of this much in the lows (rms) from one stretch of `SCOPE_HOP` samples to the next, and at least so
/// many of those after the last one.
const JUMP: f32 = 0.07;
const APART: u64 = 8;
/// Further off than this (seconds), the reading place jumps instead of easing there.
const FAR: f64 = 0.25;

/// A gentle low-pass: two poles at `hz`.
#[derive(Clone, Copy)]
struct LowPass {
    k: f32,
    y: [f32; 2],
}

impl LowPass {
    fn at(hz: f32) -> LowPass {
        LowPass { k: 1.0 - (-std::f32::consts::TAU * hz / RATE).exp(), y: [0.0; 2] }
    }

    fn next(&mut self, x: f32) -> f32 {
        self.y[0] += self.k * (x - self.y[0]);
        self.y[1] += self.k * (self.y[0] - self.y[1]);
        self.y[1]
    }
}

/// Which copy of the sound.
#[derive(Clone, Copy)]
pub enum Of {
    Left,
    Right,
    /// both together, below 1 kHz: the wave as it is drawn
    Wave,
    /// below 480 Hz: a rounder wave
    Soft,
    /// below 160 Hz: what the trigger hears
    Low,
    /// below 90 Hz: the bass note alone
    Bass,
    /// left against right, below 700 Hz
    Side,
}
const COPIES: usize = 7;

pub struct Stream {
    copies: [Vec<f32>; COPIES],
    filters: [LowPass; 5],
    /// samples dropped before the first one kept
    gone: u64,
    seq: Option<u32>,
    /// dropped frames so far: what follows a sound held still starts afresh
    breaks: u32,
    came: Option<Instant>,
    /// the reading place, and where it was the frame before, in samples since the start
    head: f64,
    before: f64,
    /// the lows in the last two whole stretches read, the last beat's stretch, and whether one came since the frame
    /// before
    lows: [f32; 2],
    kicked: u64,
    beat: bool,
}

impl Default for Stream {
    fn default() -> Self {
        Stream {
            copies: Default::default(),
            filters: [1000.0, 480.0, 160.0, 90.0, 700.0].map(LowPass::at),
            gone: 0,
            seq: None,
            breaks: 0,
            came: None,
            head: 0.0,
            before: 0.0,
            lows: [0.0; 2],
            kicked: 0,
            beat: false,
        }
    }
}

impl Stream {
    pub fn push(&mut self, f: &ScopeFrame) {
        if self.seq.replace(f.seq).is_some_and(|s| s.wrapping_add(1) != f.seq) {
            self.breaks = self.breaks.wrapping_add(1);
        }
        self.came = Some(Instant::now());
        let [left, right, wave, soft, low, bass, side] = &mut self.copies;
        let [f_wave, f_soft, f_low, f_bass, f_side] = &mut self.filters;
        for s in f.samples.as_chunks::<2>().0 {
            let (l, r) = (s[0] as f32 / 127.0, s[1] as f32 / 127.0);
            let (m, d) = ((l + r) / 2.0, (l - r) / 2.0);
            left.push(l);
            right.push(r);
            wave.push(f_wave.next(m));
            soft.push(f_soft.next(m));
            low.push(f_low.next(m));
            bass.push(f_bass.next(m));
            side.push(f_side.next(d));
        }
        let over = self.copies[0].len().saturating_sub(KEPT);
        // (in one go now and then, not a little every frame)
        if over > KEPT {
            self.copies.iter_mut().for_each(|c| drop(c.drain(..over)));
            self.gone += over as u64;
        }
    }

    /// How long ago the last samples came.
    pub fn age(&self) -> Option<Duration> {
        self.came.map(|t| t.elapsed())
    }

    fn newest(&self) -> f64 {
        (self.gone + self.copies[0].len() as u64) as f64
    }

    /// Read on by `dt` seconds of sound, easing towards a steady distance from the newest sample.
    pub fn advance(&mut self, dt: f32) {
        let (dt, rate) = (dt as f64, RATE as f64);
        self.before = self.head;
        let next = self.head + dt * rate;
        let off = self.newest() - BEHIND - next;
        self.head = if off.abs() > FAR * rate { next + off } else { next + off * (dt * 1.5).min(1.0) };
        // never past what has come, never back
        self.head = self.head.min(self.newest()).max(self.before).max(self.gone as f64);
        self.listen_for_beats();
    }

    /// Beats are found in the sound as it is read, not by when the Daemon's own detector says so: a mark sits at its
    /// kick, once, whatever the frame rate.
    fn listen_for_beats(&mut self) {
        self.beat = false;
        let hop = SCOPE_HOP as u64;
        // (after a jump of the reading place, only the last stretches)
        let to = self.head as u64 / hop;
        let from = (self.before as u64 / hop).max(self.gone.div_ceil(hop)).max(to.saturating_sub(APART));
        for n in from..to {
            let at = (n * hop - self.gone) as usize;
            let now = rms(&self.copies[Of::Low as usize][at..at + SCOPE_HOP]);
            if now - self.lows[0].min(self.lows[1]) > JUMP && n > self.kicked + APART {
                (self.kicked, self.beat) = (n, true);
            }
            self.lows = [self.lows[1], now];
        }
    }

    /// A beat came since the frame before.
    pub fn beat(&self) -> bool {
        self.beat
    }

    /// Nothing plays: the reading place stays.
    pub fn rest(&mut self) {
        self.before = self.head;
        self.beat = false;
    }

    /// One copy of the sound, up to the reading place.
    pub fn heard(&self, of: Of) -> &[f32] {
        let v = &self.copies[of as usize];
        &v[..((self.head as u64).saturating_sub(self.gone) as usize).min(v.len())]
    }

    /// How many samples the reading place moved on since the frame before.
    pub fn fresh(&self) -> usize {
        (self.head as u64 - self.before as u64) as usize
    }

    /// How loud the lows are now (rms over a frame's worth).
    fn lows(&self) -> f32 {
        let v = self.heard(Of::Low);
        rms(&v[v.len().saturating_sub(SCOPE_HOP)..])
    }
}

fn rms(v: &[f32]) -> f32 {
    (v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32).sqrt()
}

/// The sum of `a` times `b`, in lanes the compiler can do side by side.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = [0.0f32; 8];
    let ((a, a_rest), (b, b_rest)) = (a.as_chunks::<8>(), b.as_chunks::<8>());
    for (x, y) in a.iter().zip(b) {
        for k in 0..8 {
            sum[k] += x[k] * y[k];
        }
    }
    sum.iter().sum::<f32>() + a_rest.iter().zip(b_rest).map(|(x, y)| x * y).sum::<f32>()
}

/// The calm trigger (D96). Rising zero crossings of the bass are the possible starts of the picture; of those, the one
/// whose stretch of sound looks most like what was shown last wins, so harmonics and drums can't make it jump to
/// another edge.
#[derive(Default)]
pub struct Lock {
    like: Vec<f32>,
    breaks: u32,
}

impl Lock {
    /// How far back a start is looked for: a little more than one wave of the lowest bass note.
    const SEARCH: usize = (SCOPE_RATE as usize * 30) / 1000;

    /// Where in `src` (a copy of the sound that ends now) a picture `win` samples wide starts; `keep`: how much of the
    /// remembered picture stays. None: not enough sound yet.
    pub fn at(&mut self, stream: &Stream, src: &[f32], win: usize, keep: f32) -> Option<usize> {
        let last = src.len().checked_sub(win)?;
        let from = last.checked_sub(Self::SEARCH)?.max(1);
        if std::mem::replace(&mut self.breaks, stream.breaks) != stream.breaks || self.like.len() != win {
            self.like.clear();
        }
        let near = &src[from - 1..=last];
        if near.iter().all(|x| x.abs() < 0.01) {
            self.like.clear();
            return Some(last);
        }
        let mut best: Option<(f32, usize)> = None;
        for i in from..=last {
            if src[i - 1] <= 0.0 && src[i] > 0.0 {
                let w = &src[i..i + win];
                // (without a picture to compare with, the newest edge)
                let score = if self.like.is_empty() { i as f32 } else { dot(w, &self.like) / (dot(w, w).sqrt() + 1e-6) };
                if best.is_none_or(|(b, _)| score > b) {
                    best = Some((score, i));
                }
            }
        }
        let Some((_, at)) = best else {
            self.like.clear();
            return Some(last);
        };
        let w = &src[at..at + win];
        if self.like.is_empty() {
            self.like.extend_from_slice(w);
        } else {
            self.like.iter_mut().zip(w).for_each(|(l, x)| *l = *l * keep + x * (1.0 - keep));
        }
        Some(at)
    }
}

/// The bass note's period, held while it isn't sure (drums, no bass), so nothing that depends on it wobbles.
pub struct Pitch {
    /// samples
    pub period: f32,
    /// seconds for which it still counts as heard
    sure: f32,
    /// the note as last shown: it changes only when the note does
    shown: f32,
}

impl Default for Pitch {
    fn default() -> Self {
        Pitch { period: RATE / 55.0, sure: 0.0, shown: 0.0 }
    }
}

impl Pitch {
    pub fn listen(&mut self, m: &super::Moment) {
        self.sure = (self.sure - m.dt).max(0.0);
        if !m.live || m.stream.lows() < 0.09 {
            return;
        }
        if let Some((p, sure)) = period(m.stream.heard(Of::Bass))
            && sure > 0.93
        {
            // another note, or the same one a little closer
            let same = (p / self.period - 1.0).abs() <= 0.04;
            self.period = if same { self.period + (p - self.period) * (1.0 - m.keep(0.8)) } else { p };
            self.sure = 0.4;
        }
    }

    /// The note for the readout, while it is sure.
    pub fn hz(&mut self) -> Option<u32> {
        let f = RATE / self.period;
        if (f - self.shown).abs() > self.shown * 0.03 {
            self.shown = f;
        }
        (self.sure > 0.0).then_some(self.shown.round() as u32)
    }
}

/// The period (in samples) of the note at the end of `bass`, between 36 and 130 Hz, and how sure that is (0..1): the
/// shortest stretch after which the sound best repeats itself.
fn period(bass: &[f32]) -> Option<(f32, f32)> {
    /// below 90 Hz every eighth sample says it all
    const SKIP: usize = 8;
    const LEN: usize = (SCOPE_RATE as usize * 75 / 1000) / SKIP;
    const SHORT: usize = SCOPE_RATE as usize / 130 / SKIP;
    const LONG: usize = SCOPE_RATE as usize / 36 / SKIP + 1;
    let span = (LEN + LONG + 1) * SKIP;
    let tail = &bass[bass.len().checked_sub(span)?..];
    let mut v = [0.0f32; LEN + LONG + 1];
    v.iter_mut().zip(tail.iter().skip(SKIP - 1).step_by(SKIP)).for_each(|(o, x)| *o = *x);
    let now = &v[LONG + 1..];
    let power = dot(now, now);
    if swing(now) < 0.02 {
        return None;
    }
    let mut like = [0.0f32; LONG - SHORT + 1];
    for (k, l) in like.iter_mut().enumerate() {
        let then = &v[LONG + 1 - (SHORT + k)..][..LEN];
        *l = dot(now, then) / ((power * dot(then, then)).sqrt() + 1e-9);
    }
    let top = like.iter().fold(0.0f32, |a, x| a.max(*x));
    // the first good one, up to its own top: not a multiple of it
    let mut i = like.iter().position(|l| *l > top * 0.975)?;
    while i + 1 < like.len() && like[i + 1] > like[i] {
        i += 1;
    }
    // between the samples: the top of a parabola through its neighbours
    let (a, b, c) = (like[i.saturating_sub(1)], like[i], like[(i + 1).min(like.len() - 1)]);
    let bend = a - 2.0 * b + c;
    let off = if bend < -1e-9 { ((a - c) / (2.0 * bend)).clamp(-0.5, 0.5) } else { 0.0 };
    Some((((SHORT + i) as f32 + off) * SKIP as f32, b))
}

fn swing(v: &[f32]) -> f32 {
    super::swing(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bass note at `hz` with harmonics (one of them louder than the note itself) and noise, as sample frames.
    fn note(hz: f32, noise: f32, frames: usize) -> Vec<ScopeFrame> {
        let mut seed = 1u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
        };
        (0..frames)
            .map(|k| ScopeFrame {
                seq: k as u32,
                samples: (0..SCOPE_HOP)
                    .flat_map(|i| {
                        let t = (k * SCOPE_HOP + i) as f32 / RATE * std::f32::consts::TAU * hz;
                        let x = 0.35 * t.sin() + 0.4 * (2.0 * t + 1.0).sin() + 0.15 * (3.0 * t).sin() + noise * rnd();
                        [(x * 127.0).clamp(-127.0, 127.0) as i8; 2]
                    })
                    .collect(),
            })
            .collect()
    }

    /// The heart of the calm: however the bursts fall, the picture starts at the same place in the bass's wave.
    #[test]
    fn the_trigger_stays_on_the_same_edge_of_a_noisy_bass_note() {
        let win = (RATE * 0.04) as usize;
        for hz in [41.2, 55.0, 98.0] {
            let wave = RATE / hz;
            let mut s = Stream::default();
            let mut lock = Lock::default();
            let mut phases = vec![];
            // the tap's bursts: two frames at once, then none
            for pair in note(hz, 0.15, 240).chunks(2) {
                pair.iter().for_each(|f| s.push(f));
                for _ in 0..2 {
                    s.advance(1.0 / 30.0);
                    let src = s.heard(Of::Low);
                    if let Some(at) = lock.at(&s, src, win, 0.6) {
                        phases.push((at as f32 + s.gone as f32) % wave / wave);
                    }
                }
            }
            let settled = &phases[20..];
            let first = settled[0];
            for p in settled {
                let off = (p - first + 0.5).rem_euclid(1.0) - 0.5;
                assert!(off.abs() < 0.04, "{hz} Hz: from {first:.3} to {p:.3} of a wave");
            }
        }
    }

    #[test]
    fn the_note_is_found_and_not_its_octave() {
        for hz in [41.2, 55.0, 73.4, 98.0] {
            let mut s = Stream::default();
            note(hz, 0.1, 30).iter().for_each(|f| s.push(f));
            s.head = s.newest();
            let (p, sure) = period(s.heard(Of::Bass)).unwrap();
            assert!((RATE / p / hz - 1.0).abs() < 0.03 && sure > 0.93, "{hz} Hz heard as {:.1} ({sure:.2})", RATE / p);
        }
    }

    /// The reading place runs evenly behind the newest sample, whatever the bursts.
    #[test]
    fn it_reads_evenly_a_little_behind_the_newest_sample() {
        let mut s = Stream::default();
        let frames = note(55.0, 0.0, 240);
        let mut steps = vec![];
        for (k, burst) in frames.chunks(3).enumerate() {
            burst.iter().for_each(|f| s.push(f));
            for _ in 0..3 {
                s.advance(1.0 / 30.0);
                assert!(s.head <= s.newest());
                if k > 20 {
                    steps.push(s.fresh());
                }
            }
        }
        let (least, most) = (steps.iter().min().unwrap(), steps.iter().max().unwrap());
        assert!(*least > 600 && *most < 870, "steps of {least} to {most} samples, {SCOPE_HOP} a frame");
        assert!(s.copies[0].len() <= 2 * KEPT + SCOPE_HOP, "old sound is let go");
        // paused: it stays; after a long gap it goes straight to the new sound
        s.rest();
        assert_eq!(s.fresh(), 0);
        (0..30).for_each(|i| s.push(&frames[i]));
        s.advance(1.0 / 30.0);
        assert!((s.newest() - BEHIND - s.head).abs() < 1.0);
    }

    #[test]
    fn a_dropped_frame_is_noticed() {
        let mut s = Stream::default();
        let f = note(55.0, 0.0, 4);
        s.push(&f[0]);
        s.push(&f[1]);
        assert_eq!(s.breaks, 0);
        s.push(&f[3]);
        assert_eq!(s.breaks, 1);
    }
}
