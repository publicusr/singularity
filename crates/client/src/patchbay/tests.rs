//! The patch bay, as a Widget and in the devices popup, driven through the App with the Daemon's device lists.

use super::*;
use crate::app::Modal;
use crate::layout::{Axis, Node, Size};
use crate::pane::Widget;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use singularity_proto::{Command, Event, Item, StreamInfo};
use tokio::sync::mpsc::Receiver;

const FRAME: f32 = 1.0 / 30.0;
const NAMES: [&str; 5] = ["Singularity", "Bedroom", "Kitchen", "Living room", "a phone"];

fn device(i: usize, active: bool) -> Device {
    let name = NAMES.get(i).map_or_else(|| format!("Speaker {i:02}"), |n| n.to_string());
    let kind = if i == 4 { "smartphone" } else { "speaker" };
    Device { id: format!("d{i}"), name, kind: kind.into(), active, volume: Some(20 + (i as u32 * 17 % 80) as u8), is_engine: i == 0 }
}

/// `n` devices as the Daemon sends them: the playing one first.
fn devices(n: usize, active: Option<usize>) -> Vec<Device> {
    let mut all: Vec<Device> = (0..n).map(|i| device(i, Some(i) == active)).collect();
    all.sort_by_key(|d| !d.active);
    all
}

fn app(n: usize, active: Option<usize>) -> (App, Receiver<Command>) {
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    let mut a = App::new(Some(tx));
    a.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::pane(Widget::PatchBay)).into();
    a.link = crate::app::Link::Connected { version: "test".into() };
    a.playback.status = PlayStatus::Playing;
    a.playback.item = Some(Item { name: "Slow Harbour".into(), artists: vec!["The Tidemarks".into()], ..Default::default() });
    a.stream = Some(StreamInfo { codec: "flac".into(), bitrate: 1_411_000, average_bitrate: None, sample_rate: 44_100, sample_format: String::new() });
    a.hear(Event::Devices { devices: devices(n, active) });
    (a, rx)
}

/// `n` frames of the Widget into `buf`'s `r`.
fn frames(a: &mut App, buf: &mut Buffer, r: Rect, n: usize) {
    let th = a.theme.clone();
    for _ in 0..n {
        r.positions().for_each(|p| buf[p].reset());
        let (mut cable, show) = (std::mem::take(&mut a.patchbay.pane), a.patchbay.sel);
        cable.draw(buf, r, a, &th, Some(show), show, Some(FRAME));
        a.patchbay.pane = cable;
    }
}

fn drawn(a: &mut App, w: u16, h: u16, n: usize) -> Buffer {
    let mut buf = Buffer::empty(Rect::new(0, 0, w, h));
    let r = buf.area;
    frames(a, &mut buf, r, n);
    buf
}

fn says(buf: &Buffer) -> String {
    buf.content.chunks(buf.area.width as usize).map(|row| row.iter().map(|c| c.symbol()).collect::<String>() + "\n").collect()
}

/// The device whose socket has the plug.
fn plugged(buf: &Buffer) -> Option<String> {
    // (not the song's own jack, which has the cable after it)
    let names = |l: &str| l.split("(●) ").skip(1).map(|n| n.split("  ").next().unwrap_or("").trim().to_string()).collect::<Vec<_>>();
    says(buf).lines().flat_map(names).find(|n| n.starts_with(char::is_alphabetic))
}

fn screen(a: &mut App, w: u16, h: u16) -> String {
    let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::frame(f, a)).unwrap();
    says(t.backend().buffer())
}

fn press(a: &mut App, code: KeyCode) {
    a.key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn click(a: &mut App, x: u16, y: u16) {
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        a.pointer(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64 + 0.5, false);
    }
}

/// (the last one drawn: the popup's, if it's open over the Pane)
fn row(a: &App, i: usize) -> Rect {
    a.all_hits().iter().rev().find_map(|(r, h)| (*h == Hit::DeviceRow(i)).then_some(*r)).unwrap_or_else(|| panic!("device {i} isn't on show"))
}

fn moves(rx: &mut Receiver<Command>) -> Vec<String> {
    std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|c| if let Command::Transfer { device_id } = c { Some(device_id) } else { None }).collect()
}

