//! Synced lyrics (#14): the current line lit and held a third of the way down, timestamps like a log
//! (`tail -f lyrics.log`), click a line to seek there. Unsynced lyrics follow the song's progress until the wheel takes
//! over; no lyrics is a calm, empty Pane that says why. Long lines wrap (#30), the timestamp only on the first row; a bar
//! of the accent beside the current line holds its rows together (D99).
//!
//! Scaling: how the lyrics sit in a Pane comes from its size alone (`fit`): a tiny Pane shows the current line and the
//! next. The text always runs from the Pane's left edge like a log and wraps only at
//! the Pane's width, one row after another with no blank rows between lines (a blank row read as a line split in
//! two, and a centred column left dead space either side: both tried and taken out). Between lines the view glides
//! (`ease`). The layout pieces (`wrap`, `fit`, `first_row`, `ease`, `tone`) are plain functions, so another lyrics
//! view can lay out the same way.
//!
//! A big Pane (#53, the owner's contact sheet marks) keeps the cells' look and centres the lines as a block
//! (`centring`); on the pixel tier it also draws them a step larger (`step`: growing with the Pane from the cells' size
//! to `MAX_STEP`, so no size jumps to another font): the same view, in the terminal's own font (`bigtext`), each row an
//! image placed on cells.

use crate::app::{App, Hit};
use crate::house;
use crate::theme::Theme;
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_proto::LyricLine;
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

/// The line playing at `pos_ms`: the last one that has started.
pub fn current(lines: &[LyricLine], pos_ms: u64) -> Option<usize> {
    let n = lines.partition_point(|l| l.start_ms <= pos_ms);
    n.checked_sub(1)
}

/// Every line's rows, kept between frames for the lyrics in hand at one width: wrapping all of a song's lines on every
/// frame was a third of the Client's allocations (#71). Also where the view is (it glides between lines) and whether
/// the reader has taken over an unsynced song with the wheel. `SongLyrics` starts it afresh when new lyrics arrive.
#[derive(Default)]
pub struct Wrapped {
    /// the text width (or the big text's size) the rows are wrapped for
    key: Option<u64>,
    /// whether the fonts draw every line (else big text keeps to the cells), once worked out
    covers: Option<bool>,
    /// the widest row, in the units the rows were wrapped in (columns, or big text's pixels)
    widest: f32,
    /// (line, text)
    rows: Vec<(usize, String)>,
    /// where each line's first row is
    starts: Vec<usize>,
    /// the row after each line's last
    ends: Vec<usize>,
    /// the top of the view, easing toward where it belongs, and when it was last drawn
    shown: f32,
    at: Option<Instant>,
    /// unsynced: the scroll the follow set last frame (the wheel moving it means the reader took over: `held`)
    followed: Option<usize>,
    held: bool,
    /// synced: the wheel takes the view for a while, then it follows the song again
    pub(crate) follow: crate::scroll::Follow,
    /// unsynced: the first row shown
    pub(crate) scroll: usize,
}

impl Wrapped {
    /// For new lyrics of the same song (Spotify's lines, then LRCLIB's with word times): the rows are wrapped afresh,
    /// the view stays where it is (where it glides, the wheel's hold, the reader's scroll).
    pub(crate) fn same_song(self) -> Wrapped {
        Wrapped { shown: self.shown, at: self.at, followed: self.followed, held: self.held, follow: self.follow, scroll: self.scroll, ..Default::default() }
    }

    /// Whether the fonts draw every line, worked out once for the lyrics in hand.
    fn covers(&mut self, lines: &[LyricLine]) -> bool {
        *self.covers.get_or_insert_with(|| lines.iter().all(|l| crate::bigtext::covers(&l.text)))
    }

    /// The widest row as `measure` measures it.
    fn widest(&self, measure: impl Fn(&str) -> f32) -> f32 {
        self.rows.iter().map(|(_, t)| measure(t)).fold(0.0, f32::max)
    }

    /// Every line's rows for a layout (`key`: the text width, or the big text's size) as `wrap` breaks a line: wrapped
    /// again only for another layout (new lyrics start afresh). Whether they were wrapped just now.
    fn wrap(&mut self, lines: &[LyricLine], key: u64, wrap: impl Fn(&str) -> Vec<String>) -> bool {
        if self.key == Some(key) {
            return false;
        }
        self.key = Some(key);
        // each old row's line: a view the reader holds stays on its line (the switch to big text, Q243; a resize)
        let was: Vec<usize> = self.rows.iter().map(|(i, _)| *i).collect();
        self.rows.clear();
        self.starts.clear();
        self.ends.clear();
        for (i, line) in lines.iter().enumerate() {
            self.starts.push(self.rows.len());
            let words = if line.text.trim().is_empty() { "♪" } else { line.text.as_str() };
            self.rows.extend(wrap(words).into_iter().map(|t| (i, t)));
            self.ends.push(self.rows.len());
        }
        if !was.is_empty() {
            let starts = &self.starts;
            let to = |row: usize| was.get(row).and_then(|&i| starts.get(i).copied()).unwrap_or(row);
            self.follow.renumber(to);
            self.scroll = to(self.scroll);
            self.followed = self.followed.map(to);
        }
        true
    }
}

/// The timestamps' column at least, `0:14`, and the gap after it.
const STAMP_W: u16 = 4;
const STAMP_GAP: u16 = 2;
/// The current line's bar and the blank after it.
const BAR_W: u16 = 2;

/// A line's rows: words fill `w` columns; a word too long for a row is broken. Widths are display columns.
pub fn wrap(s: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let mut rows = vec![String::new()];
    for word in s.split_whitespace() {
        let cur = rows.last().unwrap();
        let need = if cur.is_empty() { word.width() } else { cur.width() + 1 + word.width() };
        if need <= w {
            let cur = rows.last_mut().unwrap();
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
            continue;
        }
        if !rows.last().unwrap().is_empty() {
            rows.push(String::new());
        }
        // a word wider than a row is broken across rows
        for c in word.chars() {
            let cur = rows.last().unwrap();
            if !cur.is_empty() && cur.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) > w {
                rows.push(String::new());
            }
            rows.last_mut().unwrap().push(c);
        }
    }
    rows
}

/// How the lyrics sit in a Pane of `w`×`h` cells (inside its frame). It depends on the size only, so nothing jumps
/// while a song plays. Offsets are from the Pane's left edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// where the lines start, timestamps and bar included
    pub left: u16,
    /// the timestamps' width, when there's room for them (0: none)
    pub stamp_w: u16,
    /// the columns of the current line's bar (0: no bar)
    pub bar_w: u16,
    pub text_x: u16,
    pub text_w: u16,
    /// rows for the lyrics (the credit's row not included)
    pub body: u16,
    /// the source credit on the last row, when there are rows to spare
    pub credit: bool,
    /// the body row the current line starts on: about a third of the way down
    pub anchor: u16,
}

