//! The wheel over the Panes, by construction, as popups have it (`App::modal_scroll`): every Widget a Pane can show
//! is a [`Widget`], every page of the main Pane an `app::Page`, and `App::pane_wheel` / `App::page_wheel` match them
//! with no catch-all arm. A new Widget or page can't be added without saying what the wheel does over it, and the test
//! in `wheel/tests.rs` wheels every one of them at a size where it holds more than fits and checks that it moved.
//!
//! The wheel and the touchpad move a list's highlight a row a step, as ↑ and ↓ do (Q279; Shift: a page), and the view
//! follows it (`scroll::moved`, `scroll::window`); the pointer moving over a row of a focused list highlights it, a
//! click picks it. Text scrolls (`scroll::TextScroll`), a view that follows the song is held for a while
//! (`scroll::Follow`). Wheeling a Pane that scrolls focuses it, as a click does, so its highlight shows.

use crate::app::{App, Hit, Page};
use crate::scroll::moved;

pub(crate) use crate::pane::Widget;

impl App {
    /// The wheel over Pane `w` at (`x`, `y`): `rows` notches down (negative: up), `coarse` with Shift (a page). Every
    /// Widget decides here: no catch-all arm.
    pub(crate) fn pane_wheel(&mut self, w: Widget, x: u16, y: u16, rows: i32, coarse: bool) {
        // a Pane showing its needs line: nothing it hides moves (#36)
        if self.layout.pane_of(w).is_some_and(|p| self.pane_is_short(p)) {
            return;
        }
        match w {
            Widget::Home => {
                self.focus_on(Widget::Home);
                self.page_wheel(x, y, rows, coarse);
            }
            Widget::Library => {
                self.focus_on(Widget::Library);
                let n = crate::sidebar::len(self);
                let step = if coarse { self.sidebar.visible.max(1) as i64 } else { 1 };
                self.sidebar.move_sel(rows as i64 * step, n);
            }
            Widget::Queue => {
                self.focus_on(Widget::Queue);
                let n = self.playback.queue.len();
                let step = if coarse { self.queue_view.visible.max(1) as i64 } else { 1 };
                self.queue_view.move_sel(rows as i64 * step, n);
            }
            Widget::PatchBay => {
                self.focus_on(Widget::PatchBay);
                self.patchbay.sel = moved(self.patchbay.sel, rows * if coarse { 5 } else { 1 }, self.devices.len());
            }
            Widget::Nearby => {
                self.focus_on(Widget::Nearby);
                self.nearby_move(rows * if coarse { 5 } else { 1 });
            }
            Widget::StarChart => {
                self.focus_on(Widget::StarChart);
                self.star_move(rows * if coarse { 5 } else { 1 });
            }
            Widget::Crate => {
                self.focus_on(Widget::Crate);
                self.crate_flip(rows * if coarse { 5 } else { 1 });
            }
            Widget::Presets => {
                self.focus_on(Widget::Presets);
                self.presets.sel = moved(self.presets.sel, rows, crate::presets::PLACES);
            }
            // the record's songs; the cover has nothing to scroll
            Widget::NowPlaying => {
                if crate::record::on(self) {
                    self.focus_on(Widget::NowPlaying);
                    self.record_move(rows * if coarse { 5 } else { 1 });
                }
            }
            // three rows a notch; synced lyrics are held where the wheel puts them for a while, then follow the song
            // again; unsynced ones stay where the reader took them
            Widget::Lyrics => {
                if self.lyrics.wheel_lyrics(rows * if coarse { 10 } else { 3 }) {
                    self.focus_on(Widget::Lyrics);
                }
            }
            // the line being sung is the whole point when the lyrics are synced (the whole song is the lyrics
            // Widget's); unsynced, it shows the whole text, which the wheel scrolls for a while
            Widget::Karaoke => {
                if self.lyrics.wheel_karaoke(rows * if coarse { 10 } else { 3 }) {
                    self.focus_on(Widget::Karaoke);
                }
            }
            Widget::TopWeek => {
                self.focus_on(Widget::TopWeek);
                self.top_week_scroll.by(rows * if coarse { 5 } else { 1 });
            }
            // they scale to their Pane (size tiers) rather than cut anything off, or are Visuals: nothing to scroll
            Widget::Stream | Widget::Top | Widget::Listening | Widget::Today | Widget::Marquee | Widget::Glow => {}
            Widget::Fft | Widget::Loudness | Widget::Levels | Widget::Scope | Widget::Rain | Widget::Starfield | Widget::Contour | Widget::Sand | Widget::Well | Widget::Hole => {}
            // another build's Widget: nothing is drawn in it
            Widget::Unknown(_) => {}
        }
    }

