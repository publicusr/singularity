//! The album playing as a record (D103): a look of the now playing Widget (`[nowplaying] look`). Every song is a ring as
//! wide as the song is long, the one playing lit up to where the needle is; the cover is the label, and turns while
//! music plays. Paused, the arm is up and nothing moves. Without pictures there is no disc: the album lies flat, a line
//! a song, as long as the song.

mod disc;

use crate::app::{App, Hit};
use crate::gfx::ImageKey;
use crate::house::{self, clip};
use crate::pace::Steps;
use crate::pane::Widget;
use crate::peeks::Look;
use crate::theme::Theme;
use crate::ui::{blank, text};
use disc::{Groove, LABEL};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_config::NowPlayingLook;
use singularity_proto::{Command, Item, PlayStatus};
use std::time::Instant;

/// The pictures of one turn of the label.
const STEPS: u32 = 36;
/// Seconds a turn takes: 33⅓ a minute.
const TURN: f32 = 1.8;

#[derive(Clone, Debug, PartialEq)]
struct Song {
    uri: String,
    name: String,
    ms: u64,
}

#[derive(Default)]
pub struct State {
    steps: Steps,
    /// how far the label has turned, in turns
    turned: f32,
    /// the album's songs, and which album
    album: String,
    songs: Vec<Song>,
    /// the song picked with the keys, the wheel or a click (None: the highlight is on the one playing)
    pub sel: Option<usize>,
    /// the song playing when it was picked: the next song takes the highlight back
    on: String,
    /// the first song listed, and how many are
    top: usize,
    shown: usize,
    /// where the disc was drawn, in cells: its centre, and its radius across and down
    disc: Option<(f64, f64, f64, f64)>,
}

/// Whether now playing is a record.
pub fn on(app: &App) -> bool {
    app.config.nowplaying.look == NowPlayingLook::Record
}

impl App {
    /// Now playing's next look, remembered in `config.toml`.
    pub(crate) fn nowplaying_next_look(&mut self) {
        let look = self.config.nowplaying.look.next();
        if self.remember_look("nowplaying.look", look.name()) {
            self.config.nowplaying.look = look;
            self.say(format!("Now playing look: {}", look.name()));
        }
    }

    /// The song of the album that plays.
    fn record_playing(&self) -> Option<usize> {
        let i = self.playback.item.as_ref()?;
        let songs = &self.record.songs;
        songs.iter().position(|s| s.uri == i.uri).or_else(|| songs.iter().position(|s| s.name == i.name))
    }

    /// The highlighted song of the record.
    pub(crate) fn record_sel(&self) -> usize {
        self.record.sel.or(self.record_playing()).unwrap_or(0)
    }

    /// Move the record's highlight `by` songs.
    pub(crate) fn record_move(&mut self, by: i32) {
        self.record.sel = Some(crate::scroll::moved(self.record_sel(), by, self.record.songs.len()));
    }

    pub(crate) fn record_key(&mut self, k: KeyEvent) -> bool {
        if !on(self) || self.record.songs.len() < 2 {
            return false;
        }
        match k.code {
            KeyCode::Up => self.record_move(-1),
            KeyCode::Down => self.record_move(1),
            KeyCode::Enter => self.record_play(self.record_sel()),
            _ => return false,
        }
        true
    }

    /// Put the needle on song `i`.
    pub(crate) fn record_play(&mut self, i: usize) {
        let r = &self.record;
        if let (Some(s), false) = (r.songs.get(i), r.album.is_empty()) {
            let c = Command::PlayFrom { context_uri: r.album.clone(), index: i as u32, track_uri: Some(s.uri.clone()) };
            self.send(c);
        }
    }

    /// The song whose ring is under the cell at `x`, `y`.
    pub(crate) fn record_ring(&self, x: u16, y: u16) -> Option<usize> {
        let (cx, cy, rx, ry) = self.record.disc?;
        let r = ((x as f64 + 0.5 - cx) / rx).hypot((y as f64 + 0.5 - cy) / ry) as f32;
        disc::grooves(self.record.songs.iter().map(|s| s.ms)).iter().enumerate().position(|(i, g)| (r <= g.outer || i == 0 && r <= 1.0) && r > g.inner)
    }

