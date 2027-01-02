//! The house style (D99): what every Widget shares, so one screen reads as one app. The margins inside a Pane, a
//! section's heading, how a time is written, where a name is cut and what an empty Pane looks like are here and nowhere
//! else. All of it follows from a Pane's size, never from the words in it: nothing moves when the song changes.

use crate::app::App;
use crate::theme::{Rgb, Theme};
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::borrow::Cow;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// From this many rows inside its frame, a Pane leaves its first row blank, and its sections have a blank row between.
pub const AIR: u16 = 12;

/// The columns text may use inside `r`: one blank at each side.
pub fn sides(r: Rect) -> (u16, u16) {
    (r.x + 1, r.width.saturating_sub(2))
}

/// `r` without its first row, where it is tall enough to spare one.
pub fn below_air(r: Rect) -> Rect {
    let air = u16::from(r.height >= AIR);
    Rect { y: r.y + air, height: r.height - air, ..r }
}

/// The inside of a Pane within the margins.
pub fn inset(r: Rect) -> Rect {
    let (x, width) = sides(r);
    Rect { x, width, ..below_air(r) }
}

/// `s` in `w` columns: whole where it fits, else cut with an ellipsis. Borrowed when it fits (most names, every frame).
pub fn clip(s: &str, w: u16) -> Cow<'_, str> {
    let w = w as usize;
    if s.width() <= w {
        return s.into();
    }
    if w == 0 {
        return "".into();
    }
    let mut used = 1; // the ellipsis
    let mut out: String = s.chars().take_while(|c| { used += c.width().unwrap_or(0); used <= w }).collect();
    out.push('…');
    out.into()
}

/// `s` wrapped by words into at most `lines` rows, the last cut where it runs on. `wrap` breaks it, `cut` cuts a row.
fn rows(s: &str, lines: u16, wrap: impl Fn(&str) -> Vec<String>, cut: impl Fn(&str) -> String) -> Vec<String> {
    let mut rows = wrap(s);
    let lines = lines.max(1) as usize;
    if rows.len() > lines {
        let rest = rows.split_off(lines - 1).join(" ");
        rows.push(cut(&rest));
    }
    rows
}

/// The name a Pane is about, in bold at the text's size, on the last of `r`'s rows (a longer one grows upwards).
pub fn strong(buf: &mut Buffer, r: Rect, s: &str, th: &Theme) {
    strong_in(buf, r, s, th.fg, th);
}

/// [`strong`] in the colour `c`.
pub fn strong_as(buf: &mut Buffer, r: Rect, s: &str, c: Rgb, th: &Theme) {
    strong_in(buf, r, s, c, th);
}

fn strong_in(buf: &mut Buffer, r: Rect, s: &str, c: Rgb, th: &Theme) {
    let rows = rows(s, r.height, |s| crate::lyrics::wrap(s, r.width as usize), |s| clip(s, r.width).into_owned());
    for (y, row) in (r.bottom().saturating_sub(rows.len() as u16)..r.bottom()).zip(&rows) {
        text(buf, r.x, y, r.width, row, th.s(c).add_modifier(Modifier::BOLD));
    }
}

/// [`strong`] at twice the text's size, two rows a line, in the terminal's own font (D99): each line one image, stored
/// under its words, so a title that stands still costs nothing. The row under `r` stays free; without pictures, or without
/// the letters, it is `strong` there.
pub fn lead(buf: &mut Buffer, r: Rect, s: &str, app: &mut App, th: &Theme) {
    lead_in(buf, r, s, th.fg, app, th);
}

/// Whether [`lead`] would draw `s` in `r` big.
pub fn leads(r: Rect, s: &str, app: &App) -> bool {
    app.pixel_text_for(r).is_some() && crate::bigtext::covers(s)
}

/// [`lead`] in the colour `c`.
pub fn lead_in(buf: &mut Buffer, r: Rect, s: &str, c: Rgb, app: &mut App, th: &Theme) {
    use crate::bigtext::{Span, ascent, covers, key, line, render, width};
    let Some((cw, ch)) = app.pixel_text_for(r).filter(|_| covers(s)) else { return strong_in(buf, Rect { y: r.y + 1, ..r }, s, c, th) };
    let px = (2.0 * ch) as f32 / line();
    let (w, h) = ((r.width as f64 * cw).round() as u32, (2.0 * ch).round() as u32);
    let measure = |s: &str| width(s, px, true);
    let cut = |s: &str| {
        let mut out = s.to_string();
        while !out.is_empty() && measure(&format!("{}…", out.trim_end())) > w as f32 {
            out.pop();
        }
        format!("{}…", out.trim_end())
    };
    let rows = rows(s, r.height / 2, |s| crate::bigtext::wrap(s, w as f32, measure), |s| if measure(s) <= w as f32 { s.to_string() } else { cut(s) });
    let Some(kitty) = app.kitty.as_mut() else { return };
    let top = r.bottom().saturating_sub(2 * rows.len() as u16);
    for (i, row) in rows.iter().enumerate() {
        // as wide as its words, in whole cells
        let cells = (((measure(row) + px * 0.15) as f64 / cw).ceil() as u16).clamp(1, r.width);
        let w = (cells as f64 * cw).round() as u32;
        let spans = [Span { x: 0.0, text: row, rgb: c, px, bold: true }];
        let base = (px * ascent()).round();
        kitty.place_rgba(key(&spans, w, h, base), Rect::new(r.x, top + 2 * i as u16, cells, 2), None, || (w, h, render(&spans, w, h, base)));
    }
}

