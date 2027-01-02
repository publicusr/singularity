//! The star chart (D109): the artists you heard most in a period as stars, each with its songs strung from it: a sky of
//! your own listening. Bigger stars and dots were played more. Where a figure stands comes from the artist's name, so
//! the same artists always make the same sky. While the artist playing is in it, light runs along their figure to the
//! song; paused, nothing moves.
//!
//! All of it is the listening log on this computer (`GetStats`), nothing is looked up.

use crate::app::{App, Hit, Link};
use crate::dots;
use crate::house::{self, clip};
use crate::pace::Steps;
use crate::pane::Widget;
use crate::theme::{Rgb, Theme};
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_proto::{Command, PlayStatus, Stats, StatsPeriod};
use std::f32::consts::TAU;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

/// At most this many songs hang from a star, and this many columns of its name are beside it.
const SONGS: usize = 5;
/// The most stars a sky holds, however big.
const MOST: usize = 18;
const NAME: usize = 22;
/// A Pane this big (inside) has the whole sky; a smaller one the one constellation.
const WHOLE: (u16, u16) = (44, 11);

pub struct State {
    pub period: StatsPeriod,
    /// the highlighted star or song, in `Sky::items`'s order; None: what plays, else the first
    pub sel: Option<usize>,
    sky: Sky,
    steps: Steps,
    /// seconds of music the light has run
    t: f32,
}

impl Default for State {
    fn default() -> State {
        State { period: StatsPeriod::Month, sel: None, sky: Sky::default(), steps: Steps::default(), t: 0.0 }
    }
}

/// The figures, worked out when the stats or the Pane's size change.
#[derive(Default)]
struct Sky {
    of: u64,
    figures: Vec<Figure>,
}

/// An artist's star and the songs on its line, in dots (two a column, four a row).
struct Figure {
    artist: usize,
    at: (f32, f32),
    songs: Vec<(usize, (f32, f32))>,
}

/// A star's or a song's place in the stats.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Star {
    Artist(usize),
    Song(usize),
}

impl Sky {
    fn items(&self) -> Vec<Star> {
        self.figures.iter().flat_map(|f| std::iter::once(Star::Artist(f.artist)).chain(f.songs.iter().map(|(s, _)| Star::Song(*s)))).collect()
    }
}

/// Numbers that are always the same for the same seed (splitmix64).
struct Dice(u64);

impl Dice {
    fn named(name: &str) -> Dice {
        // (FNV-1a: std's hasher may change between Rust versions, and the sky with it)
        Dice(name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)))
    }
    /// 0..1
    fn roll(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    fn between(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.roll()
    }
}

/// `artist`'s songs in `s`, the most played first.
fn songs_of(s: &Stats, artist: &str) -> Vec<usize> {
    let mut all: Vec<usize> = (0..s.top_tracks.len()).filter(|i| s.top_tracks[*i].subtitle == artist).collect();
    all.sort_by_key(|i| std::cmp::Reverse(s.top_tracks[*i].plays));
    all.truncate(SONGS);
    all
}

