//! Editing your own playlists (batch 3, #51–#56). Create and delete (#51): a new playlist is named in the naming
//! popup and opened once Spotify answers; a delete asks twice, leaves the sidebar at once and comes back with the
//! Daemon's fresh library if Spotify refused. Edit details (#52): a name and a description, shown everywhere at once
//! and put back if Spotify refuses. Add to playlist (#53): a picker over your own playlists, filtered as you type,
//! "New playlist" on top; a playlist that has the song already asks first. Remove (#54): one row, by its uid, gone at
//! once and put back where it was if Spotify refuses. Reorder (#55): drag a row (or Alt+↑↓) in the playlist's own
//! order; the preview follows the pointer, the drop sends one move anchored to a neighbour's uid.

use crate::app::{App, Hit, MenuAct, Naming, Page, PageName, Target};
use crate::gesture::{Gesture, Held, RowPress};
use crate::theme::Theme;
use crate::ui::{text, blank};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_proto::{AddOutcome, Command, LibraryItem};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A second "Delete playlist" within this long deletes it.
const CONFIRM: Duration = Duration::from_secs(10);
/// Spotify's limits (the web player's form).
const NAME_MAX: usize = 100;
const DESCRIPTION_MAX: usize = 300;
/// Lines of description the form shows (the end of a long one stays in view).
const DESCRIPTION_LINES: usize = 3;

/// The "Add to playlist" picker: what's being added, and the filter typed so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Adding {
    pub uris: Vec<String>,
    /// the song's name (the picker's title)
    pub label: String,
    pub filter: String,
    pub sel: usize,
}

/// A playlist row being dragged: from and to, as view positions (the view is in the playlist's own order).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowDrag {
    pub from: usize,
    pub to: usize,
}

/// The "Edit details" form.
#[derive(Clone, Debug, PartialEq)]
pub struct Details {
    pub uri: String,
    pub name: String,
    pub description: String,
    /// typing into the description (else the name)
    pub on_description: bool,
    /// the description has arrived (until then saving could clear it by mistake)
    pub known: bool,
    /// lines back from the description's end (the wheel; typing comes back to the end)
    pub scroll: crate::scroll::TextScroll,
}

#[derive(Default)]
pub struct Playlists {
    /// the name of the playlist we asked for, opened when it arrives
    creating: Option<String>,
    /// "Delete playlist" was chosen once for this URI
    confirm: Option<(String, Instant)>,
    /// details shown before Spotify answered: what to put back if it refuses
    was: HashMap<String, (String, String)>,
    /// songs for the playlist being named in the naming popup ("New playlist" in the picker)
    with: Vec<String>,
    /// playlists (by name) this Client asked to add to: their answers toast here
    asked: Vec<String>,
    /// Spotify said this playlist has these already: picking it again within 10 s adds them anyway
    dup: Option<(String, Vec<String>, Instant)>,
    /// rows taken out before Spotify answered, by (playlist, uid): where they were
    removing: HashMap<(String, String), (usize, singularity_proto::TrackRow)>,
    /// rows moved before Spotify answered, by (playlist, uid): where they were, and how many moves are unanswered
    moving: HashMap<(String, String), (usize, usize)>,
}

impl App {
    /// Change the library (a refresh, a playlist made, renamed or deleted): the sidebar's highlight and the "Add to
    /// playlist" picker's stay on what they were on, wherever that is now; if it's gone, on the row that took its
    /// place, as an open Track list's does.
    pub(crate) fn change_library(&mut self, change: impl FnOnce(&mut Option<singularity_proto::Library>)) {
        let side = self.sidebar.sel.checked_sub(crate::sidebar::FIXED).and_then(|i| self.library.as_ref()?.items.get(i)).cloned();
        let pick = self.adding().map(|a| a.sel).and_then(|i| self.adding_rows().into_iter().nth(i)).and_then(|(uri, _)| uri);
        change(&mut self.library);
        let now = side.and_then(|was| self.library.as_ref()?.items.iter().position(|i| i.uri == was.uri && (!was.uri.is_empty() || i.name == was.name)));
        self.sidebar.sel = now.map_or(self.sidebar.sel, |i| i + crate::sidebar::FIXED).min(crate::sidebar::len(self).saturating_sub(1));
        let rows = self.adding_rows();
        if let Some(a) = self.adding_mut() {
            let now = pick.and_then(|was| rows.iter().position(|(uri, _)| uri.as_ref() == Some(&was)));
            a.sel = now.unwrap_or(a.sel).min(rows.len().saturating_sub(1));
        }
    }

    /// The library entry for `uri`, if it's a playlist of yours.
    pub fn own_playlist(&self, uri: &str) -> Option<&LibraryItem> {
        self.library.as_ref()?.items.iter().find(|i| i.uri == uri && i.own)
    }

    /// Menu entries for a playlist: Edit details and Delete on your own.
    pub fn playlist_entries(&self, uri: &str) -> Vec<(String, MenuAct)> {
        match self.own_playlist(uri) {
            Some(_) => vec![
                ("Edit details…".into(), MenuAct::EditPlaylist),
                ("Change cover…".into(), MenuAct::ChangeCover),
                ("Remove cover".into(), MenuAct::RemoveCover),
                ("Delete playlist…".into(), MenuAct::DeletePlaylist),
            ],
            None => vec![],
        }
    }

    pub fn ask_new_playlist(&mut self) {
        self.playlists.with.clear();
        self.open_popup(crate::app::Popup::Naming(Naming::playlist()));
    }

