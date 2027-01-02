//! The queue as a departure board (D102): when each song starts, and when the music you chose runs out. It is a look of
//! the queue Widget (`[queue] look`), so the two are never on screen at once. The times follow from what's left of the
//! song playing and the lengths after it; while paused they slip with the clock. When the song changes, only the
//! letters that differ turn.

use crate::app::{App, Hit};
use crate::house::{self, clip};
use crate::theme::Theme;
use crate::ui::{blank, text};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_config::QueueLook;
use singularity_proto::{Command, PlayStatus, PlaybackState, RepeatMode};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;

/// How long the letters take to turn.
const TURN: Duration = Duration::from_millis(800);
/// How often a turning letter changes, in ms.
const TICK: u128 = 50;
/// A queue this long is cut off by the player: what comes after it isn't known.
const CUT: usize = 48;

#[derive(Default)]
pub struct State {
    /// the song the board was last drawn for
    song: String,
    /// the rows as they were (time, song, artist), and the board's size
    shown: Vec<[String; 3]>,
    size: (u16, u16),
    /// the rows before the last change, turning into today's since then
    turning: Option<(Instant, Vec<[String; 3]>)>,
}

/// Whether the queue is a departure board.
pub fn on(app: &App) -> bool {
    app.config.queue.look == QueueLook::Departures
}

impl App {
    /// Titles of Widgets whose look has its own.
    pub(crate) fn look_titles(&self) -> Vec<(crate::pane::Widget, &'static str)> {
        let record = crate::record::on(self).then_some((crate::pane::Widget::NowPlaying, "record"));
        on(self).then_some((crate::pane::Widget::Queue, "departures")).into_iter().chain(record).collect()
    }

    /// The queue's next look, remembered in `config.toml`.
    pub(crate) fn queue_next_look(&mut self) {
        let look = self.config.queue.look.next();
        if self.remember_look("queue.look", look.name()) {
            self.config.queue.look = look;
            self.queue_view.top = 0;
            self.say(format!("Queue look: {}", look.name()));
        }
    }

    /// Play on from entry `i` of the queue: a song of the context by its place there. One you queued, or one of
    /// autoplay's, can't be jumped to: its menu opens.
    pub(crate) fn play_queued(&mut self, i: usize) {
        let Some(q) = self.playback.queue.get(i) else { return };
        match self.playback.context_uri.clone().filter(|_| !matches!(q.source.as_str(), "queue" | "autoplay")) {
            Some(context_uri) => {
                let track_uri = Some(q.item.uri.clone());
                self.send(Command::PlayFrom { context_uri, index: 0, track_uri });
            }
            None => self.open_queue_menu(i, None),
        }
    }
}

/// When things happen, in Unix ms.
#[derive(Debug, PartialEq)]
struct Times {
    /// when each entry of the queue starts (None after a song whose length isn't known, or while one song repeats)
    starts: Vec<Option<u64>>,
    /// when the music you chose ends: before autoplay's first song
    end: Option<u64>,
    /// it goes on after that (a queue cut off, or a context that repeats)
    at_least: bool,
    autoplay: bool,
}

fn times(p: &PlaybackState, now: u64) -> Times {
    let len = p.item.as_ref().map_or(0, |i| i.duration_ms);
    let speed = if p.speed > 0.0 { p.speed as f64 } else { 1.0 };
    let left = (len.saturating_sub(p.position_at(now)) as f64 / speed) as u64;
    let mut at = (len > 0 && p.repeat != RepeatMode::Track).then_some(now + left);
    let mut out = Times { starts: vec![], end: at, at_least: p.repeat == RepeatMode::Context || p.queue.len() >= CUT, autoplay: false };
    for q in &p.queue {
        out.starts.push(at);
        out.autoplay |= q.source == "autoplay";
        at = at.filter(|_| q.item.duration_ms > 0).map(|t| t + q.item.duration_ms);
        if !out.autoplay {
            // (past a song of unknown length, the last time that is known)
            out.at_least |= at.is_none();
            out.end = at.or(out.end);
        }
    }
    if out.autoplay {
        out.at_least = p.repeat == RepeatMode::Context || out.starts.iter().zip(&p.queue).any(|(t, q)| q.source == "autoplay" && t.is_none());
    }
    out
}

/// `21:47`, by this computer's clock.
fn clock(ms: u64) -> String {
    let secs = (ms / 1000) as libc::time_t;
    // SAFETY: an all-zero tm is a valid one, and localtime_r only writes the tm we pass
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&secs, &mut tm);
        tm
    };
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

