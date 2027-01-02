use super::*;
use crate::pane::Widget;
use singularity_proto::{Item, QueueEntry};

const NOW: u64 = 1_800_000_000_000;

fn song(n: u64, source: &str, secs: u64) -> QueueEntry {
    QueueEntry { item: Item { uri: format!("spotify:track:{n}"), name: format!("Song {n}"), artists: vec![format!("Artist {n}")], duration_ms: secs * 1000, ..Default::default() }, source: source.into(), uid: format!("u{n}") }
}

fn playing() -> PlaybackState {
    PlaybackState {
        status: PlayStatus::Playing,
        item: Some(song(0, "", 200).item),
        context_uri: Some("spotify:album:a".into()),
        context_name: Some("An Album".into()),
        position_ms: 80_000,
        timestamp_ms: NOW,
        speed: 1.0,
        queue: vec![song(1, "queue", 60), song(2, "context", 120), song(3, "autoplay", 180)],
        ..Default::default()
    }
}

fn board(p: PlaybackState) -> App {
    let mut a = App::new(None);
    a.playback = p;
    a.config.queue.look = QueueLook::Departures;
    a
}

fn drawn(a: &mut App, w: u16, h: u16, now: u64) -> Vec<String> {
    let r = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(r);
    let th = a.theme.clone();
    draw_at(&mut buf, r, a, &th, now);
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string()).collect()
}

#[test]
fn every_song_gets_its_time_and_the_queue_ends_before_autoplay() {
    let t = times(&playing(), NOW);
    let s = |secs: u64| Some(NOW + secs * 1000);
    assert_eq!(t, Times { starts: vec![s(120), s(180), s(300)], end: s(300), at_least: false, autoplay: true });
    // paused, the same lengths from a later now: the times slip
    let held = PlaybackState { status: PlayStatus::Paused, speed: 0.0, ..playing() };
    assert_eq!(times(&held, NOW + 60_000).starts[0], s(180));
    // a length nobody knows: no times after it, and the end is a least
    let mut p = playing();
    p.queue = vec![song(1, "context", 60), song(2, "context", 0), song(3, "context", 60)];
    let t = times(&p, NOW);
    assert_eq!((t.starts, t.end, t.at_least), (vec![s(120), s(180), None], s(180), true));
    // one song over and over: nothing else is due
    p.repeat = RepeatMode::Track;
    let t = times(&p, NOW);
    assert_eq!((t.starts, t.end), (vec![None; 3], None));
    // a queue the player cuts off
    let long = PlaybackState { queue: (0..50).map(|n| song(n, "context", 60)).collect(), ..playing() };
    assert!(times(&long, NOW).at_least);
}

#[test]
fn the_board_reads_at_every_size() {
    for (w, h) in [(14, 2), (22, 6), (46, 16), (90, 34), (160, 50)] {
        let s = drawn(&mut board(playing()), w, h, NOW).join("\n");
        assert!(s.contains("now") && s.contains(if w < 20 { "SONG" } else { "SONG 0" }), "{w}x{h}\n{s}");
        assert!(h < 5 || s.contains(&format!("{}  SONG 1", clock(NOW + 120_000))), "{w}x{h}\n{s}");
        assert_eq!(w >= 46, s.contains("Artist 1"), "{w}x{h}\n{s}");
        assert_eq!(h >= 12, s.contains("the queue ends") && s.contains("then autoplay"), "{w}x{h}\n{s}");
        assert_eq!(w >= 90, s.contains("you") && s.contains("An Album") && s.contains("−2:00"), "{w}x{h}\n{s}");
    }
    let held = drawn(&mut board(PlaybackState { status: PlayStatus::Paused, speed: 0.0, ..playing() }), 46, 16, NOW).join("\n");
    assert!(held.contains("held") && held.contains("the times slip") && !held.contains("now"), "{held}");
    let none = drawn(&mut board(PlaybackState::default()), 46, 16, NOW).join("\n");
    assert!(none.contains("Nothing is due."), "{none}");
}

#[test]
fn a_new_song_turns_only_the_letters_that_differ_and_comes_to_rest() {
    assert_eq!(turned("SONG 1", "SONG 2", TURN), "SONG 2");
    let mid = turned("SONG 1", "SONG 2", Duration::from_millis(60));
    assert!(mid.starts_with("SONG ") && mid != "SONG 2", "{mid}");
    assert_eq!(turned("夜", "AB", Duration::ZERO).chars().next(), Some('A'), "a wide letter doesn't turn");
    let mut a = board(playing());
    drawn(&mut a, 46, 16, NOW);
    assert!(a.departures.turning.is_none(), "a board that just came up stands still");
    a.playback.item = Some(song(1, "", 60).item);
    a.playback.queue.remove(0);
    drawn(&mut a, 46, 16, NOW);
    assert!(a.departures.turning.is_some());
    a.departures.turning.as_mut().unwrap().0 -= TURN;
    let s = drawn(&mut a, 46, 16, NOW).join("\n");
    assert!(a.departures.turning.is_none() && s.contains("SONG 1"), "{s}");
}

#[test]
fn v_changes_the_look_and_enter_plays_from_a_song_of_the_context() {
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    let mut a = App::new(Some(tx));
    a.playback = playing();
    a.link = crate::app::Link::Connected { version: "test".into() };
    a.layout = crate::layout::Node::split(crate::layout::Axis::Horizontal, crate::layout::Size::Ratio(0.5), crate::layout::Node::pane(Widget::Home), crate::layout::Node::pane(Widget::Queue)).into();
    a.focus_on(Widget::Queue);
    a.run(crate::app::Action::NextLook);
    assert!(on(&a) && a.layout.has(Widget::Queue), "the same Pane, another look");
    assert_eq!(a.look_titles(), [(Widget::Queue, "departures")]);
    assert!(crate::queue::QueueDrag::start(&a, 0).is_none());
    while rx.try_recv().is_ok() {}
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    a.queue_view.sel = 1;
    a.queue_key(enter);
    assert_eq!(rx.try_recv().unwrap(), Command::PlayFrom { context_uri: "spotify:album:a".into(), index: 0, track_uri: Some("spotify:track:2".into()) });
    // one you queued has no place to play from: its menu
    a.queue_view.sel = 0;
    a.queue_key(enter);
    assert!(a.is_open(crate::app::Modal::Menu) && !std::iter::from_fn(|| rx.try_recv().ok()).any(|c| matches!(c, Command::PlayFrom { .. })));
    a.popup = None;
    a.run(crate::app::Action::NextLook);
    assert!(!on(&a));
}
