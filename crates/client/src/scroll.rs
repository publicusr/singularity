//! Scrolling, wherever there's more than fits. Every popup is an `app::Modal` and `App::modal_scroll` says what the
//! wheel does in it; every Widget is a `pane::Widget` and every main-Pane page an `app::Page`, and `App::pane_wheel`
//! says what it does over them. A list moves its selection with [`moved`] and shows a [`window`] that follows it (over
//! a Pane the wheel scrolls a list's view instead, [`Wheeled`], D86, and in a popup, [`WheelView`], #148), text taller
//! than its box scrolls with a [`TextScroll`], and a view that follows the song (lyrics) is a [`Follow`].

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use std::cell::Cell;
use std::time::{Duration, Instant};

/// A list's selection `rows` rows on (negative: up), kept inside a list of `len` items.
pub fn moved(sel: usize, rows: i32, len: usize) -> usize {
    (sel as i64 + rows as i64).clamp(0, len.saturating_sub(1) as i64) as usize
}

/// The first row to show so that `sel` stays in a window of `rows` rows over `len` items.
pub fn window(sel: usize, rows: usize, len: usize) -> usize {
    let rows = rows.max(1);
    sel.saturating_sub(rows - 1).min(len.saturating_sub(rows))
}

/// The first row to show so that `sel` stays in a window of `rows` rows over `len` items, moving the window that
/// starts at `top` no more than that takes: it stays put while `sel` shows in it (#176: the pointer highlighting a row
/// the wheel brought into view put the window back where [`window`] has it).
pub fn reveal(sel: usize, top: usize, rows: usize, len: usize) -> usize {
    let rows = rows.max(1);
    let top = if sel < top {
        sel
    } else if sel >= top + rows {
        sel + 1 - rows
    } else {
        top
    };
    top.min(len.saturating_sub(rows))
}

/// Text that can be taller than its popup: how far it's scrolled, and how far it can go (learnt when it's drawn, so
/// the wheel never takes it past its end; drawing takes `&self`, hence the cells).
#[derive(Default, Clone, Debug, PartialEq)]
pub struct TextScroll {
    offset: Cell<usize>,
    max: Cell<usize>,
}

impl TextScroll {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn offset(&self) -> usize {
        self.offset.get()
    }

    /// `rows` rows on (negative: back), within what the last frame showed there is.
    pub fn by(&self, rows: i32) {
        self.offset.set((self.offset.get() as i64 + rows as i64).clamp(0, self.max.get() as i64) as usize);
    }

    pub fn reset(&self) {
        self.offset.set(0);
    }

    /// `len` rows of content in a box `rows` tall: the first one to show (the offset, clamped to the new end).
    pub fn window(&self, len: usize, rows: usize) -> usize {
        self.max.set(len.saturating_sub(rows));
        self.offset.set(self.offset.get().min(self.max.get()));
        self.offset.get()
    }

    /// Draw content of any height into `r`, scrolled: `body` draws into a tall scratch area shaped like `r` and
    /// returns how many rows it used.
    pub fn draw(&self, buf: &mut Buffer, r: Rect, body: impl FnOnce(&mut Buffer, Rect) -> u16) {
        if r.is_empty() {
            return;
        }
        let tall = Rect::new(r.x, r.y, r.width, 256.max(r.height));
        let mut scratch = Buffer::empty(tall);
        // the popup's own background
        let base = buf[(r.x, r.y)].style();
        scratch.set_style(tall, base);
        let used = body(&mut scratch, tall).min(tall.height);
        let first = self.window(used as usize, r.height as usize) as u16;
        for y in 0..r.height.min(tall.height - first) {
            for x in r.x..r.right() {
                buf[(x, r.y + y)] = scratch[(x, r.y + first + y)].clone();
            }
        }
    }
}

/// A list's view under the wheel (D86): the wheel and the touchpad scroll the view and leave the highlight where it
/// is; keys, a click or the pointer moving over a row move the highlight, and the view follows it again (the list's
/// own reveal or [`window`]). The list keeps its first row shown itself; this says which of the two has the view.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wheeled {
    /// the highlight when the wheel last moved the view (None: the view follows the highlight)
    held: Option<usize>,
    /// the last first row there is, as the last frame had it
    end: usize,
}

impl Wheeled {
    /// The wheel: the view's first row `top` moves `rows` on (negative: up), within what the last frame showed there
    /// is, and the highlight `sel` stays.
    pub fn by(&mut self, top: &mut usize, rows: i32, sel: usize) {
        *top = (*top as i64 + rows as i64).clamp(0, self.end as i64) as usize;
        self.held = Some(sel);
    }