    /// The songs of the album playing; true while they are on their way.
    fn record_load(&mut self, item: &Item) -> bool {
        let alone = || vec![Song { uri: item.uri.clone(), name: item.name.clone(), ms: item.duration_ms }];
        let album = item.album_uri.clone().filter(|u| u.starts_with("spotify:album:"));
        let look = album.as_ref().and_then(|a| self.look_up(a));
        let asked = album.is_some() && look.is_none() && matches!(self.link, crate::app::Link::Connected { .. });
        let songs = match look {
            Some(Look::Tracks(p)) => p.tracks.iter().map(|t| Song { uri: t.uri.clone(), name: t.name.clone(), ms: t.duration_ms }).collect(),
            _ => vec![],
        };
        let r = &mut self.record;
        // (a song that isn't on its own album's list, or an album nobody knows: a record with that song alone)
        if songs.iter().any(|s: &Song| s.uri == item.uri || s.name == item.name) {
            (r.album, r.songs) = (album.unwrap_or_default(), songs);
        } else {
            (r.album, r.songs) = (String::new(), alone());
        }
        if r.on != item.uri {
            (r.sel, r.on) = (None, item.uri.clone());
        }
        r.sel = r.sel.map(|s| s.min(r.songs.len() - 1));
        asked
    }
}

/// Where the record and the words go, from the Pane's size and the shape of a cell.
struct Plan {
    /// the cells the disc's picture covers
    disc: Rect,
    /// the disc's centre in its picture, and its radius, in pixels
    at: (f64, f64),
    radius: f64,
    words: Rect,
    /// the album's songs are listed beside it
    lists: bool,
}

impl Plan {
    fn of(r: Rect, (cw, ch): (f64, f64)) -> Option<Plan> {
        let (w, h) = (r.width as f64 * cw, r.height as f64 * ch);
        // short: the right half of the disc at the left edge
        if r.height < 9 {
            let radius = h / 2.0 * 0.98;
            let dw = (radius * 1.12 / cw).ceil() as u16 + 1;
            (r.height >= 3 && dw + 9 <= r.width).then_some(())?;
            return Some(Plan { disc: Rect { width: dw, ..r }, at: (radius * 0.02, h / 2.0), radius, words: Rect { x: r.x + dw + 1, width: r.width - dw - 1, ..r }, lists: false });
        }
        // wide: the whole disc, the words (the songs, where there is room) beside it
        let words = if r.width >= 72 && r.height >= 14 { 26 } else { 14 };
        if r.width as f64 * cw >= h * 0.75 + words as f64 * cw {
            let side = h.min((r.width - words - 1) as f64 * cw);
            let dw = (side / cw).ceil() as u16;
            let x = r.x + dw + if words > 14 { 3 } else { 1 };
            let radius = side / 2.0 * 0.985;
            return Some(Plan { disc: Rect { width: dw, ..r }, at: (side / 2.0, h / 2.0), radius, words: Rect { x, width: r.right() - x, ..r }, lists: words > 14 });
        }
        // tall: the disc on top, the words under it
        let side = w.min(h - 7.0 * ch);
        (side >= 4.0 * ch).then_some(())?;
        let dh = (side / ch).ceil() as u16;
        let words = Rect { y: r.y + dh + 1, height: r.height - dh - 1, ..r };
        Some(Plan { disc: Rect { height: dh, ..r }, at: (w / 2.0, dh as f64 * ch / 2.0), radius: side / 2.0 * 0.985, words, lists: false })
    }
}

pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    app.record.disc = None;
    let Some(item) = app.playback.item.clone() else {
        return house::empty(buf, r, "Nothing is playing. The album you play goes on here.", th);
    };
    let pane = r;
    let r = house::inset(r);
    if r.width == 0 || r.height == 0 {
        return;
    }
    if app.record_load(&item) {
        return house::empty(buf, pane, "loading…", th);
    }
    let live = app.playback.status == PlayStatus::Playing;
    let now = Instant::now();
    if let Some(dt) = app.record.steps.next(now)
        && live
    {
        // (one drawn again after a while away turns on from where it was)
        app.record.turned = (app.record.turned + dt.min(0.2) / TURN).fract();
    }
    let playing = app.record_playing().unwrap_or(0);
    let at = app.playback.position_at(singularity_proto::now_ms());
    let left = format!("−{}", house::time(item.duration_ms.saturating_sub(at)));
    let plan = app.pixel_over_for(r).and_then(|px| Some((px, Plan::of(r, px)?)));
    let Some((px, plan)) = plan else { return flat(buf, pane, r, app, &item, playing, at, &left, th) };
    picture(&plan, px, app, &item, playing, at, live, th);
    app.hit(plan.disc, Hit::Disc);

    let (x, w) = (plan.words.x, plan.words.width);
    let (bold, words) = (Modifier::BOLD, plan.words);
    let album = item.album.clone().unwrap_or_default();
    let artists = item.artists.join(", ");
    if plan.lists {
        text(buf, x, words.y, w, &clip(&album, w), th.s(th.fg).add_modifier(bold));
        text(buf, x, words.y + 1, w, &clip(&artists, w), th.s(th.dim));
        text(buf, x, words.y + 2, w, &clip(&adds_up(&app.record.songs), w), th.s(th.dim));
        let list = Rect { y: words.y + 4, height: words.height - 4, ..words };
        return songs(buf, list, app, playing, &left, th);
    }
    // the highlighted song where the keys have moved off the one playing, else the one playing
    let sel = app.record_sel();
    let picked = app.is_focused(Widget::NowPlaying) && sel != playing;
    let (name, colour) = match app.record.songs.get(sel).filter(|_| picked) {
        Some(s) => (s.name.clone(), th.fg),
        None => (item.name.clone(), th.accent),
    };
    let foot = words.bottom() - 1;
    let lines = crate::lyrics::wrap(&name, w as usize);
    let tall = words.height >= 9;
    let room = if tall { 3 } else { words.height.saturating_sub(2).clamp(1, 3) };
    let n = (lines.len() as u16).min(room);
    let top = if tall { foot.saturating_sub(1 + n) } else { words.y };
    for (k, line) in lines.iter().take(n as usize).enumerate() {
        let line = if k as u16 + 1 == n && lines.len() as u16 > n { clip(&lines[k..].join(" "), w).into_owned() } else { clip(line, w).into_owned() };
        text(buf, x, top + k as u16, w, &line, th.s(colour).add_modifier(bold));
    }
    if tall {
        let mut y = words.y;
        for line in crate::lyrics::wrap(&album, w as usize).iter().take(2) {
            text(buf, x, y, w, &clip(line, w), th.s(th.fg));
            y += 1;
        }
        text(buf, x, y, w, &clip(&artists, w), th.s(th.dim));
    }
    if foot >= top + n {
        let number = (if picked { sel } else { playing } + 1).to_string();
        text(buf, x, foot, w, &number, th.s(th.dim));
        let nw = number.len() as u16 + 1;
        let (note, c) = if picked { (app.record.songs[sel].ms, th.dim) } else { (0, if live { th.accent } else { th.dim }) };
        let note = if picked { house::time(note) } else { left };
        text(buf, x + nw, foot, w.saturating_sub(nw), &note, th.s(c));
    }
}

/// `9 songs · 39 min`.
fn adds_up(songs: &[Song]) -> String {
    let n = songs.len();
    let count = format!("{n} song{}", if n == 1 { "" } else { "s" });
    if songs.iter().any(|s| s.ms == 0) { count } else { format!("{count} · {}", crate::stats::fmt_minutes((songs.iter().map(|s| s.ms).sum::<u64>() / 60_000).max(1) as u32)) }
}

