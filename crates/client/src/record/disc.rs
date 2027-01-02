//! The record's pictures, drawn pixel by pixel with soft edges: the disc with a ring a song, the turning label, and the
//! arm with what it has played.

use crate::theme::{Rgb, Theme};
use image::RgbImage;
use std::f32::consts::TAU;

/// The songs' part of the disc, from its edge inwards, and the label, as parts of its radius.
const OUTER: f32 = 0.97;
const INNER: f32 = 0.43;
pub const LABEL: f32 = 0.36;
/// Where the needle is while the arm is up: beside the disc.
pub const LIFTED: f32 = 1.06;

/// One song's ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Groove {
    pub outer: f32,
    pub inner: f32,
}

/// A ring for each song, as wide as it is long (one of unknown length as an average one).
pub fn grooves(ms: impl Iterator<Item = u64>) -> Vec<Groove> {
    let ms: Vec<u64> = ms.collect();
    let known: Vec<u64> = ms.iter().copied().filter(|m| *m > 0).collect();
    let average = if known.is_empty() { 1 } else { known.iter().sum::<u64>() / known.len() as u64 };
    let ms: Vec<f32> = ms.iter().map(|m| if *m > 0 { *m } else { average } as f32).collect();
    let total: f32 = ms.iter().sum();
    let mut at = 0.0;
    let place = |at: f32| OUTER - (OUTER - INNER) * at / total;
    ms.iter().map(|m| { let g = Groove { outer: place(at), inner: place(at + m) }; at += m; g }).collect()
}

type Colour = [f32; 3];

fn of(c: Rgb) -> Colour {
    [c.0 as f32, c.1 as f32, c.2 as f32]
}