/// [`lead_in`] from the top of `r`, on as many rows as it needs (at most `r`'s); the rows it took.
pub fn lead_top(buf: &mut Buffer, r: Rect, s: &str, c: Rgb, app: &mut App, th: &Theme) -> u16 {
    use crate::bigtext::{line, width, wrap};
    let Some((cw, ch)) = app.pixel_text_for(r).filter(|_| leads(r, s, app) && r.height >= 2) else {
        let height = (crate::lyrics::wrap(s, r.width as usize).len() as u16).clamp(1, r.height.max(1));
        strong_in(buf, Rect { height, ..r }, s, c, th);
        return height;
    };
    let px = (2.0 * ch) as f32 / line();
    let n = wrap(s, (r.width as f64 * cw).round() as f32, |s: &str| width(s, px, true)).len() as u16;
    let height = 2 * n.clamp(1, r.height / 2);
    lead_in(buf, Rect { height, ..r }, s, c, app, th);
    height
}

/// What the keys do: `⏎ play  ↑ ↓ flip`, as many of them as fit in `r`'s row.
pub fn hints(buf: &mut Buffer, r: Rect, keys: &[(&str, &str)], th: &Theme) {
    let mut x = r.x;
    for (key, does) in keys {
        let (kw, dw) = (key.width() as u16, does.width() as u16);
        if x + kw + 1 + dw > r.right() {
            break;
        }
        text(buf, x, r.y, kw, key, th.s(th.fg));
        text(buf, x + kw + 1, r.y, dw, does, th.s(th.dim));
        x += kw + dw + 3;
    }
}

/// A hairline `w` columns long.
pub fn rule(buf: &mut Buffer, x: u16, y: u16, w: u16, th: &Theme) {
    for i in 0..w {
        text(buf, x + i, y, 1, "─", th.s(th.border));
    }
}

/// A section's heading: its name, a hairline, and at the end what it adds up to, where there's room for all three.
pub fn heading(buf: &mut Buffer, x: u16, y: u16, w: u16, name: &str, note: &str, th: &Theme) {
    let name = clip(name, w);
    let (nw, note_w) = (name.width() as u16, note.width() as u16);
    text(buf, x, y, w, &name, th.s(th.fg).add_modifier(Modifier::BOLD));
    let note_w = if note_w > 0 && nw + note_w + 6 < w { note_w + 1 } else { 0 };
    rule(buf, x + nw + 1, y, w.saturating_sub(nw + 1 + note_w), th);
    if note_w > 0 {
        right(buf, x + w, y, note, th.s(th.dim));
    }
}

/// One row of a list. Its columns come from its width, never from its words, so they line up from row to row and from
/// one Pane to the next.
pub struct Row<'a> {
    pub name: &'a str,
    pub style: Style,
    /// who made it, or what it is: dropped where it has no room for a column of its own
    pub second: &'a str,
    /// its length, in a list that has them (`""`: not known)
    pub time: Option<&'a str>,
    pub bg: ratatui::style::Color,
}

/// From this many columns beside the time a row has its second fact.
const SECOND_FROM: u16 = 34;
/// The time's column, with the gap before it.
const TIME_W: u16 = 6;

