//! Every Widget and every page of the main Pane, holding more than fits in a small Pane, under the wheel.

use super::Widget;
use crate::app::{Action, App, Hit, Link, Page};
use crate::layout::{Axis, Node, Size};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;
use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use singularity_proto::{Card, HomeFeed, Item, LibraryItem, LyricLine, Lyrics, PlayStatus, QueueEntry, SearchResults, Shelf, StatsPeriod, StatsRow, TrackPage, TrackRow};

/// The screen: the smallest that isn't the mini-player, give or take, so every Pane is short.
const W: u16 = 100;
const H: u16 = 22;

fn app() -> App {
    let (tx, rx) = tokio::sync::mpsc::channel(4096);
    std::mem::forget(rx);
    let mut app = App::new(Some(tx));
    app.link = Link::Connected { version: "test".into() };
    app.playback.item = Some(Item { uri: "spotify:track:s".into(), name: "Song".into(), duration_ms: 200_000, ..Default::default() });
    // paused: nothing that follows the song moves by itself between frames
    app.playback.status = PlayStatus::Paused;
    app.playback.position_ms = 61_000;
    app.playback.timestamp_ms = singularity_proto::now_ms();
    app
}

fn render(app: &mut App) -> Buffer {
    let mut t = Terminal::new(TestBackend::new(W, H)).unwrap();
    t.draw(|f| crate::ui::frame(f, app)).unwrap();
    t.backend().buffer().clone()
}

type Buffer = ratatui::buffer::Buffer;

