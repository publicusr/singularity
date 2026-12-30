//! The play controls the player bar and the mini-player share (D99): the play/pause button and the progress line. The
//! button is a small picture where the terminal shows them, as no font puts ▶ and ‖ exactly in the middle of a cell.

use crate::app::{Action, App, Hit};
use crate::gfx::ImageKey;
use crate::scrub::{self, Bar};
use crate::theme::{Rgb, Theme};
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use singularity_proto::PlayStatus;

/// Previous and next, two columns each.
pub const PREVIOUS: &str = "|◄";
pub const NEXT: &str = "►|";

/// Samples along each side of a pixel: smooth edges at a few pixels' height.
const FINE: u32 = 4;

/// A `w`×`h` RGBA picture of `at`: the colour at a point (in pixels), or nothing there.
fn picture(w: u32, h: u32, at: impl Fn(f32, f32) -> Option<Rgb>) -> (u32, u32, Vec<u8>) {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    let step = |i: u32| (i as f32 + 0.5) / FINE as f32;
    for y in 0..h {
        for x in 0..w {
            let (mut sum, mut n) = ([0u32; 3], 0);
            for (i, j) in (0..FINE).flat_map(|j| (0..FINE).map(move |i| (i, j))) {
                if let Some(c) = at(x as f32 + step(i), y as f32 + step(j)) {
                    for (s, v) in sum.iter_mut().zip([c.0, c.1, c.2]) {
                        *s += v as u32;
                    }
                    n += 1;
                }
            }
            px.extend(sum.map(|s| (s / n.max(1)) as u8));
            px.push((n * 255 / (FINE * FINE)) as u8);
        }
    }
    (w, h, px)
}

/// The button's picture: pause's two bars or play's triangle on a rounded tile, the bars' and the triangle's centre of
/// mass exactly the tile's, at any size, odd or even.
fn button_picture(w: u32, h: u32, playing: bool, tile: Rgb, symbol: Rgb) -> (u32, u32, Vec<u8>) {
    let (cx, cy, s) = (w as f32 / 2.0, h as f32 / 2.0, h as f32 * 0.27);
    let (inset, round) = ((h as f32 * 0.06).round(), h as f32 * 0.3);
    picture(w, h, |x, y| {
        let (dx, dy) = ((x - cx).abs(), (y - cy).abs());
        let on = if playing {
            dy <= s && (dx - 0.52 * s).abs() <= 0.27 * s
        } else {
            // two thirds of its length lie right of a triangle's centre of mass
            let from = x - (cx - 0.557 * s);
            from >= 0.0 && dy <= s * (1.0 - from / (1.67 * s))
        };
        let (ox, oy) = ((dx - (cx - round)).max(0.0), (dy - (cy - inset - round)).max(0.0));
        if on { Some(symbol) } else { (ox * ox + oy * oy <= round * round).then_some(tile) }
    })
}

/// Play/pause over `r`, one row of 3 or 5 columns: what it shows is what a press does. `pictures`: off where something
/// is drawn over it this frame.
pub fn button(buf: &mut Buffer, r: Rect, pictures: bool, app: &mut App, th: &Theme) {
    let playing = app.playback.status == PlayStatus::Playing;
    app.hit(r, Hit::Action(Action::TogglePlay));
    if let Some((cw, ch)) = app.pixel_over_for(r).filter(|_| pictures) {
        let (w, h) = ((r.width as f64 * cw).round() as u32, ch.round() as u32);
        let source = format!("button/{}/{:?}/{:?}", if playing { "pause" } else { "play" }, th.accent, th.bg);
        if let Some(k) = app.kitty.as_mut() {
            k.place_rgba(ImageKey { source, w, h }, r, None, || button_picture(w, h, playing, th.accent, th.bg));
        }
        return;
    }
    let w = r.width as usize;
    text(buf, r.x, r.y, r.width, &format!("{:^w$}", if playing { "‖" } else { "►" }), th.chip(th.accent));
}

/// The song's progress over `bar`, a click or a drag on it seeks. Returns the column the playhead is in.
pub fn progress(buf: &mut Buffer, bar: Rect, pos: u64, app: &mut App, th: &Theme) -> u16 {
    let dur = app.playback.item.as_ref().map_or(0, |i| i.duration_ms);
    let (full, tip) = scrub::fill(pos, dur, bar.width);
    for x in 0..bar.width {
        let (ch, col) = if x < full { ("━", th.accent) } else if x == full && tip { ("╸", th.accent) } else { ("─", th.border) };
        text(buf, bar.x + x, bar.y, 1, ch, th.s(col));
    }
    app.hit(bar, Hit::Bar(Bar::Seek, bar));
    bar.x + full.min(bar.width.saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TILE: Rgb = Rgb(255, 210, 150);
    const INK: Rgb = Rgb(0, 0, 0);
    /// Cells of odd and even sizes: Noto Sans Mono's and JetBrains Mono's at 12 to 28 pixels, and a few of others.
    const CELLS: [(u32, u32); 18] = [
        (7, 17), (8, 18), (8, 20), (9, 21), (9, 22), (10, 22), (10, 23), (10, 24), (11, 25), (11, 26), (13, 30), (14, 33), (14, 34), (17, 38), (17, 39),
        (7, 15), (9, 19), (16, 33),
    ];

    /// The centre of mass of the picture's symbol, from its middle, in pixels.
    fn off_centre(w: u32, h: u32, playing: bool) -> (f32, f32) {
        let (_, _, px) = button_picture(w, h, playing, TILE, INK);
        let (mut mass, mut mx, mut my) = (0.0, 0.0, 0.0);
        for (i, p) in px.chunks(4).enumerate().filter(|(_, p)| p[3] == 255) {
            let ink = 1.0 - p[0] as f32 / 255.0;
            mass += ink;
            mx += ink * ((i as u32 % w) as f32 + 0.5);
            my += ink * ((i as u32 / w) as f32 + 0.5);
        }
        assert!(mass > 0.0, "{w}×{h}: a symbol");
        (mx / mass - w as f32 / 2.0, my / mass - h as f32 / 2.0)
    }

    #[test]
    fn the_buttons_symbol_is_in_the_middle_of_its_tile() {
        for (cw, ch) in CELLS {
            for cols in [3, 5] {
                for playing in [true, false] {
                    let (x, y) = off_centre(cols * cw, ch, playing);
                    // pause and the triangle's height mirror exactly; its length is sampled in quarter pixels
                    assert!(y.abs() < 0.01 && x.abs() < if playing { 0.01 } else { 0.2 }, "{cw}×{ch} px, {cols} columns, playing {playing}: ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn a_picture_blends_its_edges_by_what_covers_them() {
        // the left half of one pixel
        let (_, _, px) = picture(1, 1, |x, _| (x < 0.5).then_some(TILE));
        assert_eq!(px, [255, 210, 150, 127]);
    }
}
