//! The house style (D99): what every Widget shares, so one screen reads as one app. The margins inside a Pane, a
//! section's heading, how a time is written, where a name is cut and what an empty Pane looks like are here and nowhere
//! else. All of it follows from a Pane's size, never from the words in it: nothing moves when the song changes.

use crate::theme::Theme;
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use std::borrow::Cow;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// From this many rows inside its frame, a Pane leaves its first row blank.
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
    let rows = crate::lyrics::wrap_indented(why, w as usize, 0);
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
