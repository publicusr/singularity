//! The crate (D106): your saved albums as a crate of records to flip through, one big cover at a time, the next ones
//! behind it. Finding something you saved and forgot, rather than searching for it. It redraws on a key press only.

use crate::app::{App, Hit, Link};
use crate::house::{self, clip};
use crate::peeks::Look;
use crate::theme::Theme;
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use singularity_proto::{Command, LibraryItem};
use std::time::{Duration, Instant};

/// An album has to stay in front this long before its songs are looked up: flipping past asks for nothing.
const RESTS: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct State {
    /// the album in front (the library may change around it)
    front: String,
    since: Option<Instant>,
}

/// What is known of an album beyond the library's line: the year, and `11 songs · 47 min`.
#[derive(Default)]
struct About {
    year: Option<String>,
    length: Option<String>,
}

impl App {
    fn crate_albums(&self) -> Vec<&LibraryItem> {
        self.library.as_ref().map_or(vec![], |l| l.items.iter().filter(|i| i.kind == "album").collect())
    }

    pub(crate) fn crate_at(&self) -> usize {
        self.crate_albums().iter().position(|a| a.uri == self.album_crate.front).unwrap_or(0)
    }

    /// Bring album `i` to the front.
    pub(crate) fn crate_front(&mut self, i: usize) {
        if let Some(uri) = self.crate_albums().get(i).map(|a| a.uri.clone()) {
            self.album_crate = State { front: uri, since: Some(Instant::now()) };
        }
    }

    pub(crate) fn crate_flip(&mut self, by: i32) {
        self.crate_front(crate::scroll::moved(self.crate_at(), by, self.crate_albums().len()));
    }

    pub(crate) fn crate_play(&mut self) {
        if let Some(uri) = self.crate_albums().get(self.crate_at()).map(|a| a.uri.clone()) {
            self.send(Command::Play { uri: Some(uri) });
        }
    }

    pub(crate) fn crate_key(&mut self, k: KeyEvent) -> bool {
        let n = self.crate_albums().len();
        if n == 0 {
            return false;
        }
        match k.code {
            KeyCode::Up => self.crate_flip(-1),
            KeyCode::Down => self.crate_flip(1),
            KeyCode::PageUp => self.crate_flip(-10),
            KeyCode::PageDown => self.crate_flip(10),
            KeyCode::Home => self.crate_front(0),
            KeyCode::End => self.crate_front(n - 1),
            // any other one
            KeyCode::Char('a') if n > 1 => self.crate_front((self.crate_at() + 1 + singularity_proto::now_ms() as usize % (n - 1)) % n),
            KeyCode::Enter => self.crate_play(),
            _ => return false,
        }
        true
    }

    fn crate_about(&mut self, uri: &str) -> About {
        if self.album_crate.since.is_some_and(|s| s.elapsed() < RESTS) {
            return About::default();
        }
        let Some(Look::Tracks(p)) = self.look_up(uri) else { return About::default() };
        let n = p.total;
        let ms: u64 = p.tracks.iter().map(|t| t.duration_ms).sum();
        let songs = format!("{n} song{}", if n == 1 { "" } else { "s" });
        // (a long album whose first page is all there is: its songs, not a wrong length)
        let whole = p.tracks.len() as u32 == n && ms > 0;
        let length = if whole { format!("{songs} · {}", crate::stats::fmt_minutes((ms / 60_000).max(1) as u32)) } else { songs };
        let year = p.header.as_ref().and_then(|h| h.subtitle.split(" · ").find(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit())).map(String::from));
        About { year, length: (n > 0).then_some(length) }
    }
}

