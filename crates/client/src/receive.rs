//! The one way Daemon events enter the Client (D82): `main` and tests alike call [`App::receive`], so what an event
//! does is tested where it happens. Nothing here touches the terminal or starts a program: what the main loop does
//! for an event (opening the pairing page) is left for it in a field, like the clipboard.

use crate::app::{App, Link};
use crate::conn::ConnEvent;
use singularity_proto::{CatalogueStatus, DaemonMsg, EngineStatus, Event};

impl App {
    /// A Daemon event, or a change in the connection.
    pub fn receive(&mut self, ev: ConnEvent) {
        // demo mode (D90): what this Client may show, before anything reads it
        let ev = match (ev, self.demo.as_mut()) {
            (ConnEvent::Msg(DaemonMsg::Event(e)), Some(d)) => ConnEvent::Msg(DaemonMsg::Event(d.scrub(e))),
            (ev, _) => ev,
        };
        match ev {
            ConnEvent::Connecting => {}
            ConnEvent::Updating => self.say("Updating singularityd…"),
            ConnEvent::Disconnected => self.link = Link::Connecting,
            ConnEvent::Connected { daemon_version, engine, demo, account } => {
                // demo mode: the saved login's name is redacted from the start (errors come before the login is
                // Ready); a Daemon that didn't confirm demo mode would show the real stats, so none show
                if let Some(d) = self.demo.as_mut() {
                    d.redactor.learn(&account, "user");
                    d.confirmed = demo;
                    d.reconnected();
                    if !demo {
                        self.listening = None;
                        self.stats.clear();
                    }
                }
                self.link = Link::Connected { version: daemon_version };
                self.engine_kind = engine;
                self.peeks.connected();
                self.on_connected();
            }
            ConnEvent::Incompatible(m) => {
                self.say(m.clone());
                self.link = Link::Incompatible(m);
            }
            ConnEvent::Msg(DaemonMsg::Event(Event::Engine(s))) => {
                self.setup.engine_was_ready |= matches!(s, EngineStatus::Ready { .. });
                self.engine = Some(s);
            }
            ConnEvent::Msg(DaemonMsg::Event(Event::Playback(p))) => self.playback_event(p),
            ConnEvent::Msg(DaemonMsg::Event(Event::Error { message })) => self.say(message),
            ConnEvent::Msg(DaemonMsg::Event(Event::NoAudioPermission { player })) => self.want_audio_ask(player),
            ConnEvent::Msg(DaemonMsg::Event(Event::Catalogue(c))) => {
                if let CatalogueStatus::LoginPending { url, .. } = &c
                    && !matches!(self.catalogue, Some(CatalogueStatus::LoginPending { .. }))
                {
                    self.login_hidden = false;
                    // the main loop opens the pairing page in the browser; not in demo mode, where it would show the
                    // account's name and picture on the recording (the link and code still show)
                    if self.demo.is_none() {
                        self.open_url = Some(url.clone());
                    }
                }
                self.account_said(&c);
                self.catalogue = Some(c);
            }
            // demo mode: Home waits for the library, the Demo set it's built from
            ConnEvent::Msg(DaemonMsg::Event(Event::Home(_))) if self.demo.as_ref().is_some_and(|d| !d.knows_library()) => {}
            ConnEvent::Msg(DaemonMsg::Event(Event::Home(h))) => {
                // the selection stays on its Card (#23)
                if let Some(old) = &self.home {
                    self.home_view.refeed(old, &h);
                }
                self.home = Some(h);
            }
            ConnEvent::Msg(DaemonMsg::Event(Event::Library(l))) => self.change_library(|lib| *lib = Some(l)),
            ConnEvent::Msg(DaemonMsg::Event(Event::PlaylistCreated { uri, name })) => {
                // demo mode: a playlist this Client made in this session stays in the library
                if self.asked_to_create(&name)
                    && let Some(d) = self.demo.as_mut()
                {
                    d.created(&uri);
                    if let Some(l) = d.library_again() {
                        self.change_library(|lib| *lib = Some(l));
                    }
                }
                self.playlist_created(&uri, &name)
            }
            ConnEvent::Msg(DaemonMsg::Event(Event::AddedToPlaylist { playlist, name, uris, outcome })) => self.added_to_playlist(&playlist, &name, uris, outcome),
            ConnEvent::Msg(DaemonMsg::Event(Event::PlaylistCoverSet { playlist, ok })) => self.cover_set(&playlist, ok),
            ConnEvent::Msg(DaemonMsg::Event(Event::MovedInPlaylist { playlist, uids, ok })) => self.moved_in_playlist(&playlist, &uids, ok),
            ConnEvent::Msg(DaemonMsg::Event(Event::RemovedFromPlaylist { playlist, uids, ok })) => self.removed_from_playlist(&playlist, &uids, ok),
            ConnEvent::Msg(DaemonMsg::Event(Event::PlaylistEdited { uri, name, description, ok })) => self.playlist_edited(&uri, &name, &description, ok),
            ConnEvent::Msg(DaemonMsg::Event(Event::Tracks(p))) => self.track_page(p),
            ConnEvent::Msg(DaemonMsg::Event(Event::Spectrum(f))) => {
                // the setup's audio check passes once real sound comes through
                if f.level > 20 {
                    self.setup.heard = true;
                }
                self.osc.bands(f.level > 0 && self.layout.has(crate::pane::Widget::Scope));
                self.meters.push(f);
            }
            ConnEvent::Msg(DaemonMsg::Event(Event::Scope(f))) => self.osc.samples(&f),
            ConnEvent::Msg(DaemonMsg::Event(Event::Stream(s))) => self.stream = Some(s),
            ConnEvent::Msg(DaemonMsg::Event(Event::Delivery(d))) => self.delivery_event(d),
            ConnEvent::Msg(DaemonMsg::Event(Event::Health(h))) => self.health = Some(h),
            ConnEvent::Msg(DaemonMsg::Event(Event::Artist(p))) => self.artist_page(p),
            ConnEvent::Msg(DaemonMsg::Event(Event::Peeked { uri, tracks, artist })) => self.peeks.answer(&uri, tracks, artist),
            ConnEvent::Msg(DaemonMsg::Event(Event::PageFailed { uri })) => self.page_failed(uri),
            ConnEvent::Msg(DaemonMsg::Event(Event::EpisodeShow { episode, show })) => self.episode_show(episode, show),
            ConnEvent::Msg(DaemonMsg::Event(Event::Devices { devices })) => self.devices_event(devices),
            ConnEvent::Msg(DaemonMsg::Event(Event::Jam { jam })) => self.jam = jam,
            ConnEvent::Msg(DaemonMsg::Event(Event::Search(r))) => {
                self.search.receive(r);
            }
            ConnEvent::Msg(DaemonMsg::Event(Event::Lyrics(l))) => self.lyrics_event(l),
            ConnEvent::Msg(DaemonMsg::Event(Event::Notice { message })) => self.say(message),
            ConnEvent::Msg(DaemonMsg::Event(Event::Saved { entries })) => self.saved_event(entries),
            // demo mode with a Daemon that didn't confirm it: these would be the real log's
            ConnEvent::Msg(DaemonMsg::Event(Event::Listening(_) | Event::Stats(_))) if self.demo.as_ref().is_some_and(|d| !d.confirmed) => {}
            ConnEvent::Msg(DaemonMsg::Event(Event::Listening(s))) => {
                self.listening = Some(s);
                // a Play was logged (or old plays got their links): stats on screen ask again
                self.refresh_stats();
            }
            ConnEvent::Msg(DaemonMsg::Event(Event::Stats(s))) => {
                self.stats.insert(s.period, s);
            }
            ConnEvent::Msg(_) => {}
        }
        self.demo_follow_up();
    }