/// The layout for a `w`×`h` Pane: flush left like a log (`0:14 │ text`), the text as wide as the Pane allows. `stamp`:
/// how wide the song's last timestamp is (None: the lyrics aren't synced).
pub fn fit(w: u16, h: u16, stamp: Option<u16>) -> Fit {
    let left = u16::from(w > 1);
    let avail = w.saturating_sub(2 * left);
    let stamp_w = stamp.filter(|_| avail >= 34).map_or(0, |s| s.max(STAMP_W));
    let bar_w = if stamp.is_some() && avail >= 8 { BAR_W } else { 0 };
    let gutter = bar_w + if stamp_w > 0 { stamp_w + STAMP_GAP } else { 0 };
    let credit = h >= 8;
    let body = h - u16::from(credit);
    Fit { left, stamp_w, bar_w, text_x: left + gutter, text_w: avail - gutter, body, credit, anchor: body / 3 }
}

/// The first row in view for a current line whose rows are `top..end`: it starts on row `anchor` of the `body` rows,
/// and all its rows are in view (from its start, if it has more rows than the view).
pub fn first_row(top: usize, end: usize, body: usize, anchor: usize) -> usize {
    let first = top.saturating_sub(anchor);
    if end > first + body { end.saturating_sub(body).min(top) } else { first }
}

/// The view's top row `shown` moved toward `target` after `dt` seconds: a glide of about a tenth of a second between
/// lines; a jump (a seek, a new song) is taken at once.
pub fn ease(shown: f32, target: f32, dt: f32) -> f32 {
    let d = target - shown;
    if d.abs() > 12.0 || d.abs() < 0.05 {
        return target;
    }
    shown + d * (1.0 - (-dt / 0.045).exp())
}

/// The smallest Pane (inside its frame, credit row not counted) whose lines grow and move to the middle: smaller ones
/// stay as they are, flush left at the cells' size.
const BIG_W: u16 = 96;
const BIG_H: u16 = 23;
/// How much bigger than the cells a big Pane's lyrics get at most (#53, the owner: "the same font, only a little
/// bigger"; the full screen "a slightly larger font", not the far bigger one before).
pub const MAX_STEP: f32 = 1.5;
/// Below this step the lines stay the cells' own: an image a few per cent bigger isn't worth it.
const PIXEL_STEP: f32 = 1.1;
/// The columns and rows past `BIG_W`×`BIG_H` over which the lines ease from flush left to the Pane's middle, so a Pane
/// a cell bigger never jumps.
const CENTRE_W: f32 = 20.0;
const CENTRE_H: f32 = 8.0;

/// How much bigger than the cells' text the lyrics are drawn in a Pane laid out as `f` (`w` columns): 1 up to a big
/// Pane, then growing with it (its width or height against the big Pane's, whichever is less) to `MAX_STEP`. A step,
/// never a jump: a Pane a column wider draws them at most a 96th bigger, a row taller a 24th.
pub fn step(f: &Fit, w: u16) -> f32 {
    if w < BIG_W || f.body < BIG_H {
        return 1.0;
    }
    (w as f32 / BIG_W as f32).min(f.body as f32 / BIG_H as f32).min(MAX_STEP)
}

/// How far a Pane laid out as `f` (`w` columns) moves its lines toward its middle: 0, flush left like a log, up to a
/// big Pane; 1, a block centred in it (#53: "centre it so a large Pane looks balanced"), eased in over
/// `CENTRE_W`×`CENTRE_H` cells.
pub fn centring(f: &Fit, w: u16) -> f32 {
    if w < BIG_W || f.body < BIG_H {
        return 0.0;
    }
    ((w - BIG_W) as f32 / CENTRE_W).min((f.body - BIG_H) as f32 / CENTRE_H).min(1.0)
}

/// `f` with its lines moved `t` of the way to the middle: the block of the timestamps and the song's `widest` row
/// (columns) centred in the Pane's margins at 1. The text keeps its rows; only where they start moves.
pub fn centred(f: Fit, widest: f32, t: f32) -> Fit {
    let spare = (f.text_w as f32 - widest).max(0.0);
    let shift = (spare / 2.0 * t).floor() as u16;
    Fit { left: f.left + shift, text_x: f.text_x + shift, text_w: f.text_w - 2 * shift, ..f }
}

/// How a big Pane on the pixel tier draws its lines a step larger: their size, a row's height, the columns in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BigFit {
    /// the lines' and the timestamps' pixels to the em: the font's ascent and descent fill a row, as a terminal's
    /// fill a cell
    pub px: f32,
    /// pixels a row takes, top to bottom: `step` cells
    pub row: f32,
    /// pixels from the column's left: where the text starts (after the timestamps)
    pub text_x: f32,
    /// pixels for the text
    pub text_w: f32,
}

impl BigFit {
    /// What the rows depend on, for the wrap cache (kept apart from the cells' widths by its top bit).
    fn key(&self) -> u64 {
        1 << 63 | (self.px.to_bits() as u64) << 16 | (self.text_w as u64) << 48 | self.row as u64
    }

    /// The rows wholly in a body of `cells` cells `ch` pixels tall, wherever the view's top falls in its first cell.
    fn rows(&self, cells: u16, ch: f64) -> usize {
        ((cells as f64 * ch - ch) / self.row as f64).floor().max(1.0) as usize
    }
}

/// The lines a step larger for a Pane laid out as `f` (`w` columns), cells of `cw`×`ch` pixels: `step` times the
/// cells' text, the timestamps as big as the lines, wrapped at the Pane's width. None while the step is too small to
/// leave the cells.
pub fn big_fit(f: &Fit, w: u16, (cw, ch): (f64, f64)) -> Option<BigFit> {
    let s = step(f, w);
    if s < PIXEL_STEP || cw <= 0.0 || ch <= 0.0 {
        return None;
    }
    let row = (s as f64 * ch).round() as f32;
    let px = row / crate::bigtext::line();
    let avail = (f.text_x + f.text_w - f.left) as f32 * cw as f32;
    let text_x = (f.text_x - f.left) as f32 * crate::bigtext::width("0", px, false);
    Some(BigFit { px, row, text_x, text_w: avail - text_x })
}