/// `was` on its way to `is`, `at` into the turn: a letter that differs runs through others until its moment comes.
fn turned(was: &str, is: &str, at: Duration) -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let n = was.chars().count().max(is.chars().count());
    let (mut a, mut b) = (was.chars().chain(std::iter::repeat(' ')), is.chars().chain(std::iter::repeat(' ')));
    let mut out = String::new();
    for i in 0..n {
        let (a, b) = (a.next().unwrap_or(' '), b.next().unwrap_or(' '));
        // left to right, but not in step
        let settles = TURN.as_millis() * (30 + (i as u128 * 37 % 70)) / 100;
        let narrow = a.width() == Some(1) && b.width() == Some(1);
        let turns = a != b && narrow && at.as_millis() < settles;
        out.push(if turns { LETTERS[(i * 11 + (at.as_millis() / TICK) as usize * 5) % LETTERS.len()] as char } else { b });
    }
    out.trim_end().to_string()
}

/// The columns of a row, each a place and a width, from the board's width alone.
struct Columns {
    name: u16,
    artist: Option<(u16, u16)>,
    /// the large board's: where it's from
    from: Option<(u16, u16)>,
}

const TIME_W: u16 = 5;
const LENGTH_W: u16 = 6;

impl Columns {
    fn of(w: u16) -> Columns {
        let body = w.saturating_sub(TIME_W + 2);
        let at = TIME_W + 2;
        if w >= 72 {
            let name = body * 42 / 100;
            let artist = body * 24 / 100;
            let from = at + name + 2 + artist + 2;
            Columns { name, artist: Some((at + name + 2, artist)), from: Some((from, w.saturating_sub(from + LENGTH_W + 2))) }
        } else if w >= 41 {
            let name = body * 58 / 100;
            Columns { name, artist: Some((at + name + 2, body - name - 2)), from: None }
        } else {
            Columns { name: body, artist: None, from: None }
        }
    }
}

pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    draw_at(buf, r, app, th, singularity_proto::now_ms());
}