    /// Whose login it is, as the Catalogue says it: another account's lists, hearts and artist pages aren't shown to
    /// this one. A logout takes Home and the library too; with another account's `Ready` those two are its own already
    /// (they come just before it). Anything else (`Unavailable`, a login under way) isn't a logout.
    fn account_said(&mut self, c: &CatalogueStatus) {
        let now = match c {
            CatalogueStatus::LoggedOut => None,
            CatalogueStatus::Ready { username, .. } => Some(username.clone()),
            _ => return,
        };
        let was = std::mem::replace(&mut self.account, now);
        if self.account.is_none() {
            self.change_library(|lib| *lib = None);
            self.home = None;
            self.home_view = Default::default();
        } else if was.is_none() || was == self.account {
            return;
        }
        self.forget_pages();
        self.saved = Default::default();
    }

    /// Every frame, in demo mode: Home's looks that went unanswered for a while are given up on (#170: a Daemon older
    /// than `Peek` never answers), and what waited for them goes ahead.
    pub(crate) fn demo_tick(&mut self) {
        if self.demo.as_mut().is_some_and(|d| d.give_up_looks(std::time::Instant::now())) {
            self.demo_follow_up();
        }
    }

    /// Demo mode (Q155–Q157): Home and the player again when what decides them came (the library, a Demo playlist's
    /// songs, an artist's picture), what Home still needs looked at, and the track shown as playing for the Daemon.
    fn demo_follow_up(&mut self) {
        let Some(up) = self.demo.as_mut().map(|d| d.follow_up()) else { return };
        if let Some(h) = up.home {
            // the selection stays on its Card (#23)
            if let Some(old) = &self.home {
                self.home_view.refeed(old, &h);
            }
            self.home = Some(h);
        }
        if let Some(p) = up.playback {
            self.playback_event(p);
        }
        for c in up.send {
            self.send(c);
        }
        // (told only while connected, and remembered only once it went: a reconnect tells it again)
        if let Some(uri) = up.shown
            && matches!(self.link, crate::app::Link::Connected { .. })
            && self.send_ok(singularity_proto::Command::ShownInDemo { uri: uri.clone() })
            && let Some(d) = self.demo.as_mut()
        {
            d.reported(&uri);
        }
    }
}