#[test]
fn it_draws_at_every_size_and_stays_inside() {
    let whole = Rect::new(0, 0, 210, 60);
    for n in [0, 1, 5, 20] {
        let (mut a, _rx) = app(n, Some(0));
        for (w, h) in [(22, 6), (58, 18), (14, 3), (28, 50), (150, 7), (198, 48), (1, 1), (4, 2), (12, 1), (54, 10), (58, 18)] {
            let r = Rect::new(3, 2, w, h);
            let mut buf = Buffer::empty(whole);
            buf.content.iter_mut().for_each(|c| _ = c.set_symbol("x"));
            frames(&mut a, &mut buf, r, 40);
            assert!(whole.positions().filter(|p| !r.contains(*p)).all(|p| buf[p].symbol() == "x"), "{n} devices, {w}×{h}: drew outside");
            if n > 0 && w >= 22 {
                assert!(says(&buf).contains("Singul"), "{n} devices, {w}×{h}:\n{}", says(&buf));
            }
        }
    }
}

#[test]
fn the_sockets_keep_their_places_and_the_cable_goes_to_the_playing_one() {
    let (mut a, _rx) = app(5, Some(0));
    let names = |a: &App| a.devices.iter().map(|d| d.name.clone()).collect::<Vec<_>>();
    let places = names(&a);
    assert_eq!(places, NAMES, "this computer first, then by name");
    let buf = drawn(&mut a, 58, 18, 2);
    assert_eq!(plugged(&buf).as_deref(), Some("Singularity"));
    let s = says(&buf);
    assert!(s.contains("Slow Harbour") && s.contains("FLAC 44.1 kHz") && s.contains("1 411 kb/s") && s.contains("this computer"), "{s}");
    let from = a.patchbay.pane.rope.end();
    a.hear(Event::Devices { devices: devices(5, Some(3)) });
    assert_eq!(names(&a), places);
    drawn(&mut a, 58, 18, 5);
    assert!(a.patchbay.pane.carried.is_some(), "on its way");
    let buf = drawn(&mut a, 58, 18, 60);
    assert_eq!(plugged(&buf).as_deref(), Some("Living room"));
    assert!(a.patchbay.pane.rope.end().1 > from.1 + 8.0);
    assert!(says(&buf).contains("streams itself"));
    // none plays: the plug lies about
    a.hear(Event::Devices { devices: devices(5, None) });
    let buf = drawn(&mut a, 58, 18, 60);
    assert_eq!(plugged(&buf), None);
    assert!(says(&buf).contains("plugged in nowhere"));
}

/// Paused, it swings out and then no cell changes; playing, only the light on the cable moves.
#[test]
fn it_comes_to_rest_when_paused_and_changes_few_cells_when_playing() {
    for (w, h) in [(58, 18), (22, 6), (198, 48)] {
        let (mut a, _rx) = app(5, Some(0));
        drawn(&mut a, w, h, 2);
        a.hear(Event::Devices { devices: devices(5, Some(2)) });
        let mut last = drawn(&mut a, w, h, 300);
        let mut changed = 0;
        for _ in 0..90 {
            let now = drawn(&mut a, w, h, 1);
            changed += last.diff(&now).len();
            last = now;
        }
        assert!(changed > 0 && changed < 90 * 40, "{w}×{h}: {changed} cells in 90 frames");
        a.playback.status = PlayStatus::Paused;
        let still = drawn(&mut a, w, h, 2);
        assert_eq!(drawn(&mut a, w, h, 60), still, "{w}×{h}");
    }
}

#[test]
fn a_move_is_lit_once_it_happens() {
    let (mut a, mut rx) = app(5, Some(0));
    drawn(&mut a, 58, 18, 2);
    a.transfer_to(2);
    assert_eq!(moves(&mut rx), ["d2"]);
    let buf = drawn(&mut a, 58, 18, 10);
    assert!(plugged(&buf).is_none() && says(&buf).contains("moving…"), "{}", says(&buf));
    // it goes there at once, and stays
    drawn(&mut a, 58, 18, 60);
    let there = a.patchbay.pane.rope.end();
    // a list that doesn't have it there yet changes nothing
    a.hear(Event::Devices { devices: devices(5, Some(0)) });
    assert_eq!(plugged(&drawn(&mut a, 58, 18, 10)), None);
    a.hear(Event::Devices { devices: devices(5, Some(2)) });
    assert_eq!(plugged(&drawn(&mut a, 58, 18, 1)).as_deref(), Some("Kitchen"));
    assert_eq!(a.patchbay.pane.rope.end(), there);
    // never confirmed: back into the old one
    a.transfer_to(1);
    drawn(&mut a, 58, 18, 10);
    a.patchbay.asked.as_mut().unwrap().1 = Instant::now().checked_sub(UNANSWERED).unwrap();
    assert_eq!(plugged(&drawn(&mut a, 58, 18, 60)).as_deref(), Some("Kitchen"));
}

