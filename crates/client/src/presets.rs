//! Presets (D105): nine numbered places for the music you always go back to, like a car radio's buttons. With the Pane
//! focused, 1–9 plays what's stored there; `a`, then a number, stores what's playing (an empty number stores at once).
//! Kept in a small file of this computer's own. Nothing moves: it redraws on a key press.

use crate::app::{App, Hit};
use crate::house::{self, clip};
use crate::pane::Widget;
use crate::theme::Theme;
use crate::ui::{blank, text};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use serde::{Deserialize, Serialize};
use singularity_proto::{Command, PlayStatus};

pub const PLACES: usize = 9;

/// What a number plays.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub uri: String,
    pub name: String,
    /// who made it (an album), or what it is: `playlist`, `artist`…
    #[serde(default)]
    pub what: String,
    #[serde(default)]
    pub cover: Option<String>,
}

#[derive(Default)]
pub struct State {
    pub places: [Option<Preset>; PLACES],
    /// the highlighted place, and whether the next number stores what's playing
    pub sel: usize,
    pub storing: bool,
}

impl State {
    /// The places kept on this computer.
    pub fn load() -> State {
        let kept: Vec<Option<Preset>> = std::fs::read_to_string(file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let mut state = State::default();
        for (place, p) in state.places.iter_mut().zip(kept) {
            *place = p;
        }
        state
    }
}

fn file() -> std::path::PathBuf {
    // demo mode keeps its own (D90), as Search does
    let name = if crate::demo::on() { "presets-demo.json" } else { "presets.json" };
    singularity_config::app_folders::AppFolders::this().state.join(name)
}

impl App {
    pub(crate) fn presets_key(&mut self, k: KeyEvent) -> bool {
        let storing = std::mem::take(&mut self.presets.storing);
        match k.code {
            KeyCode::Char(c @ '1'..='9') => {
                let i = c as usize - '1' as usize;
                if storing { self.preset_store(i) } else { self.preset_press(i) }
            }
            KeyCode::Char('a') => self.presets.storing = !storing,
            KeyCode::Up => self.presets.sel = self.presets.sel.saturating_sub(1),
            KeyCode::Down => self.presets.sel = (self.presets.sel + 1).min(PLACES - 1),
            KeyCode::Enter if storing => self.preset_store(self.presets.sel),
            KeyCode::Enter => self.preset_press(self.presets.sel),
            KeyCode::Esc => return storing,
            _ => return false,
        }
        true
    }

    /// Number `i` pressed: it plays, or stores what's playing where there is nothing yet.
    pub(crate) fn preset_press(&mut self, i: usize) {
        self.presets.sel = i;
        match &self.presets.places[i] {
            None => self.preset_store(i),
            Some(p) if p.uri == crate::tracks::LIKED => {
                let c = Command::PlayFrom { context_uri: p.uri.clone(), index: 0, track_uri: None };
                self.send(c);
            }
            Some(p) => {
                let c = Command::Play { uri: Some(p.uri.clone()) };
                self.send(c);
            }
        }
    }

    /// Store what's playing under number `i`.
    pub(crate) fn preset_store(&mut self, i: usize) {
        self.presets.sel = i;
        let Some(p) = self.preset_of_playing() else {
            return self.say("Nothing to store: play an album, a playlist or an artist first");
        };
        self.say(format!("{} is on {} now", p.name, i + 1));
        self.presets.places[i] = Some(p);
        if !cfg!(test) && let Err(e) = crate::search::write_private(&file(), &serde_json::to_string(&self.presets.places).unwrap_or_default()) {
            self.say(format!("Couldn't keep the presets: {e}"));
        }
    }

