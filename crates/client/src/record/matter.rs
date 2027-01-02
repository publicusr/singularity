//! The record's picture: the album as the matter round a black hole, seen from a little above. The cover is ground into
//! grains, each in the colour it had there; a song is a ring of them as wide as the song is long. What has played has
//! fallen in. The far side is seen bent up over the hole, as its light would be.

use crate::theme::{Rgb, Theme};
use image::RgbImage;
use std::f32::consts::TAU;

/// The songs' part of the disc, from its edge inwards, and the hole's shadow, as parts of its radius.
const OUTER: f32 = 1.0;
const INNER: f32 = 0.25;
const SHADOW: f32 = 0.145;
/// How much the far side is bent up over the hole.
const BEND: f32 = 0.10;
/// The disc leans to one side, by this much (radians).
const LEAN: f32 = -0.2;
/// The colour of the hottest matter.
const WHITE: [f32; 3] = [255.0, 236.0, 208.0];
/// A picture's height, as a part of its width, that holds the biggest disc.
pub const TALL: f32 = 0.50;
/// How long a grain takes to fall in, in seconds.
const FALL: f32 = 8.0;

/// One song's ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub outer: f32,
    pub inner: f32,
}

/// A ring for each song, as wide as it is long (one of unknown length as an average one).
pub fn rings(ms: impl Iterator<Item = u64>) -> Vec<Ring> {
    let ms: Vec<u64> = ms.collect();
    let known: Vec<u64> = ms.iter().copied().filter(|m| *m > 0).collect();
    let average = if known.is_empty() { 1 } else { known.iter().sum::<u64>() / known.len() as u64 };
    let ms: Vec<f32> = ms.iter().map(|m| if *m > 0 { *m } else { average } as f32).collect();
    let total: f32 = ms.iter().sum();
    let mut at = 0.0;
    let place = |at: f32| OUTER - (OUTER - INNER) * at / total;
    ms.iter().map(|m| { let g = Ring { outer: place(at), inner: place(at + m) }; at += m; g }).collect()
}

/// Where the disc is in its picture, in texels: its centre, its radius, and how flat it is seen (1: from above).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub flat: f32,
}

impl Place {
    /// The biggest disc in `w`×`h`: seen flatter where there is less height.
    pub fn of(w: f32, h: f32) -> Place {
        // (the lean and the far side's bend take some height too)
        let radius = (w * 0.485).min(h * 0.97 / 0.96);
        let flat = (0.26 + 0.05 * (h * 0.97 / radius - 0.96)).min(0.32);
        Place { x: w / 2.0, y: h / 2.0 + 0.11 * radius, radius, flat }
    }

    /// How far from the hole, as a part of the disc's radius, the matter at `x`, `y` is.
    pub fn out(&self, x: f32, y: f32) -> f32 {
        let (sin, cos) = LEAN.sin_cos();
        let (dx, dy) = ((x - self.x) / self.radius, (y - self.y) / self.radius);
        (dx * cos + dy * sin).hypot((dy * cos - dx * sin) / self.flat)
    }
}

struct Grain {
    out: f32,
    angle: f32,
    /// the song it belongs to
    song: u32,
    colour: [f32; 3],
    /// the part of the sound that lifts it, and how far (up or down)
    band: f32,
    lift: f32,
    /// it leaves some dust where it was
    dust: bool,
}

/// What a picture is drawn from, besides the grains.
pub struct Now<'a> {
    pub playing: usize,
    /// how much of the song has played, and how long it is, in seconds
    pub part: f32,
    pub long: f32,
    /// the song picked with the keys
    pub lit: Option<usize>,
    /// how long it has turned, in seconds of music
    pub turned: f32,
    /// the sound's parts, 0..1, and a beat fading
    pub sound: &'a [f32],
    pub beat: f32,
}

#[derive(Default)]
pub struct Matter {
    rings: Vec<Ring>,
    grains: Vec<Grain>,
}

fn of(c: Rgb) -> [f32; 3] {
    [c.0 as f32, c.1 as f32, c.2 as f32]
}