fn text(buf: &Buffer, r: Rect) -> String {
    (r.y..r.bottom()).map(|y| (r.x..r.right()).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

fn cells(buf: &Buffer, r: Rect) -> Vec<Cell> {
    (r.y..r.bottom()).flat_map(|y| (r.x..r.right()).map(move |x| (x, y))).map(|(x, y)| buf[(x, y)].clone()).collect()
}

/// The rectangle of the Pane showing `w`, where the Screen plan has it now.
fn pane(app: &App, w: Widget) -> Rect {
    app.layout.pane_of(w).and_then(|id| app.plan().pane(id).map(|p| p.rect)).unwrap_or_else(|| panic!("no Pane shows {w}"))
}

fn wheel(app: &mut App, kind: MouseEventKind, x: u16, y: u16, notches: usize) {
    for _ in 0..notches {
        app.pointer(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64 + 0.5, false);
    }
}

fn row(i: usize, kind: &str) -> TrackRow {
    TrackRow { uri: format!("spotify:{kind}:r{i}"), name: format!("Row number {i}"), artists: vec!["Nova Drift".into()], album: "Album".into(), duration_ms: 180_000, playable: true, ..Default::default() }
}

fn card(i: usize, kind: &str) -> Card {
    Card { uri: format!("spotify:{kind}:c{i}"), name: format!("Card {i}"), subtitle: "Nova Drift".into(), image_url: None, kind: kind.into() }
}

fn lyrics(app: &mut App, synced: bool) {
    let lines = (0..120u64).map(|i| LyricLine { start_ms: 1_000 + i * 3_000, text: format!("Line number {i} of the song"), ..Default::default() }).collect();
    app.lyrics_event(Lyrics { uri: "spotify:track:s".into(), synced, lines, source: "LRCLIB".into(), ..Default::default() });
}

fn stats(period: StatsPeriod) -> singularity_proto::Stats {
    let r = |kind: &str, i: usize| StatsRow { name: format!("{kind} {i}"), uri: Some(format!("spotify:{kind}:{i}")), track_uri: format!("spotify:track:t{i}"), subtitle: "Nova Drift".into(), minutes: 300 - i as u32 * 5, plays: 40, all_time_plays: 90 };
    singularity_proto::Stats {
        period,
        minutes: 1234,
        plays: 321,
        by_hour: vec![10; 24],
        top_artists: (0..40).map(|i| r("artist", i)).collect(),
        top_tracks: (0..40).map(|i| r("track", i)).collect(),
        top_albums: (0..40).map(|i| r("album", i)).collect(),
        ..Default::default()
    }
}

/// One thing to wheel: what it is, how to set it up, and how many notches in a row each move it (0: nothing to
/// scroll there). A list's view moves a row a notch (D86), so a list moves as many notches as it has rows that don't
/// fit.
struct Case {
    what: &'static str,
    set: fn(&mut App),
    moves: usize,
}

/// What each Widget holds that doesn't fit, as cases. No catch-all arm: a new Widget needs its cases here.
fn cases(w: Widget) -> Vec<Case> {
    let still = |what| vec![Case { what, set: |_| {}, moves: 0 }];
    match w {
        // the main Pane's pages have cases of their own (`pages`)
        Widget::Home => vec![],
        Widget::Library => vec![Case {
            what: "a long library",
            set: |app| {
                let item = |n: usize| LibraryItem { uri: format!("spotify:playlist:p{n}"), name: format!("Playlist {n}"), subtitle: "Playlist".into(), kind: "playlist".into(), image_url: None, depth: 0, own: false, authors: vec![] };
                app.hear(singularity_proto::Event::Library(singularity_proto::Library { items: (0..60).map(item).collect() }));
            },
            moves: 20,
        }],
        Widget::Queue => vec![Case {
            what: "a long queue",
            set: |app| {
                app.playback.queue = (0..40).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Queued {i}"), duration_ms: 150_000, ..Default::default() }, source: "queue".into(), uid: format!("u{i}") }).collect();
            },
            moves: 20,
        }],
        Widget::Lyrics => vec![Case { what: "synced lyrics", set: |app| lyrics(app, true), moves: 12 }, Case { what: "unsynced lyrics", set: |app| lyrics(app, false), moves: 12 }],
        Widget::Karaoke => vec![Case { what: "karaoke, synced: the line being sung", set: |app| lyrics(app, true), moves: 0 }, Case { what: "karaoke, unsynced: the whole text", set: |app| lyrics(app, false), moves: 12 }],
        Widget::TopWeek => vec![
            Case {
                what: "top this week (tracks)",
                set: |app| {
                    app.stats.insert(StatsPeriod::Week, stats(StatsPeriod::Week));
                    app.top_week_tracks = true;
                },
                moves: 20,
            },
            Case { what: "top this week (artists)", set: |app| drop(app.stats.insert(StatsPeriod::Week, stats(StatsPeriod::Week))), moves: 20 },
        ],
        Widget::Stream => still("stream"),
        Widget::NowPlaying => still("now playing"),
        Widget::Top => still("top"),
        Widget::Listening => still("listening"),
        Widget::Today => still("today"),
        Widget::Marquee => still("marquee"),
        Widget::Glow => still("glow"),
        Widget::Fft => still("fft"),
        Widget::Loudness => still("loudness"),
        Widget::Levels => still("levels"),
        Widget::Scope => still("scope"),
        Widget::Rain => still("rain"),
        Widget::Starfield => still("starfield"),
        Widget::Well => still("well"),
        Widget::Hole => still("hole"),
        Widget::Unknown(_) => vec![],
    }
}

/// Which `Page` a case shows, as a number: no catch-all arm, so a new page needs cases in `pages`.
fn page_index(p: &Page) -> usize {
    match p {
        Page::Home => 0,
        Page::List { .. } => 1,
        Page::Artist(_) => 2,
        Page::Search => 3,
        Page::Stats(_) => 4,
        Page::Settings(_) => 5,
    }
}
const PAGES: usize = 6;

fn search(app: &mut App, chip: usize) {
    app.run(Action::Search);
    let s = app.searching_mut().unwrap();
    s.type_text("orbit");
    let cards = |kind: &str| (0..30).map(|i| card(i, kind)).collect::<Vec<_>>();
    s.receive(SearchResults {
        query: "orbit".into(),
        top: cards("album"),
        tracks: (0..30).map(|i| row(i, "track")).collect(),
        artists: cards("artist"),
        albums: cards("album"),
        playlists: cards("playlist"),
        podcasts: cards("show"),
        episodes: (0..30).map(|i| row(i, "episode")).collect(),
        audiobooks: cards("show"),
        ..Default::default()
    });
    s.set_chip(chip);
}

fn list(app: &mut App, uri: &str, header: Option<singularity_proto::ListHeader>) {
    app.open(uri, "A long list", "", "");
    let kind = if uri.contains(":show:") { "episode" } else { "track" };
    app.track_page(TrackPage { uri: uri.into(), offset: 0, total: 200, tracks: (0..200).map(|i| row(i, kind)).collect(), header });
}

/// Every page of the main Pane, holding more than fits.
fn pages() -> Vec<Case> {
    vec![
        Case {
            what: "Home's Shelves",
            set: |app| {
                let shelf = |s: usize| Shelf { id: String::new(), title: format!("Shelf {s}"), kind: "shelf".into(), cards: (0..12).map(|i| card(i, "album")).collect() };
                app.hear(singularity_proto::Event::Home(HomeFeed { fetched_unix_ms: 0, shelves: (0..8).map(shelf).collect() }));
            },
            moves: 20,
        },
        Case { what: "a playlist", set: |app| list(app, "spotify:playlist:p", None), moves: 20 },
        Case { what: "Liked Songs", set: |app| list(app, "spotify:collection", None), moves: 20 },
        Case { what: "a Show page", set: |app| list(app, "spotify:show:s", Some(Default::default())), moves: 20 },
        Case { what: "a Book page", set: |app| list(app, "spotify:show:b", Some(singularity_proto::ListHeader { book: true, ..Default::default() })), moves: 20 },
        Case {
            what: "an artist page",
            set: |app| {
                app.open("spotify:artist:a", "Nova Drift", "", "artist");
                let shelf = |s: usize| Shelf { id: String::new(), title: format!("Releases {s}"), kind: "shelf".into(), cards: (0..12).map(|i| card(i, "album")).collect() };
                let page = singularity_proto::ArtistPage { uri: "spotify:artist:a".into(), name: "Nova Drift".into(), top_tracks: (0..10).map(|i| row(i, "track")).collect(), shelves: (0..8).map(shelf).collect(), ..Default::default() };
                app.page.artist_mut().unwrap().set_page(page);
            },
            // ten popular tracks, four of them shown: six notches to the last
            moves: 6,
        },
        Case {
            what: "an artist page without Shelves",
            set: |app| {
                app.open("spotify:artist:a", "Nova Drift", "", "artist");
                let page = singularity_proto::ArtistPage { uri: "spotify:artist:a".into(), name: "Nova Drift".into(), top_tracks: (0..10).map(|i| row(i, "track")).collect(), ..Default::default() };
                app.page.artist_mut().unwrap().set_page(page);
            },
            moves: 6,
        },
        Case {
            what: "search: recent searches",
            set: |app| {
                app.search = crate::search::Search::with_recent((0..30).map(|i| format!("query {i}")).collect());
                app.run(Action::Search);
            },
            moves: 19,
        },
        // (a few songs above the Shelves)
        Case { what: "search: All", set: |app| search(app, 0), moves: 3 },
        Case { what: "search: Songs", set: |app| search(app, 1), moves: 19 },
        Case { what: "search: Artists", set: |app| search(app, 2), moves: 20 },
        Case { what: "search: Albums", set: |app| search(app, 3), moves: 20 },
        Case { what: "search: Playlists", set: |app| search(app, 4), moves: 20 },
        Case { what: "search: Podcasts", set: |app| search(app, 5), moves: 20 },
        Case { what: "search: Audiobooks", set: |app| search(app, 6), moves: 20 },
        Case {
            what: "the Stats page",
            set: |app| {
                app.run(Action::Stats);
                let p = app.page.stats().unwrap().period;
                app.stats.insert(p, stats(p));
            },
            moves: 20,
        },
        // from the first setting to the last
        Case { what: "the Settings page", set: |app| app.run(Action::Settings), moves: singularity_config::SETTINGS.len() - 1 },
    ]
}

/// The layout for `slot`: it beside Home (or the library beside Home), each half the screen.
fn layout(slot: Widget) -> Node {
    let other = if slot == Widget::Home { Widget::Library } else { Widget::Home };
    Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(other), Node::pane(slot))
}

/// Wheel `case` in the Pane showing `slot` at a few places; returns what went wrong.
fn check(slot: Widget, case: &Case) -> Vec<String> {
    let mut bad = vec![];
    let other = if slot == Widget::Home { Widget::Library } else { Widget::Home };
    // the top of the body, the middle, the bottom (the main Pane's pages have songs on top and Shelves below)
    for at in 0..3 {
        let mut app = app();
        app.layout = layout(slot).into();
        (case.set)(&mut app);
        app.focus_on(other);
        render(&mut app);
        let r = pane(&app, slot);
        let inner = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height.saturating_sub(2));
        let y = [inner.y + 4, inner.y + inner.height / 2, inner.bottom().saturating_sub(2)][at];
        let x = inner.x + inner.width / 3;
        let what = format!("{} in {slot} ({}x{} Pane), wheeled at row {}", case.what, r.width, r.height, y - inner.y);
        // the first notch focuses the Pane, as a click does (so a highlight shows)
        wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
        if case.moves == 0 {
            render(&mut app);
            continue;
        }
        if !app.is_focused(slot) {
            bad.push(format!("{what}: the wheel left the focus on {:?}", app.focused()));
        }
        // every notch moves it, all the way (a highlight that leaves the window, or a window that stops short, doesn't)
        let mut last = render(&mut app);
        for n in 2..=case.moves {
            wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
            let now = render(&mut app);
            if cells(&now, inner) == cells(&last, inner) {
                bad.push(format!("{what}: notch {n} down moved nothing\n{}", text(&now, inner)));
                break;
            }
            last = now;
        }
        wheel(&mut app, MouseEventKind::ScrollUp, x, y, 1);
        let up = render(&mut app);
        if cells(&up, inner) == cells(&last, inner) {
            bad.push(format!("{what}: a notch up moved nothing\n{}", text(&up, inner)));
        }
    }
    bad
}