    /// The list that plays, as a preset: the playlist, album, artist or show; a song on its own stands for its album.
    fn preset_of_playing(&self) -> Option<Preset> {
        let p = &self.playback;
        let item = p.item.as_ref()?;
        let album = || Some(Preset { uri: item.album_uri.clone()?, name: item.album.clone()?, what: item.artists.join(", "), cover: item.cover_url.clone() });
        let Some(uri) = p.context_uri.clone().filter(|u| !u.is_empty()) else { return album() };
        if uri == crate::tracks::LIKED || uri.ends_with(":collection") {
            return Some(Preset { uri: crate::tracks::LIKED.into(), name: "Liked Songs".into(), what: "your library".into(), cover: None });
        }
        if Some(&uri) == item.album_uri.as_ref() {
            return album();
        }
        let saved = self.library.as_ref().and_then(|l| l.items.iter().find(|i| i.uri == uri));
        let what = match uri.split(':').nth(1)? {
            "playlist" => "playlist",
            "artist" => "artist",
            "album" => "album",
            "show" if saved.is_some_and(|s| s.subtitle.starts_with("Audiobook")) => "audiobook",
            "show" => "podcast",
            // (a song, an episode or a station of Spotify's own: nothing to come back to)
            _ => return album(),
        };
        let name = p.context_name.clone().or_else(|| saved.map(|s| s.name.clone()))?;
        // its own cover where the library has it; an artist's or a show's song has the one they are known by
        let cover = saved.and_then(|s| s.image_url.clone()).or_else(|| item.cover_url.clone());
        Some(Preset { uri, name, what: what.into(), cover })
    }