    /// Enter in the naming popup for a new playlist. False if it couldn't be sent: the popup stays, with the name.
    pub fn create_playlist(&mut self, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            self.say("A playlist needs a name");
            return true;
        }
        if !self.send_ok(Command::CreatePlaylist { name: name.into(), uris: self.playlists.with.clone() }) {
            return false;
        }
        let uris = std::mem::take(&mut self.playlists.with);
        // made for a song: it stays where you are and says when the song's in it; else it opens
        if uris.is_empty() {
            self.playlists.creating = Some(name.to_string());
        } else {
            self.playlists.asked.push(name.to_string());
        }
        self.say(format!("Creating {name}…"));
        true
    }

    /// `Event::PlaylistCreated`: the one we asked for opens (another Client's just shows in the library).
    /// This Client asked for a playlist called `name` (and its answer hasn't come yet).
    pub(crate) fn asked_to_create(&self, name: &str) -> bool {
        self.playlists.creating.as_deref() == Some(name)
    }

    pub fn playlist_created(&mut self, uri: &str, name: &str) {
        if self.playlists.creating.as_deref() != Some(name) {
            return;
        }
        self.playlists.creating = None;
        self.change_library(|lib| {
            if let Some(lib) = lib
                && !lib.items.iter().any(|i| i.uri == uri)
            {
                let at = lib.items.iter().position(|i| i.kind != "liked").unwrap_or(lib.items.len());
                lib.items.insert(at, LibraryItem { uri: uri.into(), name: name.into(), subtitle: "Playlist".into(), kind: "playlist".into(), image_url: None, depth: 0, own: true, authors: vec![] });
            }
        });
        self.open(uri, name, "Playlist", "playlist");
        self.say(format!("Created {name}"));
    }

    /// "Delete playlist": the first time asks, a second within 10 s deletes.
    pub fn delete_playlist(&mut self, uri: &str) {
        let Some(name) = self.own_playlist(uri).map(|i| i.name.clone()) else {
            return self.say("Only your own playlists can be deleted");
        };
        let confirmed = self.playlists.confirm.take().is_some_and(|(u, t)| u == uri && t.elapsed() < CONFIRM);
        if !confirmed {
            self.playlists.confirm = Some((uri.to_string(), Instant::now()));
            return self.say(format!("Delete “{name}”? Choose Delete again within 10 s"));
        }
        if !self.send_ok(Command::DeletePlaylist { uri: uri.into() }) {
            return;
        }
        self.change_library(|lib| {
            if let Some(lib) = lib {
                lib.items.retain(|i| i.uri != uri);
            }
        });
        if self.shows_list(uri) {
            self.navigate(PageName::Home);
        }
        self.say(format!("Deleted {name}"));
    }

    /// What the palette acts on: the open playlist if it's yours, else the one selected in the sidebar.
    fn this_playlist(&self) -> Option<String> {
        let open = self.page.list().map(str::to_string);
        let side = self.sidebar.sel.checked_sub(crate::sidebar::FIXED).and_then(|i| self.library.as_ref()?.items.get(i)).map(|i| i.uri.clone());
        open.filter(|u| self.own_playlist(u).is_some()).or(side.filter(|u| self.own_playlist(u).is_some()))
    }

    pub fn delete_this_playlist(&mut self) {
        match self.this_playlist() {
            Some(uri) => self.delete_playlist(&uri),
            None => self.say("Open or select one of your playlists to delete it"),
        }
    }

    pub fn cover_this_playlist(&mut self) {
        match self.this_playlist() {
            Some(uri) => self.ask_cover(&uri),
            None => self.say("Open or select one of your playlists to change its cover"),
        }
    }

    pub fn edit_this_playlist(&mut self) {
        match self.this_playlist() {
            Some(uri) => self.edit_details(&uri),
            None => self.say("Open or select one of your playlists to edit it"),
        }
    }

    /// The description is known once the playlist's first page has arrived (it carries the header).
    fn description_known(&self, uri: &str) -> bool {
        self.open.has(uri)
    }

    /// A track page arrived: the form waiting for this playlist's description gets it.
    pub fn details_arrived(&mut self, uri: &str) {
        if self.details().is_some_and(|d| d.uri == uri && !d.known) {
            let description = self.description_of(uri);
            let d = self.details_mut().unwrap();
            d.description = format!("{description}{}", d.description);
            d.known = true;
        }
    }

    /// The playlist's description as last heard (its page's header), if its page has been open.
    fn description_of(&self, uri: &str) -> String {
        self.open.list(uri).and_then(|l| l.header.as_ref()).map(|h| h.description.clone()).unwrap_or_default()
    }

    /// Open the "Edit details" form, filled in.
    pub fn edit_details(&mut self, uri: &str) {
        let Some(name) = self.own_playlist(uri).map(|i| i.name.clone()) else {
            return self.say("Only your own playlists can be edited");
        };
        // the description comes with the playlist's first page: fetch it if it hasn't been open
        let known = self.description_known(uri);
        if !known {
            self.send(Command::GetTracks { uri: uri.into() });
        }
        let description = self.description_of(uri);
        self.open_popup(crate::app::Popup::Details(Details { uri: uri.into(), name, description, on_description: false, known, scroll: Default::default() }));
    }

    pub fn details_key(&mut self, k: KeyEvent) {
        let Some(d) = self.details_mut() else { return };
        d.scroll.reset();
        let field = if d.on_description { &mut d.description } else { &mut d.name };
        let max = if d.on_description { DESCRIPTION_MAX } else { NAME_MAX };
        match k.code {
            KeyCode::Esc => self.close_if_open(crate::app::Modal::Details),
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Up | KeyCode::Down => d.on_description = !d.on_description,
            KeyCode::Enter => self.save_details(),
            KeyCode::Backspace if k.modifiers.contains(KeyModifiers::CONTROL) => {
                let keep = field.trim_end().rfind(' ').map_or(0, |i| i + 1);
                field.truncate(keep);
            }
            KeyCode::Backspace => {
                field.pop();
            }
            KeyCode::Char('u') if k.modifiers.contains(KeyModifiers::CONTROL) => field.clear(),
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) && field.chars().count() < max => field.push(c),
            _ => {}
        }
    }

    /// Pasted text goes into the field being typed (line breaks become spaces).
    pub fn details_paste(&mut self, s: &str) {
        let Some(d) = self.details_mut() else { return };
        d.scroll.reset();
        let (field, max) = if d.on_description { (&mut d.description, DESCRIPTION_MAX) } else { (&mut d.name, NAME_MAX) };
        let room = max.saturating_sub(field.chars().count());
        field.extend(s.chars().map(|c| if c.is_control() { ' ' } else { c }).take(room));
    }

    /// Enter: show the new details at once and send them; nothing changed just closes.
    fn save_details(&mut self) {
        let Some(d) = self.details().cloned() else { return };
        let (name, description) = (d.name.trim().to_string(), d.description.trim().to_string());
        if name.is_empty() {
            return self.say("A playlist needs a name");
        }
        if !d.known {
            return self.say("Still fetching the description…");
        }
        let old = self.own_playlist(&d.uri).map(|i| (i.name.clone(), self.description_of(&d.uri)));
        let Some(old) = old.filter(|o| *o != (name.clone(), description.clone())) else {
            return self.close_if_open(crate::app::Modal::Details);
        };
        // (not sent: the popup stays, with what was typed)
        if !self.send_ok(Command::EditPlaylist { uri: d.uri.clone(), name: name.clone(), description: description.clone() }) {
            return;
        }
        self.close_if_open(crate::app::Modal::Details);
        // the first one shown is what Spotify still has, if edits pile up
        self.playlists.was.entry(d.uri.clone()).or_insert(old);
        self.show_details(&d.uri, &name, &description);
        self.say(format!("Saved {name}"));
    }

    /// A name and description everywhere they show: the sidebar, the page and its header, back/forward.
    fn show_details(&mut self, uri: &str, name: &str, description: &str) {
        self.change_library(|lib| {
            if let Some(lib) = lib {
                lib.items.iter_mut().filter(|i| i.uri == uri).for_each(|i| i.name = name.into());
            }
        });
        if let Some(v) = self.open.view_mut(uri) {
            v.title = name.into();
        }
        if let Page::List { uri: u, title, .. } = &mut self.page
            && u == uri
        {
            *title = name.into();
        }
        for p in self.back.iter_mut().chain(self.forward.iter_mut()) {
            if let PageName::List { uri: u, title, .. } = p
                && u == uri
            {
                *title = name.into();
            }
        }
        if let Some(mut l) = self.open.edit(uri) {
            l.header.get_or_insert_with(Default::default).description = description.into();
        }
    }

    /// `Event::PlaylistEdited`: settled, or put back (ours) / shown (another Client's).
    pub fn playlist_edited(&mut self, uri: &str, name: &str, description: &str, ok: bool) {
        let was = self.playlists.was.remove(uri);
        match (ok, was) {
            (true, _) => self.show_details(uri, name, description),
            (false, Some((n, d))) => {
                self.show_details(uri, &n, &d);
                self.say(format!("Spotify didn't take the new details; it's still {n}"));
            }
            (false, None) => {}
        }
    }

    /// Right-click (or the Menu key) on a sidebar row.
    pub fn open_side_menu(&mut self, row: usize, at: Option<(u16, u16)>) {
        self.sidebar.sel = row;
        let Some(it) = row.checked_sub(crate::sidebar::FIXED).and_then(|i| self.library.as_ref()?.items.get(i)).cloned() else { return };
        let mut items = vec![];
        // (demo mode's hint row is no playlist either)
        let plays = !matches!(it.kind.as_str(), "folder" | "hint");
        if plays {
            items.push(("Play".to_string(), MenuAct::Play));
        }
        items.push(("New playlist…".into(), MenuAct::NewPlaylist));
        items.extend(self.playlist_entries(&it.uri));
        items.extend(self.demo_entry(&it.kind, &it.uri));
        if plays {
            items.push(("Copy link".into(), MenuAct::CopyLink));
        }
        let at = at.or_else(|| self.hit_rect(&crate::app::Hit::Side(row)).map(|r| (r.x + 2, r.y + 1))).unwrap_or((0, 0));
        self.open_popup(crate::app::Popup::Menu(crate::app::Menu { at, target: Target::Library { uri: it.uri, name: it.name }, items, selected: 0 }));
    }
}

impl App {
    /// "Add to playlist…": open the picker for these songs.
    pub fn ask_add(&mut self, uris: Vec<String>, label: &str) {
        if uris.iter().any(|u| !u.starts_with("spotify:track:") && !u.starts_with("spotify:episode:")) {
            return self.say("Only songs and episodes go into playlists");
        }
        self.open_popup(crate::app::Popup::Adding(Adding { uris, label: label.into(), filter: String::new(), sel: 0 }));
    }