    /// Whether the wheel has the view while the highlight is on `sel`.
    pub fn holds(&self, sel: usize) -> bool {
        self.held == Some(sel)
    }

    /// The view follows the highlight again (a key that acts on it).
    pub fn release(&mut self) {
        self.held = None;
    }

    /// A key: the view follows the highlight `sel` again; whether the wheel had it until now.
    pub fn take(&mut self, sel: usize) -> bool {
        let held = self.holds(sel);
        self.release();
        held
    }

    /// The list changed under a view the wheel has, and the highlight's row is at `sel` now: the wheel keeps it.
    pub fn keep(&mut self, sel: usize) {
        if self.held.is_some() {
            self.held = Some(sel);
        }
    }

    /// Whether a view whose first row is `top` shows the list's end (as the last frame had it).
    pub fn at_end(&self, top: usize) -> bool {
        top >= self.end
    }

    /// Drawing: whether the view follows the highlight `sel` this frame (not while it is where the wheel left it);
    /// `end` is the last first row there is.
    pub fn follows(&mut self, sel: usize, end: usize) -> bool {
        self.end = end;
        if self.held == Some(sel) {
            return false;
        }
        self.held = None;
        true
    }
}

/// A popup's list under the wheel, as a Pane's (#148, Q146): the wheel scrolls the view and leaves the highlight
/// ([`Wheeled`]); keys bring the view back to the highlight, which it then follows as before ([`window`]). It keeps
/// the first row shown and how many rows show, as the last frame had them.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct WheelView {
    top: usize,
    rows: usize,
    end: usize,
    wheeled: Wheeled,
}

impl WheelView {
    /// The wheel: the view `rows` rows on (negative: up), within what the last frame showed there is; the highlight
    /// `sel` stays.
    pub fn by(&mut self, rows: i32, sel: usize) {
        self.wheeled.by(&mut self.top, rows, sel);
    }

    /// Drawing: the first row to show of `len` in `rows` rows, the highlight on `sel`.
    pub fn first(&mut self, sel: usize, rows: usize, len: usize) -> usize {
        let rows = rows.max(1);
        self.end = len.saturating_sub(rows);
        self.top = if self.wheeled.follows(sel, self.end) { window(sel, rows, len) } else { self.top.min(self.end) };
        self.rows = rows;
        self.top
    }

    /// A key: the view follows the highlight `sel` again. True when the wheel had the view and `sel` wasn't in it (a
    /// key that acts on the highlight then only brings it back: nothing acts on a row unseen).
    pub fn back(&mut self, sel: usize) -> bool {
        self.wheeled.take(sel) && !(self.top..self.top + self.rows).contains(&sel)
    }

    /// The view follows the highlight again (a paste into the popup's filter).
    pub fn release(&mut self) {
        self.wheeled.release();
    }

    /// The first row shown.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn top(&self) -> usize {
        self.top
    }

    /// Whether there's more than shows, as the last frame had it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn scrolls(&self) -> bool {
        self.end > 0
    }
}

/// How long a view that follows the song stays where the wheel left it before it follows again.
pub const HOLD: Duration = Duration::from_secs(5);

/// A view that follows something by itself (lyrics follow the song) until the wheel takes it: then it stays where the
/// wheel put it until [`HOLD`] after the last notch, and goes back to following. Drawing takes `&self`, hence the cells.
#[derive(Default, Debug)]
pub struct Follow {
    /// the first row the last frame showed, and the last first row the wheel may take it to
    shown: Cell<usize>,
    max: Cell<usize>,
    /// where the wheel put it, and when
    held: Cell<Option<(usize, Instant)>>,
}

impl Follow {
    /// `rows` rows on (negative: back) from what's on screen, within what there is; held there for a while.
    pub fn by(&self, rows: i32) {
        let from = self.held.get().map_or(self.shown.get(), |(at, _)| at) as i64;
        let to = (from + rows as i64).clamp(0, self.max.get() as i64) as usize;
        self.held.set(Some((to, Instant::now())));
    }

    /// The rows were numbered anew (wrapped for another layout): the view, and where the wheel holds it, move to `to`
    /// of the rows they were on. The hold keeps its time.
    pub fn renumber(&self, to: impl Fn(usize) -> usize) {
        self.shown.set(to(self.shown.get()));
        if let Some((at, t)) = self.held.get() {
            self.held.set(Some((to(at), t)));
        }
    }