fn mix(a: Colour, b: Colour, t: f32) -> Colour {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// How much of the pixel at `d` pixels outside an edge is inside it.
fn inside(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// The light on the disc at angle `a`: two bright wedges and a faint sheen.
fn glint(a: f32) -> f32 {
    (a + 2.25).cos().max(0.0).powi(26) + (a - 0.9).cos().max(0.0).powi(26) * 0.8 + 0.22 * (2.0 * (a + 0.75)).cos().max(0.0).powi(6)
}

/// The fine lines, 3 pixels apart.
fn lines(px: f32) -> f32 {
    0.5 + 0.5 * (px * TAU / 3.2).sin()
}

/// Every pixel of a `w`×`h` picture with a circle at (`cx`, `cy`): `f` gets its distance from the centre, in pixels, and
/// its angle, and gives its colour and how solid it is.
fn round(w: u32, h: u32, (cx, cy): (f32, f32), f: impl Fn(f32, f32, f32, f32) -> (Colour, f32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let (c, a) = f(dx, dy, dx.hypot(dy), dy.atan2(dx));
            out.extend(c.map(|v| v.round().clamp(0.0, 255.0) as u8));
            out.push((a * 255.0).round() as u8);
        }
    }
    out
}

/// The disc without its label: what's played a shade warmer, the song playing warmer still, `lit` brighter.
pub fn vinyl(w: u32, h: u32, (cx, cy, radius): (f32, f32, f32), grooves: &[Groove], playing: usize, lit: Option<usize>, th: &Theme) -> Vec<u8> {
    let accent = of(th.accent);
    round(w, h, (cx, cy), |_, _, d, a| {
        let r = d / radius;
        if d > radius + 1.0 {
            return ([0.0; 3], 0.0);
        }
        let line = lines(d);
        let base = 13.0 + 5.0 * line + glint(a) * (52.0 + 34.0 * line);
        let mut c = [base * 1.06, base, base * 0.93];
        if let Some(i) = grooves.iter().position(|g| r <= g.outer && r > g.inner) {
            let warm = if Some(i) == lit { 0.28 } else if i == playing { 0.14 } else if i < playing { 0.07 } else { 0.0 };
            if warm > 0.0 {
                c = std::array::from_fn(|k| c[k] * 0.8 + accent[k] * warm);
            }
        }
        // the gap before each song (thinner where there are many)
        let gap = if grooves.len() > 24 { 0.6 } else { 1.2 };
        for g in grooves.iter().skip(1) {
            c = mix(c, [4.0; 3], inside(((r - g.outer) * radius).abs() - gap));
        }
        c = mix(c, [15.0, 14.0, 13.0], inside((r - INNER) * radius));
        c = mix(c, accent.map(|v| v * 0.38), inside((d - radius + 1.0).abs() - 1.0));
        (c, inside(d - radius))
    })
}

/// The cover cut round, turned by `turn` of a turn; without one, a plain label.
pub fn label(w: u32, h: u32, (cx, cy, radius): (f32, f32, f32), cover: Option<&RgbImage>, turn: f32, th: &Theme) -> Vec<u8> {
    let (sin, cos) = (turn * TAU).sin_cos();
    let plain = of(th.bg.lerp(th.accent, 0.45));
    round(w, h, (cx, cy), |dx, dy, d, _| {
        if d > radius + 1.0 {
            return ([0.0; 3], 0.0);
        }
        let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let mut c = match cover {
            Some(img) => sample(img, (u / radius + 1.0) / 2.0, (v / radius + 1.0) / 2.0),
            // (a stripe, so it shows that it turns)
            None => mix(plain, of(th.bg), 0.6 * inside(u.abs() - radius * 0.06)),
        };
        c = mix(c, [6.0; 3], inside((d - radius).abs() - 1.0));
        // the hole
        c = mix(c, [0.0; 3], inside(d - (radius * 0.06).max(1.5)));
        (c, inside(d - radius))
    })
}

/// The colour of `img` at (`u`, `v`) of its width and height, between its pixels.
fn sample(img: &RgbImage, u: f32, v: f32) -> Colour {
    let (w, h) = img.dimensions();
    let (x, y) = ((u * w as f32 - 0.5).clamp(0.0, w as f32 - 1.0), (v * h as f32 - 0.5).clamp(0.0, h as f32 - 1.0));
    let (x0, y0) = (x as u32, y as u32);
    let at = |x: u32, y: u32| img.get_pixel(x.min(w - 1), y.min(h - 1)).0.map(|c| c as f32);
    let row = |y: u32| mix(at(x0, y), at(x0 + 1, y), x.fract());
    mix(row(y0), row(y0 + 1), y.fract())
}

/// The part of a ring already played, and the arm with its needle at `needle` of the radius. The arm turns on a pin at
/// the disc's upper right and keeps its length, so the needle's place on its ring follows.
pub fn arm(w: u32, h: u32, (cx, cy, radius): (f32, f32, f32), played: Groove, needle: f32, th: &Theme) -> Vec<u8> {
    let accent = of(th.accent);
    let metal = of(th.dim.lerp(th.fg, 0.75));
    // from the centre
    let pin = (radius * 0.92, -radius * 0.92);
    let far = pin.0.hypot(pin.1);
    let (long, r) = (far * 0.97, needle * radius);
    let turn = ((r * r + far * far - long * long) / (2.0 * r * far)).clamp(-1.0, 1.0).acos();
    let a = pin.1.atan2(pin.0) + turn;
    let tip = (r * a.cos(), r * a.sin());
    let along = ((pin.0 - tip.0) / long, (pin.1 - tip.1) / long);
    let thin = (radius / 85.0).max(1.1) * 0.65;
    // how far (`x`, `y`) is from the arm between its tip and `len` along it
    let from = |x: f32, y: f32, len: f32| {
        let t = ((x - tip.0) * along.0 + (y - tip.1) * along.1).clamp(0.0, len);
        (x - tip.0 - along.0 * t).hypot(y - tip.1 - along.1 * t)
    };
    let (knob, head) = (radius * 0.05, radius * 0.1);
    round(w, h, (cx, cy), |x, y, d, a| {
        let line = lines(d);
        let ring = inside(d - played.outer * radius) * inside(played.inner * radius - d);
        let light = 0.66 + 0.16 * line;
        let c = accent.map(|v| v * light + glint(a) * 40.0);
        // paint over: `c` at `s` of the colour so far
        let over = |(c, a): (Colour, f32), p: Colour, s: f32| {
            let out = s + a * (1.0 - s);
            if out <= 0.0 { ([0.0; 3], 0.0) } else { (std::array::from_fn(|k| (p[k] * s + c[k] * a * (1.0 - s)) / out), out) }
        };
        let mut px = (c, ring);
        px = over(px, [0.0; 3], 0.8 * inside(from(x - 2.0 * thin, y - 3.0 * thin, long) - thin * 1.4));
        px = over(px, metal, inside(from(x, y, long) - thin));
        px = over(px, metal, inside(from(x, y, head) - thin * 2.8));
        let p = (x - pin.0).hypot(y - pin.1);
        px = over(px, metal, inside(p - knob));
        px = over(px, [28.0, 26.0, 24.0], inside(p - knob + 2.0 * thin));
        over(px, metal, inside(p - knob / 4.0))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_songs_ring_is_as_wide_as_the_song_is_long() {
        let g = grooves([60_000, 180_000, 0].into_iter());
        assert!((g[0].outer - OUTER).abs() < 1e-6 && (g[2].inner - INNER).abs() < 1e-5);
        let wide = |g: Groove| g.outer - g.inner;
        assert!((wide(g[1]) / wide(g[0]) - 3.0).abs() < 1e-3 && (wide(g[2]) / wide(g[0]) - 2.0).abs() < 1e-3, "{g:?}");
        assert_eq!(grooves([0].into_iter()).len(), 1);
    }

    #[test]
    fn the_pictures_are_clear_outside_the_disc_and_the_arm_leaves_it_when_lifted() {
        let th = Theme::singularity();
        let g = grooves([60_000, 60_000].into_iter());
        let px = |v: &[u8], x: usize, y: usize| -> [u8; 4] { v[(y * 100 + x) * 4..][..4].try_into().unwrap() };
        let disc = vinyl(100, 100, (50.0, 50.0, 49.0), &g, 1, None, &th);
        assert_eq!((px(&disc, 0, 0)[3], px(&disc, 50, 10)[3]), (0, 255));
        let played = Groove { inner: 0.85, ..g[0] };
        let down = arm(100, 100, (50.0, 50.0, 49.0), played, 0.85, &th);
        assert!(px(&down, 5, 50)[3] > 200 && px(&down, 50, 50)[3] == 0, "the played ring is lit, the middle is clear");
        assert_ne!(down, arm(100, 100, (50.0, 50.0, 49.0), played, LIFTED, &th));
        // a turned label is another picture, a whole turn the same one
        let cover = RgbImage::from_fn(40, 40, |x, _| image::Rgb([x as u8 * 6, 0, 0]));
        let of = |t| label(40, 40, (20.0, 20.0, 19.0), Some(&cover), t, &th);
        assert_ne!(of(0.0), of(0.25));
        assert_eq!(px(&disc, 99, 99)[3], 0);
    }
}