/// A line's colour by where it is from the current one (`d` = line − current), and whether it is bold: the current line
/// lit, the next one plain, the rest dim, all of them readable.
fn tone(th: &Theme, d: i64) -> (crate::theme::Rgb, bool) {
    match d {
        0 => (th.accent, true),
        1 => (th.fg, false),
        _ => (th.dim, false),
    }
}

/// Line `i`'s `tone` while line `now` is current (before the first one, that is the next); unsynced lyrics are plain.
fn line_tone(th: &Theme, i: usize, now: Option<usize>, synced: bool) -> (crate::theme::Rgb, bool) {
    if synced { tone(th, i as i64 - now.map_or(-1, |c| c as i64)) } else { (th.fg, false) }
}

pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    if r.height == 0 || r.width < 4 {
        return;
    }
    let Some(item) = app.playback.item.as_ref() else {
        return house::empty(buf, r, "nothing playing", th);
    };
    let Some(lyr) = app.lyrics.for_song(&item.uri) else {
        return house::empty(buf, r, "looking for lyrics…", th);
    };
    if lyr.lines.is_empty() {
        let why = if lyr.missing.is_empty() { "no lyrics for this one" } else { lyr.missing.as_str() };
        return house::empty(buf, r, why, th);
    }
    let duration = item.duration_ms;
    let r = house::below_air(r);
    let last = lyr.lines.last().map_or(0, |l| l.start_ms);
    let f = fit(r.width, r.height, lyr.synced.then(|| house::time(last).len() as u16));
    let pos = app.lyrics_position(singularity_proto::now_ms());
    // a big Pane on the pixel tier: the lines a step larger, rows `b.row` pixels tall
    let cpx = app.pixel_text_for(r);
    let Some((lyr, cache)) = app.lyrics.lyrics_view() else { return };
    let big = cpx.filter(|_| cache.covers(&lyr.lines)).and_then(|cpx| big_fit(&f, r.width, cpx).map(|b| (b, cpx)));
    let (body, anchor) = match big {
        Some((b, (_, ch))) => (b.rows(f.body, ch), b.rows(f.body, ch) / 3),
        None => (f.body as usize, f.anchor as usize),
    };
    // every line's rows, and where each line's rows are
    let fresh = match big {
        Some((b, _)) => cache.wrap(&lyr.lines, b.key(), |s| crate::bigtext::wrap(s, b.text_w, |s| crate::bigtext::width(s, b.px, true))),
        None => cache.wrap(&lyr.lines, f.text_w as u64, |s| wrap(s, f.text_w as usize)),
    };
    if fresh {
        cache.widest = match big {
            Some((b, _)) => cache.widest(|s| crate::bigtext::width(s, b.px, true)),
            None => cache.widest(|s| s.width() as f32),
        };
    }
    // a big Pane holds the lines in its middle
    let f = if big.is_none() { centred(f, cache.widest, centring(&f, r.width)) } else { f };
    let now = if lyr.synced { current(&lyr.lines, pos) } else { None };
    let total = cache.rows.len();
    // big text glides by cells: where the view's top is between rows (-1: on a row)
    let mut glide: f32 = -1.0;
    let first = match now {
        // synced: the current line on the anchor row, gliding there from the last one, and always whole in view
        Some(c) => {
            let (top, end) = (cache.starts[c], cache.ends[c]);
            let target = first_row(top, end, body, anchor);
            let dt = cache.at.map_or(1.0, |t| t.elapsed().as_secs_f32());
            cache.shown = if fresh { target as f32 } else { ease(cache.shown, target as f32, dt) };
            if big.is_some() {
                let lo = if end - top <= body { (end - body.min(end)) as f32 } else { top as f32 };
                glide = cache.shown.max(lo).min(top as f32).max(0.0);
            }
            let first = cache.shown.round().max(0.0) as usize;
            if end - top <= body { first.clamp(end - body.min(end), top) } else { top }
        }
        None if lyr.synced => {
            cache.shown = 0.0;
            0
        }
        // unsynced: the reading place follows the song's progress until the wheel moves the view
        None => {
            let max = total.saturating_sub(body);
            if cache.followed.is_some_and(|v| v != cache.scroll) || (cache.followed.is_none() && cache.scroll != 0) {
                cache.held = true;
            }
            if !cache.held && duration > 0 {
                let at = (pos.min(duration) as f64 / duration as f64 * total as f64) as usize;
                cache.scroll = at.saturating_sub(anchor).min(max);
                cache.followed = Some(cache.scroll);
            }
            cache.scroll = cache.scroll.min(max);
            cache.scroll
        }
    };
    // synced: the wheel can hold the view elsewhere for a while (`scroll::Follow`); it glides back from there
    let first = if lyr.synced {
        let held = cache.follow.first(first, total.saturating_sub(body).max(first));
        if cache.follow.held() {
            cache.shown = held as f32;
            glide = held as f32;
        }
        held
    } else {
        first
    };
    cache.at = Some(Instant::now());
    if let Some((b, cpx)) = big {
        let top = if glide >= 0.0 { glide } else { first as f32 };
        let hits = draw_big(r, app, th, &f, &b, cpx, top, now);
        return finish(buf, r, app, th, &f, hits);
    }
    let mut hits = vec![];
    for (k, (i, words)) in cache.rows.iter().enumerate().skip(first).take(body) {
        let (i, y) = (*i, r.y + (k - first) as u16);
        // the tail of a line that starts above the view isn't shown: alone on the top row it read as a line of its own
        // (synced only: unsynced lyrics scroll by rows under the reader's wheel)
        if lyr.synced && cache.starts[i] < first && now != Some(i) {
            continue;
        }
        let current = now == Some(i);
        if f.stamp_w > 0 && cache.starts[i] == k {
            let st = th.s(if current { th.accent } else { th.dim });
            house::right(buf, r.x + f.left + f.stamp_w, y, &house::time(lyr.lines[i].start_ms), st);
        }
        if current && f.bar_w > 0 {
            text(buf, r.x + f.text_x - f.bar_w, y, 1, "│", th.s(th.accent));
        }
        let (c, bold) = line_tone(th, i, now, lyr.synced);
        let st = if bold { th.s(c).add_modifier(Modifier::BOLD) } else { th.s(c) };
        text(buf, r.x + f.text_x, y, f.text_w, words, st);
        if lyr.synced {
            hits.push((Rect::new(r.x, y, r.width, 1), Hit::Lyric(lyr.lines[i].start_ms)));
        }
    }
    finish(buf, r, app, th, &f, hits);
}

