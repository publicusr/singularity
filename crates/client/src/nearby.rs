//! Nearby (D107): the artists close to the one playing, wired to it, for finding new music: the ones you have never
//! played are bright and say `new`. Close is what Spotify's artist page lists ("Fans also like"); new is checked
//! against your whole listening log and your library. Nothing moves; it changes with the artist.

use crate::app::{App, Hit, Link};
use crate::gfx::ImageKey;
use crate::house::{self, clip};
use crate::pane::Widget;
use crate::peeks::Look;
use crate::theme::{Rgb, Theme};
use crate::ui::{blank, text};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_proto::{Card, StatsPeriod};
use std::time::{Duration, Instant};

/// The shelf of an artist's page that has them (the Daemon names it).
const SHELF: &str = "Fans also like";
/// The highlight has to rest on an artist this long before their songs are looked up.
const RESTS: Duration = Duration::from_millis(300);

#[derive(Default)]
pub struct State {
    pub sel: usize,
    /// when the highlight came to where it is
    since: Option<Instant>,
    /// the artist it's for: another one starts from the top
    of: String,
}

/// How well you know an artist.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Known {
    /// (the listening log isn't here to tell)
    Unsure,
    New,
    Saved,
    Played { plays: u32, minutes: u32 },
}

impl App {
    /// The artist playing: link and name.
    fn near_whom(&self) -> Option<(String, String)> {
        let i = self.playback.item.as_ref()?;
        Some((i.artist_uris.first().cloned().unwrap_or_default(), i.artists.first()?.clone()))
    }

    /// The artists close to `uri`; None until they are here.
    fn near(&mut self, uri: &str) -> Option<Vec<Card>> {
        if uri.is_empty() {
            return Some(vec![]);
        }
        match self.look_up(uri) {
            Some(Look::Artist(p)) => Some(p.shelves.iter().find(|s| s.title == SHELF).map(|s| s.cards.clone()).unwrap_or_default()),
            Some(_) => Some(vec![]),
            None => None,
        }
    }

    fn near_known(&self, uri: &str, name: &str) -> Known {
        // (the log counts by name)
        let all = self.stats.get(&StatsPeriod::All);
        if let Some(row) = all.and_then(|s| s.top_artists.iter().find(|r| r.uri.as_deref() == Some(uri) || r.name == name)) {
            return Known::Played { plays: row.plays, minutes: row.minutes };
        }
        let saved = self.library.as_ref().is_some_and(|l| l.items.iter().any(|i| i.uri == uri || i.kind == "album" && i.authors.iter().any(|a| a == name)));
        if saved { Known::Saved } else if all.is_some() { Known::New } else { Known::Unsure }
    }

    pub(crate) fn nearby_len(&mut self) -> usize {
        self.near_whom().and_then(|(uri, _)| self.near(&uri)).map_or(0, |n| n.len())
    }

    pub(crate) fn nearby_pick(&mut self, i: usize) {
        if i != self.nearby.sel {
            self.nearby.since = Some(Instant::now());
        }
        self.nearby.sel = i;
    }

    pub(crate) fn nearby_move(&mut self, by: i32) {
        let n = self.nearby_len();
        self.nearby_pick(crate::scroll::moved(self.nearby.sel, by, n));
    }

    pub(crate) fn nearby_open(&mut self, i: usize) {
        let Some((uri, _)) = self.near_whom() else { return };
        if let Some(a) = self.near(&uri).and_then(|n| n.get(i).cloned()) {
            self.open(&a.uri, &a.name, "", "artist");
        }
    }

    pub(crate) fn nearby_key(&mut self, k: KeyEvent) -> bool {
        if self.nearby_len() == 0 {
            return false;
        }
        match k.code {
            KeyCode::Up => self.nearby_move(-1),
            KeyCode::Down => self.nearby_move(1),
            KeyCode::Enter => self.nearby_open(self.nearby.sel),
            _ => return false,
        }
        true
    }
}