impl Row<'_> {
    /// Draw it over `r` (one row), its name `indent` columns in (a folder's contents).
    pub fn draw(&self, buf: &mut Buffer, r: Rect, indent: u16, th: &Theme) {
        let (Rect { x, y, width: w, .. }, dim) = (r, th.s(th.dim).bg(self.bg));
        let time = self.time.unwrap_or_default();
        let tw = time.width() as u16;
        let body = if self.time.is_some() { w.saturating_sub(TIME_W) } else { w };
        // (an hour's time is wider than its column: the words give way on that row)
        let end = if tw > 0 { body.min(w.saturating_sub(tw + 1)) } else { body };
        let second = !self.second.is_empty() && body >= SECOND_FROM;
        let at = if second { body * 55 / 100 } else { end };
        let name_w = at.saturating_sub(indent + u16::from(second));
        text(buf, x + indent, y, name_w, &clip(self.name, name_w), self.style.bg(self.bg));
        if second {
            text(buf, x + at, y, end - at, &clip(self.second, end - at), dim);
        }
        // (a length wider than a narrow Pane is left out, not drawn over its frame and the next Pane: #75)
        if tw > 0 && tw <= w {
            right(buf, x + w, y, time, dim);
        }
    }
}

/// A length or a position: `3:21`, `1:02:07`.
pub fn time(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// `s` ending just before column `x`: a time or a count at the right of its row.
pub fn right(buf: &mut Buffer, x: u16, y: u16, s: &str, st: Style) {
    let w = s.width() as u16;
    text(buf, x.saturating_sub(w), y, w, s, st);
}

/// A Pane with nothing to show: one dim sentence saying why, in its middle.
pub fn empty(buf: &mut Buffer, r: Rect, why: &str, th: &Theme) {
    let (x, w) = if r.width > 2 { sides(r) } else { (r.x, r.width) };
    let rows = crate::lyrics::wrap(why, w as usize);
    let top = crate::balance::centre(r.y, r.height, rows.len() as u16);
    for (y, row) in (top..r.bottom()).zip(&rows) {
        let rw = row.width() as u16;
        text(buf, crate::balance::centre(x, w, rw), y, w, row, th.s(th.dim));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_name_counts_columns_and_ends_in_an_ellipsis() {
        assert_eq!(clip("Nova Drift", 10), "Nova Drift");
        assert_eq!(clip("Nova Drift", 6), "Nova …");
        assert_eq!(clip("Nova Drift", 1), "…");
        assert_eq!(clip("Nova Drift", 0), "");
        for w in 0..20 {
            assert!(clip("光が曲がる光が曲がる", w).width() <= w as usize, "{w}");
        }
    }

    /// The words of a buffer `w` columns wide and one row tall that `f` drew in.
    fn line(w: u16, f: impl Fn(&mut Buffer, &Theme)) -> String {
        let mut buf = Buffer::empty(Rect::new(0, 0, w, 1));
        f(&mut buf, &Theme::singularity());
        (0..w).map(|x| buf[(x, 0)].symbol()).collect()
    }

    #[test]
    fn a_headings_line_fills_what_its_name_and_note_leave() {
        let at = |w, name: &'static str, note: &'static str| line(w, move |b, th| heading(b, 0, 0, w, name, note, th));
        assert_eq!(at(30, "Next in queue", "3 songs"), "Next in queue ──────── 3 songs");
        assert_eq!(at(24, "Next in queue", "3 songs"), "Next in queue ──────────", "no room for the note");
        assert_eq!(at(8, "Next in queue", "3 songs"), "Next in…");
    }

    #[test]
    fn a_rows_columns_come_from_its_width_alone() {
        let at = |w, name: &'static str, second: &'static str, time: Option<&'static str>| {
            line(w, move |b, th| Row { name, style: th.s(th.fg), second, time, bg: th.bg.color() }.draw(b, Rect::new(0, 0, w, 1), 0, th))
        };
        assert_eq!(at(40, "Salt Rooms", "Velvet Harbour", Some("3:21")), "Salt Rooms        Velvet Harbour    3:21");
        assert_eq!(at(40, "Letters from the Northern Shore", "Mira Vale", Some("1:02:07")), "Letters from the… Mira Vale      1:02:07");
        assert_eq!(at(39, "Letters from the Northern Shore", "Mira Vale", Some("3:21")), "Letters from the Northern Shore    3:21", "no second column");
        assert_eq!(at(34, "Salt Rooms", "Velvet Harbour", None), "Salt Rooms        Velvet Harbour  ");
        assert_eq!(at(3, "Salt Rooms", "", Some("3:21")), "   ");
    }

    #[test]
    fn times_have_hours_only_from_an_hour() {
        assert_eq!([time(0), time(201_999), time(3_599_000), time(3_727_000)], ["0:00", "3:21", "59:59", "1:02:07"]);
    }

    #[test]
    fn the_margins_come_from_the_size_alone() {
        assert_eq!(inset(Rect::new(4, 3, 30, 11)), Rect::new(5, 3, 28, 11));
        assert_eq!(inset(Rect::new(4, 3, 30, 12)), Rect::new(5, 4, 28, 11));
        assert_eq!(inset(Rect::new(4, 3, 1, 0)).width, 0);
    }
}