    /// The wheel over the main Pane, by the page it shows. Every page decides here: no catch-all arm.
    fn page_wheel(&mut self, x: u16, y: u16, rows: i32, coarse: bool) {
        // a song row (or its name links) under the pointer, on the pages with songs above Shelves
        let on_song = self.hits.iter().any(|(r, h)| matches!(h, Hit::TopTrack(_) | Hit::SearchTrack(_)) && r.y == y && x >= r.x && x < r.right());
        match &mut self.page {
            // Shelves scroll by lines (Shift over a Shelf: sideways, a Card at a time)
            Page::Home => self.shelves_wheel(x, y, rows, coarse),
            // track lists, Show and Book pages: the highlight, and the list follows it
            Page::List { uri, .. } => {
                let len = self.open.order(uri).len();
                if let Some(v) = self.open.view_mut(uri) {
                    let step = if coarse { v.visible.max(1) as i32 } else { 1 };
                    v.sel = moved(v.sel, rows * step, len);
                    v.reveal();
                }
            }
            // popular tracks on top, Shelves below: over a track (or with no Shelves) the highlight, else the Shelves
            Page::Artist(a) => {
                let n = a.page.as_ref().map_or(0, |p| p.top_tracks.len());
                let step = rows * if coarse { 5 } else { 1 };
                if n > 0 && (on_song || a.feed.shelves.is_empty()) && (a.feed.shelves.is_empty() || !a.top_stop(step)) {
                    a.top_sel = moved(a.top_sel, step, n);
                    a.top_lit = true;
                } else {
                    // (over the tracks with the highlight on the last one, or on the first going up, the Shelves below
                    // move, as under Search's songs: #181)
                    self.shelves_wheel(x, y, rows, coarse);
                }
            }
            // no query yet: the recent searches; then songs (or episodes) and Shelves, as on an artist page
            Page::Search => {
                let s = &mut self.search;
                let recent = s.recent().len();
                let step = rows * if coarse { 5 } else { 1 };
                if s.query().trim().is_empty() {
                    s.recent_sel = moved(s.recent_sel, step, recent);
                    return;
                }
                let n = s.songs();
                // a short Pane shows the songs or the Shelves: the wheel goes on from the last song into the Shelves,
                // and back up from their top row to the last song, as ↓ and ↑ do
                let shelves = !s.feed.shelves.is_empty();
                if s.short && shelves && step > 0 && on_song && s.track_sel.is_some_and(|i| i + 1 >= n) {
                    s.track_sel = None;
                    s.shelves.enter_from_above();
                } else if s.short && n > 0 && step < 0 && s.shelves.on_top_row() {
                    s.shelves.sel = None;
                    s.track_sel = Some(n - 1);
                } else if s.short && n > 0 && step < 0 && s.shelves.sel.is_some() && s.shelves.offset == 0 {
                    // the Shelves at their top, the highlight lower down: it climbs a row a step to the top row
                    s.shelves.move_sel(0, -1);
                } else if n > 0 && (on_song || s.feed.shelves.is_empty()) && (s.short || !shelves || !s.songs_stop(step)) {
                    s.track_sel = Some(s.track_sel.map_or(0, |i| moved(i, step, n)));
                    s.shelves.sel = None;
                } else {
                    // (over the songs with the highlight on the last one, or on the first going up, the Shelves below
                    // move: #176)
                    self.shelves_wheel(x, y, rows, coarse);
                }
            }
            Page::Stats(v) => {
                let n = self.stats.get(&v.period).map_or(0, |s| crate::stats::entries(s).len());
                let step = if coarse { v.visible.max(1) as i32 } else { 1 };
                v.sel = moved(v.sel, rows * step, n);
            }
            Page::Settings(_) => self.settings_wheel(rows as i64, coarse),
        }
    }

    /// The Shelves of the page on show (Home, an artist's, the search results'): by lines, or with Shift over a Shelf
    /// sideways. A highlighted Card the view leaves behind goes to the nearest one on show (D93); on an artist's page
    /// the Shelves then hold the keys again.
    fn shelves_wheel(&mut self, x: u16, y: u16, rows: i32, coarse: bool) {
        let at = self.home_row_at(x, y);
        let v = self.feed_view();
        match at {
            Some(row) if coarse => v.scroll_shelf(row, rows),
            _ => v.scroll_lines(rows * 2),
        }
        v.keep_in_view();
        if let Some(a) = self.page.artist_mut() {
            a.top_lit = false;
        }
    }
}

#[cfg(test)]
mod tests;