    /// The picker's rows: "New playlist" first, then your playlists whose names have the filter in them.
    pub fn adding_rows(&self) -> Vec<(Option<String>, String)> {
        let Some(a) = self.adding() else { return vec![] };
        let f = a.filter.trim().to_lowercase();
        let new = if f.is_empty() { "+ New playlist…".to_string() } else { format!("+ New playlist “{}”", a.filter.trim()) };
        let mut rows = vec![(None, new)];
        let own = self.library.iter().flat_map(|l| &l.items).filter(|i| i.own && i.kind == "playlist");
        rows.extend(own.filter(|i| i.name.to_lowercase().contains(&f)).map(|i| (Some(i.uri.clone()), i.name.clone())));
        rows
    }

    pub fn adding_key(&mut self, k: KeyEvent) {
        let Some(a) = self.adding_mut() else { return };
        match k.code {
            KeyCode::Esc => self.close_if_open(crate::app::Modal::Adding),
            KeyCode::Up => self.adding_move(-1),
            KeyCode::Down => self.adding_move(1),
            KeyCode::Enter => {
                let sel = a.sel;
                self.add_pick(sel);
            }
            KeyCode::Backspace => {
                a.filter.pop();
                a.sel = 0;
            }
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) && a.filter.chars().count() < NAME_MAX => {
                a.filter.push(c);
                a.sel = 0;
            }
            _ => {}
        }
    }

    pub fn adding_move(&mut self, d: i32) {
        let n = self.adding_rows().len();
        if let Some(a) = self.adding_mut() {
            a.sel = (a.sel as i64 + d as i64).clamp(0, n.saturating_sub(1) as i64) as usize;
        }
    }

    /// Picker row `i`: a new playlist (named by the filter, else in the naming popup) or one of yours.
    pub fn add_pick(&mut self, i: usize) {
        let Some((uri, name)) = self.adding_rows().get(i).cloned() else { return };
        let Some(a) = self.take_adding() else { return };
        let Some(uri) = uri else {
            self.playlists.with = a.uris.clone();
            if a.filter.trim().is_empty() {
                self.open_popup(crate::app::Popup::Naming(Naming::playlist()));
            } else if !self.create_playlist(&a.filter) {
                self.open_popup(crate::app::Popup::Adding(a));
            }
            return;
        };
        let anyway = self.playlists.dup.take().is_some_and(|(u, uris, t)| u == uri && uris == a.uris && t.elapsed() < CONFIRM);
        // (not sent: the picker stays)
        if !self.send_ok(Command::AddToPlaylist { playlist: uri, name: name.clone(), uris: a.uris.clone(), anyway }) {
            return self.open_popup(crate::app::Popup::Adding(a));
        }
        self.playlists.asked.push(name.clone());
        self.say(format!("Adding to {name}…"));
    }

    /// `Event::AddedToPlaylist`: an open view of the playlist fetches its new end; the Client that asked is told.
    pub fn added_to_playlist(&mut self, playlist: &str, name: &str, uris: Vec<String>, outcome: AddOutcome) {
        let mine = self.playlists.asked.iter().position(|n| n == name).map(|i| self.playlists.asked.remove(i)).is_some();
        match outcome {
            AddOutcome::Added => {
                if self.shows_list(playlist) {
                    self.send(Command::GetTracks { uri: playlist.into() });
                } else {
                    self.open.drop_list(playlist);
                }
                if mine {
                    self.say(format!("Added to {name}"));
                }
            }
            AddOutcome::AlreadyThere if mine => {
                self.playlists.dup = Some((playlist.into(), uris, Instant::now()));
                self.say(format!("Already in {name}. Add it there again within 10 s to have it twice"));
            }
            _ => {}
        }
    }
}

/// As tall as its rows, up to 18.
impl App {
    /// The open list is one of your playlists, so its rows can be removed.
    pub fn rows_removable(&self) -> bool {
        self.list_view().is_some_and(|v| self.own_playlist(&v.uri).is_some())
    }

    /// Take the row at view position `vi` out of the open playlist.
    pub fn remove_row(&mut self, vi: usize) {
        let Some(playlist) = self.list_view().map(|v| v.uri.clone()).filter(|u| self.own_playlist(u).is_some()) else {
            return self.say("Only your own playlists can lose songs");
        };
        let Some((_, row)) = self.open.row_at(&playlist, vi).map(|(i, r)| (i, r.clone())) else { return };
        let Some(uid) = row.uid.clone() else {
            return self.say("Spotify didn't say which row this is; open the playlist again");
        };
        if !self.send_ok(Command::RemoveFromPlaylist { playlist: playlist.clone(), uids: vec![uid.clone()] }) {
            return;
        }
        let Some(taken) = self.open.edit(&playlist).and_then(|mut l| l.take_uid(&uid)) else { return };
        // (the selection settles on the row that took its place)
        self.playlists.removing.insert((playlist, uid), taken);
        self.say(format!("Removed {}", row.name));
    }

    /// `Event::RemovedFromPlaylist`: settled; or put back (ours); another Client's removal leaves here too.
    pub fn removed_from_playlist(&mut self, playlist: &str, uids: &[String], ok: bool) {
        // pages still arriving by offset no longer line up with the rows left: the list starts over (as Liked Songs
        // does), and comes with or without the row as Spotify has it now
        let partial = self.open.list(playlist).is_some_and(|l| !l.complete());
        let mut again = false;
        for uid in uids {
            let was = self.playlists.removing.remove(&(playlist.to_string(), uid.clone()));
            again |= partial && (ok || was.is_some());
            if let (Some((_, row)), false) = (&was, ok) {
                self.say(format!("Spotify didn't remove {}; it's back", row.name));
            }
            if partial {
                continue;
            }
            let Some(mut l) = self.open.edit(playlist) else { continue };
            match (was, ok) {
                // (ours is out already, unless the list was fetched again meanwhile)
                (_, true) => {
                    l.take_uid(uid);
                }
                // (and is back already, if it was)
                (Some((at, row)), false) if !l.rows().iter().any(|r| r.uid == row.uid) => l.put_back(at, row),
                _ => {}
            }
        }
        if again {
            self.refetch(playlist);
        }
    }
}