#[test]
fn the_highlight_stays_on_its_device() {
    let (mut a, _rx) = app(5, Some(0));
    a.focus_on(Widget::PatchBay);
    a.patchbay.sel = 3;
    a.hear(Event::Devices { devices: devices(5, Some(3)).into_iter().filter(|d| d.id != "d1").collect() });
    assert_eq!(a.devices[a.patchbay.sel].name, "Living room");
    // its device gone: the one that took its place
    a.hear(Event::Devices { devices: devices(3, Some(0)) });
    assert_eq!(a.patchbay.sel, 2);
}

#[test]
fn keys_and_clicks_in_the_widget_move_playback() {
    let (mut a, mut rx) = app(5, Some(0));
    screen(&mut a, 160, 48);
    a.focus_on(Widget::PatchBay);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert_eq!(moves(&mut rx), ["d2"]);
    screen(&mut a, 160, 48);
    let r = row(&a, 4);
    click(&mut a, r.x + 5, r.y);
    assert_eq!(moves(&mut rx), ["d4"]);
    assert_eq!(a.patchbay.sel, 4);
}

#[test]
fn more_devices_than_fit_scroll_with_the_highlight() {
    let (mut a, _rx) = app(20, Some(0));
    a.patchbay.sel = 19;
    let buf = drawn(&mut a, 58, 10, 3);
    let s = says(&buf);
    assert!(s.contains("Speaker 19") && !s.contains("Singularity"), "{s}");
}

#[test]
fn the_popup_has_the_picture_and_falls_back_to_the_list() {
    for n in [1, 5, 20] {
        let (mut a, mut rx) = app(n, Some(0));
        press(&mut a, KeyCode::Char('d'));
        let s = screen(&mut a, 120, 40);
        assert!(s.contains("Play on") && s.contains("(●) Singularity") && s.contains("Start a Jam"), "{s}");
        for (w, h) in [(56, 40), (120, 14)] {
            let s = screen(&mut a, w, h);
            assert!(s.contains("♪ playing") && s.contains("Singularity (this one)") && s.contains("Start a Jam"), "{n} devices, {w}×{h}:\n{s}");
        }
        // by key to the last device, by click to the first one
        screen(&mut a, 120, 40);
        (1..n).for_each(|_| press(&mut a, KeyCode::Down));
        screen(&mut a, 120, 40);
        row(&a, n - 1);
        press(&mut a, KeyCode::Enter);
        // (one device: it plays there already)
        assert_eq!(a.is_open(Modal::Devices), n > 1);
        assert_eq!(moves(&mut rx).len(), usize::from(n > 1));
    }
}

fn mouse(a: &mut App, kind: MouseEventKind, x: u16, y: u16) {
    a.pointer(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64 + 0.5, false);
}

const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

fn bar(a: &App, i: usize) -> Rect {
    a.all_hits().iter().rev().find_map(|(r, h)| matches!(h, Hit::DeviceVolume(j, _) if *j == i).then_some(*r)).unwrap_or_else(|| panic!("device {i} has no volume bar"))
}

fn commands(rx: &mut Receiver<Command>) -> Vec<Command> {
    std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, Command::Transfer { .. } | Command::SetVolume { .. } | Command::SetDeviceVolume { .. })).collect()
}