pub fn draw(buf: &mut Buffer, pane: Rect, app: &mut App, th: &Theme) {
    let r = house::inset(pane);
    if r.width < 4 || r.height == 0 {
        return;
    }
    let Some((uri, artist)) = app.near_whom() else {
        return house::empty(buf, pane, "Nothing is playing. Artists close to the one you hear show here.", th);
    };
    let Some(all) = app.near(&uri) else {
        let why = if matches!(app.link, Link::Connected { .. }) { "loading…" } else { "" };
        return house::empty(buf, pane, why, th);
    };
    if all.is_empty() {
        return house::empty(buf, pane, &format!("No artists are listed close to {artist}."), th);
    }
    if app.nearby.of != uri {
        app.nearby = State { of: uri.clone(), ..Default::default() };
    }
    app.nearby.sel = app.nearby.sel.min(all.len() - 1);
    let sel = app.nearby.sel;
    let focused = app.is_focused(Widget::Nearby);
    let (bold, mid) = (Modifier::BOLD, th.dim.lerp(th.fg, 0.55));
    let accent = th.s(th.accent).add_modifier(bold);
    // the highlight behind a row
    let lit = |buf: &mut Buffer, row: Rect, on: bool| {
        let bg = if on { th.selection.color() } else { th.bg.color() };
        for y in row.y..if on { row.bottom() } else { row.y } {
            blank(buf, row.x, y, row.width, th.base().bg(bg));
        }
        bg
    };

    if r.width < 40 || r.height < 10 {
        // small: the artist, then a line each
        let head = u16::from(r.height >= 3);
        if head > 0 {
            text(buf, r.x, r.y, r.width, &clip(&artist, r.width), accent);
        }
        let shown = ((r.height - head) as usize).min(all.len());
        let top = crate::scroll::window(sel, shown, all.len());
        for (y, i) in (r.y + head..).zip(top..top + shown) {
            let row = Rect::new(r.x - 1, y, r.width + 2, 1);
            let bg = lit(buf, row, focused && i == sel);
            let known = app.near_known(&all[i].uri, &all[i].name);
            mark(buf, r.x, y, known, bg, th);
            text(buf, r.x + 2, y, r.width - 2, &clip(&all[i].name, r.width - 2), th.s(tone(known, th)).bg(bg));
            app.hit(row, Hit::NearRow(i));
        }
        return;
    }

    let large = r.width >= 72 && r.height >= 24;
    let (side, list_x, pitch) = if large { (9, 38, 3) } else { (5, 21, 1) };
    let shown = ((r.height + pitch - 2 + u16::from(!large)) / pitch).min(all.len() as u16);
    let top = crate::scroll::window(sel, shown as usize, all.len());
    let tall = shown * pitch - if large { 1 } else { 0 };
    let y0 = r.y + (r.height - tall) / 2;
    let cover_url = app.playback.item.as_ref().and_then(|i| i.cover_url.clone()).unwrap_or_default();
    let cover = Rect::new(r.x, (r.y + (r.height - side) / 2).saturating_sub(1).max(r.y), 2 * side, side);
    crate::home::cover(buf, cover, &cover_url, "◍", app, th);
    let under = 2 * side;
    let lines = crate::lyrics::wrap(&artist, under as usize);
    let named = (lines.len() as u16).min(2);
    house::strong_as(buf, Rect::new(r.x, cover.bottom() + 1, under, named), &artist, th.accent, th);
    if let Known::Played { plays, .. } = app.near_known(&uri, &artist) {
        let y = cover.bottom() + 1 + named;
        if y < r.bottom() {
            text(buf, r.x, y, under, &format!("{plays} play{}", if plays == 1 { "" } else { "s" }), th.s(th.dim));
        }
    }

    let known: Vec<Known> = (top..top + shown as usize).map(|i| app.near_known(&all[i].uri, &all[i].name)).collect();
    // the wires, between the cover and the list; without pictures a mark before each name says what a wire's weight does
    let gap = Rect::new(cover.right(), y0, r.x + list_x - 1 - cover.right(), tall);
    let wired = if let Some((cw, ch)) = app.pixel_over_for(gap) {
        let (w, h) = ((gap.width as f64 * cw).round() as u32, (gap.height as f64 * ch).round() as u32);
        let from = (cover.y as f64 - gap.y as f64 + side as f64 * 0.1, side as f64 * 0.8);
        let wires: Vec<Wire> = known
            .iter()
            .enumerate()
            .map(|(k, known)| {
                let t = if shown > 1 { k as f64 / (shown - 1) as f64 } else { 0.5 };
                let to = (k as f64 * pitch as f64 + if large { 1.0 } else { 0.5 }) * ch;
                let on = top + k == sel && (large || focused);
                let (weight, light) = if on { (2.6, 1.0) } else if *known == Known::New || *known == Known::Unsure { (1.1, 0.5) } else { (1.8, 0.78) };
                Wire { from: ((from.0 + from.1 * t) * ch) as f32, to: to as f32, weight: weight * ch as f32 / 20.0, light }
            })
            .collect();
        let key = ImageKey { source: format!("nearby:{wires:?}{:?}{:?}", th.accent, th.bg), w, h };
        let (bg, fg) = (th.bg, th.accent);
        if let Some(k) = app.kitty.as_mut() {
            k.place_rgba(key, gap, None, || (w, h, draw_wires(w, h, &wires, bg, fg)));
        }
        app.under_image(buf, gap, th);
        true
    } else {
        false
    };

    let x = r.x + list_x;
    let songs = large && r.width >= 84;
    let end = if songs { r.x + 62 } else { r.right() };
    for (k, known) in known.iter().enumerate() {
        let i = top + k;
        let (a, y) = (&all[i], y0 + k as u16 * pitch);
        let on = i == sel;
        let row = Rect::new(x - 1, y, end - x + 2, if large { 2 } else { 1 });
        let bg = lit(buf, row, focused && on);
        if !wired {
            mark(buf, x - 2, y, *known, th.bg.color(), th);
        }
        if large {
            crate::home::cover(buf, Rect::new(x, y, 4, 2), a.image_url.as_deref().unwrap_or_default(), "◍", app, th);
            let w = end - x - 6;
            text(buf, x + 6, y, w, &clip(&a.name, w), th.s(if on { th.accent } else { th.fg }).bg(bg).add_modifier(bold));
            let what = match known {
                Known::New => "new to you".into(),
                Known::Saved => "in your library".into(),
                Known::Played { minutes, .. } => crate::stats::fmt_minutes((*minutes).max(1)),
                Known::Unsure => String::new(),
            };
            text(buf, x + 6, y + 1, w, &clip(&what, w), th.s(th.dim).bg(bg));
        } else {
            let what = match known {
                Known::New => "new".into(),
                Known::Saved => "saved".into(),
                Known::Played { plays, .. } => plays.to_string(),
                Known::Unsure => String::new(),
            };
            let w = end - x - what.len() as u16 - 1;
            text(buf, x, y, w, &clip(&a.name, w), th.s(if on && focused { th.accent } else { tone(*known, th) }).bg(bg));
            house::right(buf, end, y, &what, th.s(th.dim).bg(bg));
        }
        app.hit(row, Hit::NearRow(i));
    }
    if songs {
        let (x, w) = (end + 2, r.right() - end - 2);
        let rested = app.nearby.since.is_none_or(|s| s.elapsed() >= RESTS);
        let page = if rested { app.look_up(&all[sel].uri) } else { None };
        // level with its artist, where that leaves room for all of it
        let y = (y0 + (sel - top) as u16 * pitch).min(r.bottom().saturating_sub(8));
        if let Some(Look::Artist(p)) = page && !p.top_tracks.is_empty() {
            text(buf, x, y, w, "Most played", th.s(th.dim));
            for (k, t) in p.top_tracks.iter().take(5).enumerate() {
                let y = y + 1 + k as u16;
                text(buf, x, y, w.saturating_sub(6), &clip(&t.name, w.saturating_sub(6)), th.s(mid));
                house::right(buf, x + w, y, &house::time(t.duration_ms), th.s(th.dim));
            }
            house::hints(buf, Rect::new(x, y + 7, w, 1), &[("⏎", "open the artist")], th);
        }
    }
}