pub fn draw(buf: &mut Buffer, pane: Rect, app: &mut App, th: &Theme) {
    let r = house::inset(pane);
    if r.width < 4 || r.height == 0 {
        return;
    }
    let albums: Vec<LibraryItem> = app.crate_albums().into_iter().cloned().collect();
    let at = app.crate_at();
    let Some(a) = albums.get(at) else {
        let waiting = app.library.is_none() && matches!(app.link, Link::Connected { .. });
        return house::empty(buf, pane, if waiting { "loading…" } else { "No saved albums yet. Save one with l and it goes in the crate." }, th);
    };
    let (artist, place) = (crate::sidebar::tag(a), format!("{} of {}", at + 1, albums.len()));
    let front = |buf: &mut Buffer, app: &mut App, c: Rect| {
        crate::home::cover(buf, c, a.image_url.as_deref().unwrap_or_default(), "◎", app, th);
        app.hit(c, Hit::Crate(at));
    };
    let mid = th.dim.lerp(th.fg, 0.55);
    if r.width < 40 || r.height < 14 {
        // small: the cover with its words beside it, or under it in a tall Pane; in a few rows the words alone
        let tall = r.height >= r.width / 2 + 4 && r.width >= 8;
        let side = if tall { r.width / 2 } else { r.height.min(r.width / 4).max(1) };
        let (words, foot) = if tall {
            front(buf, app, Rect::new(r.x, r.y, side * 2, side));
            (Rect { y: r.y + side + 1, height: r.height - side - 1, ..r }, r.bottom() - 1)
        } else if r.height >= 3 && r.width >= 16 {
            let side = if r.height > side { side } else { side - 1 };
            front(buf, app, Rect::new(r.x, r.y, side * 2, side));
            (Rect { x: r.x + side * 2 + 1, width: r.width - side * 2 - 1, height: side, ..r }, r.y + side)
        } else {
            app.hit(r, Hit::Crate(at));
            (r, r.bottom())
        };
        let lines = (words.height.saturating_sub(u16::from(words.height >= 2) + u16::from(words.height >= 5))).clamp(1, 3);
        let used = name(buf, words, &a.name, lines, th);
        let y = if tall { words.y + used } else { words.bottom() - 1 };
        if words.height >= 2 && y < words.bottom() {
            text(buf, words.x, y, words.width, &clip(&artist, words.width), th.s(th.dim));
        }
        if foot < r.bottom() && foot >= y {
            text(buf, r.x, foot, r.width, &clip(&place, r.width), th.s(th.dim));
        }
        return;
    }
    let about = app.crate_about(&a.uri);
    let large = r.width >= 72 && r.height >= 24;
    let (small, gap) = if large { (7, 4) } else { (3, 3) };
    let h = (r.height - small - if large { 2 } else { 1 }).min(if large { r.width / 4 } else { (r.width / 2 - 2) / 2 });
    let cover = Rect::new(r.x, r.y, 2 * h, h);
    front(buf, app, cover);
    let x = cover.right() + if large { 3 } else { 2 };
    let w = r.right() - x;
    let foot = cover.bottom() - 1;
    if large {
        let mut y = r.y + house::lead_top(buf, Rect::new(x, r.y, w, 4), &a.name, th.fg, app, th) + 1;
        text(buf, x, y, w, &clip(&artist, w), th.s(mid));
        y += 2;
        for (label, fact) in [("released", about.year), ("length", about.length)] {
            if let Some(fact) = fact.filter(|_| y < foot) {
                text(buf, x, y, w, label, th.s(th.dim));
                text(buf, x + 10, y, w.saturating_sub(10), &clip(&fact, w.saturating_sub(10)), th.s(th.fg));
                y += 1;
            }
        }
    } else {
        let y = r.y + name(buf, Rect::new(x, r.y, w, 2), &a.name, 2, th) + 1;
        text(buf, x, y, w, &clip(&artist, w), th.s(mid));
        for (k, fact) in [about.length, about.year].into_iter().flatten().enumerate() {
            text(buf, x, y + 2 + k as u16, w, &clip(&fact, w), th.s(th.dim));
        }
    }
    house::hints(buf, Rect::new(x, foot, w, 1), &[("⏎", "play"), ("↑ ↓", "flip"), ("a", "random")], th);
    let y = cover.bottom() + 1;
    let y = if large {
        house::heading(buf, r.x, y, r.width, "Behind it", &place, th);
        y + 1
    } else {
        y
    };
    // the next ones, spread so that a full row ends at the right margin
    let (small, sw) = (small.min(r.bottom().saturating_sub(y)), 2 * small);
    let n = (r.width + gap) / (sw + gap);
    for k in 0..(n as usize).min(albums.len() - 1) {
        let i = (at + 1 + k) % albums.len();
        let c = Rect::new(r.x + (r.width - sw) * k as u16 / (n - 1).max(1), y, sw, small);
        crate::home::cover(buf, c, albums[i].image_url.as_deref().unwrap_or_default(), "◎", app, th);
        app.hit(c, Hit::Crate(i));
    }
}