impl Matter {
    /// Grind `cover` (the Theme's ramp without one) into the rings of an album, for a disc `place`.
    pub fn grind(rings: Vec<Ring>, cover: Option<&RgbImage>, place: Place, th: &Theme) -> Matter {
        let mut seed = 0x9e37_79b9u32;
        let mut roll = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / (1u32 << 24) as f32
        };
        // a dark strip between two songs, a texel or two (thinner where there are many)
        let narrowest = rings.iter().map(|r| r.outer - r.inner).fold(1.0, f32::min);
        let gap = (3.0 / place.radius).clamp(0.012, 0.03).min(narrowest * 0.3);
        let n = (place.radius * place.radius * place.flat * 2.6).clamp(120.0, 30_000.0) as usize;
        let mut grains = Vec::with_capacity(n);
        for _ in 0..n {
            let out = (INNER * INNER + (OUTER * OUTER - INNER * INNER) * roll()).sqrt();
            let (angle, band, lift, dust) = (roll() * TAU, roll(), roll() * 2.0 - 1.0, roll() < 0.14);
            let Some(song) = rings.iter().position(|r| out <= r.outer && out > r.inner) else { continue };
            if song > 0 && rings[song].outer - out < gap {
                continue;
            }
            let colour = match cover {
                Some(img) => {
                    let (w, h) = img.dimensions();
                    let (u, v) = (0.5 + 0.5 * out * angle.cos(), 0.5 + 0.5 * out * angle.sin());
                    of({ let p = img.get_pixel(((u * w as f32) as u32).min(w - 1), ((v * h as f32) as u32).min(h - 1)); Rgb(p[0], p[1], p[2]) })
                }
                None => of(th.ramp_at(0.9 - 0.7 * (out - INNER) / (OUTER - INNER))),
            };
            // a dark cover still shines: its blacks as embers, the rest no darker than it can be seen
            let most = colour.iter().copied().fold(0.0, f32::max);
            let colour = if most < 30.0 { of(th.dim).map(|v| v * 0.55) } else { colour.map(|v| v * (125.0 / most).max(1.0)) };
            grains.push(Grain { out, angle, song: song as u32, colour, band, lift, dust });
        }
        Matter { rings, grains }
    }

    /// The light in each texel of a `w`×`h` picture.
    pub fn light(&self, w: usize, h: usize, place: Place, now: &Now, th: &Theme) -> Vec<[f32; 3]> {
        let mut out = vec![[0f32; 3]; w * h];
        let Some(ring) = self.rings.get(now.playing) else { return out };
        let (sin, cos) = LEAN.sin_cos();
        let accent = of(th.accent);
        let ash = of(th.dim);
        let wide = (ring.outer - ring.inner).max(1e-4);
        // a splat spread over the four texels it lies on, so slow grains glide
        let mut splat = |x: f32, y: f32, c: [f32; 3], k: f32| {
            let (x, y) = (x - 0.5, y - 0.5);
            if x < 0.0 || y < 0.0 || x as usize + 1 >= w || y as usize + 1 >= h {
                return;
            }
            let (i, fx, fy) = (y as usize * w + x as usize, x.fract(), y.fract());
            for (i, s) in [(i, (1.0 - fx) * (1.0 - fy)), (i + 1, fx * (1.0 - fy)), (i + w, (1.0 - fx) * fy), (i + w + 1, fx * fy)] {
                let s = s * k;
                out[i] = [out[i][0] + c[0] * s, out[i][1] + c[1] * s, out[i][2] + c[2] * s];
            }
        };
        for g in &self.grains {
            let song = g.song as usize;
            // how long ago it came loose (below 0: it hasn't)
            let loose = match song.cmp(&now.playing) {
                std::cmp::Ordering::Less => FALL,
                std::cmp::Ordering::Equal => (now.part - (ring.outer - g.out) / wide) * now.long,
                std::cmp::Ordering::Greater => -1.0,
            };
            let gone = loose >= FALL;
            if gone && !g.dust {
                continue;
            }
            let (mut r, mut angle) = (g.out, g.angle + now.turned * 0.2 / (g.out * g.out.sqrt()));
            let (mut c, mut k) = (g.colour, 0.62);
            let mut up = g.lift * 0.008;
            if gone {
                (c, k) = (ash, 0.30);
            } else if loose >= 0.0 {
                // falling: in ever quicker turns, in the accent's light
                let t = loose / FALL;
                r = SHADOW * 0.9 + (g.out - SHADOW * 0.9) * (1.0 - t * t).sqrt();
                angle += 5.0 * t * t;
                let hot = (t * 5.0).min(1.0) * 0.8;
                (c, k) = (std::array::from_fn(|i| c[i] + (accent[i] - c[i]) * hot), 1.5);
            } else if song == now.playing {
                let loud = now.sound.get((g.band * now.sound.len() as f32) as usize).copied().unwrap_or(0.0);
                up += g.lift * loud * 0.075;
                k = 1.25 + 0.7 * loud + 0.25 * now.beat;
            }
            if let Some(lit) = now.lit {
                k *= if lit == song { 1.9 } else { 0.55 };
            }
            let (s, co) = angle.sin_cos();
            // the side that comes toward the eye is brighter, and so is what is near the hole
            k *= (1.0 - 0.45 * co) * (1.55 - 0.85 * r);
            if !gone {
                let hot = (0.55 - r).max(0.0) * 1.1;
                c = std::array::from_fn(|i| c[i] + (WHITE[i] - c[i]) * hot);
            }
            let (x, y) = (r * co, r * s * place.flat);
            let (x, y) = if s < 0.0 {
                // behind the hole: its light comes round it
                let b = x.hypot(y).max(1e-4);
                let to = (b + (b * b - 4.0 * BEND * r * s).sqrt()) / 2.0;
                (x * to / b, y * to / b)
            } else {
                (x, y)
            };
            let y = y - up;
            splat(place.x + (x * cos - y * sin) * place.radius, place.y + (x * sin + y * cos) * place.radius, c, k);
        }
        // the ring of light round the shadow, brighter on the side that comes toward the eye
        for (ring, k) in [(1.0, 0.34), (1.05, 0.14), (1.11, 0.07)] {
            let edge = SHADOW * place.radius * ring;
            let n = (edge * 14.0).max(24.0) as usize;
            for i in 0..n {
                let (s, c) = (i as f32 / n as f32 * TAU).sin_cos();
                splat(place.x + c * edge, place.y + s * edge, std::array::from_fn(|i| (accent[i] + WHITE[i]) / 2.0), k * (1.0 + 0.25 * now.beat) * (1.0 - 0.45 * c));
            }
        }
        out
    }

    /// The picture, a texel each, over the Theme's background.
    pub fn picture(&self, w: usize, h: usize, place: Place, now: &Now, th: &Theme) -> Vec<u8> {
        // light to colour, in steps of a half: bright light rolls off instead of clipping to flat patches
        let shades = [th.bg.0, th.bg.1, th.bg.2].map(|bg| -> [u8; 2048] {
            std::array::from_fn(|i| {
                let v = i as f32 / 510.0;
                (bg as f32 + (255.0 - bg as f32) * v / (1.0 + v * v * v).cbrt()).round() as u8
            })
        });
        let mut px = [th.bg.0, th.bg.1, th.bg.2, 255].repeat(w * h);
        for (p, l) in px.as_chunks_mut::<4>().0.iter_mut().zip(self.light(w, h, place, now, th)).filter(|(_, l)| *l != [0.0; 3]) {
            for i in 0..3 {
                p[i] = shades[i][((l[i] * 2.0) as usize).min(2047)];
            }
        }
        px
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_songs_ring_is_as_wide_as_the_song_is_long() {
        let g = rings([60_000, 180_000, 0].into_iter());
        assert!((g[0].outer - OUTER).abs() < 1e-6 && (g[2].inner - INNER).abs() < 1e-5);
        let wide = |g: Ring| g.outer - g.inner;
        assert!((wide(g[1]) / wide(g[0]) - 3.0).abs() < 1e-3 && (wide(g[2]) / wide(g[0]) - 2.0).abs() < 1e-3, "{g:?}");
        assert_eq!(rings([0].into_iter()).len(), 1);
    }

    /// The disc stays in its picture at every shape, and a point on it is as far out as it was put.
    #[test]
    fn the_disc_fits_its_picture() {
        for (w, h) in [(60.0, 60.0), (300.0, 120.0), (120.0, 300.0), (300.0, 340.0)] {
            let p = Place::of(w, h);
            let (sin, cos) = LEAN.sin_cos();
            for i in 0..64 {
                let (s, c) = (i as f32 / 64.0 * TAU).sin_cos();
                let (x, y) = (c, s * p.flat);
                let (sx, sy) = (p.x + (x * cos - y * sin) * p.radius, p.y + (x * sin + y * cos) * p.radius);
                assert!(sx >= 0.0 && sx <= w && sy >= 0.0 && sy <= h, "{w}×{h}: {sx}, {sy}");
                assert!((p.out(sx, sy) - 1.0).abs() < 1e-3);
            }
        }
    }

    /// Time to draw a frame: `cargo test --release -p singularity matter_cpu -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn matter_cpu() {
        let th = Theme::singularity();
        for (w, h) in [(174, 84), (354, 180), (800, 400)] {
            let place = Place::of(w as f32, h as f32);
            let m = Matter::grind(rings([200_000; 9].into_iter()), None, place, &th);
            let now = Now { playing: 2, part: 0.5, long: 200.0, lit: None, turned: 9.0, sound: &[0.5; 12], beat: 0.5 };
            let t = std::time::Instant::now();
            (0..100).for_each(|_| drop(std::hint::black_box(m.light(w, h, place, &now, &th))));
            let light = t.elapsed() / 100;
            let t = std::time::Instant::now();
            (0..100).for_each(|_| drop(std::hint::black_box(m.picture(w, h, place, &now, &th))));
            println!("{w}×{h}, {} grains: light {light:?}, whole {:?}", m.grains.len(), t.elapsed() / 100);
        }
    }

    /// As the album plays its light goes: what has played is dust, what comes is still there.
    #[test]
    fn what_has_played_has_fallen_in() {
        let th = Theme::singularity();
        let place = Place::of(200.0, 120.0);
        let m = Matter::grind(rings([200_000; 5].into_iter()), None, place, &th);
        let sum = |playing, part| -> f32 {
            let now = Now { playing, part, long: 200.0, lit: None, turned: 0.0, sound: &[], beat: 0.0 };
            m.light(200, 120, place, &now, &th).iter().map(|l| l.iter().sum::<f32>()).sum()
        };
        let all: Vec<f32> = [(0, 0.0), (1, 0.0), (2, 0.5), (4, 0.0), (4, 1.0)].iter().map(|(i, p)| sum(*i, *p)).collect();
        assert!(all.is_sorted_by(|a, b| a > b), "{all:?}");
        // (the hole's own ring of light stays)
        assert!(all[4] < all[0] * 0.35, "{all:?}");
    }
}