/// The wheel over every Widget (`Widget::ALL`) and every page of the main Pane, each holding more than fits in a
/// short Pane, wherever the pointer is in it: what scrolls moves (and focuses its Pane), and comes back up.
#[test]
fn the_wheel_scrolls_every_widget_and_page_that_holds_more_than_fits() {
    let mut bad = vec![];
    for &w in Widget::ALL {
        for case in cases(w) {
            bad.extend(check(w, &case));
        }
    }
    let mut seen = [false; PAGES];
    for case in pages() {
        let mut app = app();
        (case.set)(&mut app);
        seen[page_index(&app.page)] = true;
        bad.extend(check(Widget::Home, &case));
    }
    assert!(seen.iter().all(|s| *s), "every page has a case: {seen:?}");
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

/// A big queue (#59: each song on two rows beside its cover): the pointer finds the song under either of its rows
/// (hover, click, right-click), and the wheel moves its highlight one song a notch, the list following, all the way.
#[test]
fn a_big_queues_two_row_songs_take_the_pointer_and_the_wheel_song_by_song() {
    use crate::app::{Popup, Target};
    use ratatui::crossterm::event::MouseButton;
    let (w, h) = (200, 48);
    let draw = |app: &mut App| {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| crate::ui::frame(f, app)).unwrap();
        t.backend().buffer().clone()
    };
    let mut app = app();
    app.layout = layout(Widget::Queue).into();
    app.playback.queue = (0..40).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Queued {i}"), artists: vec!["Nova Drift".into()], duration_ms: 150_000, ..Default::default() }, source: "queue".into(), uid: format!("u{i}") }).collect();
    app.focus_on(Widget::Home);
    draw(&mut app);
    let r = pane(&app, Widget::Queue);
    assert!(crate::queue::is_big(Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2)), "{r:?}");
    let row = |app: &App, i: usize| app.hit_rect(&Hit::QueueRow(i)).unwrap_or_else(|| panic!("song {i} isn't drawn"));
    // hover: both rows of each song shown are that song
    for i in 0..5 {
        let rr = row(&app, i);
        assert_eq!(rr.height, 2);
        for y in [rr.y, rr.y + 1] {
            assert_eq!(app.hit_at(rr.x + rr.width / 2, y), Some(Hit::QueueRow(i)), "song {i}, row {y}");
        }
    }
    // a click on a song's second row highlights that song; a right-click there opens its menu
    let rr = row(&app, 3);
    let press = |app: &mut App, b: MouseButton, x: u16, y: u16| {
        app.pointer(MouseEvent { kind: MouseEventKind::Down(b), column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64 + 0.5, false);
        app.pointer(MouseEvent { kind: MouseEventKind::Up(b), column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64 + 0.5, false);
    };
    press(&mut app, MouseButton::Left, rr.x + 20, rr.y + 1);
    assert_eq!((app.queue_view.sel, app.focused()), (3, Some(Widget::Queue)));
    draw(&mut app);
    let rr = row(&app, 2);
    press(&mut app, MouseButton::Right, rr.x + 20, rr.y + 1);
    match app.popup.as_ref() {
        Some(Popup::Menu(m)) => assert!(matches!(&m.target, Target::Queued { name, .. } if name == "Queued 2"), "{:?}", m.target),
        _ => panic!("no menu"),
    }
    app.popup = None;
    // the wheel: the list one song a notch, to its end, the highlight where it was (D86)
    app.queue_view.sel = 0;
    let mut last = draw(&mut app);
    let (x, y) = (r.x + r.width / 3, r.y + r.height / 2);
    let mut n = 0;
    while app.queue_view.top + app.queue_view.visible < 41 {
        wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
        let now = draw(&mut app);
        n += 1;
        assert_eq!((app.queue_view.sel, app.queue_view.top), (0, n), "a song a notch");
        assert!(cells(&now, r) != cells(&last, r), "notch {n} moved nothing");
        last = now;
        assert!(n < 40, "the wheel never reaches the end");
    }
    assert!(app.hits.iter().any(|(_, h)| *h == Hit::QueueRow(39)), "at the end, the last song shows");
    wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
    assert!(cells(&draw(&mut app), r) == cells(&last, r), "past the end");
    wheel(&mut app, MouseEventKind::ScrollUp, x, y, 1);
    assert!(cells(&draw(&mut app), r) != cells(&last, r), "a notch up moved nothing");
    assert_eq!((app.queue_view.sel, app.queue_view.top), (0, n - 1));
}

/// #148 (Q146): the library and queue popups (D87: their Panes' lists, where no Pane shows them) under the wheel as
/// over their Panes: the view a row a notch, notch by notch to its end, the highlight where it is, every notch
/// changing what the box shows; a notch up comes back a row.
#[test]
fn the_library_and_queue_popups_wheel_their_view_as_their_panes_do() {
    for (w, show) in [(Widget::Library, Action::ShowLibrary), (Widget::Queue, Action::ShowQueue)] {
        let mut app = app();
        (cases(w)[0].set)(&mut app);
        app.layout = Node::pane(Widget::Home).into();
        render(&mut app);
        app.run(show);
        let mut last = render(&mut app);
        let r = app.overlays.first().copied().unwrap_or_else(|| panic!("{w}: no popup"));
        let at = |app: &App| if w == Widget::Library { (app.sidebar.sel, app.sidebar.top) } else { (app.queue_view.sel, app.queue_view.top) };
        let (x, y) = (r.x + r.width / 3, r.y + r.height / 2);
        let mut n = 0;
        loop {
            wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
            let now = render(&mut app);
            if at(&app).1 == n {
                // its end: nothing moves
                assert!(cells(&now, r) == cells(&last, r), "{w}: past the end");
                break;
            }
            n += 1;
            assert_eq!(at(&app), (0, n), "{w}: notch {n}: the view a row, the highlight where it was");
            assert!(cells(&now, r) != cells(&last, r), "{w}: notch {n} moved nothing\n{}", text(&now, r));
            last = now;
            assert!(n < 100, "{w}: the wheel never reaches the end");
        }
        assert!(n >= 10, "{w}: the popup holds more than fits ({n} notches to its end)");
        wheel(&mut app, MouseEventKind::ScrollUp, x, y, 1);
        assert!(cells(&render(&mut app), r) != cells(&last, r), "{w}: a notch up moved nothing");
        assert_eq!(at(&app), (0, n - 1));
    }
}

/// Every Widget's name in a saved Design reads back as that Widget.
#[test]
fn every_widget_name_reads_back() {
    for &w in Widget::ALL {
        assert_eq!(Widget::of(w.name()), Some(w));
    }
}

/// Search in the smallest Homes (owner, after #55; review of #79): the songs and the Shelves take turns under the chips.
/// Notch by notch the wheel goes down the songs, on into the Shelves (several of them) to their end, and all the way
/// back up to the first song; every notch moves something, and only one highlight is ever live.
#[test]
fn a_short_homes_search_wheels_through_the_songs_and_every_shelf_and_back() {
    let (sw, sh) = crate::needs::smallest(Widget::Home);
    for (w, h) in [(sw, sh), (40, sh), (40, sh + 1)] {
        let mut app = app();
        app.layout = Node::split(Axis::Vertical, Size::Cells(h), Node::split(Axis::Horizontal, Size::Cells(w), Node::pane(Widget::Home), Node::pane(Widget::Library)), Node::pane(Widget::Queue)).into();
        search(&mut app, 0);
        // songs whose names still tell them apart in a 12-column row
        let s = app.searching_mut().unwrap();
        let cards = |kind: &str| (0..30).map(|i| card(i, kind)).collect::<Vec<_>>();
        let tracks = (0..30).map(|i| TrackRow { name: format!("S{i}"), ..row(i, "track") }).collect();
        s.receive(SearchResults { query: "orbit".into(), top: cards("album"), tracks, artists: cards("artist"), albums: cards("album"), playlists: cards("playlist"), ..Default::default() });
        render(&mut app);
        let r = pane(&app, Widget::Home);
        let inner = Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2);
        // over the first result row
        let (x, y) = (inner.x + 3, inner.y + 2);
        let what = format!("{w}x{h} Home");
        let one = |app: &App| app.searching().is_some_and(|s| !(s.track_sel.is_some() && s.shelves.sel.is_some()));
        let songs = app.searching().unwrap().songs();
        let mut last = render(&mut app);
        let (mut down, mut shelves_seen) = (0, false);
        loop {
            wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
            let now = render(&mut app);
            assert!(one(&app), "{what}: two highlights after notch {}", down + 1);
            if cells(&now, inner) == cells(&last, inner) {
                break;
            }
            shelves_seen |= app.searching().unwrap().showing_shelves();
            down += 1;
            last = now;
            assert!(down < 200, "{what}: the wheel never stops");
        }
        // every song, then the Shelves (more than a notch of them: several Shelves of Cards under All)
        assert!(shelves_seen && down > songs + 2, "{what}: {down} notches down\n{}", text(&last, inner));
        // up: every notch moves something until the first song shows again
        let mut up = 0;
        while !text(&last, inner).contains("S0 ") {
            wheel(&mut app, MouseEventKind::ScrollUp, x, y, 1);
            let now = render(&mut app);
            assert!(one(&app), "{what}: two highlights after notch {} up", up + 1);
            assert!(cells(&now, inner) != cells(&last, inner), "{what}: notch {} up moved nothing\n{}", up + 1, text(&now, inner));
            last = now;
            up += 1;
            assert!(up < 200, "{what}: the wheel never gets back to the first song");
        }
        assert!(up >= down - songs, "{what}: {up} notches up, {down} down");
    }
}

