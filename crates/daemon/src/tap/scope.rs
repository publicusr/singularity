//! The samples the oscilloscope draws (D96): the tap's stereo at half its rate, 8 bits a sample, 30 frames a second.
//! Low-passed before it is halved, so hats don't fold down into the bass, and levelled by the track's recent peak, so
//! volume 20 and 100 look alike as in the other Visuals.

use super::{DT, GATE_DB};
use singularity_proto::{SCOPE_HOP, ScopeFrame};
use std::sync::LazyLock;

/// The low-pass's length, and its corner as a share of the 44.1 kHz input: gone by the top of what 22.05 kHz can hold.
const TAPS: usize = 31;
const CORNER: f32 = 10_000.0 / super::RATE;
/// how fast the level lets go of a louder past
const RELEASE_DB: f32 = 1.5;
/// how high the recent peak is drawn: a little under full scale
const TOP: f32 = 0.92;
/// frames after the level was set afresh in which it still falls fast (dB a second): the first sound after a change of
/// volume can be some of the old, louder one
const SETTLE: u32 = 15;
const SETTLE_DB: f32 = 40.0;
/// pairs over which a frame moves from the last frame's gain to its own (a step would show as an edge)
const EASE: usize = 128;

/// A windowed sinc (Hamming), its sum 1.
static LOW_PASS: LazyLock<[f32; TAPS]> = LazyLock::new(|| {
    use std::f32::consts::{PI, TAU};
    let mid = (TAPS / 2) as f32;
    let mut k = [0.0; TAPS];
    for (i, k) in k.iter_mut().enumerate() {
        let x = i as f32 - mid;
        let sinc = if x == 0.0 { 2.0 * CORNER } else { (TAU * CORNER * x).sin() / (PI * x) };
        *k = sinc * (0.54 - 0.46 * (TAU * i as f32 / (TAPS - 1) as f32).cos());
    }
    let sum: f32 = k.iter().sum();
    k.map(|v| v / sum)
});

#[derive(Default)]
pub struct Sampler {
    /// the last inputs, a ring, and where the next goes
    past: [[f32; 2]; TAPS],
    at: usize,
    /// every other input pair makes an output pair
    odd: bool,
    frame: Vec<[f32; 2]>,
    seq: u32,
    /// the recent peak; None: the next sound sets it
    peak: Option<f32>,
    /// frames with sound since it was set
    heard: u32,
    gain: f32,
    /// the frame that says "silence" went out
    quiet: bool,
}

impl Sampler {
    /// Forget the level (the volume just changed): the next sound sets it afresh.
    pub fn reset_gain(&mut self) {
        self.peak = None;
    }

    /// Nobody listens: start clean next time. The sequence goes on, with a gap, so a Client sees the break.
    pub fn stop(&mut self) {
        if !self.frame.is_empty() || self.peak.is_some() {
            *self = Sampler { seq: self.seq.wrapping_add(1), ..Default::default() };
        }
    }

    /// Feed interleaved stereo at 44.1 kHz; returns the frames completed meanwhile. A silent stretch yields one frame
    /// of zeros and then nothing until sound returns.
    pub fn push(&mut self, stereo: &[f32]) -> Vec<ScopeFrame> {
        let mut out = vec![];
        for s in stereo.as_chunks::<2>().0 {
            self.past[self.at] = *s;
            self.at = (self.at + 1) % TAPS;
            self.odd = !self.odd;
            if self.odd {
                continue;
            }
            // oldest first: from the ring's write position round to it
            let (new, old) = self.past.split_at(self.at);
            let mut y = [0.0f32; 2];
            for (p, k) in old.iter().chain(new).zip(LOW_PASS.iter()) {
                y[0] += p[0] * k;
                y[1] += p[1] * k;
            }
            self.frame.push(y);
            if self.frame.len() == SCOPE_HOP {
                out.extend(self.level());
                self.frame.clear();
            }
        }
        out
    }

