use super::*;
use singularity_proto::Event;

const ALBUM: &str = "spotify:album:salt";

/// An album of `n` songs, the third playing 30 s in, in a Client with a Daemon behind it.
fn playing(n: usize) -> (App, tokio::sync::mpsc::Receiver<Command>) {
    let (tx, rx) = tokio::sync::mpsc::channel(4096);
    let mut a = App::new(Some(tx));
    a.link = crate::app::Link::Connected { version: "test".into() };
    a.config.nowplaying.look = NowPlayingLook::Record;
    album_for_tests(&mut a, n);
    a.layout = crate::layout::Node::split(crate::layout::Axis::Horizontal, crate::layout::Size::Ratio(0.5), crate::layout::Node::pane(Widget::Home), crate::layout::Node::pane(Widget::NowPlaying)).into();
    a.focus_on(Widget::NowPlaying);
    (a, rx)
}

fn drawn(a: &mut App, w: u16, h: u16) -> String {
    let r = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(r);
    let th = a.theme.clone();
    draw(&mut buf, r, a, &th);
    (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol()).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")
}

fn with_pictures(a: &mut App) {
    a.kitty = Some(crate::gfx::Kitty::new(false));
    a.cell_px = Some((10.0, 20.0));
}

fn plays(rx: &mut tokio::sync::mpsc::Receiver<Command>) -> Vec<(u32, String)> {
    std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|c| if let Command::PlayFrom { context_uri, index, track_uri } = c { assert_eq!(context_uri, ALBUM); Some((index, track_uri.unwrap())) } else { None }).collect()
}

#[test]
fn flat_it_has_a_line_a_song_and_says_where_the_music_is() {
    for (w, h) in [(14, 2), (22, 6), (22, 28), (46, 16), (90, 34)] {
        let (mut a, _rx) = playing(9);
        let s = drawn(&mut a, w, h);
        assert!(s.contains("Song 3") && (h < 4 || s.contains("−3:30")), "{w}x{h}\n{s}");
        assert_eq!(h >= 10, s.contains("Song 9"), "{w}x{h}\n{s}");
        assert!(h < 6 || s.contains("Salt"), "{w}x{h}\n{s}");
    }
    let (mut a, _rx) = playing(9);
    a.playback = Default::default();
    assert!(drawn(&mut a, 46, 16).contains("Nothing is playing."));
}

#[test]
fn an_album_is_asked_for_once_and_a_song_without_one_plays_alone() {
    let (mut a, mut rx) = playing(9);
    a.peeks = Default::default();
    while rx.try_recv().is_ok() {}
    assert!(drawn(&mut a, 46, 16).contains("loading…"));
    drawn(&mut a, 46, 16);
    let asked: Vec<Command> = std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, Command::Peek { .. })).collect();
    assert_eq!(asked, [Command::Peek { uri: ALBUM.into() }]);
    a.hear(Event::Peeked { uri: ALBUM.into(), tracks: None, artist: None });
    let s = drawn(&mut a, 46, 16);
    assert!(s.contains("Song 3") && !s.contains("Song 4"), "{s}");
    a.record_play(0);
    assert!(plays(&mut rx).is_empty(), "no album to play from");
}

#[test]
fn keys_and_clicks_put_the_needle_on_a_song() {
    let key = |c| KeyEvent::new(c, ratatui::crossterm::event::KeyModifiers::NONE);
    let (mut a, mut rx) = playing(9);
    drawn(&mut a, 46, 16);
    assert_eq!(a.record_sel(), 2, "the highlight starts on the song playing");
    a.key(key(KeyCode::Down));
    a.key(key(KeyCode::Enter));
    assert_eq!(plays(&mut rx), [(3, "spotify:track:r3".to_string())]);
    // the next song takes the highlight back
    a.playback.item.as_mut().unwrap().uri = "spotify:track:r5".into();
    drawn(&mut a, 46, 16);
    assert_eq!(a.record_sel(), 5);
}

#[test]
fn the_disc_is_sent_once_and_only_the_label_turns_while_music_plays() {
    let (mut a, _rx) = playing(9);
    with_pictures(&mut a);
    let mut sink = vec![];
    let mut sent = |a: &mut App| {
        a.hits.clear();
        let s = drawn(a, 46, 16);
        sink.clear();
        a.kitty.as_mut().unwrap().flush(&mut sink).unwrap();
        (s, sink.windows(4).filter(|w| *w == b"a=t,").count())
    };
    let (s, first) = sent(&mut a);
    assert_eq!(first, 3, "disc, label, arm");
    assert!(s.contains("Salt") && s.contains("3 −3:30"), "{s}");
    // where the rings are, a click finds their songs: the outermost is the first
    let (cx, cy, rx, _) = a.record.disc.unwrap();
    let songs: Vec<usize> = ((cx - rx).ceil() as u16..cx as u16).filter_map(|x| a.record_ring(x, cy as u16)).collect();
    assert!(songs[0] == 0 && *songs.last().unwrap() >= 7 && songs.is_sorted(), "{songs:?}");
    assert_eq!(a.record_ring(cx as u16, cy as u16), None, "the label is no song");
    a.record.turned = 0.5;
    assert_eq!(sent(&mut a).1, 1, "the label alone");
    // paused: the arm goes up, then nothing is sent, however long
    a.playback.status = PlayStatus::Paused;
    a.playback.speed = 0.0;
    assert_eq!(sent(&mut a).1, 1);
    let at = a.record.turned;
    for _ in 0..5 {
        std::thread::sleep(std::time::Duration::from_millis(40));
        assert_eq!(sent(&mut a).1, 0);
    }
    assert_eq!(a.record.turned, at);
}

#[test]
fn every_size_has_a_picture_or_the_flat_album_inside_its_pane() {
    for (w, h) in [(14, 2), (22, 6), (22, 28), (46, 16), (90, 34), (110, 4), (200, 60), (16, 30)] {
        let (mut a, _rx) = playing(14);
        with_pictures(&mut a);
        let s = drawn(&mut a, w, h);
        assert!(s.contains("Song") || s.contains("Son"), "{w}x{h}\n{s}");
        for (r, hit) in &a.hits {
            assert!(r.right() <= w && r.bottom() <= h, "{w}x{h}: {hit:?} at {r:?}");
        }
    }
}