/// New names are bright: they are what it's for.
fn tone(k: Known, th: &Theme) -> Rgb {
    if matches!(k, Known::Saved | Known::Played { .. }) { th.dim } else { th.fg }
}

fn mark(buf: &mut Buffer, x: u16, y: u16, k: Known, bg: ratatui::style::Color, th: &Theme) {
    let (m, c) = if matches!(k, Known::Saved | Known::Played { .. }) { ("●", th.dim) } else { ("○", th.fg) };
    text(buf, x, y, 1, m, th.s(c).bg(bg));
}

/// One wire: where it leaves and arrives (pixels from the top), how thick, and how much of the accent it has.
#[derive(Debug)]
struct Wire {
    from: f32,
    to: f32,
    weight: f32,
    light: f32,
}

/// The wires across a `w`×`h` picture, each level at both its ends.
fn draw_wires(w: u32, h: u32, wires: &[Wire], bg: Rgb, accent: Rgb) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    // (half a cell of air at each side)
    let (x0, x1) = (w as f32 * 0.03, w as f32 * 0.97);
    // the brightest last, over the others
    let mut order: Vec<&Wire> = wires.iter().collect();
    order.sort_by(|a, b| a.light.total_cmp(&b.light));
    for wire in order {
        let c = bg.lerp(accent, wire.light);
        for x in x0 as u32..x1 as u32 {
            let t = ((x as f32 + 0.5 - x0) / (x1 - x0)).clamp(0.0, 1.0);
            let y = wire.from + (wire.to - wire.from) * t * t * (3.0 - 2.0 * t);
            let slope = (wire.to - wire.from) * 6.0 * t * (1.0 - t) / (x1 - x0);
            // a steep piece covers more rows of each column
            let lean = (1.0 + slope * slope).sqrt();
            let half = wire.weight / 2.0;
            let reach = (half + 1.0) * lean;
            for py in (y - reach).max(0.0) as u32..((y + reach).ceil().max(0.0) as u32).min(h) {
                let d = (py as f32 + 0.5 - y).abs() / lean;
                let a = (half + 0.5 - d).clamp(0.0, 1.0);
                let i = ((py * w + x) * 4) as usize;
                if a > 0.0 && (a * 255.0) as u8 >= out[i + 3] {
                    out[i..i + 4].copy_from_slice(&[c.0, c.1, c.2, (a * 255.0) as u8]);
                }
            }
        }
    }
    out
}