/// The disc, the label on it and the arm over it, each a picture of its own: the disc is sent once a song, the label
/// `STEPS` times, the arm (with the part of the ring already played) when it has moved a pixel.
#[allow(clippy::too_many_arguments)]
fn picture(plan: &Plan, (cw, ch): (f64, f64), app: &mut App, item: &Item, playing: usize, at: u64, live: bool, th: &Theme) {
    let (w, h) = ((plan.disc.width as f64 * cw).round() as u32, (plan.disc.height as f64 * ch).round() as u32);
    let (cx, cy, radius) = (plan.at.0 as f32, plan.at.1 as f32, plan.radius as f32);
    app.record.disc = Some((plan.disc.x as f64 + plan.at.0 / cw, plan.disc.y as f64 + plan.at.1 / ch, plan.radius / cw, plan.radius / ch));
    let grooves = disc::grooves(app.record.songs.iter().map(|s| s.ms));
    let sel = app.record_sel();
    let lit = (app.is_focused(Widget::NowPlaying) && sel != playing).then_some(sel);
    let groove = grooves[playing.min(grooves.len() - 1)];
    let part = if item.duration_ms > 0 { (at as f32 / item.duration_ms as f32).min(1.0) } else { 0.0 };
    // to the pixel: a picture is sent only when the needle has moved
    let needle = ((groove.outer + (groove.inner - groove.outer) * part) * radius).round() / radius;
    // (every layer's name has the song and the highlight in it, so they are sent in this order and lie in it)
    let of = format!("{}/{}/{playing}/{lit:?}/{:?}{:?}", app.record.album, item.uri, th.accent, th.bg);
    let url = item.cover_url.clone().unwrap_or_default();
    let tint = app.art_tint.clone();
    let cover = app.covers.get(&url);
    let name = format!("{}{}", crate::covers::tinted_key(&url, tint.as_ref()), if cover.is_some() { "" } else { "/none" });
    let step = (app.record.turned * STEPS as f32) as u32 % STEPS;
    let Some(k) = app.kitty.as_mut() else { return };
    k.place_rgba(ImageKey { source: format!("disc:{of}"), w, h }, plan.disc, None, || (w, h, disc::vinyl(w, h, (cx, cy, radius), &grooves, playing, lit, th)));

    // the label, in the cells it touches
    let rl = radius as f64 * LABEL as f64 + 1.0;
    let (x0, x1) = (((plan.at.0 - rl) / cw).floor().max(0.0), ((plan.at.0 + rl) / cw).ceil().min(plan.disc.width as f64));
    let (y0, y1) = (((plan.at.1 - rl) / ch).floor().max(0.0), ((plan.at.1 + rl) / ch).ceil().min(plan.disc.height as f64));
    let cells = Rect::new(plan.disc.x + x0 as u16, plan.disc.y + y0 as u16, (x1 - x0) as u16, (y1 - y0) as u16);
    let (lw, lh) = ((cells.width as f64 * cw).round() as u32, (cells.height as f64 * ch).round() as u32);
    let centre = ((plan.at.0 - x0 * cw) as f32, (plan.at.1 - y0 * ch) as f32, radius * LABEL);
    k.place_rgba(ImageKey { source: format!("label:{of}:{name}:{step}"), w: lw, h: lh }, cells, None, || {
        let side = (2.0 * centre.2).ceil().max(1.0) as u32;
        let cover = cover.map(|c| crate::covers::fit_tinted(&c, side, side, tint.as_ref()));
        (lw, lh, disc::label(lw, lh, centre, cover.as_ref(), step as f32 / STEPS as f32, th))
    });
    let played = Groove { inner: needle, ..groove };
    let arm = if live { needle } else { disc::LIFTED };
    k.place_rgba(ImageKey { source: format!("arm:{of}:{}:{live}", (needle * radius) as u32), w, h }, plan.disc, None, || (w, h, disc::arm(w, h, (cx, cy, radius), played, arm, th)));
}