/// Reports as the terminal sends them (µs after the first, in one direction), through `term::WheelSteps` into the App
/// over (`x`, `y`), each group settled as the next frame would.
fn replay(app: &mut App, kind: MouseEventKind, x: u16, y: u16, reports: &[u64]) {
    use std::time::{Duration, Instant};
    let (mut steps, t) = (crate::term::WheelSteps::default(), Instant::now());
    let m = MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE };
    let mut out = vec![];
    for &us in reports {
        out.extend(steps.push(m, t + Duration::from_micros(us)));
    }
    out.extend(steps.settle(t + Duration::from_micros(reports.last().copied().unwrap_or(0)) + crate::term::WheelSteps::TOGETHER));
    for m in out {
        app.pointer(m, x as f64 + 0.5, false);
    }
}

/// D86 (#32): a touchpad's reports scroll a list a row each, a fast flick as far as its reports go, where a mouse
/// wheel's notch in Ghostty (three reports at once) stays one row; the highlight stays where it was throughout.
#[test]
fn a_touchpad_swipe_scrolls_a_row_a_report_and_a_wheel_notch_one_row() {
    let mut app = app();
    app.layout = layout(Widget::Home).into();
    list(&mut app, "spotify:playlist:p", None);
    render(&mut app);
    let r = pane(&app, Widget::Home);
    let (x, y) = (r.x + r.width / 3, r.y + r.height / 2);
    let top = |app: &App| app.list_view().unwrap().top;
    // five notches of a mouse wheel in Ghostty (`discrete:3`), 40 ms apart: five rows
    let notches: Vec<u64> = (0..5).flat_map(|i| [i * 40_000, i * 40_000 + 1, i * 40_000 + 2]).collect();
    replay(&mut app, MouseEventKind::ScrollDown, x, y, &notches);
    render(&mut app);
    assert_eq!(top(&app), 5);
    // the owner's fast flick (eleven reports in 44 ms, some at once): eleven rows
    let flick = [0, 0, 23_700, 23_700, 23_700, 30_400, 30_500, 43_300, 43_700, 43_800, 43_800];
    replay(&mut app, MouseEventKind::ScrollDown, x, y, &flick);
    render(&mut app);
    assert_eq!(top(&app), 16);
    // a slow drag back up (reports 30 to 400 ms apart): a row each
    let slow = [0, 66_900, 116_600, 250_300, 299_900, 334_100, 384_100, 467_400, 584_100, 684_200];
    replay(&mut app, MouseEventKind::ScrollUp, x, y, &slow);
    render(&mut app);
    assert_eq!(top(&app), 6);
    assert_eq!(app.list_view().unwrap().sel, 0, "the highlight stayed");
}