/// Forty made-up artists close to the one playing; the first played before.
#[cfg(test)]
pub(crate) fn fill_for_tests(app: &mut App) {
    let uri = "spotify:artist:near";
    app.playback.item = Some(singularity_proto::Item { uri: "spotify:track:x".into(), name: "Low Tide".into(), artists: vec!["Velvet Harbour".into()], artist_uris: vec![uri.into()], ..Default::default() });
    app.look_up(uri);
    let card = |i: usize| Card { uri: format!("spotify:artist:n{i}"), name: format!("Artist {i}"), subtitle: String::new(), image_url: None, kind: "artist".into() };
    let shelf = singularity_proto::Shelf { id: String::new(), title: SHELF.into(), kind: "shelf".into(), cards: (0..40).map(card).collect() };
    let page = singularity_proto::ArtistPage { uri: uri.into(), name: "Velvet Harbour".into(), shelves: vec![shelf], ..Default::default() };
    app.hear(singularity_proto::Event::Peeked { uri: uri.into(), tracks: None, artist: Some(page) });
    let row = singularity_proto::StatsRow { name: "Artist 0".into(), uri: Some("spotify:artist:n0".into()), minutes: 192, plays: 48, ..Default::default() };
    app.stats.insert(StatsPeriod::All, singularity_proto::Stats { period: StatsPeriod::All, top_artists: vec![row], ..Default::default() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Axis, Node, Size};
    use singularity_proto::Command;

    fn client() -> (App, tokio::sync::mpsc::Receiver<Command>) {
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        let mut a = App::new(Some(tx));
        a.link = Link::Connected { version: "test".into() };
        a.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::pane(Widget::Nearby)).into();
        a.focus_on(Widget::Nearby);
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
    fn it_says_who_is_new_and_enter_opens_them() {
        let (mut a, mut rx) = client();
        assert!(drawn(&mut a, 46, 16).contains("Nothing is playing."));
        fill_for_tests(&mut a);
        let s = drawn(&mut a, 46, 16);
        assert!(s.contains("● Artist 0") && s.contains("48") && s.contains("○ Artist 1 ") && s.contains("new"), "{s}");
        let s = drawn(&mut a, 90, 34);
        assert!(s.contains("3 h 12 min") && s.contains("new to you"), "{s}");
        // (without the log nobody is called new)
        let all = a.stats.remove(&StatsPeriod::All);
        assert!(!drawn(&mut a, 46, 16).contains("new"));
        a.stats.insert(StatsPeriod::All, all.unwrap());
        while rx.try_recv().is_ok() {}
        let key = |c| KeyEvent::new(c, ratatui::crossterm::event::KeyModifiers::NONE);
        a.key(key(KeyCode::Down));
        drawn(&mut a, 90, 34);
        assert!(rx.try_recv().is_err(), "nothing looked up in passing");
        a.key(key(KeyCode::Enter));
        let sent: Vec<Command> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(sent.contains(&Command::GetArtist { uri: "spotify:artist:n1".into() }), "{sent:?}");
    }

    #[test]
    fn another_artist_starts_from_the_top_and_one_without_any_says_so() {
        let (mut a, _rx) = client();
        fill_for_tests(&mut a);
        drawn(&mut a, 46, 16);
        a.nearby_move(30);
        assert!(drawn(&mut a, 46, 16).contains("Artist 30"));
        a.playback.item.as_mut().unwrap().artist_uris = vec!["spotify:artist:other".into()];
        assert!(drawn(&mut a, 46, 16).contains("loading"));
        a.hear(singularity_proto::Event::Peeked { uri: "spotify:artist:other".into(), tracks: None, artist: Some(Default::default()) });
        assert!(drawn(&mut a, 46, 16).contains("No artists are listed close to"));
    }

    #[test]
    fn every_size_shows_the_artist_and_the_ones_near_them_with_or_without_pictures() {
        for pictures in [false, true] {
            for (w, h) in [(14, 2), (22, 6), (22, 28), (46, 16), (90, 34), (74, 30), (110, 4), (200, 60), (16, 30)] {
                let (mut a, _rx) = client();
                fill_for_tests(&mut a);
                if pictures {
                    a.kitty = Some(crate::gfx::Kitty::new(false));
                    a.cell_px = Some((10.0, 20.0));
                }
                let s = drawn(&mut a, w, h);
                assert!(s.contains("Artist 0") && (h < 4 || s.contains("Velvet")), "{w}x{h}\n{s}");
            }
        }
    }

    #[test]
    fn a_wire_runs_from_side_to_side_without_a_gap() {
        let th = Theme::singularity();
        let (w, h) = (80, 200);
        let wire = Wire { from: 100.0, to: 5.0, weight: 1.1, light: 1.0 };
        let px = draw_wires(w, h, &[wire], th.bg, th.accent);
        for x in 4..76 {
            assert!((0..h).any(|y| px[((y * w + x) * 4 + 3) as usize] > 100), "column {x}");
        }
    }
}