/// Q313: after a choice the popup's picture stays a moment; using it meanwhile keeps it, the same choice again or Esc
/// closes it at once. The plain list closes at once.
#[test]
fn the_popup_stays_a_moment_after_a_choice() {
    let (mut a, mut rx) = app(5, Some(0));
    let pick = |a: &mut App| {
        press(a, KeyCode::Char('d'));
        screen(a, 120, 40);
        press(a, KeyCode::Down);
        press(a, KeyCode::Enter);
    };
    let past = |a: &mut App| {
        if a.patchbay.close_at.is_some() {
            a.patchbay.close_at = Some(Instant::now());
        }
        a.tick();
    };
    pick(&mut a);
    a.tick();
    assert!(a.is_open(Modal::Devices));
    past(&mut a);
    assert!(!a.is_open(Modal::Devices));
    assert_eq!(moves(&mut rx), ["d1"]);
    a.patchbay.asked = None;
    pick(&mut a);
    press(&mut a, KeyCode::Down);
    past(&mut a);
    assert!(a.is_open(Modal::Devices), "still in use");
    press(&mut a, KeyCode::Up);
    press(&mut a, KeyCode::Enter);
    assert!(!a.is_open(Modal::Devices));
    assert_eq!(moves(&mut rx), ["d1"], "asked for once");
    a.patchbay.asked = None;
    press(&mut a, KeyCode::Char('d'));
    screen(&mut a, 56, 40);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert!(!a.is_open(Modal::Devices), "the plain list");
}

/// Q314, in the Pane and in the popup: the plug follows the pointer and goes into the socket it's let go on.
#[test]
fn the_plug_is_dragged_to_a_device() {
    for popup in [false, true] {
        let (mut a, mut rx) = app(5, Some(0));
        if popup {
            press(&mut a, KeyCode::Char('d'));
        }
        screen(&mut a, 160, 48);
        let (from, to) = (row(&a, 0), row(&a, 3));
        let end = |a: &App| if popup { a.patchbay.popup.rope.end() } else { a.patchbay.pane.rope.end() };
        let home = end(&a);
        mouse(&mut a, DOWN, from.x + 1, from.y);
        assert_eq!(commands(&mut rx), []);
        mouse(&mut a, DRAG, from.x - 8, from.y + 4);
        assert!(a.moving_now());
        std::thread::sleep(Duration::from_millis(40));
        let s = screen(&mut a, 160, 48);
        assert!(s.contains("moving…"), "{s}");
        let held = end(&a);
        assert!((held.0 - home.0 + 14.0).abs() < 3.0 && (held.1 - home.1 - 16.0).abs() < 3.0, "popup {popup}: {home:?} to {held:?}");
        mouse(&mut a, DRAG, to.x + 6, to.y);
        assert_eq!(if popup { a.devices_sel() } else { Some(a.patchbay.sel) }, Some(3), "the socket under it is highlighted");
        mouse(&mut a, UP, to.x + 6, to.y);
        assert_eq!(commands(&mut rx), [Command::Transfer { device_id: "d3".into() }]);
        assert!(!a.moving_now() && a.is_open(Modal::Devices) == popup);
    }
}

#[test]
fn a_plug_let_go_elsewhere_goes_back() {
    let (mut a, mut rx) = app(5, Some(0));
    screen(&mut a, 160, 48);
    let (from, other) = (row(&a, 0), row(&a, 2));
    // beside the sockets, on its own, and a release never heard
    for (x, y, kind) in [(from.x - 8, from.y + 3, UP), (from.x + 9, from.y, UP), (other.x + 5, other.y, MouseEventKind::Moved)] {
        mouse(&mut a, DOWN, from.x + 1, from.y);
        mouse(&mut a, DRAG, x, y);
        mouse(&mut a, kind, x, y);
        assert!(commands(&mut rx).is_empty() && !a.moving_now());
    }
    // in the popup, closed meanwhile by a key: nothing behind it gets the plug
    press(&mut a, KeyCode::Char('d'));
    screen(&mut a, 160, 48);
    let from = row(&a, 0);
    mouse(&mut a, DOWN, from.x + 1, from.y);
    mouse(&mut a, DRAG, other.x + 5, other.y);
    press(&mut a, KeyCode::Esc);
    screen(&mut a, 160, 48);
    mouse(&mut a, UP, other.x + 5, other.y);
    assert!(commands(&mut rx).is_empty() && !a.moving_now());
}

