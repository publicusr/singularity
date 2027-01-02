//! The album playing as a record (D104): a look of the now playing Widget (`[nowplaying] look`). It is the matter round a
//! black hole: the cover ground into grains, a ring a song, as wide as the song is long. The song playing comes loose
//! from its ring's outer edge and falls in, and trembles with the sound; at the album's end only the hole is left.
//! Paused, nothing moves. In a Pane too small for it, the song and its line.

mod matter;

use crate::app::{App, Hit};
use crate::house::{self, clip};
use crate::pace::Steps;
use crate::pane::Widget;
use crate::peeks::Look;
use crate::theme::Theme;
use crate::ui::{blank, text};
use matter::{Matter, Now, Place};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_config::NowPlayingLook;
use singularity_proto::{Command, Item, PlayStatus};
use std::time::Instant;

/// Its Visual's id on the pixel tier (the hole is 1, the idle takeover 2, glow 3, karaoke's ball 4, sand 5).
const RECORD_ID: u32 = 6;
/// The parts the sound is split into.
const PARTS: usize = 12;

#[derive(Clone, Debug, PartialEq)]
struct Song {
    uri: String,
    name: String,
    ms: u64,
}

#[derive(Default)]
pub struct State {
    steps: Steps,
    /// how long it has turned, in seconds of music
    turned: f32,
    /// the sound's parts, eased (0..=1), and a beat fading
    sound: [f32; PARTS],
    beat: f32,
    matter: Matter,
    /// what the grains were ground for, and what the picture on screen shows
    ground: String,
    shown_as: String,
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
    /// where the disc was drawn: its picture's corner in cells, its place in it, and a cell in its texels
    disc: Option<(Rect, Place, (f32, f32))>,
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
        let (r, place, (cw, ch)) = self.record.disc?;
        let out = place.out((x.saturating_sub(r.x) as f32 + 0.5) * cw, (y.saturating_sub(r.y) as f32 + 0.5) * ch);
        matter::rings(self.record.songs.iter().map(|s| s.ms)).iter().enumerate().position(|(i, g)| (out <= g.outer || i == 0 && out <= 1.06) && out > g.inner)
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
    words: Rect,
    /// the album's songs are listed beside it
    lists: bool,
}