/// The album's songs in `r`, a blank row between them where all fit so.
fn songs(buf: &mut Buffer, r: Rect, app: &mut App, playing: usize, left: &str, th: &Theme) {
    let n = app.record.songs.len();
    let focused = app.is_focused(Widget::NowPlaying);
    let sel = app.record_sel();
    let pitch = if 2 * n <= r.height as usize + 1 { 2 } else { 1 };
    let shown = (r.height as usize).div_ceil(pitch).min(n);
    app.record.shown = shown;
    app.record.top = crate::scroll::window(sel, shown, n);
    let top = app.record.top;
    let mut y = r.bottom().saturating_sub(((shown.max(1) - 1) * pitch + 1) as u16);
    for i in top..top + shown {
        let s = app.record.songs[i].clone();
        let lit = focused && i == sel;
        let bg = if lit { th.selection.color() } else { th.bg.color() };
        let row = Rect::new(r.x - 1, y, r.width + 2, 1);
        if lit {
            blank(buf, row.x, y, row.width, th.base().bg(bg));
        }
        let time = if i == playing { left.to_string() } else if s.ms > 0 { house::time(s.ms) } else { String::new() };
        let style = match i.cmp(&playing) {
            std::cmp::Ordering::Equal => th.s(th.accent).add_modifier(Modifier::BOLD),
            std::cmp::Ordering::Less => th.s(th.dim),
            std::cmp::Ordering::Greater => th.s(th.fg),
        };
        let w = r.width.saturating_sub(7);
        text(buf, r.x, y, w, &clip(&s.name, w), style.bg(bg));
        house::right(buf, r.right(), y, &time, if i == playing { style } else { th.s(th.dim) }.bg(bg));
        app.hit(row, Hit::RecordRow(i));
        y += pitch as u16;
    }
}