/// A device's bar sets that device: the playing one as the player bar does, another by its id, heard now and then while
/// it's dragged and once at the end. An old list doesn't make it jump back.
#[test]
fn a_volume_bar_is_dragged() {
    let (mut a, mut rx) = app(5, Some(0));
    screen(&mut a, 160, 48);
    let b = bar(&a, 2);
    mouse(&mut a, DOWN, b.x, b.y);
    (1..=30).for_each(|d| mouse(&mut a, DRAG, b.x + d, b.y));
    assert_eq!(a.devices[2].volume, Some(30));
    a.hear(Event::Devices { devices: devices(5, Some(0)) });
    assert_eq!(a.devices[2].volume, Some(30), "kept against an old list");
    mouse(&mut a, UP, b.x + 30, b.y);
    let sent = commands(&mut rx);
    let to = |percent| Command::SetDeviceVolume { device_id: "d2".into(), percent };
    assert_eq!((sent.first(), sent.last()), (Some(&to(0)), Some(&to(30))));
    assert!(sent.len() <= 4, "{sent:?}");
    // past the hold, the list's word counts
    a.patchbay.volume.as_mut().unwrap().at = Instant::now().checked_sub(VOLUME_HOLD).unwrap();
    a.hear(Event::Devices { devices: devices(5, Some(0)) });
    assert_eq!(a.devices[2].volume, device(2, false).volume);
    // the playing one
    a.playback.volume = 90;
    let b = bar(&a, 0);
    mouse(&mut a, DOWN, b.x, b.y);
    mouse(&mut a, DRAG, b.x + 3, b.y);
    mouse(&mut a, UP, b.x + 3, b.y);
    assert_eq!(commands(&mut rx), [Command::SetVolume { percent: 0 }, Command::SetVolume { percent: 3 }]);
    assert_eq!(a.playback.volume, 3);
}

/// The popup opens with the last list known; the fresh one may have another device playing.
#[test]
fn the_popups_highlight_goes_to_the_device_that_plays() {
    let (mut a, _rx) = app(5, Some(0));
    press(&mut a, KeyCode::Char('d'));
    a.hear(Event::Devices { devices: devices(5, Some(3)) });
    assert_eq!(a.devices_sel(), Some(3));
}

/// Frames may come faster than the cable's steps: it moves no faster for it.
#[test]
fn the_cable_moves_at_the_same_speed_at_any_frame_rate() {
    let after = |fps: usize| {
        let (mut a, _rx) = app(5, Some(0));
        drawn(&mut a, 58, 18, 2);
        a.hear(Event::Devices { devices: devices(5, Some(3)) });
        let th = a.theme.clone();
        let mut buf = Buffer::empty(Rect::new(0, 0, 58, 18));
        let r = buf.area;
        let mut cable = std::mem::take(&mut a.patchbay.pane);
        (0..fps / 3).for_each(|_| cable.draw(&mut buf, r, &mut a, &th, None, 0, Some(1.0 / fps as f32)));
        cable.rope.end()
    };
    let (slow, fast) = (after(30), after(120));
    assert!((slow.1 - fast.1).abs() < 4.0, "{slow:?} {fast:?}");
}

/// Time to draw a frame and the cells it changes: `cargo test --release -p singularity patchbay_cpu -- --ignored --nocapture`.
#[test]
#[ignore]
fn patchbay_cpu() {
    for (w, h) in [(24, 8), (60, 20), (200, 50)] {
        for moving in [false, true] {
            let (mut a, _rx) = app(5, Some(0));
            let th = a.theme.clone();
            let mut buf = drawn(&mut a, w - 2, h - 2, 200);
            let r = buf.area;
            let (mut each, mut changed) = (vec![], 0);
            for k in 0..600 {
                if moving && k % 30 == 0 {
                    a.hear(Event::Devices { devices: devices(5, Some(k / 30 % 5)) });
                }
                let before = buf.clone();
                r.positions().for_each(|p| buf[p].reset());
                let mut cable = std::mem::take(&mut a.patchbay.pane);
                let t = Instant::now();
                cable.draw(&mut buf, r, &mut a, &th, None, 0, Some(FRAME));
                each.push(t.elapsed().as_secs_f64() * 1e6);
                a.patchbay.pane = cable;
                changed += before.diff(&buf).len();
            }
            each.sort_by(f64::total_cmp);
            let what = if moving { "always swinging" } else { "hanging still" };
            println!("patch bay {w}×{h}, {what}: median {:.0} µs, 99th {:.0} µs a frame; {} of {} cells changed a frame", each[300], each[594], changed / 600, r.area());
        }
    }
}