    fn level(&mut self) -> Option<ScopeFrame> {
        let top = self.frame.iter().flatten().fold(0.0f32, |a, x| a.max(x.abs()));
        let silent = 20.0 * (top + 1e-12).log10() < GATE_DB;
        if silent && self.quiet {
            return None;
        }
        self.quiet = silent;
        let samples = if silent {
            vec![0; SCOPE_HOP * 2]
        } else {
            self.heard = if self.peak.is_some() { self.heard.saturating_add(1) } else { 0 };
            let release = if self.heard < SETTLE { SETTLE_DB } else { RELEASE_DB };
            let peak = match self.peak {
                None => top,
                Some(p) if top > p => p + (top - p) * 0.6,
                Some(p) => (p * 10f32.powf(-release * DT / 20.0)).max(top),
            };
            let (from, to) = (if self.peak.is_some() { self.gain } else { TOP / peak }, TOP / peak);
            (self.peak, self.gain) = (Some(peak), to);
            let gain = |i: usize| from + (to - from) * (i as f32 / EASE as f32).min(1.0);
            self.frame.iter().enumerate().flat_map(|(i, s)| s.map(|x| (x * gain(i) * 127.0).round().clamp(-127.0, 127.0) as i8)).collect()
        };
        self.seq = self.seq.wrapping_add(1);
        Some(ScopeFrame { seq: self.seq, samples })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{HOP, RATE, synth};
    use super::*;

    fn tone(freq: f32, amp: f32, secs: f32) -> Vec<f32> {
        (0..(RATE * secs) as usize).flat_map(|i| [(std::f32::consts::TAU * freq * i as f32 / RATE).sin() * amp; 2]).collect()
    }

    fn loudest(f: &ScopeFrame) -> i32 {
        f.samples.iter().map(|s| (*s as i32).abs()).max().unwrap()
    }

    #[test]
    fn thirty_frames_a_second_in_order_however_the_audio_arrives() {
        let audio = synth(0, RATE as usize * 2);
        let whole = Sampler::default().push(&audio);
        assert_eq!(whole.len(), 60);
        assert!(whole.iter().all(|f| f.samples.len() == SCOPE_HOP * 2));
        assert!(whole.windows(2).all(|w| w[1].seq == w[0].seq + 1));
        let mut s = Sampler::default();
        let bursts: Vec<ScopeFrame> = audio.chunks(2 * 1111).flat_map(|c| s.push(c)).collect();
        assert_eq!(bursts, whole, "bursts change nothing");
        assert_eq!(SCOPE_HOP * 2, HOP);
    }

    #[test]
    fn volume_20_looks_like_volume_100_and_a_step_down_grows_back() {
        let music = synth(0, RATE as usize * 3);
        let quiet: Vec<f32> = music.iter().map(|x| x * 0.04).collect();
        let (a, b) = (Sampler::default().push(&music), Sampler::default().push(&quiet));
        for (x, y) in a.iter().zip(&b) {
            assert!(x.samples.iter().zip(&y.samples).all(|(p, q)| (*p as i32 - *q as i32).abs() <= 1));
        }
        assert!(a.iter().any(|f| loudest(f) > 110), "the peak is near the top");
        // 12 dB quieter: small at first, 1.5 dB a second bigger
        let mut s = Sampler::default();
        s.push(&tone(200.0, 0.8, 1.0));
        let after: Vec<i32> = s.push(&tone(200.0, 0.2, 4.0)).iter().map(loudest).collect();
        assert!(after[1] < 35 && after[118] > after[1] * 3 / 2, "{after:?}");
        // but a change of volume is no quiet passage
        s.reset_gain();
        // (the filter still holds a little of the louder sound: it settles in under half a second)
        assert!(loudest(&s.push(&tone(200.0, 0.05, 0.5))[14]) > 110);
    }

    /// Without the low-pass a 15 kHz tone would come out as one at 7 kHz.
    #[test]
    fn what_half_the_rate_cannot_hold_is_filtered_out() {
        let mut s = Sampler::default();
        // (levelled by a loud bass first)
        s.push(&tone(100.0, 0.5, 1.0));
        let bass = loudest(&s.push(&tone(100.0, 0.5, 0.1))[1]);
        let high = loudest(&s.push(&tone(15_000.0, 0.5, 0.2))[3]);
        assert!(bass > 110 && high < 6, "100 Hz {bass}, 15 kHz {high}");
    }

    #[test]
    fn silence_is_said_once() {
        let mut s = Sampler::default();
        s.push(&tone(200.0, 0.3, 0.5));
        let frames = s.push(&vec![0.0; RATE as usize * 2]);
        // (the filter's tail can take a frame of its own)
        assert!(frames.len() <= 2 && loudest(frames.last().unwrap()) == 0, "{} frames", frames.len());
        assert!(s.push(&vec![0.0; RATE as usize * 2]).is_empty());
        assert!(!s.push(&tone(200.0, 0.3, 0.1)).is_empty(), "and back with the sound");
    }

    #[test]
    fn a_new_listener_sees_a_break_in_the_sequence() {
        let mut s = Sampler::default();
        let last = s.push(&tone(200.0, 0.3, 0.1)).pop().unwrap().seq;
        s.stop();
        s.stop();
        assert_eq!(s.push(&tone(200.0, 0.3, 0.1))[0].seq, last + 2);
    }
}