impl App {
    /// Why the open list's rows can't be moved, if they can't.
    fn unmovable(&self) -> Option<&'static str> {
        let v = self.list_view()?;
        if self.own_playlist(&v.uri).is_none() {
            Some("Only your own playlists can be reordered")
        } else if v.sort.is_some() || !v.filter.is_empty() {
            Some("Clear the sort and the filter to reorder: moves follow the playlist's own order")
        } else {
            None
        }
    }

    /// The pointer moved with the button held after pressing a row: start or follow a drag.
    pub fn drag_row_to(&mut self, y: u16) {
        let Some(from) = self.gesture.row().and_then(|r| self.row_at(&r.id)) else { return };
        // the row under the pointer (rows are drawn in the preview's order), clamped to the visible ones
        let rows: Vec<(u16, usize)> = self.hits.iter().filter_map(|(r, h)| if let Hit::Track(k) = h { Some((r.y, *k)) } else { None }).collect();
        let to = match rows.iter().find(|(ry, _)| *ry == y) {
            Some((_, k)) => *k,
            None if rows.first().is_some_and(|(ry, _)| y < *ry) => rows.iter().map(|(_, k)| *k).min().unwrap_or(from),
            None => rows.iter().map(|(_, k)| *k).max().unwrap_or(from),
        };
        // a drag starts once the pointer reaches another row (a shaky click isn't one)
        if self.gesture.row().is_some_and(|r| r.drag.is_none()) {
            if to == from {
                return;
            }
            if let Some(why) = self.unmovable() {
                self.gesture = None;
                return self.say(why);
            }
        }
        if let Some(Gesture::Row(r)) = self.gesture.as_mut() {
            r.drag = Some(RowDrag { from, to });
        }
        if let Some(v) = self.list_view_mut() {
            v.sel = to;
        }
    }

    /// The button let go of row `r`: a drag lands.
    pub fn drop_row(&mut self, r: RowPress) {
        let from = self.row_at(&r.id);
        let Some(d) = r.drag else { return };
        match from {
            Some(from) if from != d.to => self.move_row(from, d.to),
            Some(_) => {}
            None => self.say("That song isn't in the list any more"),
        }
    }

    /// Where row `id` shows now.
    fn row_at(&self, id: &crate::openlist::RowId) -> Option<usize> {
        self.open.find(self.page.list()?, id).map(|(vi, _)| vi)
    }

    /// Alt+↑↓ on the selected row.
    pub fn nudge_row(&mut self, sel: usize, d: i32) {
        if let Some(why) = self.unmovable() {
            return self.say(why);
        }
        let len = self.open.order(self.page.list().unwrap_or_default()).len();
        let to = sel as i64 + d as i64;
        if (0..len as i64).contains(&to) {
            self.move_row(sel, to as usize);
        }
    }

    /// Move row `from` to `to` (positions in the playlist's own order): at once here, then one move on Spotify,
    /// anchored to the row it lands before (or after, at the end).
    fn move_row(&mut self, from: usize, to: usize) {
        let Some((playlist, top)) = self.list_view().map(|v| (v.uri.clone(), v.top)) else { return };
        let moved = {
            let Some(mut list) = self.open.edit(&playlist) else { return };
            list.rows().get(from).and_then(|r| r.uid.clone()).map(|uid| {
                list.move_row(from, to);
                let before = list.rows().get(to + 1).and_then(|r| r.uid.clone());
                let after = if before.is_none() { to.checked_sub(1).and_then(|i| list.rows().get(i)).and_then(|r| r.uid.clone()) } else { None };
                (uid, before, after)
            })
        };
        let Some((uid, before, after)) = moved else {
            return self.say("Spotify didn't say which row this is; open the playlist again");
        };
        if !self.send_ok(Command::MoveInPlaylist { playlist: playlist.clone(), uids: vec![uid.clone()], before, after }) {
            if let Some(mut list) = self.open.edit(&playlist) {
                list.move_row(to, from);
            }
            return;
        }
        self.playlists.moving.entry((playlist, uid)).or_insert((from, 0)).1 += 1;
        // the moved row is selected where it lands, and the list doesn't scroll under it
        if let Some(v) = self.list_view_mut() {
            (v.sel, v.top) = (to, top);
            v.reveal();
        }
    }

    /// `Event::MovedInPlaylist`: settled; or moved back (ours); another Client's move: fetch the new order.
    pub fn moved_in_playlist(&mut self, playlist: &str, uids: &[String], ok: bool) {
        for uid in uids {
            let key = (playlist.to_string(), uid.clone());
            // the last answer for a row settles it (a refusal puts it back where the first move took it from)
            let mine = match self.playlists.moving.get_mut(&key) {
                Some((_, n)) if *n > 1 && ok => {
                    *n -= 1;
                    continue;
                }
                Some(_) => self.playlists.moving.remove(&key).map(|(was, _)| was),
                None => None,
            };
            match (mine, ok) {
                (Some(was), false) => {
                    if let Some(mut l) = self.open.edit(playlist)
                        && let Some(i) = l.rows().iter().position(|r| r.uid.as_deref() == Some(uid.as_str()))
                    {
                        l.move_row(i, was);
                    }
                    self.say("Spotify didn't take the move; it's back where it was");
                }
                (None, true) => {
                    if self.shows_list(playlist) {
                        self.send(Command::GetTracks { uri: playlist.into() });
                    } else {
                        self.open.drop_list(playlist);
                    }
                }
                _ => {}
            }
        }
    }
}

pub fn adding_rect(area: Rect, rows: usize) -> Rect {
    crate::ui::centered(area, 56, (rows as u16 + 4).clamp(7, 18))
}

/// The "Add to playlist" picker: the filter, "New playlist", your playlists.
pub fn draw_adding(buf: &mut Buffer, area: Rect, app: &mut App, th: &Theme) {
    let Some(a) = app.adding().cloned() else { return };
    let rows = app.adding_rows();
    let title = format!("Add “{}” to", a.label);
    let inner = crate::ui::popup(buf, adding_rect(area, rows.len()), th, &title);
    let w = inner.width;
    let shown = if a.filter.is_empty() { "type to filter".to_string() } else { a.filter.clone() };
    text(buf, inner.x + 1, inner.y, w.saturating_sub(2), &format!("› {shown}▏"), th.s(if a.filter.is_empty() { th.dim } else { th.fg }).add_modifier(Modifier::BOLD));
    // the filter above, the hint below
    let room = inner.height.saturating_sub(2) as usize;
    // keep the selection in view
    let top = crate::scroll::window(a.sel, room, rows.len());
    for (n, (i, (uri, name))) in rows.iter().enumerate().skip(top).take(room).enumerate() {
        let y = inner.y + 1 + n as u16;
        let on = i == a.sel;
        let bg = if on { th.selection.color() } else { th.bg.color() };
        blank(buf, inner.x, y, w, th.base().bg(bg));
        text(buf, inner.x + 1, y, 2, if on { "›" } else { " " }, th.s(th.accent).bg(bg));
        let style = if uri.is_none() { th.s(th.accent) } else if on { th.title() } else { th.s(th.fg) };
        text(buf, inner.x + 3, y, w.saturating_sub(4), name, style.bg(bg));
        app.hit(Rect::new(inner.x, y, w, 1), crate::app::Hit::AddPick(i));
    }
    if rows.len() == 1 && !a.filter.is_empty() {
        text(buf, inner.x + 3, inner.y + 2, w.saturating_sub(4), "none of your playlists match", th.s(th.dim));
    }
    text(buf, inner.x + 1, inner.bottom().saturating_sub(1), w.saturating_sub(2), "type to filter · ↑↓ · Enter add · Esc close", th.s(th.dim));
}

pub fn details_rect(area: Rect) -> Rect {
    crate::ui::centered(area, 64, 5 + DESCRIPTION_LINES as u16 + 1)
}

/// `s` in lines of at most `w` characters, broken at spaces where it can.
fn wrap(s: &str, w: usize) -> Vec<String> {
    let w = w.max(1);
    let (mut lines, mut cur) = (vec![], String::new());
    for word in s.split(' ') {
        let wl = word.chars().count();
        if !cur.is_empty() {
            if cur.chars().count() + 1 + wl <= w {
                cur.push(' ');
                cur.push_str(word);
                continue;
            }
            lines.push(std::mem::take(&mut cur));
        }
        let mut chars: Vec<char> = word.chars().collect();
        while chars.len() > w {
            lines.push(chars.drain(..w).collect());
        }
        cur = chars.into_iter().collect();
    }
    lines.push(cur);
    lines
}

/// The "Edit details" form: Name, Description (wrapped), and how to save.
pub fn draw_details(buf: &mut Buffer, area: Rect, app: &App, th: &Theme) {
    let Some(d) = app.details() else { return };
    let inner = crate::ui::popup(buf, details_rect(area), th, "Edit details");
    let (x, w) = (inner.x + 1, inner.width.saturating_sub(2));
    let label = |on: bool| th.s(if on { th.accent } else { th.dim });
    let cursor = |on: bool| if on { "▏" } else { "" };
    text(buf, x, inner.y, w, "Name", label(!d.on_description));
    let fw = w.saturating_sub(3) as usize;
    let shown: String = d.name.chars().skip(d.name.chars().count().saturating_sub(fw.saturating_sub(1))).collect();
    text(buf, x, inner.y + 1, w, &format!("› {shown}{}", cursor(!d.on_description)), th.s(th.fg).add_modifier(Modifier::BOLD));
    text(buf, x, inner.y + 2, w, if d.known { "Description" } else { "Description (fetching…)" }, label(d.on_description));
    let lines = wrap(&format!("{}{}", d.description, cursor(d.on_description)), fw);
    // the end shows, or as far back as the wheel took it
    let back = d.scroll.window(lines.len(), DESCRIPTION_LINES);
    let skip = lines.len().saturating_sub(DESCRIPTION_LINES + back);
    for (i, l) in lines.iter().skip(skip).take(DESCRIPTION_LINES).enumerate() {
        let lead = if i == 0 && skip == 0 { "› " } else { "  " };
        text(buf, x, inner.y + 3 + i as u16, w, &format!("{lead}{l}"), th.s(th.fg));
    }
    let hint = format!("Tab next field · Enter save · Esc cancel · {}/{DESCRIPTION_MAX}", d.description.chars().count());
    text(buf, x, inner.y + 3 + DESCRIPTION_LINES as u16, w, &hint, th.s(th.dim));
}

