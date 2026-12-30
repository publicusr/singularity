//! The play controls the player bar and the mini-player share (D99): the play/pause button and the progress line. The
//! button and the line's round head are small pictures where the terminal shows them, as no font puts ▶, ‖, ● and ━
//! exactly in the middle of a cell.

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
///
/// The Sunrise look (D99, on trial): the played part climbs the Theme's colours up to the head, the brightest. The
/// plain line of before is this function with `th.accent` for every played cell and no `sunrise`.
pub fn progress(buf: &mut Buffer, bar: Rect, pos: u64, app: &mut App, th: &Theme) -> u16 {
    let dur = app.playback.item.as_ref().map_or(0, |i| i.duration_ms);
    let (full, tip) = scrub::fill(pos, dur, bar.width);
    let head = full.min(bar.width.saturating_sub(1));
    app.hit(bar, Hit::Bar(Bar::Seek, bar));
    if dur > 0 && bar.width > 0 && sunrise(buf, bar, head, app, th) {
        return bar.x + head;
    }
    for x in 0..bar.width {
        // (in steps, so a cell of progress changes a few cells' colours and not the whole line's)
        let lit = || climb((x as f32 / (full - 1).max(1) as f32 * STEPS).round() / STEPS, th);
        let (ch, col) = if x < full { ("━", lit()) } else if x == full && tip { ("╸", th.ramp_at(1.0)) } else { ("─", th.border) };
        text(buf, bar.x + x, bar.y, 1, ch, th.s(col));
    }
    bar.x + head
}

/// How many steps of colour the played part climbs in cells.
const STEPS: f32 = 24.0;

/// The played part's colour at `t` of the way to the head: the Theme's ramp without its darkest fifth, which wouldn't
/// show on the background.
fn climb(t: f32, th: &Theme) -> Rgb {
    th.ramp_at(0.22 + 0.78 * t)
}

/// [`progress`] in pictures, with a round head in column `head`: false where there are none. The line and its head are
/// pictures together, as a font's `━` isn't always in the middle of its cell. The terminal stretches the line's two
/// from a small one each, so progress moves them and sends no pixels.
fn sunrise(buf: &mut Buffer, bar: Rect, head: u16, app: &mut App, th: &Theme) -> bool {
    let Some((cw, ch)) = app.pixel_over_for(bar) else { return false };
    let Some(kitty) = app.kitty.as_mut() else { return false };
    let (w, h) = (cw.round() as u32, ch.round() as u32);
    crate::ui::blank(buf, bar.x, bar.y, bar.width, th.base());
    let colours = format!("{:?}/{:?}/{:?}", th.ramp, th.accent, th.border);
    let mut place = |part: Part, w: u32, x: u16, cols: u16| {
        if cols > 0 {
            let key = ImageKey { source: format!("progress/{part:?}/{colours}"), w, h };
            kitty.place_rgba(key, Rect::new(bar.x + x, bar.y, cols, 1), None, || line_picture(w, h, part, th));
        }
    };
    place(Part::Played, 64, 0, head);
    place(Part::Head, w, head, 1);
    place(Part::Ahead, 1, head + 1, bar.width - head - 1);
    true
}

/// The pictures [`sunrise`] puts side by side.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Part {
    Played,
    Head,
    Ahead,
}