    /// Whether the wheel has the view.
    pub fn held(&self) -> bool {
        self.held.get().is_some_and(|(_, t)| t.elapsed() < HOLD)
    }

    /// The first row to show: `auto` (where following puts it), unless the wheel has the view; `max` is the last first
    /// row the wheel may take it to.
    pub fn first(&self, auto: usize, max: usize) -> usize {
        self.max.set(max);
        let first = match self.held.get() {
            Some((at, _)) if self.held() => at.min(max),
            _ => {
                self.held.set(None);
                auto
            }
        };
        self.shown.set(first);
        first
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_following_view_is_held_by_the_wheel_then_follows_again() {
        let f = Follow::default();
        assert_eq!(f.first(7, 20), 7, "following");
        f.by(3);
        assert!(f.held());
        assert_eq!(f.first(8, 20), 10, "from what was on screen, and held while the song moves on");
        f.by(-100);
        assert_eq!(f.first(9, 20), 0, "stops at the top");
        f.by(100);
        assert_eq!(f.first(9, 20), 20, "and at the end");
        // the hold runs out
        f.held.set(Some((20, Instant::now() - HOLD)));
        assert_eq!(f.first(9, 20), 9);
        assert!(!f.held());
    }

    #[test]
    fn the_wheel_takes_a_lists_view_until_the_highlight_moves() {
        let (mut w, mut top) = (Wheeled::default(), 0);
        assert!(w.follows(2, 10), "following the highlight");
        w.by(&mut top, 4, 2);
        assert_eq!(top, 4);
        assert!(!w.follows(2, 10), "the wheel has the view while the highlight stays");
        w.by(&mut top, 100, 2);
        assert_eq!(top, 10, "and stops at the end");
        w.by(&mut top, -100, 2);
        assert_eq!(top, 0, "and at the top");
        assert!(w.follows(3, 10), "the highlight moved: the view follows it again");
        assert!(w.follows(3, 10));
    }

    #[test]
    fn lists_and_text_stay_inside() {
        assert_eq!((moved(0, -1, 5), moved(3, 1, 5), moved(4, 1, 5), moved(2, 10, 5), moved(0, 1, 0)), (0, 4, 4, 4, 0));
        assert_eq!((window(0, 3, 10), window(5, 3, 10), window(9, 3, 10), window(2, 10, 4)), (0, 3, 7, 0));
        // from where the window is: it stays while the row shows, and moves only as far as it must
        assert_eq!((reveal(5, 4, 3, 10), reveal(4, 4, 3, 10), reveal(2, 4, 3, 10), reveal(8, 4, 3, 10), reveal(1, 9, 3, 10), reveal(2, 0, 10, 4)), (4, 4, 2, 6, 1, 0));
        let s = TextScroll::default();
        // nothing drawn yet: nothing to scroll
        s.by(3);
        assert_eq!(s.offset(), 0);
        assert_eq!(s.window(10, 4), 0);
        s.by(100);
        assert_eq!(s.offset(), 6);
        s.by(-2);
        assert_eq!(s.offset(), 4);
        // the content shrank: the offset follows its end
        assert_eq!(s.window(6, 4), 2);
        s.by(-100);
        assert_eq!(s.offset(), 0);
    }

    #[test]
    fn drawn_text_scrolls_and_keeps_the_background() {
        use ratatui::style::{Color, Style};
        let mut buf = Buffer::empty(Rect::new(0, 0, 10, 6));
        let r = Rect::new(1, 1, 8, 3);
        buf.set_style(r, Style::default().bg(Color::Blue));
        let s = TextScroll::default();
        let body = |b: &mut Buffer, a: Rect| {
            for i in 0..5u16 {
                b.set_string(a.x, a.y + i, format!("line {i}"), Style::default());
            }
            5
        };
        s.draw(&mut buf, r, body);
        s.by(5);
        s.draw(&mut buf, r, body);
        let row = |b: &Buffer, y: u16| (r.x..r.right()).map(|x| b[(x, y)].symbol().to_string()).collect::<String>();
        assert_eq!((row(&buf, 1), row(&buf, 3)), ("line 2  ".into(), "line 4  ".into()));
        assert_eq!(buf[(8, 1)].bg, Color::Blue);
        // the rows around the box are untouched
        assert_eq!(row(&buf, 4), "        ");
    }
}