    /// The place that plays now.
    fn preset_playing(&self) -> Option<usize> {
        let (context, album) = (self.playback.context_uri.as_deref(), self.playback.item.as_ref()?.album_uri.as_deref());
        let on = |uri: Option<&str>| self.presets.places.iter().position(|p| p.as_ref().is_some_and(|p| Some(p.uri.as_str()) == uri));
        if context.is_some_and(|c| c.ends_with(":collection")) { on(Some(crate::tracks::LIKED)) } else if context.is_some() { on(context) } else { on(album) }
    }
}

/// The columns beside the big cover (large) hold the nine as rows of this many lines, a blank one included.
const PITCH: u16 = 3;

pub fn draw(buf: &mut Buffer, pane: Rect, app: &mut App, th: &Theme) {
    let r = house::inset(pane);
    if r.width < 4 || r.height == 0 {
        return;
    }
    let playing = app.preset_playing();
    let live = app.playback.status == PlayStatus::Playing;
    // large: the one you're on, big, and all nine beside it
    if r.width >= 72 && r.height > PITCH * PLACES as u16 {
        return large(buf, r, playing, live, app, th);
    }
    let bold = Modifier::BOLD;
    let mut list = r;
    if pane.height >= house::AIR {
        let note = if app.presets.storing { "now a number" } else { "a, then a number: store" };
        house::heading(buf, r.x, r.y, r.width, if app.presets.storing { "Store what's playing" } else { "Press a number" }, note, th);
        list = Rect { y: r.y + 2, height: r.height - 2, ..r };
        // what's on, under the nine with a blank row between
        if let Some(p) = playing.and_then(|i| app.presets.places[i].as_ref()).filter(|_| list.height >= PLACES as u16 + 2) {
            let s = format!("{} is {}", p.name, if live { "playing" } else { "paused" });
            text(buf, r.x, r.bottom() - 1, r.width, &clip(&s, r.width), th.s(th.dim));
        }
    }
    let covers = list.width >= 24;
    let shown = (list.height as usize).min(PLACES);
    let top = crate::scroll::window(app.presets.sel, shown, PLACES);
    let first = app.presets.places.iter().all(Option::is_none);
    for (y, i) in (list.y..).zip(top..top + shown) {
        let p = app.presets.places[i].clone();
        let (row, bg) = lit(buf, Rect::new(r.x, y, r.width, 1), i, app, th);
        let on = playing == Some(i);
        text(buf, r.x, y, 1, &(i + 1).to_string(), th.s(if on { th.accent } else { th.fg }).bg(bg).add_modifier(bold));
        let x = r.x + if covers && !first { 6 } else { 3 };
        let w = r.right().saturating_sub(x);
        match &p {
            Some(p) => {
                if covers {
                    crate::home::cover(buf, Rect::new(r.x + 3, y, 2, 1), p.cover.as_deref().unwrap_or_default(), "♪", app, th);
                }
                let mut style = th.s(if on { th.accent } else { th.fg });
                if on {
                    style = style.add_modifier(bold);
                }
                house::Row { name: &p.name, style, second: &p.what, time: None, bg }.draw(buf, Rect::new(x, y, w, 1), 0, th);
            }
            None => {
                let why = if first && i == 0 { "press it to store what's playing" } else { "empty" };
                text(buf, x, y, w, &clip(why, w), th.s(th.dim).bg(bg));
            }
        }
        app.hit(row, Hit::Preset(i));
    }
}

/// The highlight behind place `i`, drawn over `r` and the margins beside it: the row to click, and what's behind it.
fn lit(buf: &mut Buffer, r: Rect, i: usize, app: &App, th: &Theme) -> (Rect, ratatui::style::Color) {
    let row = Rect { x: r.x - 1, width: r.width + 2, ..r };
    let on = app.is_focused(Widget::Presets) && i == app.presets.sel;
    let bg = if on { th.selection.color() } else { th.bg.color() };
    if on {
        for y in row.y..row.bottom() {
            blank(buf, row.x, y, row.width, th.base().bg(bg));
        }
    }
    (row, bg)
}

/// The place that plays (or the highlighted one) as a big cover with its name under it; the nine on the right, two
/// lines each.
fn large(buf: &mut Buffer, r: Rect, playing: Option<usize>, live: bool, app: &mut App, th: &Theme) {
    let bold = Modifier::BOLD;
    let nine = PITCH * PLACES as u16 - 1;
    // the picture takes what the rows don't need, up to half, and leaves room for its words
    let side = (r.width / 2 - 2).min((r.height - 7) * 2) / 2 * 2;
    let h = side / 2;
    let top = r.y;
    let at = if app.is_focused(Widget::Presets) { app.presets.sel } else { playing.unwrap_or(app.presets.sel) };
    let y = top + h + 1;
    let foot = Rect::new(r.x, y, side, 4.min(r.bottom().saturating_sub(y)));
    match app.presets.places[at].clone() {
        Some(p) => {
            crate::home::cover(buf, Rect::new(r.x, top, side, h), p.cover.as_deref().unwrap_or_default(), "♪", app, th);
            app.hit(Rect::new(r.x, top, side, h), Hit::Preset(at));
            let on = playing == Some(at);
            let c = if on { th.accent } else { th.fg };
            let under = y + house::lead_top(buf, Rect { height: foot.height.min(2), ..foot }, &p.name, c, app, th) + 1;
            let state = if !on { "" } else if live { " · playing" } else { " · paused" };
            if under < r.bottom() {
                text(buf, r.x, under, side, &clip(&format!("{}{state}", p.what), side), th.s(th.dim));
            }
        }
        None => {
            for (k, y) in (top..top + h).enumerate() {
                let (edge, last) = (k == 0 || k as u16 == h - 1, side - 1);
                let (a, b) = if k == 0 { ("╭", "╮") } else if edge { ("╰", "╯") } else { ("│", "│") };
                text(buf, r.x, y, 1, a, th.s(th.border));
                text(buf, r.x + last, y, 1, b, th.s(th.border));
                if edge {
                    house::rule(buf, r.x + 1, y, side - 2, th);
                }
            }
            house::empty(buf, Rect::new(r.x + 1, top + 1, side - 2, h - 2), &format!("Nothing on {} yet. Press it to store what's playing.", at + 1), th);
            app.hit(Rect::new(r.x, top, side, h), Hit::Preset(at));
        }
    }
    if app.presets.storing {
        text(buf, r.x, r.bottom() - 1, side, "now a number: it stores what's playing", th.s(th.accent));
    } else {
        house::hints(buf, Rect::new(r.x, r.bottom() - 1, side, 1), &[("1–9", "play"), ("a", "store")], th);
    }
    let x = r.x + side + 4;
    let w = r.right() - x;
    let list = r.y + (r.height - nine) / 2 * u16::from(r.height - nine < 4);
    for i in 0..PLACES {
        let p = app.presets.places[i].clone();
        let y = list + PITCH * i as u16;
        let (row, bg) = lit(buf, Rect::new(x, y, w, 2), i, app, th);
        let on = playing == Some(i);
        text(buf, x, y, 1, &(i + 1).to_string(), th.s(if on { th.accent } else { th.fg }).bg(bg).add_modifier(bold));
        let words = r.right() - (x + 8);
        match &p {
            Some(p) => {
                crate::home::cover(buf, Rect::new(x + 3, y, 4, 2), p.cover.as_deref().unwrap_or_default(), "♪", app, th);
                text(buf, x + 8, y, words, &clip(&p.name, words), th.s(if on { th.accent } else { th.fg }).bg(bg).add_modifier(bold));
                text(buf, x + 8, y + 1, words, &clip(&p.what, words), th.s(th.dim).bg(bg));
            }
            None => text(buf, x + 8, y, words, "empty", th.s(th.dim).bg(bg)),
        }
        app.hit(row, Hit::Preset(i));
    }
}

/// Nine made-up places, the eighth empty, the second playing.
#[cfg(test)]
pub(crate) fn fill_for_tests(app: &mut App) {
    for (i, place) in app.presets.places.iter_mut().enumerate() {
        *place = (i != 7).then(|| Preset { uri: format!("spotify:playlist:p{i}"), name: format!("Preset list {}", i + 1), what: "playlist".into(), cover: None });
    }
    app.playback.context_uri = Some("spotify:playlist:p1".into());
    app.playback.context_name = Some("Preset list 2".into());
    app.playback.status = PlayStatus::Playing;
    app.playback.item = Some(singularity_proto::Item { uri: "spotify:track:x".into(), name: "Low Tide".into(), album: Some("Salt Rooms".into()), album_uri: Some("spotify:album:salt".into()), artists: vec!["Velvet Harbour".into()], ..Default::default() });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Axis, Node, Size};