/// Every artist in turn, the most heard first, takes the first free piece of a `w`×`h` cell sky their name asks for:
/// their figure and name may not touch another's. One the sky has no room left for stays out.
fn whole(s: &Stats, w: u16, h: u16) -> Vec<Figure> {
    let (dw, dh) = (w as f32 * 2.0, h as f32 * 4.0);
    let (cw, ch) = (w as usize, h as usize);
    let mut busy = vec![false; cw * ch];
    let most = (cw * ch / 90).clamp(3, MOST);
    // (a smaller sky has shorter lines, and fewer songs on all but the first)
    let scale = (cw as f32 * ch as f32 / 1500.0).sqrt().clamp(0.62, 1.0);
    let mut out = vec![];
    for (artist, row) in s.top_artists.iter().take(most).enumerate() {
        let name = row.name.width().min(NAME);
        let mut songs = songs_of(s, &row.name);
        if artist > 0 && cw * ch < 1500 {
            songs.truncate(3);
        }
        let mut dice = Dice::named(&row.name);
        for go in 0..1200 {
            // the star you hear the most is near the middle
            let at = if artist == 0 {
                (dw * 0.42 + dice.between(-9.0, 9.0), dh * 0.5 + dice.between(-6.0, 6.0))
            } else {
                (dice.between(6.0, (dw - 2.0 * name as f32 - 8.0).max(7.0)), dice.between(4.0, dh - 4.0))
            };
            let (mut angle, turn) = (dice.between(0.0, TAU), if dice.roll() < 0.5 { -1.0 } else { 1.0 });
            let mut chain = vec![at];
            for _ in &songs {
                let (long, last) = (dice.between(11.0, 18.0) * scale, chain[chain.len() - 1]);
                chain.push((last.0 + angle.cos() * long * 1.1, last.1 + angle.sin() * long * 0.9));
                angle += turn * dice.between(-0.25, 1.0);
            }
            if chain.iter().any(|p| !(4.0..dw - 4.0).contains(&p.0) || !(2.0..dh - 2.0).contains(&p.1)) {
                continue;
            }
            let cell = |p: (f32, f32)| ((p.0 / 2.0) as usize, (p.1 / 4.0) as usize);
            let line: Vec<(usize, usize)> = chain.windows(2).flat_map(|p| (0..13).map(move |k| cell(between(p[0], p[1], k as f32 / 12.0)))).collect();
            let (x, y) = cell(at);
            let words: Vec<(usize, usize)> = (0..name).map(|k| (x + 2 + k, y)).collect();
            if words.iter().any(|c| c.0 + 1 >= cw || line.contains(c)) {
                continue;
            }
            let mine = || line.iter().chain(&words).copied().chain([(x, y)]);
            // (at first only where a row above and below and two columns beside it are free too)
            let (dx, dy) = if go < 600 { (2, 1) } else { (1, 0) };
            let free = |c: (usize, usize)| (c.1.saturating_sub(dy)..=(c.1 + dy).min(ch - 1)).all(|y| (c.0.saturating_sub(dx)..=(c.0 + dx).min(cw - 1)).all(|x| !busy[y * cw + x]));
            if !mine().all(free) {
                continue;
            }
            mine().for_each(|(x, y)| busy[y * cw + x] = true);
            out.push(Figure { artist, at, songs: songs.iter().copied().zip(chain[1..].iter().copied()).collect() });
            break;
        }
    }
    out
}

/// The one constellation of a small Pane: `artist`'s, drawn to fill it.
fn one(s: &Stats, artist: usize, w: u16, h: u16) -> Vec<Figure> {
    let (dw, dh) = (w as f32 * 2.0, h as f32 * 4.0);
    let at = |x: f32, y: f32| ((x * dw).clamp(0.0, dw - 1.0), (y * dh).clamp(0.0, dh - 1.0));
    let shape = [(0.30, 0.20), (0.14, 0.55), (0.38, 0.80), (0.70, 0.70), (0.88, 0.90)];
    let songs = songs_of(s, &s.top_artists[artist].name);
    vec![Figure { artist, at: at(0.60, 0.33), songs: songs.into_iter().zip(shape.map(|(x, y)| at(x, y))).collect() }]
}