#[cfg(test)]
impl App {
    /// A Daemon event, as `receive` gets it (tests).
    pub fn hear(&mut self, e: Event) {
        self.receive(ConnEvent::Msg(DaemonMsg::Event(e)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use singularity_proto::{Card, Command, EngineKind, HomeFeed, Library, LibraryItem, SavedFlag, Shelf, TrackPage, TrackRow};

    fn event(e: Event) -> ConnEvent {
        ConnEvent::Msg(DaemonMsg::Event(e))
    }

    #[test]
    fn connecting_and_losing_the_daemon_shows_on_the_link() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let mut app = App::new(Some(tx));
        app.receive(ConnEvent::Connected { daemon_version: "1.2.3".into(), engine: EngineKind::Librespot, demo: false, account: String::new() });
        assert_eq!(app.link, Link::Connected { version: "1.2.3".into() });
        assert_eq!(app.engine_kind, EngineKind::Librespot);
        assert!(std::iter::from_fn(|| rx.try_recv().ok()).any(|c| c == Command::GetListening), "connected: asks for the listening log");
        app.receive(ConnEvent::Disconnected);
        assert_eq!(app.link, Link::Connecting);
    }

    /// The pairing page opens once per login, by the main loop: never from inside `receive`, so a test can't open a
    /// browser.
    #[test]
    fn a_pending_login_asks_the_main_loop_to_open_its_page_once() {
        let mut app = App::new(None);
        let pending = || event(Event::Catalogue(CatalogueStatus::LoginPending { url: "https://example.invalid/pair".into(), code: "ABCD".into() }));
        app.receive(pending());
        assert_eq!(app.open_url.take().as_deref(), Some("https://example.invalid/pair"));
        app.receive(pending());
        assert_eq!(app.open_url, None, "still the same login: not opened again");
        assert!(matches!(app.catalogue, Some(CatalogueStatus::LoginPending { .. })));
    }

    fn ready(name: &str) -> Event {
        Event::Catalogue(CatalogueStatus::Ready { username: name.into(), country: "SE".into(), premium: true })
    }

    fn home_and_library(whose: &str) -> [Event; 2] {
        let card = Card { uri: format!("spotify:album:{whose}"), name: whose.into(), subtitle: String::new(), image_url: None, kind: "album".into() };
        let item = |uri: &str, name: &str, kind: &str| LibraryItem { uri: uri.into(), name: name.into(), subtitle: String::new(), kind: kind.into(), image_url: None, depth: 0, own: true, authors: vec![] };
        [
            Event::Home(HomeFeed { fetched_unix_ms: 1, shelves: vec![Shelf { id: "s".into(), title: "S".into(), kind: "shelf".into(), cards: vec![card] }] }),
            Event::Library(Library { items: vec![item("spotify:collection", "Liked Songs", "liked"), item(&format!("spotify:playlist:{whose}"), whose, "playlist")] }),
        ]
    }

    /// "ann" logged in, Liked Songs (one song, liked) and an artist page opened, then `left` on screen.
    fn anns(left: &str) -> (App, tokio::sync::mpsc::Receiver<Command>) {
        let (tx, rx) = tokio::sync::mpsc::channel(256);
        let mut app = App::new(Some(tx));
        app.receive(ConnEvent::Connected { daemon_version: "1".into(), engine: EngineKind::Librespot, demo: false, account: String::new() });
        home_and_library("ann").into_iter().for_each(|e| app.hear(e));
        app.hear(ready("ann"));
        app.open("spotify:artist:x", "X", "", "artist");
        app.hear(Event::Artist(singularity_proto::ArtistPage { uri: "spotify:artist:x".into(), name: "X".into(), ..Default::default() }));
        app.open(crate::tracks::LIKED, "Liked Songs", "", "liked");
        app.hear(Event::Tracks(TrackPage { uri: crate::tracks::LIKED.into(), offset: 0, total: 1, tracks: vec![TrackRow { uri: "spotify:track:1".into(), name: "One".into(), ..Default::default() }], header: None }));
        app.hear(Event::Saved { entries: vec![SavedFlag { uri: "spotify:album:1".into(), saved: true }] });
        if left == "Home" {
            app.run(crate::app::Action::GoHome);
        }
        (app, rx)
    }

    fn asks(app: &mut App, rx: &mut tokio::sync::mpsc::Receiver<Command>, kind: &str, uri: &str) -> bool {
        while rx.try_recv().is_ok() {}
        app.open(uri, "", "", kind);
        std::iter::from_fn(|| rx.try_recv().ok()).any(|c| matches!(c, Command::GetTracks { uri: u } | Command::GetArtist { uri: u } if u == uri))
    }

    fn knows_ann(app: &App) -> bool {
        app.open.has(crate::tracks::LIKED) || app.is_saved("spotify:track:1").is_some() || app.is_saved("spotify:album:1").is_some()
    }

    fn connected() -> ConnEvent {
        ConnEvent::Connected { daemon_version: "1".into(), engine: EngineKind::Librespot, demo: false, account: String::new() }
    }

    fn screen(app: &mut App) -> String {
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 48)).unwrap();
        t.draw(|f| crate::ui::frame(f, app)).unwrap();
        let b = t.backend().buffer();
        (0..48).map(|y| (0..160).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
    }

    /// Two songs of `total` in Liked Songs.
    fn two_of(total: u32) -> Event {
        let row = |n: u32| TrackRow { uri: format!("spotify:track:{n}"), name: format!("Song {n}"), ..Default::default() };
        Event::Tracks(TrackPage { uri: crate::tracks::LIKED.into(), offset: 0, total, tracks: vec![row(1), row(2)], header: None })
    }

    fn sent(rx: &mut tokio::sync::mpsc::Receiver<Command>) -> Vec<Command> {
        std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, Command::GetTracks { .. } | Command::GetArtist { .. } | Command::Search { .. })).collect()
    }

    /// The Daemon goes before its answer (or the rest of it) is here: the page on screen is asked for again once it is
    /// back. One that is complete isn't.
    #[test]
    fn a_reconnect_asks_again_for_the_page_that_was_loading() {
        let liked = || Command::GetTracks { uri: crate::tracks::LIKED.into() };
        for (came, again) in [(None, vec![liked()]), (Some(two_of(250)), vec![liked()]), (Some(two_of(2)), vec![])] {
            let (tx, mut rx) = tokio::sync::mpsc::channel(64);
            let mut app = App::new(Some(tx));
            app.receive(connected());
            app.open(crate::tracks::LIKED, "Liked Songs", "", "liked");
            let partial = came.is_some() && !again.is_empty();
            came.into_iter().for_each(|e| app.hear(e));
            sent(&mut rx);
            app.receive(ConnEvent::Disconnected);
            app.receive(connected());
            assert_eq!(sent(&mut rx), again);
            assert!(!partial || !app.open.has(crate::tracks::LIKED), "the partial list went: pages are placed by offset");
        }
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let mut app = App::new(Some(tx));
        app.receive(connected());
        app.open("spotify:artist:x", "X", "", "artist");
        app.receive(ConnEvent::Disconnected);
        sent(&mut rx);
        app.receive(connected());
        assert_eq!(sent(&mut rx), [Command::GetArtist { uri: "spotify:artist:x".into() }]);
        // a search still out
        app.run(crate::app::Action::Search);
        app.search.type_text("moon");
        app.search.submit();
        app.tick();
        assert_eq!(sent(&mut rx), [Command::Search { query: "moon".into() }]);
        app.receive(ConnEvent::Disconnected);
        app.receive(connected());
        app.tick();
        assert_eq!(sent(&mut rx), [Command::Search { query: "moon".into() }]);
    }

    #[test]
    fn a_page_that_failed_says_so_until_its_opened_again() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let mut app = App::new(Some(tx));
        app.receive(connected());
        for (uri, kind) in [(crate::tracks::LIKED, "liked"), ("spotify:artist:x", "artist")] {
            app.open(uri, "X", "", kind);
            assert!(screen(&mut app).contains("loading…"), "{kind}");
            app.hear(Event::PageFailed { uri: uri.into() });
            let s = screen(&mut app);
            assert!(!s.contains("loading…") && s.contains("loading failed"), "{kind}:\n{s}");
            sent(&mut rx);
            app.open(uri, "X", "", kind);
            assert_eq!(sent(&mut rx).len(), 1, "{kind}: asked for again");
            assert!(screen(&mut app).contains("loading…"), "{kind}");
        }
        // the pages after the first failed: what came stays
        app.open(crate::tracks::LIKED, "Liked Songs", "", "liked");
        app.hear(two_of(250));
        app.hear(Event::PageFailed { uri: crate::tracks::LIKED.into() });
        let s = screen(&mut app);
        assert!(s.contains("250 songs · loading failed at 2/250") && s.contains("Song 2"), "{s}");
    }

    #[test]
    fn a_logout_takes_the_accounts_pages_hearts_home_and_library() {
        for left in ["Home", "Liked Songs"] {
            let (mut app, mut rx) = anns(left);
            app.hear(Event::Catalogue(CatalogueStatus::LoggedOut));
            assert!(!knows_ann(&app) && app.home.is_none() && app.library.is_none(), "{left}");
            assert_eq!(app.current_page(), crate::app::PageName::Home, "{left}: no page of the old account is left on screen");
            assert!(app.back.is_empty() && app.forward.is_empty(), "nor to go back to");
            // the next account's Home and library come before its Ready
            home_and_library("bob").into_iter().for_each(|e| app.hear(e));
            app.hear(ready("bob"));
            assert!(app.home.is_some() && app.library.as_ref().is_some_and(|l| l.items[1].name == "bob"));
            assert!(asks(&mut app, &mut rx, "liked", crate::tracks::LIKED) && asks(&mut app, &mut rx, "artist", "spotify:artist:x"), "asked for bob");
        }
    }

    #[test]
    fn another_account_without_a_logout_keeps_only_its_own_home_and_library() {
        let (mut app, mut rx) = anns("Liked Songs");
        home_and_library("bob").into_iter().for_each(|e| app.hear(e));
        app.hear(ready("bob"));
        assert!(!knows_ann(&app));
        assert!(app.home.is_some() && app.library.as_ref().is_some_and(|l| l.items[1].name == "bob"), "they came just before");
        assert!(asks(&mut app, &mut rx, "liked", crate::tracks::LIKED));
    }

    #[test]
    fn the_same_account_again_or_an_outage_forgets_nothing() {
        let (mut app, mut rx) = anns("Home");
        app.hear(Event::Catalogue(CatalogueStatus::Unavailable { message: "no network".into() }));
        app.hear(Event::Catalogue(CatalogueStatus::Connecting));
        app.hear(ready("ann"));
        assert!(knows_ann(&app) && app.home.is_some() && app.library.is_some());
        assert!(!asks(&mut app, &mut rx, "liked", crate::tracks::LIKED));
    }

    #[test]
    fn an_engine_that_was_ready_once_is_remembered_by_the_setup() {
        let mut app = App::new(None);
        app.receive(event(Event::Engine(EngineStatus::Ready { device_name: "d".into(), active: true, version: "v".into(), expires_in_days: None })));
        app.receive(event(Event::Engine(EngineStatus::Failed { message: "gone".into() })));
        assert!(app.setup.engine_was_ready);
        assert_eq!(app.engine, Some(EngineStatus::Failed { message: "gone".into() }));
    }
}