    fn client() -> (App, tokio::sync::mpsc::Receiver<Command>) {
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        let mut a = App::new(Some(tx));
        a.link = crate::app::Link::Connected { version: "test".into() };
        a.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::pane(Widget::Presets)).into();
        a.focus_on(Widget::Presets);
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

    fn press(a: &mut App, c: char) {
        a.key(KeyEvent::new(KeyCode::Char(c), ratatui::crossterm::event::KeyModifiers::NONE));
    }

    fn played(rx: &mut tokio::sync::mpsc::Receiver<Command>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|c| if let Command::Play { uri } = c { uri } else { None }).collect()
    }

    #[test]
    fn a_number_plays_what_it_holds_and_an_empty_one_stores_what_plays() {
        let (mut a, mut rx) = client();
        fill_for_tests(&mut a);
        press(&mut a, '3');
        assert_eq!(played(&mut rx), ["spotify:playlist:p2"]);
        // the empty one takes what's playing; `a` overwrites a full one
        press(&mut a, '8');
        assert!(played(&mut rx).is_empty());
        assert_eq!(a.presets.places[7].as_ref().unwrap().name, "Preset list 2");
        a.playback.context_uri = None;
        press(&mut a, 'a');
        assert!(a.presets.storing);
        press(&mut a, '1');
        assert!(played(&mut rx).is_empty() && !a.presets.storing);
        let p = a.presets.places[0].clone().unwrap();
        assert_eq!((p.uri.as_str(), p.name.as_str(), p.what.as_str()), ("spotify:album:salt", "Salt Rooms", "Velvet Harbour"), "a song on its own: its album");
        // nothing playing: nothing stored
        a.playback = Default::default();
        a.presets.places[4] = None;
        press(&mut a, '5');
        assert!(a.presets.places[4].is_none());
    }

    #[test]
    fn the_numbers_work_only_in_this_pane() {
        let (mut a, mut rx) = client();
        fill_for_tests(&mut a);
        a.focus_on(Widget::Home);
        press(&mut a, '3');
        assert!(played(&mut rx).is_empty());
    }

    #[test]
    fn every_size_shows_the_numbers_and_the_one_playing() {
        for (w, h) in [(14, 2), (22, 6), (22, 28), (46, 16), (90, 34), (160, 60)] {
            let (mut a, _rx) = client();
            let s = drawn(&mut a, w, h);
            assert!(s.contains("press it") || w >= 72 && s.contains("Press it to store"), "{w}x{h}\n{s}");
            fill_for_tests(&mut a);
            let s = drawn(&mut a, w, h);
            assert!(s.contains('1') && s.contains("Preset"), "{w}x{h}\n{s}");
            if h >= 16 && w >= 46 {
                assert!(s.contains("empty") && (s.contains("is playing") || s.contains("· playing") || w >= 72), "{w}x{h}\n{s}");
                a.focus_on(Widget::Home);
                a.playback.status = PlayStatus::Paused;
                assert!(drawn(&mut a, w, h).contains("paused"), "{w}x{h}");
            }
        }
    }
}