/// D86: the pointer moving over a row of a focused list highlights it (the row a click would pick); over a Pane that
/// isn't focused it changes nothing.
#[test]
fn the_pointer_over_a_focused_lists_row_highlights_it() {
    let mut app = app();
    app.layout = layout(Widget::Queue).into();
    list(&mut app, "spotify:playlist:p", None);
    app.playback.queue = (0..40).map(|i| QueueEntry { item: Item { uri: format!("spotify:track:q{i}"), name: format!("Queued {i}"), duration_ms: 150_000, ..Default::default() }, source: "queue".into(), uid: format!("u{i}") }).collect();
    app.focus_on(Widget::Home);
    render(&mut app);
    let at = |app: &App, h: Hit| app.hit_rect(&h).unwrap_or_else(|| panic!("{h:?} isn't drawn"));
    let hover = |app: &mut App, r: Rect| app.pointer(MouseEvent { kind: MouseEventKind::Moved, column: r.x + 2, row: r.y, modifiers: KeyModifiers::NONE }, r.x as f64 + 2.5, false);
    // the focused list: the row under the pointer
    let row = at(&app, Hit::Track(4));
    hover(&mut app, row);
    assert_eq!(app.list_view().unwrap().sel, 4);
    // after the wheel, the row now under the pointer once it moves
    wheel(&mut app, MouseEventKind::ScrollDown, row.x + 2, row.y, 3);
    render(&mut app);
    assert_eq!(app.list_view().unwrap().sel, 4, "the wheel left the highlight");
    hover(&mut app, row);
    assert_eq!(app.list_view().unwrap().sel, 7);
    // the queue isn't focused: nothing changes there
    let q = at(&app, Hit::QueueRow(3));
    hover(&mut app, q);
    assert_eq!((app.queue_view.sel, app.focused()), (0, Some(Widget::Home)));
    // focused, it lights the row there and changes nothing else (the queue's highlight isn't placed by it)
    app.focus_on(Widget::Queue);
    hover(&mut app, q);
    assert_eq!((app.queue_view.sel, app.queue_view.placed), (3, false));
}

/// D86: a track list the wheel took stays where it was put while its next pages arrive (a long list loading), the
/// highlight where it was; one the wheel hasn't taken keeps its highlight on its line, as before.
#[test]
fn a_wheeled_list_stays_put_while_its_pages_arrive() {
    let uri = "spotify:collection";
    let page = |from: usize, to: usize| TrackPage { uri: uri.into(), offset: from as u32, total: 200, tracks: (from..to).map(|i| row(i, "track")).collect(), header: None };
    let mut app = app();
    app.layout = layout(Widget::Home).into();
    app.open(uri, "Liked Songs", "", "");
    app.track_page(page(0, 50));
    render(&mut app);
    let r = pane(&app, Widget::Home);
    wheel(&mut app, MouseEventKind::ScrollDown, r.x + r.width / 3, r.y + r.height / 2, 10);
    render(&mut app);
    assert_eq!((app.list_view().unwrap().sel, app.list_view().unwrap().top), (0, 10));
    for from in [50, 100, 150] {
        app.track_page(page(from, from + 50));
        render(&mut app);
        let v = app.list_view().unwrap();
        assert_eq!((v.sel, v.top), (0, 10), "after the page from {from}");
    }
    // a key brings the view back to the highlight: then pages leave it there
    app.key(ratatui::crossterm::event::KeyEvent::new(ratatui::crossterm::event::KeyCode::Down, KeyModifiers::NONE));
    render(&mut app);
    assert_eq!((app.list_view().unwrap().sel, app.list_view().unwrap().top), (1, 0));
}