fn between(a: (f32, f32), b: (f32, f32), f: f32) -> (f32, f32) {
    (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
}

/// Braille dots, each cell in the colour of its brightest dot's.
struct Layer {
    w: usize,
    cells: Vec<(u8, u8, Rgb)>,
}

impl Layer {
    fn dot(&mut self, p: (f32, f32), rank: u8, c: Rgb) {
        let (x, y) = (p.0 as usize, p.1 as usize);
        if p.0 >= 0.0 && p.1 >= 0.0 && x < self.w * 2 && let Some(cell) = self.cells.get_mut(y / 4 * self.w + x / 2) {
            cell.1 |= dots::bit(x % 2, y);
            if rank >= cell.0 {
                (cell.0, cell.2) = (rank, c);
            }
        }
    }
}

impl App {
    fn star_stats(&self) -> Option<&Stats> {
        self.stats.get(&self.starchart.period)
    }

    /// What plays, where it is in the chart: the artist's place, and the song's.
    fn star_playing(&self) -> (Option<usize>, Option<usize>) {
        let (Some(s), Some(i)) = (self.star_stats(), self.playback.item.as_ref()) else { return (None, None) };
        let Some(by) = i.artists.first() else { return (None, None) };
        // (the log counts by name: one song has more than one link)
        (s.top_artists.iter().position(|a| a.name == *by), s.top_tracks.iter().position(|t| t.track_uri == i.uri || t.name == i.name && t.subtitle == *by))
    }

    /// The highlighted star: the one picked, else the song or the artist playing, else the first.
    pub(crate) fn star_at(&self) -> usize {
        let items = self.starchart.sky.items();
        let (artist, song) = self.star_playing();
        let find = |s: Option<Star>| s.and_then(|s| items.iter().position(|i| *i == s));
        self.starchart.sel.or_else(|| find(song.map(Star::Song))).or_else(|| find(artist.map(Star::Artist))).unwrap_or(0).min(items.len().saturating_sub(1))
    }

    pub(crate) fn star_move(&mut self, by: i32) {
        let n = self.starchart.sky.items().len();
        self.starchart.sel = Some(crate::scroll::moved(self.star_at(), by, n));
    }

    /// Another period, `by` places on (it stops at the ends).
    pub(crate) fn star_period(&mut self, by: i32) {
        let all = StatsPeriod::ALL;
        let at = all.iter().position(|p| *p == self.starchart.period).unwrap_or(0);
        let to = all[crate::scroll::moved(at, by, all.len())];
        if to != self.starchart.period {
            (self.starchart.period, self.starchart.sel) = (to, None);
            if !self.stats.contains_key(&to) {
                self.send(Command::GetStats { period: to });
            }
        }
    }

    /// Enter or a double click: an artist opens, a song plays.
    pub(crate) fn star_open(&mut self, i: usize) {
        let (Some(star), Some(s)) = (self.starchart.sky.items().get(i).copied(), self.star_stats()) else { return };
        match star {
            Star::Artist(a) => match s.top_artists.get(a).cloned() {
                Some(singularity_proto::StatsRow { uri: Some(uri), name, .. }) => self.open(&uri, &name, "", "artist"),
                Some(_) => self.say("Finding its link (it was logged before links were kept); try again in a moment"),
                None => {}
            },
            Star::Song(t) => {
                if let Some(uri) = s.top_tracks.get(t).map(|t| t.track_uri.clone()).filter(|u| !u.is_empty()) {
                    self.send(Command::Play { uri: Some(uri) });
                }
            }
        }
    }

    pub(crate) fn star_key(&mut self, k: KeyEvent) -> bool {
        match k.code {
            KeyCode::Left => self.star_period(-1),
            KeyCode::Right => self.star_period(1),
            _ if self.starchart.sky.figures.is_empty() => return false,
            KeyCode::Up => self.star_move(-1),
            KeyCode::Down => self.star_move(1),
            KeyCode::Enter => self.star_open(self.star_at()),
            _ => return false,
        }
        true
    }
}

pub fn draw(buf: &mut Buffer, pane: Rect, app: &mut App, th: &Theme) {
    let playing = matches!(app.playback.status, PlayStatus::Playing | PlayStatus::Buffering);
    if let Some(dt) = app.starchart.steps.next(Instant::now()).filter(|_| playing) {
        app.starchart.t = (app.starchart.t + dt.min(0.25)) % 3600.0;
    }
    draw_at(buf, pane, app, th, playing);
}

/// [`draw`], where the light is now.
fn draw_at(buf: &mut Buffer, pane: Rect, app: &mut App, th: &Theme, playing: bool) {
    let r = house::inset(pane);
    if r.width < 6 || r.height < 2 {
        return;
    }
    let sky = Rect { height: r.height - 1, ..r };
    let foot = Rect { y: r.bottom() - 1, height: 1, ..r };
    let big = r.width >= WHOLE.0 && r.height >= WHOLE.1;
    let mut layer = Layer { w: sky.width as usize, cells: vec![(0, 0, th.dim); sky.width as usize * sky.height as usize] };
    faint(&mut layer, sky, app.starchart.t, th);

    let (on_artist, on_song) = app.star_playing();
    let Some(s) = app.star_stats().cloned().filter(|s| !s.top_artists.is_empty()) else {
        app.starchart.sky = Sky::default();
        layer.put(buf, sky);
        let here = app.stats.contains_key(&app.starchart.period);
        let why = if here { "the sky fills as you listen" } else if matches!(app.link, Link::Connected { .. }) { "loading…" } else { "" };
        house::empty(buf, pane, why, th);
        if big {
            period(buf, foot, app, th);
        }
        return;
    };
    let alone = on_artist.unwrap_or(0);
    let of = {
        let mut h = DefaultHasher::new();
        (r.width, r.height, app.starchart.period, if big { usize::MAX } else { alone }).hash(&mut h);
        s.top_artists.iter().take(MOST).for_each(|a| a.name.hash(&mut h));
        s.top_tracks.iter().for_each(|t| (&t.name, &t.subtitle, t.plays).hash(&mut h));
        h.finish()
    };
    if app.starchart.sky.of != of {
        let figures = if big { whole(&s, sky.width, sky.height) } else { one(&s, alone, sky.width, sky.height) };
        // (the highlight stays on the same star if it is still there)
        let was = app.starchart.sel.and_then(|i| app.starchart.sky.items().get(i).copied());
        app.starchart.sky = Sky { of, figures };
        app.starchart.sel = was.and_then(|w| app.starchart.sky.items().iter().position(|i| *i == w));
    }
    let at = app.star_at();
    let focused = app.is_focused(Widget::StarChart);
    let t = app.starchart.t;
    let figures = std::mem::take(&mut app.starchart.sky.figures);
    let most = s.top_artists[0].minutes.max(1) as f32;

    for f in &figures {
        let on = on_artist == Some(f.artist);
        let line = th.ramp_at(0.0).lerp(th.ramp_at(0.33), if on { 0.55 } else { 0.25 });
        // the light goes as far as the song that plays
        let to = f.songs.iter().position(|(i, _)| on_song == Some(*i)).map_or(0, |k| k + 1);
        let chain: Vec<(f32, f32)> = std::iter::once(f.at).chain(f.songs.iter().map(|(_, p)| *p)).collect();
        for (k, p) in chain.windows(2).enumerate() {
            let n = (p[1].0 - p[0].0).abs().max((p[1].1 - p[0].1).abs()) as usize + 1;
            for i in 0..=n {
                let along = k as f32 + i as f32 / n as f32;
                let lit = on && playing && k < to;
                let glow = (1.0 - (along - (t * 0.55 % (to as f32 + 1.2) - 0.3)).abs() / 0.35).max(0.0);
                let c = if lit { th.ramp_at(0.36).lerp(th.accent, glow) } else { line };
                layer.dot(between(p[0], p[1], i as f32 / n as f32), 1 + u8::from(lit), c);
            }
        }
        // the star you hear has rays; they breathe slowly while it plays
        if on && big {
            let breath = if playing { 0.6 + 0.3 * (t * TAU / 4.0).sin() } else { 0.55 };
            let (x, y) = ((f.at.0 as u32 / 2 * 2) as f32, (f.at.1 as u32 / 4 * 4 + 1) as f32);
            for (dx, dy, n) in [(1.0, 0.0, 3), (-1.0, 0.0, 6), (0.0, 1.0, 6), (0.0, -1.0, 6)] {
                for k in 3..3 + n {
                    let c = th.bg.lerp(th.accent, breath * (0.9 - 0.11 * (k - 3) as f32));
                    layer.dot((x + dx * k as f32 + if dx > 0.0 { 1.0 } else { 0.0 }, y + dy * k as f32), 1, c);
                }
            }
        }
    }
    layer.put(buf, sky);

    let cell = |p: (f32, f32)| (sky.x + p.0 as u16 / 2, sky.y + p.1 as u16 / 4);
    let mut i = 0;
    let mut named = vec![];
    for f in &figures {
        let (on, a) = (on_artist == Some(f.artist), &s.top_artists[f.artist]);
        let (x, y) = cell(f.at);
        let star = i;
        for (song, p) in &f.songs {
            i += 1;
            let (row, now, picked) = (&s.top_tracks[*song], on_song == Some(*song), focused && i == at);
            let (x, y) = cell(*p);
            let c = if now || picked { th.accent } else { th.ramp_at(0.33).lerp(th.ramp_at(0.66), (row.plays as f32 / 20.0).min(1.0)) };
            let glyph = if now { "◉" } else if row.plays >= 20 { "●" } else if row.plays >= 9 { "•" } else { "·" };
            let st = if picked { th.s(c).bg(th.selection.color()).add_modifier(Modifier::BOLD) } else { th.s(c) };
            text(buf, x, y, 1, glyph, st);
            app.hit(Rect::new(x.saturating_sub(1).max(sky.x), y, 3.min(sky.right() - x.saturating_sub(1).max(sky.x)), 1), Hit::Star(i));
            if big && (now || picked) {
                named.push((x, y, &row.name, now));
            }
        }
        let picked = focused && star == at;
        let c = if on || picked { th.accent } else { th.ramp_at(0.5).lerp(th.fg, a.minutes as f32 / most) };
        let bg = if picked { th.selection } else { th.bg };
        let st = th.s(c).bg(bg.color()).add_modifier(Modifier::BOLD);
        text(buf, x, y, 1, if a.minutes as f32 > most * 0.3 { "✦" } else { "✧" }, st);
        let mut wide = 1;
        if big {
            let w = (a.name.width().min(NAME) as u16).min(sky.right().saturating_sub(x + 2));
            let c = if picked { th.accent } else if on { th.fg } else { th.dim.lerp(th.fg, 0.45) };
            let st = th.s(c).bg(bg.color());
            text(buf, x + 1, y, 1, " ", st);
            text(buf, x + 2, y, w, &clip(&a.name, w), if on { st.add_modifier(Modifier::BOLD) } else { st });
            wide += 1 + w;
        }
        app.hit(Rect::new(x, y, wide, 1), Hit::Star(star));
        i += 1;
    }
    // the song playing and the one picked have their names where nothing else is in the way
    for (x, y, name, now) in named {
        let w = (name.width() as u16).min(NAME as u16);
        // (a far-off star gives way)
        let far = |x: u16| layer.cells[(y - sky.y) as usize * layer.w + (x - sky.x) as usize].0 == 0 && buf[(x, y)].symbol().chars().all(|c| c == ' ' || ('\u{2800}'..='\u{28ff}').contains(&c));
        let empty = |from: u16| from > sky.x && from + w <= sky.right() && (from..from + w).all(far);
        let place = [x + 2, x.saturating_sub(w + 1)].into_iter().find(|f| empty(*f));
        if let Some(from) = place {
            text(buf, if from > x { x + 1 } else { x - 1 }, y, 1, " ", th.base());
            text(buf, from, y, w, &clip(name, w), th.s(if now { th.accent } else { th.fg }));
        }
    }
    app.starchart.sky.figures = figures;

    // what is highlighted, or plays
    let room = if big { foot.width - period(buf, foot, app, th).min(foot.width) } else { foot.width };
    let accent = th.s(th.accent).add_modifier(Modifier::BOLD);
    let plays = |n: u32| format!("{n} play{}", if n == 1 { "" } else { "s" });
    let (name, rest) = match app.starchart.sky.items().get(at) {
        Some(Star::Song(k)) => {
            let t = &s.top_tracks[*k];
            (&t.name, format!("{} · {} · {}", t.subtitle, plays(t.plays), crate::stats::fmt_minutes(t.minutes.max(1))))
        }
        Some(Star::Artist(k)) => (&s.top_artists[*k].name, format!("{} · {}", plays(s.top_artists[*k].plays), crate::stats::fmt_minutes(s.top_artists[*k].minutes.max(1)))),
        None => return,
    };
    if big {
        let w = (name.width() as u16).min(room * 3 / 5);
        text(buf, foot.x, foot.y, w, &clip(name, w), accent);
        let left = room.saturating_sub(w + 2);
        text(buf, foot.x + w + 1, foot.y, left, &clip(&rest, left), th.s(th.dim));
    } else {
        let m = match app.starchart.sky.items()[at] {
            Star::Song(k) => s.top_tracks[k].minutes,
            Star::Artist(k) => s.top_artists[k].minutes,
        };
        let time = crate::stats::short_minutes(m.max(1));
        let w = room.saturating_sub(time.len() as u16 + 1);
        text(buf, foot.x, foot.y, w, &clip(name, w), accent);
        house::right(buf, foot.right(), foot.y, &time, th.s(th.dim));
    }
}

/// `◂ month ▸` at the end of `r`; the columns it takes.
fn period(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) -> u16 {
    let (p, all) = (app.starchart.period, StatsPeriod::ALL);
    let name = p.short().to_lowercase();
    let w = name.width() as u16 + 4;
    if w > r.width {
        return 0;
    }
    let x = r.right() - w;
    text(buf, x + 2, r.y, w - 4, &name, th.s(th.dim));
    for (at, sign, by, ends) in [(x, "◂", -1, p == all[0]), (r.right() - 1, "▸", 1, p == all[all.len() - 1])] {
        // (an arrow with nowhere to go isn't there)
        if !ends {
            text(buf, at, r.y, 1, sign, th.s(th.dim));
            app.hit(Rect::new(if by < 0 { at } else { at - 1 }, r.y, 2, 1), Hit::StarPeriod(by));
        }
    }
    w + 1
}

/// The rest of the sky: far-off, unnamed stars, a dot each, always the same ones. They twinkle slowly while music plays.
fn faint(layer: &mut Layer, r: Rect, t: f32, th: &Theme) {
    let mut dice = Dice(5);
    for i in 0..(r.width as usize * r.height as usize / 18).clamp(6, 160) {
        let p = (dice.roll() * r.width as f32 * 2.0, dice.roll() * r.height as f32 * 4.0);
        // (in few steps: a cell changes now and then, not every frame)
        let shine = ((0.5 + 0.5 * (t * TAU / 6.0 + i as f32 * 2.4).sin()) * 5.0).round() / 5.0;
        layer.dot(p, 0, th.bg.lerp(th.dim, 0.35 + 0.4 * shine));
    }
}

impl Layer {
    fn put(&self, buf: &mut Buffer, r: Rect) {
        for (i, (_, bits, c)) in self.cells.iter().enumerate().filter(|(_, c)| c.1 != 0) {
            dots::braille(buf, r, i % self.w, i / self.w, *bits, *c);
        }
    }
}

/// A made-up month: `artists` artists, the first ones with five songs each.
#[cfg(test)]
pub fn fill_for_tests(a: &mut App) {
    use singularity_proto::{Item, StatsRow};
    let row = |name: String, subtitle: String, uri: String, plays: u32| StatsRow { name, subtitle, uri: Some(uri.clone()), track_uri: uri, minutes: plays * 4, plays, all_time_plays: plays };
    let top_artists = (0..30).map(|i| row(format!("Artist {i}"), String::new(), format!("spotify:artist:{i}"), 90 - 2 * i)).collect();
    let top_tracks = (0..50).map(|i| row(format!("Song {i}"), format!("Artist {}", i / 5), format!("spotify:track:{i}"), 40 - i / 2)).collect();
    a.stats.insert(StatsPeriod::Month, Stats { period: StatsPeriod::Month, top_artists, top_tracks, ..Default::default() });
    a.playback.status = PlayStatus::Playing;
    a.playback.item = Some(Item { uri: "spotify:track:2".into(), name: "Song 2".into(), artists: vec!["Artist 0".into()], duration_ms: 200_000, ..Default::default() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Axis, Node, Size};

    fn client() -> (App, tokio::sync::mpsc::Receiver<Command>) {
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        let mut a = App::new(Some(tx));
        a.link = Link::Connected { version: "test".into() };
        a.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::pane(Widget::StarChart)).into();
        a.focus_on(Widget::StarChart);
        (a, rx)
    }

    fn drawn(a: &mut App, w: u16, h: u16) -> Buffer {
        let r = Rect::new(0, 0, w, h);
        let mut buf = Buffer::empty(r);
        let th = a.theme.clone();
        a.hits.clear();
        let playing = a.playback.status == PlayStatus::Playing;
        draw_at(&mut buf, r, a, &th, playing);
        for (hr, hit) in &a.hits {
            assert!(hr.right() <= w && hr.bottom() <= h, "{w}x{h}: {hit:?} at {hr:?}");
        }
        buf
    }

    fn words(b: &Buffer) -> String {
        let w = b.area.width as usize;
        b.content.chunks(w).map(|r| r.iter().map(|c| c.symbol()).collect::<String>() + "\n").collect()
    }

    #[test]
    fn the_same_artists_make_the_same_sky_and_none_touch() {
        let (mut a, _rx) = client();
        fill_for_tests(&mut a);
        let first = drawn(&mut a, 90, 34);
        let s = words(&first);
        assert!(s.contains("✦ Artist 0") && s.contains("◉ Song 2") && s.contains("Song 2 Artist 0 · 39 plays · 2 h 36 min"), "{s}");
        assert!(a.starchart.sky.figures.len() >= 8, "{}\n{s}", a.starchart.sky.figures.len());
        // every star's name is whole: nothing was drawn over it
        for f in &a.starchart.sky.figures {
            assert!(s.contains(&format!("Artist {}", f.artist)), "{s}");
        }
        let (mut b, _rx) = client();
        fill_for_tests(&mut b);
        assert_eq!(first, drawn(&mut b, 90, 34));
    }

    #[test]
    fn the_light_runs_while_it_plays_and_paused_nothing_moves() {
        let (mut a, _rx) = client();
        fill_for_tests(&mut a);
        for (w, h) in [(90, 34), (46, 16), (22, 6)] {
            a.playback.status = PlayStatus::Playing;
            a.starchart.t = 1.0;
            let one = drawn(&mut a, w, h);
            a.starchart.t = 1.6;
            assert_ne!(one, drawn(&mut a, w, h), "{w}x{h}");
            a.playback.status = PlayStatus::Paused;
            let still = drawn(&mut a, w, h);
            let (r, th) = (Rect::new(0, 0, w, h), a.theme.clone());
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_millis(40));
                let mut buf = Buffer::empty(r);
                draw(&mut buf, r, &mut a, &th);
                assert_eq!(still, buf, "{w}x{h}: paused");
            }
        }
    }

    #[test]
    fn keys_walk_the_stars_play_a_song_open_an_artist_and_change_the_period() {
        let (mut a, mut rx) = client();
        fill_for_tests(&mut a);
        drawn(&mut a, 90, 34);
        let key = |c| KeyEvent::new(c, ratatui::crossterm::event::KeyModifiers::NONE);
        let sent = |rx: &mut tokio::sync::mpsc::Receiver<Command>| std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        sent(&mut rx);
        // from the song that plays: the next one down the line
        a.key(key(KeyCode::Down));
        assert!(words(&drawn(&mut a, 90, 34)).contains("Song 3 Artist 0 ·"));
        a.key(key(KeyCode::Enter));
        assert_eq!(sent(&mut rx), [Command::Play { uri: Some("spotify:track:3".into()) }]);
        (0..9).for_each(|_| a.key(key(KeyCode::Up)));
        assert_eq!(a.star_at(), 0);
        a.key(key(KeyCode::Enter));
        assert!(sent(&mut rx).contains(&Command::GetArtist { uri: "spotify:artist:0".into() }));
        a.focus_on(Widget::StarChart);
        a.key(key(KeyCode::Right));
        assert_eq!(a.starchart.period, StatsPeriod::Year);
        assert!(sent(&mut rx).contains(&Command::GetStats { period: StatsPeriod::Year }));
        assert!(words(&drawn(&mut a, 90, 34)).contains("loading…"));
        a.stats.insert(StatsPeriod::Year, Stats { period: StatsPeriod::Year, ..Default::default() });
        let s = words(&drawn(&mut a, 90, 34));
        assert!(s.contains("the sky fills as you listen") && s.contains("◂ year ▸"), "{s}");
        // (and back, past the first)
        (0..5).for_each(|_| a.key(key(KeyCode::Left)));
        assert_eq!(a.starchart.period, StatsPeriod::Week);
    }

    #[test]
    fn every_size_shows_it_and_odd_listening_doesnt_break_it() {
        for (w, h) in [(14, 2), (16, 4), (22, 6), (22, 28), (46, 16), (48, 13), (110, 4), (90, 34), (200, 60)] {
            let (mut a, _rx) = client();
            fill_for_tests(&mut a);
            drawn(&mut a, w, h);
            // a song of someone not in the chart, artists without songs, long and wide names
            let m = a.stats.get_mut(&StatsPeriod::Month).unwrap();
            m.top_tracks.truncate(3);
            m.top_artists[0].name = "夜の音楽と長い名前のオーケストラ".into();
            m.top_artists[1].name = "An Artist With A Name That Never Seems To End".into();
            a.playback.item = None;
            let s = words(&drawn(&mut a, w, h));
            assert!(s.contains('✦') || h < 3, "{w}x{h}\n{s}");
            a.stats.get_mut(&StatsPeriod::Month).unwrap().top_artists.truncate(1);
            drawn(&mut a, w, h);
        }
    }
}