/// The credit on the last row, and the lines' click targets.
fn finish(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme, f: &Fit, hits: Vec<(Rect, Hit)>) {
    let Some(lyr) = app.lyrics.current() else { return };
    if f.credit {
        // the longest credit that fits
        let credits = if lyr.synced { vec![format!("lyrics: {}", lyr.source), lyr.source.clone()] } else { vec![format!("lyrics: {} · not time-synced", lyr.source), format!("{} · unsynced", lyr.source), lyr.source.clone()] };
        let credit = credits.iter().find(|c| c.width() < r.width as usize).unwrap_or(credits.last().unwrap());
        let cw = (credit.width() as u16).min(r.width);
        text(buf, r.right().saturating_sub(cw + 1).max(r.x), r.bottom() - 1, cw, credit, th.s(th.dim));
    }
    for (rect, h) in hits {
        app.hit(rect, h);
    }
}

/// The view a step larger: each row in view an image `b.row` pixels tall, the view's top `top` rows down the song (a
/// fraction while it glides: it moves by whole cells, so a row keeps where it falls in its cells and its image). A row
/// that doesn't start on a cell's edge is drawn that far down its image.
/// Returns the lines' click targets, each cell the row mostly over it.
#[allow(clippy::too_many_arguments)]
fn draw_big(r: Rect, app: &mut App, th: &Theme, f: &Fit, b: &BigFit, (cw, ch): (f64, f64), top: f32, now: Option<usize>) -> Vec<(Rect, Hit)> {
    use crate::bigtext::{Span, key, render, width};
    let Some((lyr, cache)) = app.lyrics.lyrics_view() else { return vec![] };
    let (cells, row) = (f.body as i64, b.row as f64);
    let body_px = cells as f64 * ch;
    let off = (top as f64 * row / ch).floor() * ch;
    // a settled view shows only whole rows; one gliding, the rows cut off at its edges too
    let settled = top.fract() == 0.0;
    let first = (off / row).floor() as usize;
    // the view's top row: settled, `top` itself (the row before it can share its first cell, but isn't shown)
    let top_row = if settled { top as usize } else { first };
    // the block (the timestamps and the song's widest row) moved toward the middle, in whole cells
    let column = (b.text_x + b.text_w) as f64;
    let block = (b.text_x + cache.widest + b.px * 0.15) as f64;
    let shift = ((column - block).max(0.0) / 2.0 * centring(f, r.width) as f64 / cw).floor() as u16;
    let left = r.x + f.left + shift;
    // a column of the timestamps and the bar, at the lines' size (a digit: the font may have narrower spaces)
    let col = width("0", b.px, false);
    let mut hits = vec![];
    let mut places = vec![];
    for (k, (i, words)) in cache.rows.iter().enumerate().skip(first) {
        let i = *i;
        // the row's top, pixels below the body's
        let y = k as f64 * row - off;
        if y >= body_px || (settled && y + row > body_px) {
            break;
        }
        if y + row <= 0.0 || (settled && y < 0.0) {
            continue;
        }
        // (as the cells do: the tail of a line that starts above the view isn't shown)
        if lyr.synced && cache.starts[i] < top_row && now != Some(i) {
            continue;
        }
        // the image: from the cell the row starts in, as many cells as it reaches, the row `sub` pixels down it
        let cy = (y / ch).floor() as i64;
        let sub = y - cy as f64 * ch;
        let n = ((sub + row) / ch).ceil() as i64;
        let img_h = (n as f64 * ch).round() as u32;
        let (c0, c1) = (cy.max(0), (cy + n).min(cells));
        if c1 <= c0 {
            continue;
        }
        // the text in the middle of its row
        let baseline = (sub as f32 + (b.row - b.px * crate::bigtext::line()) / 2.0 + b.px * crate::bigtext::ascent()).round();
        let (current, (rgb, bold)) = (now == Some(i), line_tone(th, i, now, lyr.synced));
        let st = house::time(lyr.lines[i].start_ms);
        let mut spans = vec![];
        if f.stamp_w > 0 && cache.starts[i] == k {
            let x = f.stamp_w.saturating_sub(st.len() as u16) as f32 * col;
            spans.push(Span { x, text: &st, rgb: if current { th.accent } else { th.dim }, px: b.px, bold: false });
        }
        if current && f.bar_w > 0 {
            spans.push(Span { x: b.text_x - f.bar_w as f32 * col, text: "│", rgb: th.accent, px: b.px, bold: false });
        }
        spans.push(Span { x: b.text_x, text: words, rgb, px: b.px, bold });
        // as wide as the text (and a little for the last letter's overhang), in whole cells
        let room = r.right().saturating_sub(left).max(1);
        let w_cells = (((b.text_x + width(words, b.px, bold) + b.px * 0.15) as f64 / cw).ceil() as u16).clamp(1, room);
        let img_w = (w_cells as f64 * cw).round() as u32;
        let t = ((c0 - cy) as f64 * ch).round() as u32;
        let crop = (c0 > cy || c1 < cy + n).then(|| [0, t, img_w, (((c1 - c0) as f64 * ch).round() as u32).min(img_h - t)]);
        let k = key(&spans, img_w, img_h, baseline);
        // rendered only when the terminal doesn't hold it yet
        let px = (!app.kitty.as_ref().is_some_and(|kt| kt.holds(&k))).then(|| render(&spans, img_w, img_h, baseline));
        places.push((k, Rect::new(left, r.y + c0 as u16, w_cells, (c1 - c0) as u16), crop, img_w, img_h, px));
        // the cells mostly under this row click to it
        let (h0, h1) = ((y / ch).round().max(0.0) as u16, ((y + row) / ch).round().min(cells as f64) as u16);
        if lyr.synced && h1 > h0 {
            hits.push((Rect::new(r.x, r.y + h0, r.width, h1 - h0), Hit::Lyric(lyr.lines[i].start_ms)));
        }
    }
    if let Some(kt) = app.kitty.as_mut() {
        for (k, rect, crop, img_w, img_h, px) in places {
            kt.place_rgba(k, rect, crop, || (img_w, img_h, px.unwrap_or_default()));
        }
    }
    hits
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_current_line_is_the_last_started() {
        let l: Vec<LyricLine> = [1000u64, 5000, 9000].iter().map(|&s| LyricLine { start_ms: s, ..Default::default() }).collect();
        assert_eq!(current(&l, 0), None);
        assert_eq!(current(&l, 1000), Some(0));
        assert_eq!(current(&l, 8999), Some(1));
        assert_eq!(current(&l, 60_000), Some(2));
    }

    #[test]
    fn long_lines_wrap_by_words_and_long_words_break() {
        assert_eq!(wrap("short", 20), ["short"]);
        assert_eq!(wrap("we drift past the photon sphere", 12), ["we drift", "past the", "photon", "sphere"]);
        assert_eq!(wrap("aaaa bbbb cccc", 9), ["aaaa bbbb", "cccc"]);
        assert_eq!(wrap("aaaa bbb cc", 6), ["aaaa", "bbb cc"]);
        assert_eq!(wrap("abcdefghijkl", 5), ["abcde", "fghij", "kl"]);
        // wide characters count two columns
        assert_eq!(wrap("光が曲がる", 6), ["光が曲", "がる"]);
        for w in 1..40 {
            for row in wrap("Every line a slow orbit, and the long ones fold over onto the next row", w) {
                assert!(row.width() <= w, "{w}: {row:?}");
            }
        }
        // a wide character never makes an empty row
        assert_eq!(wrap("光光", 1), ["光", "光"]);
    }

    #[test]
    fn the_layout_fits_every_size() {
        for w in 0..=300u16 {
            for h in 0..=100u16 {
                // no times, minutes, an hour
                for stamp in [None, Some(4), Some(7)] {
                    let f = fit(w, h, stamp);
                    let ctx = format!("{w}x{h} {stamp:?}: {f:?}");
                    assert!(f.text_x + f.text_w <= w, "{ctx}");
                    assert!(f.body + u16::from(f.credit) <= h && f.anchor < f.body.max(1), "{ctx}");
                    assert!(f.left + f.stamp_w + f.bar_w <= f.text_x, "{ctx}");
                    assert!(stamp.is_some() || f.text_x == f.left, "no times, no bar: {ctx}");
                    // flush left like a log, as wide as the Pane: a cell of margin either side, no dead space
                    assert_eq!(f.left, u16::from(w > 1), "{ctx}");
                    assert_eq!(w - f.text_x - f.text_w, f.left, "{ctx}");
                }
            }
        }
        // the owner's Terminal design: `0:14 │ text` from the left edge, wrapped only at the Pane's width
        let f = fit(72, 27, Some(4));
        assert!(f.stamp_w == 4 && f.text_x == 9 && f.text_w == 62 && f.anchor == 8, "{f:?}");
        // a short one: no credit, the current line on the first row
        let f = fit(10, 2, Some(4));
        assert!(!f.credit && f.anchor == 0 && f.stamp_w == 0 && f.body == 2, "{f:?}");
    }

    #[test]
    fn the_current_line_starts_a_third_down_and_is_always_whole() {
        assert_eq!(first_row(30, 31, 30, 10), 20);
        assert_eq!(first_row(3, 4, 30, 10), 0, "the start of the song: from the top");
        // a line of 6 rows in a view of 4: from its start
        assert_eq!(first_row(30, 36, 4, 1), 30);
        // a line of 3 rows a row under the anchor's reach: moved up just enough
        assert_eq!(first_row(30, 33, 4, 2), 29);
        for body in 1..40 {
            for anchor in 0..body {
                for top in 0..60 {
                    for len in 1..8 {
                        let f = first_row(top, top + len, body, anchor);
                        assert!(f <= top, "the line's start in view");
                        if len <= body {
                            assert!(top + len <= f + body, "the whole line in view");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn the_view_glides_and_jumps_when_far() {
        let mut s = 10.0;
        let mut steps = 0;
        while s != 12.0 {
            s = ease(s, 12.0, 1.0 / 60.0);
            steps += 1;
            assert!(steps < 60, "it gets there");
        }
        assert!(steps >= 4, "over a few frames, not at once: {steps}");
        assert_eq!(ease(10.0, 40.0, 0.016), 40.0, "a seek is taken at once");
        assert_eq!(ease(10.0, 12.0, 5.0), 12.0, "after a long pause, there");
    }

    #[test]
    fn the_current_line_has_a_bar_and_every_other_line_stays_readable() {
        let th = Theme::singularity();
        let mut app = pixel_app(60, 101_000);
        app.kitty = None;
        let mut buf = Buffer::empty(Rect::new(0, 0, 40, 20));
        draw(&mut buf, Rect::new(0, 0, 40, 20), &mut app, &th);
        // the current line's rows, from its click targets: the bar beside each, bold in the accent
        let rows = |app: &App, ms: u64| app.hits.iter().filter(|(_, h)| *h == Hit::Lyric(ms)).map(|(r, _)| r.y).collect::<Vec<_>>();
        for y in 0..19 {
            let (bar, word) = (&buf[(7, y)], &buf[(9, y)]);
            let now = rows(&app, 100_000).contains(&y);
            assert_eq!(bar.symbol() == "│", now, "row {y}");
            if word.symbol() != " " {
                let next = rows(&app, 104_000).contains(&y);
                let want = if now { th.accent } else if next { th.fg } else { th.dim };
                assert_eq!(word.fg, want.color(), "row {y}");
                assert_eq!(word.modifier.contains(Modifier::BOLD), now, "row {y}");
            }
        }
        assert!((0..40).all(|x| buf[(x, 0)].symbol() == " "), "a blank first row");
    }

    /// Lines of a song past ten minutes, or an hour's Episode, keep their timestamps whole and the words in one column.
    #[test]
    fn long_timestamps_get_a_wider_column() {
        for (last, x) in [(200_000u64, 9usize), (700_000, 10), (4_000_000, 12)] {
            let mut app = pixel_app(1, 0);
            app.kitty = None;
            let mut lyr = app.lyrics.current().unwrap().clone();
            lyr.lines = [0, last].map(|start_ms| LyricLine { start_ms, text: "word".into(), ..Default::default() }).to_vec();
            app.playback.item.as_mut().unwrap().uri = "spotify:track:long".into();
            lyr.uri = "spotify:track:long".into();
            app.lyrics_event(lyr);
            let mut buf = Buffer::empty(Rect::new(0, 0, 40, 6));
            draw(&mut buf, Rect::new(0, 0, 40, 6), &mut app, &Theme::singularity());
            let row = |y: u16| (0..40).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>();
            assert_eq!(row(1).trim_end(), format!(" {}   {}", house::time(last), " word"), "{last}");
            assert!([0, 1].iter().all(|&y| row(y).chars().skip(x).collect::<String>().starts_with("word")), "{last}: {}", row(0));
        }
    }

    /// An App on the pixel tier (cells of 10×20 pixels) playing a song of `n` synced lines, paused at `pos`.
    fn pixel_app(n: u64, pos: u64) -> App {
        use singularity_proto::{Item, Lyrics};
        let mut app = App::new(None);
        app.playback.item = Some(Item { uri: "spotify:track:b".into(), name: "Song".into(), duration_ms: 400_000, ..Default::default() });
        app.playback.position_ms = pos;
        let texts = ["Light bends where the music falls", "We drift past the photon sphere", "", "Every line a slow orbit, and the long ones fold over onto the next row when the Pane is narrow", "Hold on"];
        let lines = (0..n).map(|i| LyricLine { start_ms: i * 4_000, text: texts[i as usize % texts.len()].into(), ..Default::default() }).collect();
        app.lyrics_event(Lyrics { uri: "spotify:track:b".into(), synced: true, lines, source: "fake".into(), ..Default::default() });
        app.cell_px = Some((10.0, 20.0));
        app.kitty = Some(crate::gfx::Kitty::new(false));
        app
    }

    /// Draw the lyrics into a `w`×`h` Pane at (1, 1); the cells' text and what went to the terminal.
    fn frame(app: &mut App, w: u16, h: u16) -> (Vec<String>, String) {
        let th = Theme::singularity();
        let mut buf = Buffer::empty(Rect::new(0, 0, w + 2, h + 2));
        app.hits.clear();
        draw(&mut buf, Rect::new(1, 1, w, h), app, &th);
        let rows = (0..h + 2).map(|y| (0..w + 2).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect();
        let mut out = vec![];
        app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
        (rows, String::from_utf8_lossy(&out).into_owned())
    }

    /// Q243 (the owner: now and then a start took 10–15 s): no frame waits for the scan of the system's fonts that big
    /// text needs (`bigtext::warm`, thousands of faces; seconds when they aren't in memory). Until it's done the
    /// library's ⌂, the lyrics and Karaoke draw as on the cell tier; the first frame after it has big text.
    #[test]
    fn a_frame_never_waits_for_the_font_scan() {
        use crate::layout::{Axis, Node, Size};
        use crate::pane::Widget;
        // the whole screen, through `ui::frame`: its rows and how many images it placed
        let screen = |app: &mut App| {
            let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(240, 80)).unwrap();
            t.draw(|f| crate::ui::frame(f, app)).unwrap();
            let buf = t.backend().buffer().clone();
            let rows: Vec<String> = (0..80).map(|y| (0..240).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
            let mut out = vec![];
            app.kitty.as_mut().unwrap().flush(&mut out).unwrap();
            // (the player bar's own pictures are below row 75)
            (rows, placements(&String::from_utf8_lossy(&out)).iter().filter(|p| p.1 < 75).count())
        };
        // `widget` in a big Pane, Home beside it
        let alone = |widget| Node::split(Axis::Horizontal, Size::Cells(200), Node::pane(widget), Node::pane(Widget::Home)).into();
        // all three at once (the owner's layout has the library and the lyrics), then each alone
        let mut app = pixel_app(60, 101_000);
        let top = Node::split(Axis::Horizontal, Size::Cells(40), Node::pane(Widget::Library), Node::pane(Widget::Lyrics));
        let bottom = Node::split(Axis::Horizontal, Size::Cells(200), Node::pane(Widget::Karaoke), Node::pane(Widget::Home));
        app.layout = Node::split(Axis::Vertical, Size::Cells(40), top, bottom).into();
        crate::bigtext::pretend_still_finding(true);
        let (rows, images) = screen(&mut app);
        crate::bigtext::pretend_still_finding(false);
        assert!(rows.iter().any(|r| r.contains("Light bends where the music falls")) && images == 0, "cells meanwhile, no big text: {rows:#?}");
        // the song's current line in the cells: the lyrics as text, Karaoke in the cells' block letters
        for (widget, cells) in [(Widget::Lyrics, "Light bends where the music falls"), (Widget::Karaoke, "██")] {
            let mut app = pixel_app(60, 101_000);
            app.layout = alone(widget);
            crate::bigtext::pretend_still_finding(true);
            let (rows, images) = screen(&mut app);
            crate::bigtext::pretend_still_finding(false);
            assert!(rows.iter().any(|r| r.contains(cells)), "{widget:?}: the song's line in the cells meanwhile: {rows:#?}");
            assert_eq!(images, 0, "{widget:?}: no big text yet");
            // the next frame: big text, and the line's cells are no longer drawn
            let (rows, images) = screen(&mut app);
            assert!(images > 0, "{widget:?}: big text once the fonts are found");
            assert!(!rows.iter().any(|r| r.contains(cells)), "{widget:?}: the line is an image now: {rows:#?}");
        }
        // Home's ⌂ in the library: the dots meanwhile, then big (a system font has it here)
        crate::bigtext::pretend_system_has(true);
        let mut app = pixel_app(60, 101_000);
        app.layout = alone(Widget::Library);
        crate::bigtext::pretend_still_finding(true);
        let (rows, images) = screen(&mut app);
        crate::bigtext::pretend_still_finding(false);
        let (_, after) = screen(&mut app);
        crate::bigtext::pretend_system_has(false);
        assert!(images == 0 && rows.iter().any(|r| r.chars().any(|c| ('\u{2801}'..='\u{28ff}').contains(&c))), "the dots meanwhile: {rows:#?}");
        assert!(after > 0, "the big ⌂ once the fonts are found");
    }

    /// Q243: the switch from cells to big text wraps the lines afresh (other rows): a view the wheel holds stays on the
    /// line it showed, synced (`scroll::Follow`) and unsynced (the reader's scroll).
    #[test]
    fn the_view_stays_on_its_line_when_big_text_comes_in() {
        use singularity_proto::Lyrics;
        for synced in [true, false] {
            let mut app = pixel_app(60, 101_000);
            // every other line of wide letters: a row in the cells, more in big text (a W is wider than a cell there), so
            // the rows after it are numbered anew
            let long = "WMW MWM ".repeat(18);
            let lines = (0..60u64).map(|i| LyricLine { start_ms: i * 4_000, text: if i % 2 == 0 { format!("{i} {long}") } else { format!("line {i}") }, ..Default::default() }).collect();
            app.lyrics_event(Lyrics { uri: "spotify:track:b".into(), synced, lines, source: "fake".into(), ..Default::default() });
            // cells: the wheel takes the view 30 rows on
            let (w, h) = (178, 47);
            crate::bigtext::pretend_still_finding(true);
            let _ = frame(&mut app, w, h);
            assert!(app.lyrics.wheel_lyrics(30));
            let _ = frame(&mut app, w, h);
            // the line the view starts on, and the row that line starts on
            let shown = |app: &mut App| {
                let (_, cache) = app.lyrics.lyrics_view().unwrap();
                let first = if synced { cache.follow.first(0, usize::MAX) } else { cache.scroll };
                let line = cache.rows[first].0;
                (line, cache.starts[line])
            };
            let (before, row_before) = shown(&mut app);
            crate::bigtext::pretend_still_finding(false);
            // big text: wrapped afresh, the view still on the same line
            let _ = frame(&mut app, w, h);
            let (after, row_after) = shown(&mut app);
            assert_eq!(after, before, "synced {synced}: the view stays on line {before}");
            assert_ne!(row_after, row_before, "synced {synced}: (the test's point: that line's rows moved)");
        }
    }

    /// Every placement in `out`: (column, row, columns, rows), 0-based.
    pub(crate) fn placements(out: &str) -> Vec<(u16, u16, u16, u16)> {
        out.split("\x1b[")
            .filter_map(|s| {
                let (pos, rest) = s.split_once('H')?;
                let rest = rest.strip_prefix("\x1b_Ga=p,")?;
                let (y, x) = pos.split_once(';')?;
                let num = |k: &str| rest.split(',').find_map(|kv| kv.strip_prefix(k)?.parse::<u16>().ok());
                Some((x.parse::<u16>().ok()? - 1, y.parse::<u16>().ok()? - 1, num("c=")?, num("r=")?))
            })
            .collect()
    }

    /// #53: no jump to another font at any size. The lines grow a step with the Pane, from the cells' size, never
    /// more than a 96th a column (a 24th a row), and move to its middle as gently.
    #[test]
    fn lyrics_grow_a_step_with_the_pane_and_never_jump() {
        for w in 0..=300u16 {
            for h in 0..=100u16 {
                let f = fit(w, h, Some(4));
                let (s, t) = (step(&f, w), centring(&f, w));
                let ctx = format!("{w}x{h}: {s} {t}");
                assert!((1.0..=MAX_STEP).contains(&s) && (0.0..=1.0).contains(&t), "{ctx}");
                if w < BIG_W || f.body < BIG_H {
                    assert!(s == 1.0 && t == 0.0, "small and medium Panes as before: {ctx}");
                }
                for (w2, h2) in [(w + 1, h), (w, h + 1)] {
                    let f2 = fit(w2, h2, Some(4));
                    let (s2, t2) = (step(&f2, w2), centring(&f2, w2));
                    let most = if w2 > w { 1.0 / BIG_W as f32 } else { 1.0 / BIG_H as f32 };
                    assert!(s2 >= s && s2 - s <= most + 1e-4, "a cell bigger, a little bigger: {ctx} → {s2}");
                    assert!(t2 >= t && t2 - t <= 1.0 / CENTRE_H.min(CENTRE_W) + 1e-4, "{ctx} → {t2}");
                }
                if let Some(b) = big_fit(&f, w, (10.0, 20.0)) {
                    let ctx = format!("{ctx}: {b:?}");
                    assert!(s >= PIXEL_STEP, "{ctx}");
                    // the row `s` cells tall, the font's height filling it, the timestamps as big as the lines
                    assert!((b.row - s * 20.0).abs() <= 0.5 && (b.px * crate::bigtext::line() - b.row).abs() < 0.01, "{ctx}");
                    assert!((b.text_x - 8.0 * crate::bigtext::width("0", b.px, false)).abs() < 0.01, "{ctx}");
                    assert!(b.text_x + b.text_w <= (w - 2) as f32 * 10.0 + 0.01, "{ctx}");
                    assert!(b.rows(f.body, 20.0) as f32 * b.row <= (f.body - 1) as f32 * 20.0, "{ctx}");
                }
            }
        }
        // the contact sheet's big Pane a step larger, the full screen and the owner's big window the most
        let at = |w: u16, h: u16| step(&fit(w - 2, h - 2, Some(4)), w - 2);
        assert!((1.2..1.25).contains(&at(120, 40)), "{}", at(120, 40));
        assert_eq!((at(180, 49), at(242, 67)), (MAX_STEP, MAX_STEP));
        // medium Panes, the Terminal design's lyrics: the cells' own
        assert!(big_fit(&fit(58, 18, Some(4)), 58, (10.0, 20.0)).is_none() && big_fit(&fit(72, 27, Some(4)), 72, (10.0, 20.0)).is_none());
    }

    /// The owner's marks on the contact sheet (#53): a big Pane jumped to a far bigger font, out of place in the app.
    /// Now it is the cells' own look (the same font, timestamps as big as the lines, the current line bold beside its bar)
    /// a step larger, growing with the Pane to 1.5×, as a block in the Pane's middle.
    #[test]
    fn a_big_pane_on_the_pixel_tier_draws_the_cells_text_a_step_larger_and_centred() {
        let mut app = pixel_app(60, 101_000);
        // the contact sheet's big 120×40 and full 180×49 Panes, and the owner's big window, inside their frames
        for (w, h, step) in [(118u16, 38u16, 118.0f32 / 96.0), (178, 47, 1.5), (240, 65, 1.5)] {
            let (rows, out) = frame(&mut app, w, h);
            // the lyrics are images now, not cells (the credit is still text)
            assert!(!rows.iter().any(|r| r.contains("photon") || r.contains("1:40")), "{w}x{h}: {rows:#?}");
            assert!(rows.iter().any(|r| r.contains("lyrics: fake")));
            let placed = placements(&out);
            assert!(placed.len() >= 8, "{w}x{h}: {placed:?}");
            for &(x, y, c, r) in &placed {
                assert!(x >= 1 && x + c <= w + 1 && y >= 1 && y + r <= h + 1, "{w}x{h}: inside the Pane: {placed:?}");
                // a row is a step taller than a cell, not several cells
                assert!(r <= 3, "{w}x{h}: {placed:?}");
            }
            // rows `step` cells apart: the lines' click targets, a row each, share out the cells they cover
            let mut ys: Vec<(u16, u16)> = app.hits.iter().filter(|(_, h)| matches!(h, Hit::Lyric(_))).map(|(r, _)| (r.y, r.bottom())).collect();
            ys.sort();
            let span = (ys.last().unwrap().1 - ys[0].0) as f32;
            assert!((span / ys.len() as f32 - step).abs() < 0.1, "{w}x{h}: {} rows over {span} cells: {ys:?}", ys.len());
            assert!(ys.windows(2).all(|p| p[0].1 == p[1].0), "{w}x{h}: one row after another: {ys:?}");
            // centred: as much Pane left of the block, from the timestamps to the widest line, as right
            let (left, right) = (placed[0].0 - 1, w + 1 - placed.iter().map(|p| p.0 + p.2).max().unwrap());
            // (its widest row is measured in bold, as it is while it is sung: a little more room on the right)
            assert!(left >= 3 && right + 1 >= left && right <= left + w / 12, "{w}x{h}: {left} left, {right} right: {placed:?}");
            assert!(placed.iter().all(|p| p.0 == left + 1), "{w}x{h}: {placed:?}");
            // the current line (line 25, at 100 s) a third of the way down
            let cur = app.hits.iter().find(|(_, h)| *h == Hit::Lyric(100_000)).map(|(r, _)| *r).unwrap();
            let third = 1 + (h - 1) / 3;
            assert!(cur.y.abs_diff(third) <= 2, "{w}x{h}: {cur:?}");
        }
        // steady: the next frame sends nothing new and renders no glyph
        let _ = frame(&mut app, 240, 65);
        let before = crate::bigtext::rasterized();
        let (_, out) = frame(&mut app, 240, 65);
        assert!(!out.contains("a=t,"), "nothing re-sent: {out:.300}");
        assert_eq!(crate::bigtext::rasterized(), before);
        // a popup over the Pane: the cells take over and the images go
        app.overlays = vec![Rect::new(50, 20, 40, 10)];
        let (rows, out) = frame(&mut app, 240, 65);
        assert!(rows.iter().any(|r| r.contains("1:40  │ Light bends")), "{rows:#?}");
        assert!(out.contains("a=d,d=i") && placements(&out).is_empty(), "{out:.300}");
        app.overlays.clear();
        // a small Pane: the cells, as before
        let (rows, out) = frame(&mut app, 72, 27);
        assert!(rows.iter().any(|r| r.contains("1:40  │ Light bends")) && placements(&out).is_empty());
    }

    /// As in the cells (the 2026-11-05 audit): the tail of a line that starts above the view never shows alone on the
    /// top row. Rows a step taller than a cell put the view's top inside a cell, which once let such a tail through.
    #[test]
    fn a_settled_big_view_never_starts_with_a_lines_tail() {
        use singularity_proto::Lyrics;
        let mut app = pixel_app(60, 0);
        let long = "Every line a slow orbit and the long ones fold over onto the next row and the one after that when the Pane is not wide enough to hold them whole";
        let lines = (0..60u64).map(|i| LyricLine { start_ms: i * 4_000, text: if i % 2 == 0 { format!("{i} {long}") } else { format!("line {i}") }, ..Default::default() }).collect();
        app.playback.item.as_mut().unwrap().uri = "spotify:track:w".into();
        app.lyrics_event(Lyrics { uri: "spotify:track:w".into(), synced: true, lines, source: "fake".into(), ..Default::default() });
        for (w, h) in [(108u16, 28u16), (116, 36), (128, 38), (140, 44)] {
            for line in 0..60u64 {
                app.playback.position_ms = line * 4_000 + 100;
                // settled: two frames with the glide's time long past
                for _ in 0..2 {
                    app.lyrics.lyrics_view().unwrap().1.at = None;
                    let _ = frame(&mut app, w, h);
                }
                let (cells, _) = frame(&mut app, w, h);
                assert!(!cells.iter().any(|r| r.contains("│")), "{w}x{h}: big text");
                let (lyr, cache) = app.lyrics.lyrics_view().unwrap();
                let wraps = cache.ends.iter().zip(&cache.starts).any(|(e, s)| e - s > 1);
                assert!(wraps, "{w}x{h}: the long lines wrap in big text");
                // every line shown shows all its rows (the current one may be taller than the view)
                let mut shown: Vec<(u16, u64)> = app.hits.iter().filter_map(|(r, h)| if let Hit::Lyric(ms) = h { Some((r.y, *ms)) } else { None }).collect();
                shown.sort();
                let top = shown[0].1;
                let i = lyr.lines.iter().position(|l| l.start_ms == top).unwrap();
                let rows = shown.iter().filter(|s| s.1 == top).count();
                assert!(rows == cache.ends[i] - cache.starts[i] || i as u64 == line, "{w}x{h} at line {line}: line {i} starts the view with {rows} of its {} rows", cache.ends[i] - cache.starts[i]);
            }
        }
    }

    #[test]
    fn big_text_draws_at_every_size_and_moment_inside_its_pane() {
        let mut app = pixel_app(60, 0);
        for &(w, h) in &[(96u16, 25u16), (100, 30), (120, 36), (160, 45), (200, 50), (240, 65), (256, 64), (260, 70), (300, 100), (97, 90), (300, 26)] {
            for pos in [0u64, 1_000, 13_000, 14_100, 77_000, 239_000, 400_000] {
                app.playback.position_ms = pos;
                let (_, out) = frame(&mut app, w, h);
                for &(x, y, c, r) in &placements(&out) {
                    assert!(x >= 1 && x + c <= w + 1 && y >= 1 && y + r <= h + 1, "{w}x{h} at {pos}: ({x},{y},{c},{r})");
                }
                for (r, _) in &app.hits {
                    assert!(r.y >= 1 && r.bottom() <= h + 1, "{w}x{h} at {pos}: {r:?}");
                }
            }
        }
        // a song the fonts can't draw keeps to the cells
        let mut other = app.lyrics.current().unwrap().clone();
        other.lines[3].text = "光が曲がる".into();
        other.uri = "spotify:track:c".into();
        app.playback.item.as_mut().unwrap().uri = "spotify:track:c".into();
        app.lyrics_event(other);
        app.playback.position_ms = 12_100;
        let (rows, out) = frame(&mut app, 240, 65);
        assert!(placements(&out).is_empty() && rows.iter().any(|r| r.contains("光")), "{rows:#?}");
    }

    /// What big text costs (run in release: `cargo test --release -p singularity -- --ignored big_text_cost
    /// --nocapture`): a steady frame, a frame where the line changes, against the cells.
    #[test]
    #[ignore]
    fn big_text_cost() {
        let time = |label: &str, n: u32, f: &mut dyn FnMut(u32)| {
            let t = Instant::now();
            for i in 0..n {
                f(i);
            }
            println!("{label}: {:.1} µs a frame", t.elapsed().as_secs_f64() * 1e6 / n as f64);
        };
        for (w, h) in [(240u16, 65u16), (120, 36)] {
            let mut app = pixel_app(60, 41_000);
            let _ = frame(&mut app, w, h);
            time(&format!("{w}x{h} big, steady"), 2_000, &mut |_| {
                let _ = frame(&mut app, w, h);
            });
            // every frame a new line (worst case: each a fresh set of images, glyphs cached)
            time(&format!("{w}x{h} big, a new line every frame"), 200, &mut |i| {
                app.playback.position_ms = (i as u64 % 55) * 4_000 + 100;
                let _ = frame(&mut app, w, h);
            });
            let mut cells = pixel_app(60, 41_000);
            cells.cell_px = None;
            time(&format!("{w}x{h} cells, steady"), 2_000, &mut |_| {
                let _ = frame(&mut cells, w, h);
            });
        }
    }
}