impl Plan {
    fn of(r: Rect, (cw, ch): (f64, f64)) -> Option<Plan> {
        let (w, h) = (r.width as f64 * cw, r.height as f64 * ch);
        // the rows a disc `dw` cells wide takes, in the middle of `rows`
        let rows = |dw: u16, rows: u16| ((dw as f64 * cw * matter::TALL as f64 / ch).ceil() as u16).clamp(1, rows);
        let beside = |dw: u16, gap: u16, lists| Plan { disc: Rect { y: r.y + (r.height - rows(dw, r.height)) / 2, width: dw, height: rows(dw, r.height), ..r }, words: Rect { x: r.x + dw + gap, width: r.width - dw - gap, ..r }, lists };
        // short: a small disc at the left
        if r.height < 9 {
            let dw = ((h * 1.7 / cw) as u16).min(r.width.saturating_sub(10));
            return (r.height >= 3 && dw as f64 * cw >= h * 0.8).then(|| beside(dw, 1, false));
        }
        // wide: the words (the songs, where there is room) beside it
        let (words, gap) = if r.width >= 72 && r.height >= 14 { (26, 3) } else { (14, 1) };
        if w >= h * 0.8 + (words + gap) as f64 * cw {
            let dw = ((h * 1.95 / cw) as u16).min(r.width - words - gap);
            return Some(beside(dw, gap, words > 14));
        }
        // tall: the disc on top, the words under it
        let dh = rows(r.width, r.height.saturating_sub(7));
        (dh >= 3 && r.height >= dh + 7).then(|| Plan { disc: Rect { height: dh, ..r }, words: Rect { y: r.y + dh + 1, height: r.height - dh - 1, ..r }, lists: r.width >= 20 && r.height >= dh + 12 })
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
    let dt = app.record.steps.next(Instant::now());
    let playing = app.record_playing().unwrap_or(0);
    let at = app.playback.position_at(singularity_proto::now_ms());
    let left = format!("−{}", house::time(item.duration_ms.saturating_sub(at)));
    let Some(plan) = Plan::of(r, app.cell_px.unwrap_or((8.0, 16.0))) else { return small(buf, r, app, &item, playing, at, &left, th) };
    disc(buf, plan.disc, app, &item, playing, at, live, dt, th);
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
    app.hit(Rect { y: top, height: n, ..words }, Hit::RecordRow(if picked { sel } else { playing }));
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

/// The disc in `r`, `dt` seconds after the last step (None: as it was): one small picture, a texel a grain (the terminal
/// scales it up), or braille dots in cells.
#[allow(clippy::too_many_arguments)]
fn disc(buf: &mut Buffer, r: Rect, app: &mut App, item: &Item, playing: usize, at: u64, live: bool, dt: Option<f32>, th: &Theme) {
    let px = app.pixel_tier_for(r);
    let (cw, ch) = match px {
        // (a texel is a twelfth of a cell tall)
        Some((cw, ch)) => { let t = (ch / 12.0).max(1.0); ((cw / t) as f32, (ch / t) as f32) }
        None => (2.0, 4.0),
    };
    let (w, h) = ((r.width as f32 * cw).round() as usize, (r.height as f32 * ch).round() as usize);
    // (a braille dot is as wide as it is tall where a cell is twice as tall as wide, which is nearly everywhere)
    let place = Place::of(w as f32, h as f32);
    app.record.disc = Some((r, place, (cw, ch)));

    let url = item.cover_url.clone().unwrap_or_default();
    let tint = app.art_tint.clone();
    let cover = app.covers.get(&url);
    let ground = format!("{}/{}/{}/{w}x{h}/{}/{:?}{:?}", app.record.album, if app.record.album.is_empty() { item.uri.as_str() } else { "" }, crate::covers::tinted_key(&url, tint.as_ref()), cover.is_some(), th.bg, th.accent);
    if app.record.ground != ground {
        let cover = cover.map(|c| crate::covers::fit_tinted(&c, 128, 128, tint.as_ref()));
        let rings = matter::rings(app.record.songs.iter().map(|s| s.ms));
        (app.record.matter, app.record.ground) = (Matter::grind(rings, cover.as_ref(), place, th), ground);
        app.record.shown_as.clear();
    }

    // the sound: up fast, down slowly; in a pause it settles, then all is still
    let heard = app.meters.frame.as_ref().filter(|f| live && !f.bands.is_empty());
    let rec = &mut app.record;
    if let Some(dt) = dt.map(|dt| dt.min(0.2)) {
        if live {
            rec.turned += dt;
        }
        for (k, s) in rec.sound.iter_mut().enumerate() {
            let to = heard.map_or(0.0, |f| f.bands[(k * f.bands.len() * 9 / 10 / PARTS).min(f.bands.len() - 1)] as f32 / 255.0);
            *s += (to - *s) * (1.0 - (-dt * if to > *s { 18.0 } else { 6.0 }).exp());
            if heard.is_none() && *s < 0.01 {
                *s = 0.0;
            }
        }
        rec.beat = if heard.is_some_and(|f| f.beat) { 1.0 } else { rec.beat * (-dt * 5.0).exp() };
        if heard.is_none() && rec.beat < 0.01 {
            rec.beat = 0.0;
        }
    }
    let sel = app.record_sel();
    let lit = (app.is_focused(Widget::NowPlaying) && sel != playing).then_some(sel);
    let long = item.duration_ms as f32 / 1000.0;
    let part = if item.duration_ms > 0 { (at as f32 / item.duration_ms as f32).min(1.0) } else { 0.0 };
    let rec = &mut app.record;
    let now = Now { playing, part, long, lit, turned: rec.turned, sound: &rec.sound, beat: rec.beat };
    if px.is_none() {
        let light = rec.matter.light(w, h, place, &now, th);
        return cells(buf, r, &light, w, th);
    }
    // (drawn again only when something in it moved, and at most as often as a Visual steps)
    let shows = format!("{playing}/{lit:?}/{at}/{}/{:?}/{}", rec.turned, rec.sound, rec.beat);
    let again = !rec.shown_as.is_empty() && (dt.is_none() || rec.shown_as == shows);
    let Some(k) = app.kitty.as_mut() else { return };
    k.keep_under_stills(RECORD_ID);
    if !(again && k.keep(RECORD_ID, r)) {
        k.frame(RECORD_ID, r, w as u32, h as u32, std::sync::Arc::new(rec.matter.picture(w, h, place, &now, th)));
        rec.shown_as = shows;
    }
    app.under_image(buf, r, th);
}

/// The disc's light (`w` dots across) in braille: a dot where there is enough, the cell in its brightest dot's colour.
fn cells(buf: &mut Buffer, r: Rect, light: &[[f32; 3]], w: usize, th: &Theme) {
    for cy in 0..r.height as usize {
        for cx in 0..r.width as usize {
            let (mut bits, mut best, mut most) = (0, [0f32; 3], 0.0);
            for (dx, dy) in (0..4).flat_map(|dy| [(0, dy), (1, dy)]) {
                let l = light[(cy * 4 + dy) * w + cx * 2 + dx];
                let m = l[0].max(l[1]).max(l[2]);
                if m > 34.0 {
                    bits |= crate::dots::bit(dx, dy);
                }
                if m > most {
                    (best, most) = (l, m);
                }
            }
            if bits != 0 {
                let k = 1.0 / (best[0].max(best[1]).max(best[2]) / 255.0).max(1.0);
                let c = crate::theme::Rgb((best[0] * k) as u8, (best[1] * k) as u8, (best[2] * k) as u8);
                crate::dots::braille(buf, r, cx, cy, bits, th.bg.lerp(c, 0.95));
            }
        }
    }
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

/// Too small for a disc: the song, and a line with how far it is.
#[allow(clippy::too_many_arguments)]
fn small(buf: &mut Buffer, r: Rect, app: &App, item: &Item, playing: usize, at: u64, left: &str, th: &Theme) {
    let (x, w) = (r.x, r.width);
    let part = if item.duration_ms > 0 { (at as f64 / item.duration_ms as f64).min(1.0) } else { 0.0 };
    let lines = crate::lyrics::wrap(&item.name, w as usize);
    let rows = if r.height >= 5 { 2 } else { 1 };
    for (k, line) in lines.iter().take(rows).enumerate() {
        let line = if k + 1 == rows { clip(&lines[k..].join(" "), w).into_owned() } else { line.clone() };
        text(buf, x, r.y + k as u16, w, &line, th.s(th.accent).add_modifier(Modifier::BOLD));
    }
    let y = r.y + rows as u16 + u16::from(r.height >= 6);
    let played = (w as f64 * part) as u16;
    for i in (0..w).filter(|_| y < r.bottom()) {
        text(buf, x + i, y, 1, if i < played { "━" } else { "─" }, th.s(if i < played { th.accent } else { th.border }));
    }
    if y + 1 < r.bottom() {
        text(buf, x, y + 1, w, &format!("{} of {}", playing + 1, app.record.songs.len()), th.s(th.dim));
        house::right(buf, r.right(), y + 1, left, th.s(th.accent));
    }
    if y + 2 < r.bottom() {
        text(buf, x, y + 2, w, &clip(&item.album.clone().unwrap_or_default(), w), th.s(th.dim));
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