fn draw_at(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme, now: u64) {
    app.queue_view.big = false;
    let Some(item) = app.playback.item.clone() else {
        app.departures = State::default();
        return house::empty(buf, r, "Nothing is due. Play something and its songs get a time.", th);
    };
    let pane = r;
    let r = house::inset(r);
    if r.height == 0 || r.width < 8 {
        return;
    }
    let p = &app.playback;
    let held = p.status != PlayStatus::Playing;
    let t = times(p, now);
    let (mid, bold) = (th.dim.lerp(th.fg, 0.55), Modifier::BOLD);
    let (x, w) = (r.x, r.width);
    let mut y = r.y;
    // the head: when the music you chose runs out
    if pane.height >= house::AIR && w >= 30 {
        let lead = match t.end {
            _ if held => "held".to_string(),
            Some(end) => clock(end),
            None => "--:--".into(),
        };
        let (first, second) = match (held, &t) {
            (true, _) => ("the times slip until you play", ""),
            _ if p.repeat == RepeatMode::Track => ("this song repeats", ""),
            (_, Times { at_least: true, .. }) => ("the music plays at least until then", ""),
            (_, Times { autoplay: true, .. }) => ("the queue ends", " · then autoplay"),
            _ => ("the queue ends", ""),
        };
        // (a column more than five letters at twice the size: some fonts are a hair wider than their cells)
        let place = Rect::new(x, y, 2 * TIME_W + 1, 2);
        let tx = x + 2 + if house::leads(place, &lead, app) { 2 * TIME_W } else { TIME_W };
        house::lead_in(buf, place, &lead, if held { mid } else { th.fg }, app, th);
        let tw = r.right().saturating_sub(tx);
        text(buf, tx, y, tw, &clip(first, tw), th.s(mid));
        text(buf, tx, y + 1, tw, &clip(&format!("it is {}{second}", clock(now)), tw), th.s(th.dim));
        y += 3;
    }
    let c = Columns::of(w);
    let nx = x + TIME_W + 2;
    if let (Some((ax, _)), Some((fx, _))) = (c.artist, c.from) {
        for (cx, label) in [(x, "time"), (nx, "song"), (x + ax, "artist"), (x + fx, "from")] {
            text(buf, cx, y, r.right() - cx, label, th.s(th.dim));
        }
        house::right(buf, r.right(), y, "length", th.s(th.dim));
        y += 1;
    }
    let rows = r.bottom().saturating_sub(y) as usize;
    if rows == 0 {
        return;
    }
    // the song playing stays on top; the rest scrolls under it
    let n = app.playback.queue.len();
    let focused = app.is_focused(crate::pane::Widget::Queue) || app.is_open(crate::app::Modal::Queue);
    let view = &mut app.queue_view;
    view.visible = (rows - 1).max(1);
    view.list_y = y + 1;
    view.sel = view.sel.min(n.saturating_sub(1));
    if focused && n > 0 {
        view.top = view.top.clamp((view.sel + 1).saturating_sub(view.visible), view.sel);
    }
    view.top = view.top.min(n.saturating_sub(view.visible));
    let (top, sel) = (view.top, view.sel);

    let of = |at: String, i: &singularity_proto::Item| -> [String; 3] {
        let name = if i.name.is_empty() { "…".to_string() } else { i.name.to_uppercase() };
        [at, clip(&name, c.name).into_owned(), c.artist.map(|(_, w)| clip(&i.artists.join(", "), w).into_owned()).unwrap_or_default()]
    };
    let mut board = vec![of(if held { "held" } else { "now" }.into(), &item)];
    board.extend(app.playback.queue.iter().enumerate().skip(top).take(rows - 1).map(|(i, q)| of(t.starts[i].map(clock).unwrap_or_default(), &q.item)));
    // (a board that was resized, scrolled or is new has nothing to turn from)
    let st = &mut app.departures;
    let at = Instant::now();
    if st.song != item.uri {
        let turn = !st.song.is_empty() && st.size == (w, r.height) && !held;
        st.turning = turn.then(|| (at, std::mem::take(&mut st.shown)));
        st.song.clone_from(&item.uri);
    }
    st.turning = st.turning.take().filter(|(since, _)| at - *since < TURN && st.size == (w, r.height));
    st.size = (w, r.height);

    let plate = th.bg.lerp(th.accent, 0.055).color();
    let mut hits = vec![];
    for k in 0..rows {
        let y = y + k as u16;
        let entry = (k > 0).then(|| top + k - 1);
        let lit = focused && entry == Some(sel) && n > 0;
        let bg = if lit { th.selection.color() } else { plate };
        if lit {
            blank(buf, pane.x, y, pane.width, th.base().bg(bg));
        } else {
            let fields = [Some((0, TIME_W)), Some((TIME_W + 2, c.name)), c.artist, c.from, c.from.map(|_| (w - LENGTH_W, LENGTH_W))];
            for (cx, cw) in fields.into_iter().flatten() {
                blank(buf, x + cx, y, cw, th.base().bg(bg));
            }
        }
        let Some(row) = board.get(k) else { continue };
        let was = app.departures.turning.as_ref().and_then(|(since, was)| Some((at - *since, was.get(k)?)));
        let word = |f: usize| was.map_or_else(|| row[f].clone(), |(at, was)| turned(&was[f], &row[f], at));
        let q = entry.and_then(|i| app.playback.queue.get(i));
        let far = q.is_some_and(|q| q.source == "autoplay");
        let (colour, style) = match k {
            0 => (th.accent, bold),
            _ => (if far { th.dim } else { th.fg }, Modifier::empty()),
        };
        let st = th.s(colour).bg(bg).add_modifier(style);
        text(buf, x, y, TIME_W, &word(0), if held && k > 0 { th.s(th.dim).bg(bg) } else { st });
        text(buf, nx, y, c.name, &word(1), st);
        if let Some((ax, aw)) = c.artist {
            text(buf, x + ax, y, aw, &word(2), th.s(if far { th.dim } else { mid }).bg(bg));
        }
        if let Some((fx, fw)) = c.from {
            let (from, fc) = match q.map(|q| q.source.as_str()) {
                Some("queue") => ("you", th.fg),
                Some("autoplay") => ("autoplay", th.dim),
                _ => (app.playback.context_name.as_deref().unwrap_or_default(), th.dim),
            };
            text(buf, x + fx, y, fw, &clip(from, fw), th.s(fc).bg(bg));
            let length = match q {
                None if item.duration_ms > 0 => format!("−{}", house::time(item.duration_ms.saturating_sub(app.playback.position_at(now)))),
                Some(q) if q.item.duration_ms > 0 => house::time(q.item.duration_ms),
                _ => String::new(),
            };
            house::right(buf, r.right(), y, &length, if k == 0 { st } else { th.s(th.dim).bg(bg) });
        }
        if let Some(i) = entry {
            hits.push((Rect::new(pane.x, y, pane.width, 1), Hit::QueueRow(i)));
        }
    }
    app.departures.shown = board;
    for (r, h) in hits {
        app.hit(r, h);
    }
}

#[cfg(test)]
mod tests;