/// An album's name in bold on up to `lines` rows from the top of `r`; the rows it took.
fn name(buf: &mut Buffer, r: Rect, s: &str, lines: u16, th: &Theme) -> u16 {
    let rows = (crate::lyrics::wrap(s, r.width as usize).len() as u16).clamp(1, lines);
    house::strong(buf, Rect { height: rows, ..r }, s, th);
    rows
}

/// Forty made-up albums.
#[cfg(test)]
pub(crate) fn fill_for_tests(app: &mut App) {
    let item = |i: usize| LibraryItem { uri: format!("spotify:album:{i}"), name: format!("Album {i}"), subtitle: "Mira Vale".into(), kind: if i == 3 { "playlist" } else { "album" }.into(), image_url: None, depth: 0, own: false, authors: vec![] };
    app.library = Some(singularity_proto::Library { items: (0..41).map(item).collect() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Axis, Node, Size};
    use crate::pane::Widget;

    fn client() -> (App, tokio::sync::mpsc::Receiver<Command>) {
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        let mut a = App::new(Some(tx));
        a.link = Link::Connected { version: "test".into() };
        a.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::pane(Widget::Crate)).into();
        a.focus_on(Widget::Crate);
        (a, rx)
    }

    fn drawn(a: &mut App, w: u16, h: u16) -> String {
        let r = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(r);
        let th = a.theme.clone();
        a.hits.clear();
        draw(&mut buf, r, a, &th);
        for (hr, hit) in &a.hits {
            assert!(hr.right() <= w && hr.bottom() <= h, "{w}x{h}: {hit:?} at {hr:?}");
        }
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn flipping_moves_through_the_saved_albums_alone_and_enter_plays_the_front_one() {
        let key = |c| KeyEvent::new(c, ratatui::crossterm::event::KeyModifiers::NONE);
        let (mut a, mut rx) = client();
        fill_for_tests(&mut a);
        for _ in 0..3 {
            a.key(key(KeyCode::Down));
        }
        assert!(drawn(&mut a, 46, 16).contains("Album 4"), "the playlist isn't in it");
        a.key(key(KeyCode::Enter));
        let sent: Vec<Command> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(sent.contains(&Command::Play { uri: Some("spotify:album:4".into()) }) && !sent.iter().any(|c| matches!(c, Command::Peek { .. })), "nothing looked up in passing: {sent:?}");
        // the one in front stays there when the library changes around it
        a.library.as_mut().unwrap().items.remove(0);
        assert!(drawn(&mut a, 46, 16).contains("Album 4"));
        let at = a.crate_at();
        a.key(key(KeyCode::Char('a')));
        assert_ne!(a.crate_at(), at, "a: another one");
        a.key(key(KeyCode::End));
        a.key(key(KeyCode::Down));
        assert_eq!(a.crate_at(), 38);
    }

    #[test]
    fn what_is_known_of_the_album_in_front_shows_once_it_rests_there() {
        let (mut a, _rx) = client();
        fill_for_tests(&mut a);
        drawn(&mut a, 90, 34);
        let row = |ms| singularity_proto::TrackRow { duration_ms: ms, ..Default::default() };
        let header = singularity_proto::ListHeader { subtitle: "Album · 2021 · Fake Records".into(), ..Default::default() };
        let page = singularity_proto::TrackPage { uri: "spotify:album:0".into(), total: 2, tracks: vec![row(600_000), row(1_200_000)], header: Some(header), ..Default::default() };
        a.hear(singularity_proto::Event::Peeked { uri: "spotify:album:0".into(), tracks: Some(page), artist: None });
        for (w, h) in [(90, 34), (46, 16)] {
            let s = drawn(&mut a, w, h);
            assert!(s.contains("2021") && s.contains("2 songs · 30 min"), "{s}");
        }
    }

    #[test]
    fn every_size_shows_the_album_and_an_empty_crate_says_why() {
        for (w, h) in [(14, 2), (22, 6), (22, 28), (46, 16), (90, 34), (110, 4), (200, 60), (16, 30)] {
            let (mut a, _rx) = client();
            assert!(drawn(&mut a, w, h).contains("loading"), "{w}x{h}");
            a.library = Some(Default::default());
            assert!(drawn(&mut a, 46, 16).contains("No saved albums yet."));
            fill_for_tests(&mut a);
            let s = drawn(&mut a, w, h);
            assert!(s.contains("Album 0") && (h < 6 || s.contains("1 of 40") || (w, h) == (46, 16)), "{w}x{h}\n{s}");
        }
    }
}