/// D86: a key that acts on the highlight brings the view back to it first; Enter on a highlight scrolled off screen
/// only brings it back (nothing plays unseen), the next Enter acts.
#[test]
fn a_key_brings_a_wheeled_view_back_to_the_highlight_first() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
    let (tx, mut rx) = tokio::sync::mpsc::channel(4096);
    let mut app = App::new(Some(tx));
    app.link = Link::Connected { version: "test".into() };
    let mut played = move || std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, singularity_proto::Command::PlayFrom { .. })).count();
    app.layout = layout(Widget::Home).into();
    list(&mut app, "spotify:playlist:p", None);
    render(&mut app);
    let r = pane(&app, Widget::Home);
    let (x, y) = (r.x + r.width / 3, r.y + r.height / 2);
    // ↑ on the first row moves nothing, but the view comes back
    wheel(&mut app, MouseEventKind::ScrollDown, x, y, 30);
    render(&mut app);
    assert_eq!(app.list_view().unwrap().top, 30);
    key(&mut app, KeyCode::Up);
    render(&mut app);
    assert_eq!((app.list_view().unwrap().sel, app.list_view().unwrap().top), (0, 0));
    // Enter with the highlight off screen: only back to it
    wheel(&mut app, MouseEventKind::ScrollDown, x, y, 30);
    render(&mut app);
    played();
    key(&mut app, KeyCode::Enter);
    render(&mut app);
    assert_eq!((app.list_view().unwrap().sel, app.list_view().unwrap().top), (0, 0));
    assert_eq!(played(), 0, "nothing played unseen");
    assert!(app.hits.iter().any(|(_, h)| *h == Hit::Track(0)), "the highlight shows");
    key(&mut app, KeyCode::Enter);
    assert_eq!(played(), 1, "the next Enter plays it");
    // the library too: the view comes back to its highlight
    let lib = pane(&app, Widget::Library);
    app.hear(singularity_proto::Event::Library(singularity_proto::Library { items: (0..60).map(|n| LibraryItem { uri: format!("spotify:playlist:p{n}"), name: format!("Playlist {n}"), subtitle: "Playlist".into(), kind: "playlist".into(), image_url: None, depth: 0, own: false, authors: vec![] }).collect() }));
    render(&mut app);
    wheel(&mut app, MouseEventKind::ScrollDown, lib.x + 3, lib.y + 4, 30);
    render(&mut app);
    assert!(app.sidebar.top > 0 && app.sidebar.sel == 0);
    key(&mut app, KeyCode::Up);
    render(&mut app);
    assert_eq!((app.sidebar.sel, app.sidebar.top), (0, 0));
}

/// D86, #148 (review): Backspace (a Mac's delete key) removes the highlighted queued song and → opens the highlighted
/// library row; on a highlight the wheel scrolled out of view each only brings it back, in the Panes and in their
/// popups alike. The next press acts.
#[test]
fn backspace_and_right_on_an_unseen_highlight_only_bring_it_back() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    for popup in [false, true] {
        let (tx, mut rx) = tokio::sync::mpsc::channel(4096);
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "test".into() };
        let mut removed = move || std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, singularity_proto::Command::RemoveFromQueue { .. })).count();
        let where_ = if popup { "popup" } else { "Pane" };
        // the queue: Backspace
        (cases(Widget::Queue)[0].set)(&mut app);
        app.layout = if popup { Node::pane(Widget::Home) } else { layout(Widget::Queue) }.into();
        render(&mut app);
        if popup {
            app.run(Action::ShowQueue);
            render(&mut app);
        }
        let r = if popup { app.overlays[0] } else { pane(&app, Widget::Queue) };
        app.focus_on(Widget::Queue);
        wheel(&mut app, MouseEventKind::ScrollDown, r.x + 3, r.y + r.height / 2, 30);
        render(&mut app);
        assert!(!app.hits.iter().any(|(_, h)| *h == Hit::QueueRow(0)), "queue {where_}: the wheel took the view away");
        removed();
        app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(removed(), 0, "queue {where_}: Backspace removed a song unseen");
        render(&mut app);
        assert!(app.hits.iter().any(|(_, h)| *h == Hit::QueueRow(0)), "queue {where_}: Backspace brought the view back");
        app.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(removed(), 1, "queue {where_}: the next Backspace removes it");
        // the library: →
        let mut app = app_with_library();
        app.layout = if popup { Node::pane(Widget::Home) } else { layout(Widget::Library) }.into();
        render(&mut app);
        if popup {
            app.run(Action::ShowLibrary);
            render(&mut app);
        }
        let r = if popup { app.overlays[0] } else { pane(&app, Widget::Library) };
        app.focus_on(Widget::Library);
        app.sidebar.sel = crate::sidebar::FIXED + 1;
        render(&mut app);
        wheel(&mut app, MouseEventKind::ScrollDown, r.x + 3, r.y + r.height / 2, 40);
        render(&mut app);
        assert!(!app.hits.iter().any(|(_, h)| *h == Hit::Side(crate::sidebar::FIXED + 1)), "library {where_}: the wheel took the view away");
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert!(matches!(app.page, Page::Home), "library {where_}: → opened a row unseen");
        render(&mut app);
        assert!(app.hits.iter().any(|(_, h)| *h == Hit::Side(crate::sidebar::FIXED + 1)), "library {where_}: → brought the view back");
        app.key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert!(matches!(app.page, Page::List { .. }), "library {where_}: the next → opens it");
    }
}

fn app_with_library() -> App {
    let mut app = app();
    (cases(Widget::Library)[0].set)(&mut app);
    app
}