/// Without pictures: the album laid flat, a line a song on one scale.
#[allow(clippy::too_many_arguments)]
fn flat(buf: &mut Buffer, pane: Rect, r: Rect, app: &mut App, item: &Item, playing: usize, at: u64, left: &str, th: &Theme) {
    let (x, w, bold) = (r.x, r.width, Modifier::BOLD);
    let part = if item.duration_ms > 0 { (at as f64 / item.duration_ms as f64).min(1.0) } else { 0.0 };
    let bar = |buf: &mut Buffer, x: u16, y: u16, w: u16, part: f64, c| {
        let q = (w as f64 * part) as u16;
        for i in 0..w {
            text(buf, x + i, y, 1, if i < q { "━" } else { "─" }, th.s(if i < q { c } else { th.border }));
        }
    };
    let n = app.record.songs.len();
    let album = item.album.clone().unwrap_or_default();
    if r.height < 9 {
        let lines = crate::lyrics::wrap(&item.name, w as usize);
        let rows = if r.height >= 5 { 2 } else { 1 };
        for (k, line) in lines.iter().take(rows).enumerate() {
            let line = if k + 1 == rows { clip(&lines[k..].join(" "), w).into_owned() } else { line.clone() };
            text(buf, x, r.y + k as u16, w, &line, th.s(th.accent).add_modifier(bold));
        }
        let y = r.y + rows as u16 + u16::from(r.height >= 6);
        if y < r.bottom() {
            bar(buf, x, y, w, part, th.accent);
        }
        if y + 1 < r.bottom() {
            text(buf, x, y + 1, w, &format!("{} of {n}", playing + 1), th.s(th.dim));
            house::right(buf, r.right(), y + 1, left, th.s(th.accent));
        }
        if y + 2 < r.bottom() {
            text(buf, x, y + 2, w, &clip(&album, w), th.s(th.dim));
        }
        return;
    }
    let total = crate::stats::fmt_minutes((app.record.songs.iter().map(|s| s.ms).sum::<u64>() / 60_000).max(1) as u32);
    let tw = total.chars().count() as u16;
    let words = w.saturating_sub(tw + 2);
    let name = clip(&album, words).into_owned();
    let nw = unicode_width::UnicodeWidthStr::width(name.as_str()) as u16 + 2;
    text(buf, x, r.y, words, &name, th.s(th.fg).add_modifier(bold));
    text(buf, x + nw, r.y, words.saturating_sub(nw), &clip(&item.artists.join(", "), words.saturating_sub(nw)), th.s(th.dim.lerp(th.fg, 0.55)));
    house::right(buf, r.right(), r.y, &total, th.s(th.dim));
    let rows = (r.height - 2) as usize;
    // three rows a song (its name, its line, a blank one), where all fit so; else one, its line beside the name
    let pitch = if 3 * n <= rows + 1 { 3 } else { 1 };
    let shown = ((rows + usize::from(pitch == 3)) / pitch).min(n);
    let (sel, focused) = (app.record_sel(), app.is_focused(Widget::NowPlaying));
    app.record.shown = shown;
    app.record.top = crate::scroll::window(sel, shown, n);
    let longest = app.record.songs.iter().map(|s| s.ms).max().unwrap_or(0).max(1) as f64;
    let names = if w >= 41 { w * 45 / 100 } else { w.saturating_sub(7) };
    for k in 0..shown {
        let i = app.record.top + k;
        let s = app.record.songs[i].clone();
        let y = r.y + 2 + (k * pitch) as u16;
        let row = Rect::new(pane.x, y, pane.width, if pitch == 3 { 2 } else { 1 });
        let bg = if focused && i == sel { th.selection.color() } else { th.bg.color() };
        if focused && i == sel {
            blank(buf, row.x, y, row.width, th.base().bg(bg));
        }
        let c = if i == playing { th.accent } else if i < playing { th.dim } else { th.fg };
        let style = th.s(c).bg(bg).add_modifier(if i == playing { bold } else { Modifier::empty() });
        let name_w = if pitch == 3 { w.saturating_sub(7) } else { names };
        text(buf, x, y, name_w, &clip(&s.name, name_w), style);
        let time = if i == playing { left.to_string() } else if s.ms > 0 { house::time(s.ms) } else { String::new() };
        house::right(buf, r.right(), y, &time, if i == playing { style } else { th.s(th.dim).bg(bg) });
        let (lx, lw, ly) = if pitch == 3 { (x, w, y + 1) } else { (x + names + 1, w.saturating_sub(names + 9), y) };
        if pitch == 3 || w >= 41 {
            let m = ((lw as f64 * s.ms as f64 / longest) as u16).clamp(1, lw.max(1));
            bar(buf, lx, ly, m, if i < playing { 1.0 } else if i == playing { part } else { 0.0 }, if i == playing { th.accent } else { th.dim });
        }
        app.hit(row, Hit::RecordRow(i));
    }
}

/// An album of `n` songs with the third playing, 30 s in.
#[cfg(test)]
pub(crate) fn album_for_tests(app: &mut App, n: usize) {
    let row = |i: usize| singularity_proto::TrackRow { uri: format!("spotify:track:r{i}"), name: format!("Song {}", i + 1), duration_ms: 240_000, playable: true, ..Default::default() };
    app.playback.item = Some(Item { uri: "spotify:track:r2".into(), name: "Song 3".into(), artists: vec!["Velvet Harbour".into()], album: Some("Salt Rooms".into()), album_uri: Some("spotify:album:salt".into()), duration_ms: 240_000, ..Default::default() });
    app.playback.status = PlayStatus::Playing;
    (app.playback.position_ms, app.playback.timestamp_ms, app.playback.speed) = (30_000, singularity_proto::now_ms(), 0.0);
    app.look_up("spotify:album:salt");
    let page = singularity_proto::TrackPage { uri: "spotify:album:salt".into(), total: n as u32, tracks: (0..n).map(row).collect(), ..Default::default() };
    app.peeks.answer("spotify:album:salt", Some(page), None);
}

#[cfg(test)]
mod tests;