#[cfg(test)]
mod tests {
    use crate::app::{Action, App, MenuAct};
    use crate::gesture::{Gesture, Held, RowPress};
    use singularity_proto::{Command, Library, LibraryItem};

    fn item(uri: &str, name: &str, own: bool) -> LibraryItem {
        LibraryItem { uri: uri.into(), name: name.into(), subtitle: String::new(), kind: "playlist".into(), image_url: None, depth: 0, own, authors: vec![] }
    }

    fn app() -> (App, tokio::sync::mpsc::Receiver<Command>) {
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        let mut app = App::new(Some(tx));
        app.link = crate::app::Link::Connected { version: "test".into() };
        app.hear(singularity_proto::Event::Library(Library { items: vec![LibraryItem { kind: "liked".into(), ..item("spotify:collection", "Liked Songs", false) }, item("spotify:playlist:mine", "Mine", true), item("spotify:playlist:theirs", "Theirs", false)] }));
        (app, rx)
    }

    fn sent(rx: &mut tokio::sync::mpsc::Receiver<Command>) -> Vec<Command> {
        std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| !matches!(c, Command::GetTracks { .. } | Command::CheckSaved { .. })).collect()
    }

    fn menu_labels(app: &App) -> Vec<String> {
        app.menu().unwrap().items.iter().map(|(l, _)| l.clone()).collect()
    }

    #[test]
    fn a_new_playlist_is_named_created_and_opened() {
        let (mut app, mut rx) = app();
        app.run(Action::NewPlaylist);
        assert!(app.naming().is_some());
        app.paste("   ");
        app.key(ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Enter));
        assert!(sent(&mut rx).is_empty(), "no empty names");
        app.run(Action::NewPlaylist);
        for c in "Road trip".chars() {
            app.key(ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Char(c)));
        }
        app.key(ratatui::crossterm::event::KeyEvent::from(ratatui::crossterm::event::KeyCode::Enter));
        assert_eq!(sent(&mut rx), vec![Command::CreatePlaylist { name: "Road trip".into(), uris: vec![] }]);
        // another Client's playlist doesn't open here
        app.playlist_created("spotify:playlist:other", "Something else");
        assert_eq!(app.current_page(), crate::app::PageName::Home);
        app.playlist_created("spotify:playlist:new", "Road trip");
        assert!(matches!(app.current_page(), crate::app::PageName::List { uri, .. } if uri == "spotify:playlist:new"));
        let lib = &app.library.as_ref().unwrap().items;
        assert_eq!((lib[1].uri.as_str(), lib[1].own), ("spotify:playlist:new", true), "at the top, under Liked Songs");
    }

    #[test]
    fn only_your_own_playlists_can_be_deleted_and_it_asks_twice() {
        let (mut app, mut rx) = app();
        // the sidebar menu: Delete only on your own
        app.open_side_menu(crate::sidebar::FIXED + 2, None);
        assert!(!menu_labels(&app).iter().any(|l| l.starts_with("Delete")), "{:?}", menu_labels(&app));
        app.close_if_open(crate::app::Modal::Menu);
        app.open_side_menu(crate::sidebar::FIXED + 1, None);
        let labels = menu_labels(&app);
        assert!(labels.contains(&"New playlist…".to_string()) && labels.contains(&"Delete playlist…".to_string()), "{labels:?}");
        let del = app.menu().unwrap().items.iter().position(|(_, a)| *a == MenuAct::DeletePlaylist).unwrap();
        app.menu_run(del);
        assert!(sent(&mut rx).is_empty(), "the first time only asks");
        assert!(app.toast.as_ref().unwrap().0.contains("again"));
        app.open("spotify:playlist:mine", "Mine", "", "playlist");
        app.open_side_menu(crate::sidebar::FIXED + 1, None);
        app.menu_run(del);
        assert_eq!(sent(&mut rx), vec![Command::DeletePlaylist { uri: "spotify:playlist:mine".into() }]);
        assert!(app.own_playlist("spotify:playlist:mine").is_none(), "gone from the sidebar at once");
        assert_eq!(app.current_page(), crate::app::PageName::Home, "its page closes");
        // the palette can't delete someone else's
        app.open("spotify:playlist:theirs", "Theirs", "", "playlist");
        app.run(Action::DeletePlaylist);
        app.run(Action::DeletePlaylist);
        assert!(sent(&mut rx).is_empty());
    }

    fn key(app: &mut App, c: ratatui::crossterm::event::KeyCode) {
        app.key(ratatui::crossterm::event::KeyEvent::from(c));
    }

    fn typed(app: &mut App, s: &str) {
        s.chars().for_each(|c| key(app, ratatui::crossterm::event::KeyCode::Char(c)));
    }

    #[test]
    fn details_are_edited_shown_at_once_and_put_back_if_refused() {
        use ratatui::crossterm::event::KeyCode;
        use singularity_proto::{ListHeader, TrackPage};
        let (mut app, mut rx) = app();
        // others' playlists: nothing offered, nothing sent
        app.open_side_menu(crate::sidebar::FIXED + 2, None);
        assert!(!menu_labels(&app).contains(&"Edit details…".to_string()));
        app.close_if_open(crate::app::Modal::Menu);
        app.edit_details("spotify:playlist:theirs");
        assert!(app.details().is_none());
        app.open("spotify:playlist:mine", "Mine", "", "playlist");
        // until the first page brings the description, Enter can't clear it by mistake
        app.run(Action::EditPlaylist);
        assert!(!app.details().unwrap().known);
        key(&mut app, KeyCode::Enter);
        assert!(sent(&mut rx).is_empty() && app.details().is_some());
        let header = ListHeader { subtitle: "Playlist · me".into(), description: "Old words".into(), ..Default::default() };
        app.track_page(TrackPage { uri: "spotify:playlist:mine".into(), offset: 0, total: 0, tracks: vec![], header: Some(header) });
        assert_eq!(app.details().unwrap().description, "Old words");
        // an empty name is refused; the form stays
        app.details_mut().unwrap().name.clear();
        key(&mut app, KeyCode::Enter);
        assert!(sent(&mut rx).is_empty() && app.details().is_some());
        typed(&mut app, "Road trip");
        key(&mut app, KeyCode::Tab);
        app.details_mut().unwrap().description.clear();
        app.paste("Songs for\nthe car");
        key(&mut app, KeyCode::Enter);
        assert_eq!(sent(&mut rx), vec![Command::EditPlaylist { uri: "spotify:playlist:mine".into(), name: "Road trip".into(), description: "Songs for the car".into() }]);
        assert!(app.details().is_none());
        let shown = |app: &App| (app.own_playlist("spotify:playlist:mine").unwrap().name.clone(), app.current_page(), app.open.list("spotify:playlist:mine").unwrap().header.as_ref().unwrap().description.clone());
        let (name, page, desc) = shown(&app);
        assert!(name == "Road trip" && desc == "Songs for the car" && matches!(page, crate::app::PageName::List { title, .. } if title == "Road trip"), "shown at once");
        // Spotify refuses: all of it goes back
        app.playlist_edited("spotify:playlist:mine", "Road trip", "Songs for the car", false);
        let (name, page, desc) = shown(&app);
        assert!(name == "Mine" && desc == "Old words" && matches!(page, crate::app::PageName::List { title, .. } if title == "Mine"), "{name} {desc}");
        // emptying the description clears it; nothing changed sends nothing
        app.edit_details("spotify:playlist:mine");
        key(&mut app, KeyCode::Down);
        app.details_mut().unwrap().description.clear();
        key(&mut app, KeyCode::Enter);
        assert_eq!(sent(&mut rx), vec![Command::EditPlaylist { uri: "spotify:playlist:mine".into(), name: "Mine".into(), description: String::new() }]);
        app.playlist_edited("spotify:playlist:mine", "Mine", "", true);
        app.edit_details("spotify:playlist:mine");
        key(&mut app, KeyCode::Enter);
        assert!(sent(&mut rx).is_empty());
    }

    #[test]
    fn a_description_wraps_at_spaces() {
        assert_eq!(super::wrap("songs for the car", 9), vec!["songs for", "the car"]);
        assert_eq!(super::wrap("abcdefghij", 4), vec!["abcd", "efgh", "ij"]);
        assert_eq!(super::wrap("", 4), vec![""]);
    }

    #[test]
    fn songs_are_added_from_a_filtered_picker_and_a_duplicate_asks_first() {
        use ratatui::crossterm::event::KeyCode;
        use singularity_proto::AddOutcome;
        let (mut app, mut rx) = app();
        app.library.as_mut().unwrap().items.push(item("spotify:playlist:road", "Road trip", true));
        // every track menu offers it
        app.open_row_menu(0, None);
        app.close_if_open(crate::app::Modal::Menu);
        app.ask_add(vec!["spotify:track:t".into()], "Song");
        let names = |app: &App| app.adding_rows().into_iter().map(|(_, n)| n).collect::<Vec<_>>();
        assert_eq!(names(&app), vec!["+ New playlist…", "Mine", "Road trip"], "only your own, New first");
        typed(&mut app, "ROAD");
        assert_eq!(names(&app), vec!["+ New playlist “ROAD”", "Road trip"]);
        key(&mut app, KeyCode::Down);
        key(&mut app, KeyCode::Enter);
        let add = |anyway| Command::AddToPlaylist { playlist: "spotify:playlist:road".into(), name: "Road trip".into(), uris: vec!["spotify:track:t".into()], anyway };
        assert_eq!(sent(&mut rx), vec![add(false)]);
        assert!(app.adding().is_none());
        // it has it: asked, and the same pick again adds it anyway
        app.added_to_playlist("spotify:playlist:road", "Road trip", vec!["spotify:track:t".into()], AddOutcome::AlreadyThere);
        assert!(app.toast.as_ref().unwrap().0.contains("Already in Road trip"));
        app.ask_add(vec!["spotify:track:t".into()], "Song");
        app.add_pick(2);
        assert_eq!(sent(&mut rx), vec![add(true)]);
        // the open playlist fetches its new end; the toast says so
        app.open("spotify:playlist:road", "Road trip", "", "playlist");
        sent(&mut rx);
        app.added_to_playlist("spotify:playlist:road", "Road trip", vec!["spotify:track:t".into()], AddOutcome::Added);
        assert_eq!(app.toast.as_ref().unwrap().0, "Added to Road trip");
        assert!(std::iter::from_fn(|| rx.try_recv().ok()).any(|c| c == Command::GetTracks { uri: "spotify:playlist:road".into() }));
        // "New playlist" with a filter: made with the song in it, and it doesn't open
        app.ask_add(vec!["spotify:track:t".into()], "Song");
        typed(&mut app, "Fresh");
        key(&mut app, KeyCode::Enter);
        assert_eq!(sent(&mut rx), vec![Command::CreatePlaylist { name: "Fresh".into(), uris: vec!["spotify:track:t".into()] }]);
        app.playlist_created("spotify:playlist:fresh", "Fresh");
        assert!(matches!(app.current_page(), crate::app::PageName::List { uri, .. } if uri == "spotify:playlist:road"));
        // without a filter, it's named first
        app.ask_add(vec!["spotify:track:u".into()], "Other");
        key(&mut app, KeyCode::Enter);
        assert!(app.naming().is_some());
        typed(&mut app, "Named");
        key(&mut app, KeyCode::Enter);
        assert_eq!(sent(&mut rx), vec![Command::CreatePlaylist { name: "Named".into(), uris: vec!["spotify:track:u".into()] }]);
        // albums don't go into playlists
        app.ask_add(vec!["spotify:album:a".into()], "Album");
        assert!(app.adding().is_none());
    }

    /// The library changing under the highlight (another Client's new playlist on top, a refresh): Enter acts on the
    /// playlist that was highlighted, in the picker and in the sidebar.
    #[test]
    fn a_library_refresh_keeps_the_highlight_on_its_playlist() {
        use ratatui::crossterm::event::KeyCode;
        let lib = |names: &[&str]| singularity_proto::Event::Library(Library { items: names.iter().map(|n| item(&format!("spotify:playlist:{n}"), n, true)).collect() });
        let picked = |filter: &str, down: usize, after: &[&str]| {
            let (mut app, mut rx) = app();
            app.hear(lib(&["alpha", "beta", "gamma"]));
            app.ask_add(vec!["spotify:track:x".into()], "X");
            typed(&mut app, filter);
            (0..down).for_each(|_| key(&mut app, KeyCode::Down));
            app.hear(lib(after));
            key(&mut app, KeyCode::Enter);
            sent(&mut rx).into_iter().find_map(|c| if let Command::AddToPlaylist { name, .. } = c { Some(name) } else { None })
        };
        assert_eq!(picked("", 2, &["new", "alpha", "beta", "gamma"]).as_deref(), Some("beta"));
        assert_eq!(picked("", 2, &["alpha", "beta", "gamma", "new"]).as_deref(), Some("beta"));
        assert_eq!(picked("a", 3, &["gala", "alpha", "beta", "gamma"]).as_deref(), Some("gamma"), "among the filtered rows");
        assert_eq!(picked("", 3, &["alpha", "beta"]).as_deref(), Some("beta"), "gone: the highlight stays within the list");
        let opened = |after: &[&str]| {
            let (mut app, _rx) = app();
            app.hear(lib(&["alpha", "beta", "gamma"]));
            app.focus_on(crate::layout::Widget::Library);
            (0..2).for_each(|_| key(&mut app, KeyCode::Down));
            app.hear(lib(after));
            key(&mut app, KeyCode::Enter);
            app.page.list().map(String::from)
        };
        assert_eq!(opened(&["new", "alpha", "beta", "gamma"]).as_deref(), Some("spotify:playlist:beta"));
        assert_eq!(opened(&["beta", "gamma"]).as_deref(), Some("spotify:playlist:beta"));
        assert_eq!(opened(&["alpha"]).as_deref(), Some("spotify:playlist:alpha"));
    }

    #[test]
    fn one_row_is_removed_by_uid_and_put_back_if_refused() {
        use ratatui::crossterm::event::KeyCode;
        use singularity_proto::{TrackPage, TrackRow};
        let (mut app, mut rx) = app();
        let row = |uri: &str, uid: &str| TrackRow { uri: uri.into(), name: uri.into(), uid: Some(uid.into()), ..Default::default() };
        // the same song twice
        let rows = vec![row("a", "u0"), row("dup", "u1"), row("b", "u2"), row("dup", "u3")];
        app.open("spotify:playlist:mine", "Mine", "", "playlist");
        app.track_page(TrackPage { uri: "spotify:playlist:mine".into(), offset: 0, total: 4, tracks: rows, header: None });
        sent(&mut rx);
        app.open_row_menu(1, None);
        let labels = menu_labels(&app);
        let at = labels.iter().position(|l| l == "Remove from this playlist").expect("offered on your own");
        app.menu_run(at);
        assert_eq!(sent(&mut rx), vec![Command::RemoveFromPlaylist { playlist: "spotify:playlist:mine".into(), uids: vec!["u1".into()] }]);
        let uids = |app: &App| app.open.list("spotify:playlist:mine").unwrap().rows().iter().map(|r| r.uid.clone().unwrap()).collect::<Vec<_>>();
        assert_eq!(uids(&app), vec!["u0", "u2", "u3"], "one copy goes at once, the other stays");
        // refused: back where it was
        app.removed_from_playlist("spotify:playlist:mine", &["u1".into()], false);
        assert_eq!(uids(&app), vec!["u0", "u1", "u2", "u3"]);
        assert!(app.toast.as_ref().unwrap().0.contains("it's back"));
        // the Delete key on the selected row; Spotify agrees
        app.focus_on(crate::layout::Widget::Home);
        app.list_view_mut().unwrap().sel = 3;
        app.key(ratatui::crossterm::event::KeyEvent::from(KeyCode::Delete));
        assert_eq!(sent(&mut rx), vec![Command::RemoveFromPlaylist { playlist: "spotify:playlist:mine".into(), uids: vec!["u3".into()] }]);
        app.removed_from_playlist("spotify:playlist:mine", &["u3".into()], true);
        assert_eq!(uids(&app), vec!["u0", "u1", "u2"]);
        assert_eq!(app.list_view().unwrap().sel, 2, "the selection stays on a row");
        // another Client's removal leaves here too
        app.removed_from_playlist("spotify:playlist:mine", &["u0".into()], true);
        assert_eq!(uids(&app), vec!["u1", "u2"]);
        // someone else's playlist: not offered, Delete does nothing
        app.open("spotify:playlist:theirs", "Theirs", "", "playlist");
        app.track_page(TrackPage { uri: "spotify:playlist:theirs".into(), offset: 0, total: 1, tracks: vec![row("c", "x0")], header: None });
        app.open_row_menu(0, None);
        assert!(!menu_labels(&app).iter().any(|l| l.starts_with("Remove")));
        app.close_if_open(crate::app::Modal::Menu);
        app.key(ratatui::crossterm::event::KeyEvent::from(KeyCode::Delete));
        assert!(!sent(&mut rx).iter().any(|c| matches!(c, Command::RemoveFromPlaylist { .. })));
    }

    /// Without a Daemon nothing is sent, so nothing says it's done and nothing on screen changes: the song stays in the
    /// list, the heart as it was, and what was typed in a popup stays typed.
    #[test]
    fn nothing_changes_or_claims_success_while_disconnected() {
        use ratatui::crossterm::event::KeyCode;
        use singularity_proto::{Device, Event, Item, QueueEntry, TrackPage, TrackRow};
        const MINE: &str = "spotify:playlist:mine";
        type Do = fn(&mut App);
        let cases: [(&str, Do); 15] = [
            ("like", |a| a.toggle_current()),
            ("remove", |a| a.remove_row(1)),
            ("move", |a| a.nudge_row(1, 1)),
            ("delete", |a| (0..2).for_each(|_| a.delete_playlist(MINE))),
            ("create", |a| {
                a.run(Action::NewPlaylist);
                a.paste("Trip");
                key(a, KeyCode::Enter);
                assert_eq!(a.naming().unwrap().text, "Trip");
                key(a, KeyCode::Esc);
            }),
            ("add to a new one", |a| {
                a.ask_add(vec!["spotify:track:x".into()], "X");
                typed(a, "Trip");
                key(a, KeyCode::Enter);
                assert_eq!(a.adding().unwrap().filter, "Trip");
                key(a, KeyCode::Esc);
            }),
            ("add", |a| {
                a.ask_add(vec!["spotify:track:x".into()], "X");
                a.add_pick(1);
                assert!(a.adding().is_some());
                key(a, KeyCode::Esc);
            }),
            ("details", |a| {
                a.edit_details(MINE);
                typed(a, "!");
                key(a, KeyCode::Enter);
                assert_eq!(a.details().unwrap().name, "Mine!");
                key(a, KeyCode::Esc);
            }),
            ("remove cover", |a| a.remove_cover(MINE)),
            ("clear queue", |a| a.run(Action::ClearQueue)),
            ("move in queue", |a| a.drop_queued(crate::queue::QueueDrag { to: 1, ..crate::queue::QueueDrag::start(a, 0).unwrap() })),
            ("queue a song", |a| menu_pick(a, MenuAct::Queue)),
            ("play a song next", |a| menu_pick(a, MenuAct::PlayNext)),
            ("move to a device", |a| {
                a.run(Action::Devices);
                key(a, KeyCode::Down);
                key(a, KeyCode::Enter);
            }),
            ("start a jam", |a| {
                a.run(Action::Jam);
                key(a, KeyCode::Enter);
            }),
        ];
        fn menu_pick(a: &mut App, act: MenuAct) {
            a.open_row_menu(0, None);
            let i = a.menu().unwrap().items.iter().position(|(_, x)| *x == act).unwrap();
            a.menu_run(i);
        }
        let shows = |a: &App| {
            let rows: Vec<_> = a.open.list(MINE).unwrap().rows().iter().map(|r| r.uid.clone()).collect();
            let queue: Vec<_> = a.playback.queue.iter().map(|q| q.uid.clone()).collect();
            format!("{rows:?} {queue:?} {:?} {:?} {:?} {:?}", a.library, a.is_saved("spotify:track:now"), a.current_page(), a.list_view().map(|v| (v.sel, v.title.clone())))
        };
        for (what, act) in cases {
            let (mut app, mut rx) = app();
            app.open(MINE, "Mine", "", "playlist");
            let row = |i: usize| TrackRow { uri: format!("spotify:track:{i}"), name: format!("Song {i}"), uid: Some(format!("u{i}")), playable: true, ..Default::default() };
            app.track_page(TrackPage { uri: MINE.into(), offset: 0, total: 3, tracks: (0..3).map(row).collect(), header: Some(Default::default()) });
            app.playback.item = Some(Item { uri: "spotify:track:now".into(), name: "Now".into(), ..Default::default() });
            app.playback.queue = ["a", "b"].map(|u| QueueEntry { item: Item { uri: format!("spotify:track:{u}"), name: u.into(), ..Default::default() }, source: "queue".into(), uid: u.into() }).into();
            let device = |name: &str, active| Device { id: name.into(), name: name.into(), kind: "speaker".into(), active, volume: Some(50), is_engine: active };
            app.hear(Event::Devices { devices: vec![device("Desk", true), device("Kitchen", false)] });
            app.receive(crate::conn::ConnEvent::Disconnected);
            sent(&mut rx);
            app.toast = None;
            let before = shows(&app);
            act(&mut app);
            assert_eq!(app.toast.as_ref().map(|t| t.0.as_str()), Some("Not connected to singularityd"), "{what}");
            assert_eq!(shows(&app), before, "{what}");
            assert!(sent(&mut rx).is_empty(), "{what}");
        }
    }

    /// A row removed while the playlist's pages still arrive: the later pages are placed by offsets that no longer fit,
    /// so the list is asked for again once the answer is here, and loads to its end.
    #[test]
    fn a_song_removed_while_the_playlist_loads_doesnt_stop_the_loading() {
        const MINE: &str = "spotify:playlist:mine";
        let page = |from: u32, to: u32, total: u32, gone: Option<u32>| {
            let row = |i: u32| singularity_proto::TrackRow { uri: format!("spotify:track:{i}"), name: format!("Song {i}"), uid: Some(format!("u{i}")), playable: true, ..Default::default() };
            singularity_proto::Event::Tracks(singularity_proto::TrackPage { uri: MINE.into(), offset: from, total, tracks: (0..250).filter(|i| Some(*i) != gone).map(row).skip(from as usize).take((to - from) as usize).collect(), header: None })
        };
        let gone = |ok| singularity_proto::Event::RemovedFromPlaylist { playlist: MINE.into(), uids: vec!["u0".into()], ok };
        let asked = |rx: &mut tokio::sync::mpsc::Receiver<Command>| std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, Command::GetTracks { uri } if uri == MINE)).count();
        for ok in [true, false] {
            let (mut app, mut rx) = app();
            app.open(MINE, "Mine", "", "playlist");
            app.hear(page(0, 100, 250, None));
            asked(&mut rx);
            key(&mut app, ratatui::crossterm::event::KeyCode::Delete);
            assert_eq!(app.open.list(MINE).unwrap().rows()[0].name, "Song 1", "gone at once");
            app.hear(page(100, 200, 250, None));
            app.hear(page(200, 250, 250, None));
            app.hear(gone(ok));
            assert_eq!(asked(&mut rx), 1, "asked for again, once");
            let (left, out) = if ok { (249, Some(0)) } else { (250, None) };
            for (from, to) in [(0, 100), (100, 200), (200, left)] {
                app.hear(page(from, to, left, out));
            }
            let l = app.open.list(MINE).unwrap();
            assert!(l.complete() && l.rows().len() == left as usize, "{} of {}", l.rows().len(), l.total);
            assert_eq!(l.rows().iter().filter(|r| r.uid.as_deref() == Some("u0")).count(), usize::from(!ok), "a refused removal is back once");
        }
        // refused after the list was fetched again for another reason: the row is there already
        let (mut app, mut rx) = app();
        app.open(MINE, "Mine", "", "playlist");
        app.hear(page(0, 3, 3, None));
        key(&mut app, ratatui::crossterm::event::KeyCode::Delete);
        app.hear(page(0, 3, 3, None));
        app.hear(gone(false));
        assert_eq!(app.open.list(MINE).unwrap().rows().iter().filter(|r| r.uid.as_deref() == Some("u0")).count(), 1);
        asked(&mut rx);
        // a complete list isn't asked for again
        app.hear(gone(true));
        assert_eq!((asked(&mut rx), app.open.list(MINE).unwrap().rows()[0].name.as_str()), (0, "Song 1"));
    }

    /// Candidate 3 (D81): a row's menu used to remember where the row showed, and look again only when an action was
    /// chosen; a page arriving into the sorted list meanwhile made "Remove from this playlist" remove another song.
    #[test]
    fn a_row_menu_acts_on_its_row_even_if_a_page_arrives_while_it_is_open() {
        use singularity_proto::{TrackPage, TrackRow};
        let (mut app, mut rx) = app();
        let row = |name: &str, uid: &str| TrackRow { uri: format!("spotify:track:{name}"), name: name.into(), uid: Some(uid.into()), playable: true, ..Default::default() };
        let page = |offset: u32, tracks: Vec<TrackRow>| TrackPage { uri: "spotify:playlist:mine".into(), offset, total: 4, tracks, header: None };
        app.open("spotify:playlist:mine", "Mine", "", "playlist");
        app.track_page(page(0, vec![row("delta", "u0"), row("bravo", "u1")]));
        app.list_view_mut().unwrap().cycle_sort(crate::tracks::Col::Title);
        sent(&mut rx);
        // shown: bravo delta; the menu is on bravo, at the top
        app.open_row_menu(0, None);
        // the rest arrives: alpha sorts above it
        app.track_page(page(2, vec![row("alpha", "u2"), row("charlie", "u3")]));
        let remove = menu_labels(&app).iter().position(|l| l == "Remove from this playlist").unwrap();
        app.menu_run(remove);
        assert_eq!(sent(&mut rx), vec![Command::RemoveFromPlaylist { playlist: "spotify:playlist:mine".into(), uids: vec!["u1".into()] }], "bravo, not alpha");
        // a row another Client removed while its menu was open: nothing happens, and the bar says why
        app.open_row_menu(0, None);
        app.removed_from_playlist("spotify:playlist:mine", &["u2".into()], true);
        let remove = menu_labels(&app).iter().position(|l| l == "Remove from this playlist").unwrap();
        app.menu_run(remove);
        assert!(sent(&mut rx).is_empty());
        assert!(app.toast.as_ref().unwrap().0.contains("isn't in the list any more"), "{:?}", app.toast);
    }

    #[test]
    fn rows_are_dragged_or_nudged_into_place_and_moved_back_if_refused() {
        use crate::app::Hit;
        use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use singularity_proto::{TrackPage, TrackRow};
        let (mut app, mut rx) = app();
        let row = |n: usize| TrackRow { uri: format!("t{n}"), name: format!("Song {n}"), uid: Some(format!("u{n}")), playable: true, ..Default::default() };
        app.open("spotify:playlist:mine", "Mine", "", "playlist");
        app.track_page(TrackPage { uri: "spotify:playlist:mine".into(), offset: 0, total: 5, tracks: (0..5).map(row).collect(), header: None });
        sent(&mut rx);
        let draw = |app: &mut App| {
            let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 40)).unwrap();
            t.draw(|f| crate::ui::frame(f, app)).unwrap();
            t.backend().buffer().clone()
        };
        let uids = |app: &App| app.open.list("spotify:playlist:mine").unwrap().rows().iter().map(|r| r.uid.clone().unwrap()).collect::<Vec<_>>();
        draw(&mut app);
        let y = |app: &App, k: usize| app.hit_rect(&Hit::Track(k)).unwrap().y;
        // press row 0, drag down onto row 3: the preview shows it there before the drop
        let id = app.open.id_at(app.page.list().unwrap(), 0).unwrap();
        app.gesture = Some(Gesture::Row(RowPress { id, drag: None }));
        let (y0, y3) = (y(&app, 0), y(&app, 3));
        app.drag_row_to(y0);
        assert!(app.gesture.row().unwrap().drag.is_none(), "a shaky click isn't a drag");
        app.drag_row_to(y3);
        let screen = draw(&mut app);
        let line = |b: &ratatui::buffer::Buffer, yy: u16| (0..b.area.width).map(|x| b[(x, yy)].symbol().to_string()).collect::<String>();
        assert!(line(&screen, y3).contains("Song 0"), "{}", line(&screen, y3));
        assert!(sent(&mut rx).is_empty(), "nothing sent while dragging");
        let Some(Gesture::Row(r)) = app.gesture.take() else { panic!("the row is held") };
        app.drop_row(r);
        assert_eq!(sent(&mut rx), vec![Command::MoveInPlaylist { playlist: "spotify:playlist:mine".into(), uids: vec!["u0".into()], before: Some("u4".into()), after: None }]);
        assert_eq!(uids(&app), vec!["u1", "u2", "u3", "u0", "u4"]);
        // Alt+↓ on the last-but-one: to the end, anchored after the last
        app.focus_on(crate::layout::Widget::Home);
        app.list_view_mut().unwrap().sel = 3;
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT));
        assert_eq!(sent(&mut rx), vec![Command::MoveInPlaylist { playlist: "spotify:playlist:mine".into(), uids: vec!["u0".into()], before: None, after: Some("u4".into()) }]);
        assert_eq!(uids(&app), vec!["u1", "u2", "u3", "u4", "u0"]);
        // the first answer only counts down; the refused second puts it back where the first move took it from
        app.moved_in_playlist("spotify:playlist:mine", &["u0".into()], true);
        assert!(sent(&mut rx).is_empty(), "no refetch for our own move");
        app.moved_in_playlist("spotify:playlist:mine", &["u0".into()], false);
        assert_eq!(uids(&app), vec!["u0", "u1", "u2", "u3", "u4"]);
        // a sorted view says why instead
        app.list_view_mut().unwrap().sort = Some((crate::tracks::Col::Title, false));
        app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT));
        assert!(app.toast.as_ref().unwrap().0.contains("Clear the sort"));
        assert!(sent(&mut rx).is_empty());
    }

    #[test]
    fn the_wheel_moves_the_add_picker_not_the_list_behind() {
        use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
        let (mut app, _rx) = app();
        for n in 0..30 {
            app.library.as_mut().unwrap().items.push(item(&format!("spotify:playlist:p{n}"), &format!("List {n}"), true));
        }
        app.ask_add(vec!["spotify:track:t".into()], "Song");
        let draw = |app: &mut App| {
            let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 48)).unwrap();
            t.draw(|f| crate::ui::frame(f, app)).unwrap();
        };
        draw(&mut app);
        // the highlight moves a row a notch (Q279), and the list follows it
        let wheel = |app: &mut App, kind, modifiers| app.pointer(MouseEvent { kind, column: 60, row: 10, modifiers }, 60.0, false);
        for _ in 0..3 {
            wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::NONE);
        }
        assert_eq!(app.adding().unwrap().sel, 3);
        wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::SHIFT);
        assert_eq!(app.adding().unwrap().sel, 13, "Shift: ten rows");
        wheel(&mut app, MouseEventKind::ScrollUp, KeyModifiers::NONE);
        assert_eq!(app.adding().unwrap().sel, 12);
        for _ in 0..50 {
            wheel(&mut app, MouseEventKind::ScrollDown, KeyModifiers::NONE);
        }
        draw(&mut app);
        let room = app.adding_rows().len();
        assert_eq!(app.adding().unwrap().sel, room - 1, "stops at the end");
        assert!(app.hits.iter().any(|(_, h)| *h == crate::app::Hit::AddPick(room - 1)), "the highlight shows");
    }
}