/// D86, a short Home's search: with the highlight in the Shelves and the wheel back up on the songs, Enter only brings
/// the Shelves back (nothing opens unseen); the next Enter opens the highlighted Card.
#[test]
fn enter_on_a_short_searchs_hidden_shelf_highlight_only_brings_the_shelves_back() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent};
    let key = |app: &mut App, code| app.key(KeyEvent::new(code, KeyModifiers::NONE));
    let (sw, sh) = crate::needs::smallest(Widget::Home);
    let mut app = app();
    app.layout = Node::split(Axis::Vertical, Size::Cells(sh), Node::split(Axis::Horizontal, Size::Cells(sw), Node::pane(Widget::Home), Node::pane(Widget::Library)), Node::pane(Widget::Queue)).into();
    search(&mut app, 0);
    render(&mut app);
    // ↓ through the songs and into the Shelves
    for _ in 0..40 {
        key(&mut app, KeyCode::Down);
        render(&mut app);
        if app.searching().unwrap().shelves.sel.is_some() {
            break;
        }
    }
    let s = app.searching().unwrap();
    assert!(s.short && s.showing_shelves() && s.shelves.sel.is_some());
    let sel = s.shelves.sel;
    // the wheel up over the Shelves' top: the songs show, the highlight stays in the Shelves
    let r = pane(&app, Widget::Home);
    wheel(&mut app, MouseEventKind::ScrollUp, r.x + 3, r.y + 3, 1);
    render(&mut app);
    assert!(!app.searching().unwrap().showing_shelves());
    // Enter: only the Shelves back, nothing opened
    key(&mut app, KeyCode::Enter);
    render(&mut app);
    assert!(matches!(app.page, Page::Search), "nothing opened unseen");
    let s = app.searching().unwrap();
    assert!(s.showing_shelves() && s.shelves.sel == sel);
    // the next Enter opens the Card
    key(&mut app, KeyCode::Enter);
    assert!(!matches!(app.page, Page::Search), "the second Enter opens it");
}

/// What Spotify sends for a search (`searchDesktop`, limit 20, 5 top results), under `chip`; songs and episodes named
/// apart even in a narrow Pane.
fn spotify_sized_search(app: &mut App, chip: usize) {
    app.run(Action::Search);
    let s = app.searching_mut().unwrap();
    s.type_text("orbit");
    let cards = |kind: &str, n: usize| (0..n).map(|i| card(i, kind)).collect::<Vec<_>>();
    let tracks = (0..20).map(|i| TrackRow { name: format!("S{i}"), ..row(i, "track") }).collect();
    let episodes = (0..20).map(|i| TrackRow { name: format!("E{i}"), ..row(i, "episode") }).collect();
    s.receive(SearchResults { query: "orbit".into(), top: cards("album", 5), tracks, episodes, artists: cards("artist", 20), albums: cards("album", 20), playlists: cards("playlist", 20), podcasts: cards("show", 20), audiobooks: cards("show", 3), ..Default::default() });
    s.set_chip(chip);
}