/// `part` of the line, `w`×`h` pixels: every part's line, and the head on it, exactly around the middle of the height.
fn line_picture(w: u32, h: u32, part: Part, th: &Theme) -> (u32, u32, Vec<u8>) {
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    // whole pixels both sides of the middle, so the line is sharp: an odd height takes an odd thickness
    let thick = |share: f32| {
        let t = (h as f32 * share).round().max(1.0);
        if t as u32 % 2 == h % 2 { t } else { t + 1.0 }
    };
    let (played, ahead) = (thick(0.14) / 2.0, thick(0.04) / 2.0);
    let r = cx.min(h as f32 * 0.27);
    picture(w, h, |x, y| {
        let dy = (y - cy).abs();
        match part {
            Part::Played => (dy < played).then(|| climb(x / w as f32, th)),
            Part::Head if (x - cx).hypot(dy) <= r || x < cx && dy < played => Some(th.ramp_at(1.0)),
            Part::Head | Part::Ahead => (dy < ahead).then_some(th.border),
        }
    })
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

    /// The owner saw a round head a little off the line (D99): in every cell size its middle is the cell's, across and
    /// down, and the line's on both sides has the same middle.
    #[test]
    fn the_head_is_exactly_on_the_line_and_in_its_column() {
        let th = Theme { border: Rgb(1, 1, 1), ..Theme::singularity() };
        for (w, h) in CELLS {
            let (_, _, px) = line_picture(w, h, Part::Head, &th);
            let alpha = |x: u32, y: u32| px[((y * w + x) * 4 + 3) as usize];
            for y in 0..h {
                for x in 0..w {
                    assert_eq!(alpha(x, y), alpha(x, h - 1 - y), "{w}×{h}: as much above as below at ({x}, {y})");
                }
            }
            // the disc alone: the rows over the line
            let (_, _, line) = line_picture(w, h, Part::Played, &th);
            for y in (0..h).filter(|y| line[(y * w * 4 + 3) as usize] == 0) {
                assert!((0..w).all(|x| alpha(x, y) == alpha(w - 1 - x, y)), "{w}×{h}: row {y} is centred in its column");
            }
            for part in [Part::Played, Part::Ahead] {
                let (_, _, px) = line_picture(w, h, part, &th);
                let lit: Vec<u32> = (0..h).filter(|y| px[(y * w * 4 + 3) as usize] > 0).collect();
                assert_eq!(lit[0] + lit[lit.len() - 1], h - 1, "{w}×{h}: {part:?}'s middle");
                assert!(lit.iter().all(|y| px[(y * w * 4 + 3) as usize] == 255), "{w}×{h}: {part:?} is sharp");
            }
        }
    }

    /// An App playing a song of 100 s, with pictures or without, and its progress line 40 columns wide at `pos`.
    fn line(app: &mut App, pos: u64) -> (Buffer, u16, String) {
        let bar = Rect::new(2, 0, 40, 1);
        let th = app.theme.clone();
        let mut buf = Buffer::empty(Rect::new(0, 0, 44, 1));
        let head = progress(&mut buf, bar, pos, app, &th);
        let mut out = vec![];
        if let Some(k) = app.kitty.as_mut() {
            k.flush(&mut out).unwrap();
        }
        (buf, head, String::from_utf8_lossy(&out).into_owned())
    }

    fn playing() -> App {
        let mut app = App::new(None);
        app.playback.item = Some(singularity_proto::Item { uri: "spotify:track:a".into(), duration_ms: 100_000, ..Default::default() });
        app
    }

    #[test]
    fn the_line_climbs_the_themes_colours_to_its_head_without_a_dot_in_cells() {
        let mut app = playing();
        let th = app.theme.clone();
        let (buf, head, _) = line(&mut app, 50_000);
        assert_eq!(head, 22);
        let cells: Vec<_> = (2..42).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(cells[..20].iter().all(|c| *c == "━") && cells[20..].iter().all(|c| *c == "─"), "{cells:?}");
        assert_eq!((buf[(2, 0)].fg, buf[(21, 0)].fg, buf[(22, 0)].fg), (climb(0.0, &th).color(), th.ramp_at(1.0).color(), th.border.color()));
        // the start, the end and no song at all
        assert_eq!((line(&mut app, 0).1, line(&mut app, 100_000).1), (2, 41));
        app.playback.item = None;
        let (buf, head, _) = line(&mut app, 0);
        assert!(head == 2 && (2..42).all(|x| buf[(x, 0)].symbol() == "─"));
    }

    #[test]
    fn progress_moves_the_pictures_and_sends_no_pixels() {
        let mut app = playing();
        app.kitty = Some(crate::gfx::Kitty::new(false));
        app.cell_px = Some((10.0, 20.0));
        let (buf, head, out) = line(&mut app, 50_000);
        assert_eq!((head, out.matches("f=32").count()), (22, 3), "{out:.200}");
        assert!((2..42).all(|x| buf[(x, 0)].symbol() == " "), "no letters under them");
        for (x, cols) in [(3, 20), (23, 1), (24, 19)] {
            assert!(out.contains(&format!("\x1b[1;{x}H\x1b_Ga=p,")) && out.contains(&format!("c={cols},r=1,")), "{x} {cols}: {out:.900}");
        }
        assert_eq!(line(&mut app, 50_500).2, "", "nothing moved, nothing sent");
        let (_, head, out) = line(&mut app, 53_000);
        assert!(head == 23 && !out.contains("f=32") && out.len() < 600, "{} bytes: {out}", out.len());
        // a popup over the line: letters
        app.overlays = vec![Rect::new(10, 0, 5, 1)];
        assert_eq!(line(&mut app, 53_000).0[(2, 0)].symbol(), "━");
    }
}