/// #176 (owner test, 2026-11-28): Search at the owner's sizes (the PC's full screen, a laptop's, and half of one),
/// holding what Spotify sends. The pointer lights a row, and the wheel over it moves the results notch by notch: under
/// All the five songs fit, and over them the wheel moved nothing (the wheel test's short screen shows two, so they
/// scroll there); under Podcasts the episodes scroll to their end and the Shelves below go on from there. The pointer
/// then moving onto the row now under it lights that row and leaves the view where the wheel put it (it jumped back to
/// the top). Then back up, every notch moving something, to the top. The recent searches are an artificial case: 40
/// of them (12 are kept), so they hold more than these Panes show.
#[test]
fn search_results_scroll_under_the_pointer_at_the_owners_sizes() {
    let moved = |app: &mut App, x: u16, y: u16| app.pointer(MouseEvent { kind: MouseEventKind::Moved, column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64 + 0.5, false);
    let view = |app: &App| app.searching().map(|s| (s.track_first, s.recent_first, s.shelves.offset)).unwrap();
    // the lit row: a song or episode, else a recent search
    let lit = |app: &App| app.searching().map(|s| s.track_sel.unwrap_or(s.recent_sel)).unwrap();
    let mut bad = vec![];
    for (w, h) in [(264, 68), (180, 54), (90, 50)] {
        let draw = |app: &mut App| {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| crate::ui::frame(f, app)).unwrap();
            t.backend().buffer().clone()
        };
        for what in ["All", "Songs", "Podcasts", "recent searches"] {
            let mut app = app();
            match what {
                "All" => spotify_sized_search(&mut app, 0),
                "Songs" => spotify_sized_search(&mut app, 1),
                "Podcasts" => spotify_sized_search(&mut app, 5),
                _ => {
                    app.search = crate::search::Search::with_recent((0..40).map(|i| format!("query {i}")).collect());
                    app.run(Action::Search);
                }
            }
            draw(&mut app);
            let r = pane(&app, Widget::Home);
            let inner = Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2);
            let what = format!("{what} at {w}x{h} ({}x{} Pane)", r.width, r.height);
            let x = inner.x + 3;
            let under = |app: &App, x: u16, y: u16| match app.hit_at(x, y) {
                Some(Hit::SearchTrack(i) | Hit::Recent(i)) => Some(i),
                _ => None,
            };
            // the second row, under the pointer: it lights up
            let y = (inner.y..inner.bottom()).find(|&y| under(&app, x, y) == Some(1)).unwrap_or_else(|| panic!("{what}: no second row"));
            app.focus_on(Widget::Home);
            moved(&mut app, x, y);
            let mut last = draw(&mut app);
            assert_eq!(lit(&app), 1, "{what}: the pointer didn't light the row under it");
            // as many notches as there is more to show; under All, five (the Shelves), under Podcasts three more than
            // the episodes need (on into the Shelves)
            let s = app.searching().unwrap();
            let more = match s.songs() {
                0 => s.recent().len() - s.recent_first - (inner.y..inner.bottom()).filter(|&y| under(&app, x, y).is_some()).count(),
                n => n - s.song_rows,
            };
            let notches = match s.chip {
                0 if s.songs() > 0 => 5,
                5 => more + 3,
                _ => more,
            };
            // (the PC's full screen shows all 20 songs: under Songs, with no Shelves, there is nothing to wheel there)
            if s.chip == 1 && w == 264 {
                assert_eq!(more, 0, "{what}: expected all the songs to fit");
            } else if s.chip != 0 || s.songs() == 0 {
                assert!(more > 0, "{what}: everything fits, nothing to wheel");
            }
            for n in 1..=notches {
                wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
                let now = draw(&mut app);
                if cells(&now, inner) == cells(&last, inner) {
                    bad.push(format!("{what}: notch {n} down over a row moved nothing\n{}", text(&now, inner)));
                    break;
                }
                last = now;
            }
            // the pointer onto the row now under it: that row lights up, the view stays
            let before = view(&app);
            moved(&mut app, x + 1, y);
            last = draw(&mut app);
            if view(&app) != before {
                bad.push(format!("{what}: the pointer moving a cell put the view back from {before:?} to {:?}", view(&app)));
            }
            if Some(lit(&app)) != under(&app, x + 1, y) {
                bad.push(format!("{what}: the pointer is over row {:?} but row {} is lit", under(&app, x + 1, y), lit(&app)));
            }
            // and back up to the top, every notch moving something
            let mut up = 0;
            while view(&app) != (0, 0, 0) {
                wheel(&mut app, MouseEventKind::ScrollUp, x + 1, y, 1);
                let now = draw(&mut app);
                up += 1;
                if cells(&now, inner) == cells(&last, inner) || up > 200 {
                    bad.push(format!("{what}: notch {up} up moved nothing, the view at {:?}\n{}", view(&app), text(&now, inner)));
                    break;
                }
                last = now;
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

/// An artist page as Spotify sends it (`queryArtistOverview`): ten popular tracks, then the Shelves of releases,
/// appearances and related artists.
fn spotify_sized_artist(app: &mut App) {
    app.open("spotify:artist:a", "Nova Drift", "", "artist");
    let shelf = |title: &str, kind: &str, n: usize| Shelf { id: String::new(), title: title.into(), kind: "shelf".into(), cards: (0..n).map(|i| card(i, kind)).collect() };
    let shelves = vec![shelf("Popular releases", "album", 10), shelf("Albums", "album", 20), shelf("Singles and EPs", "album", 20), shelf("Compilations", "album", 5), shelf("Appears on", "album", 10), shelf("Fans also like", "artist", 20), shelf("Discovered on", "playlist", 10)];
    let page = singularity_proto::ArtistPage { uri: "spotify:artist:a".into(), name: "Nova Drift".into(), top_tracks: (0..10).map(|i| row(i, "track")).collect(), shelves, ..Default::default() };
    app.page.artist_mut().unwrap().set_page(page);
}

/// #181 (Q213): an artist page's popular tracks get Search's two wheel fixes (#176), at the owner's sizes (the PC's
/// full screen, a laptop's, and half of one) and on a short 120×30 screen where only some of the ten show. The pointer
/// lights a track, and the wheel over it moves the page notch by notch: where all ten show, it moved nothing; where
/// they don't, they scroll to their end and the Shelves below go on from there. The pointer then moving onto the
/// track now under it lights it and leaves the view where the wheel put it (it jumped back to the top). Then back up,
/// every notch moving something, to the top.
#[test]
fn an_artists_popular_tracks_scroll_under_the_pointer_at_the_owners_sizes() {
    let moved = |app: &mut App, x: u16, y: u16| app.pointer(MouseEvent { kind: MouseEventKind::Moved, column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64 + 0.5, false);
    let view = |app: &App| app.page.artist().map(|a| (a.top_first, a.shelves.offset)).unwrap();
    let lit = |app: &App| app.page.artist().map(|a| a.top_sel).unwrap();
    let mut bad = vec![];
    for (w, h) in [(264, 68), (180, 54), (90, 50), (120, 30)] {
        let draw = |app: &mut App| {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| crate::ui::frame(f, app)).unwrap();
            t.backend().buffer().clone()
        };
        let mut app = app();
        spotify_sized_artist(&mut app);
        draw(&mut app);
        let r = pane(&app, Widget::Home);
        let inner = Rect::new(r.x + 1, r.y + 1, r.width - 2, r.height - 2);
        let what = format!("an artist page at {w}x{h} ({}x{} Pane)", r.width, r.height);
        let x = inner.x + 3;
        let under = |app: &App, x: u16, y: u16| match app.hit_at(x, y) {
            Some(Hit::TopTrack(i)) => Some(i),
            _ => None,
        };
        // the second track, under the pointer: it lights up
        let y = (inner.y..inner.bottom()).find(|&y| under(&app, x, y) == Some(1)).unwrap_or_else(|| panic!("{what}: no second track"));
        app.focus_on(Widget::Home);
        moved(&mut app, x, y);
        let mut last = draw(&mut app);
        assert_eq!(lit(&app), 1, "{what}: the pointer didn't light the track under it");
        // as many notches as there are more tracks to show, and five more (on into the Shelves)
        let shown = (inner.y..inner.bottom()).filter(|&y| under(&app, x, y).is_some()).count();
        if (w, h) == (120, 30) {
            assert!(shown < 10, "{what}: expected some tracks not to fit");
        }
        for n in 1..=10 - shown + 5 {
            wheel(&mut app, MouseEventKind::ScrollDown, x, y, 1);
            let now = draw(&mut app);
            if cells(&now, inner) == cells(&last, inner) {
                bad.push(format!("{what}: notch {n} down over a track moved nothing\n{}", text(&now, inner)));
                break;
            }
            last = now;
        }
        // the pointer onto the track now under it: it lights up, the view stays
        let before = view(&app);
        moved(&mut app, x + 1, y);
        last = draw(&mut app);
        if view(&app) != before {
            bad.push(format!("{what}: the pointer moving a cell put the view back from {before:?} to {:?}", view(&app)));
        }
        if under(&app, x + 1, y).is_some_and(|i| i != lit(&app)) {
            bad.push(format!("{what}: the pointer is over track {:?} but track {} is lit", under(&app, x + 1, y), lit(&app)));
        }
        // and back up to the top, every notch moving something
        let mut up = 0;
        while view(&app) != (0, 0) {
            wheel(&mut app, MouseEventKind::ScrollUp, x + 1, y, 1);
            let now = draw(&mut app);
            up += 1;
            if cells(&now, inner) == cells(&last, inner) || up > 200 {
                bad.push(format!("{what}: notch {up} up moved nothing, the view at {:?}\n{}", view(&app), text(&now, inner)));
                break;
            }
            last = now;
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}
