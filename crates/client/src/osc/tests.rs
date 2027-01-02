//! The oscilloscope, driven through the App: its frames as the Daemon sends them, real clicks and keys, and each look
//! drawn at every size.

use super::*;
use crate::app::Action;
use crate::layout::{Axis, Node, Size};
use crate::pane::Widget;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use singularity_proto::{Command, Event, PlayStatus, SCOPE_HOP, SCOPE_RATE, ScopeFrame, SpectrumFrame};

const FRAME: f32 = 1.0 / 30.0;

/// Frame `k` of a bass note with harmonics, wider on the right, struck twice a second.
fn frame(k: u32) -> ScopeFrame {
    let samples = (0..SCOPE_HOP).flat_map(|i| {
        let t = (k as usize * SCOPE_HOP + i) as f32 / SCOPE_RATE as f32 * std::f32::consts::TAU * 55.0;
        let g = 0.4 + 0.6 * (-((k % 15) as f32) / 3.0).exp();
        let (l, r) = (0.6 * t.sin() + 0.2 * (3.0 * t).sin(), 0.6 * t.sin() + 0.3 * (4.0 * t).cos());
        [(l * g * 127.0) as i8, (r * g * 127.0) as i8]
    });
    ScopeFrame { seq: k, samples: samples.collect() }
}

fn spectrum() -> SpectrumFrame {
    SpectrumFrame { bands: vec![120; 64], level: 150, vu: [150; 2], beat: false, out_level: 150, out_vu: [150; 2], out_bands: [120; 3] }
}

/// Home beside the osc, music playing.
fn app(commands: Option<tokio::sync::mpsc::Sender<Command>>) -> App {
    let mut a = App::new(commands);
    a.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::pane(Widget::Scope)).into();
    a.playback.status = PlayStatus::Playing;
    a
}

/// `n` frames of music from `from` on into `buf`'s `r`.
fn play(a: &mut App, buf: &mut Buffer, r: Rect, from: u32, n: u32) {
    let th = a.theme.clone();
    for k in from..from + n {
        a.hear(Event::Scope(frame(k)));
        a.hear(Event::Spectrum(spectrum()));
        clear(buf, r);
        draw_after(buf, r, a, &th, FRAME);
    }
}

fn clear(buf: &mut Buffer, r: Rect) {
    r.positions().for_each(|p| buf[p].reset());
}

fn screen(a: &mut App) -> String {
    let (w, h) = (140, 40);
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::frame(f, a)).unwrap();
    let b = t.backend().buffer();
    (0..h).map(|y| (0..w).map(|x| b[(x, y)].symbol()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

fn click_picture(a: &mut App) {
    let r = a.hit_rect(&Hit::Osc).expect("the picture is there to click");
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        a.mouse(MouseEvent { kind, column: r.x + r.width / 2, row: r.y + r.height / 2, modifiers: KeyModifiers::NONE });
    }
}

#[test]
fn a_click_and_v_go_through_the_looks_and_the_file_remembers() {
    let dir = tempfile::tempdir().unwrap();
    let (config, keys) = (dir.path().join("config.toml"), dir.path().join("keys.toml"));
    std::fs::write(&config, "schema = 7\n\n# mine\n[osc]\nwindow = 9\n").unwrap();
    let mut a = app(None);
    a.load_config_from(config.clone(), keys.clone());
    a.layout = app(None).layout;
    let mut seen = vec![];
    for i in 0..OscLook::ALL.len() {
        let look = a.osc_look_now().name();
        let s = screen(&mut a);
        assert!(s.contains(&format!("osc · {look}")), "the title says {look}:\n{s}");
        seen.push(look);
        if i % 2 == 0 {
            click_picture(&mut a);
            assert!(a.is_focused(Widget::Scope));
        } else {
            a.run(Action::NextLook);
        }
        let now = a.osc_look_now().name();
        assert_eq!(a.toast.as_ref().unwrap().0, format!("Osc look: {now}"));
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains(&format!("look = \"{now}\"")) && text.contains("# mine") && text.contains("window = 9"), "{text}");
        // another Client, or the next start
        let mut b = App::new(None);
        b.load_config_from(config.clone(), keys.clone());
        assert_eq!((b.osc_look_now().name(), b.config.osc.window), (now, 9.0));
    }
    assert_eq!(seen, OscLook::ALL.iter().map(|l| l.name()).collect::<Vec<_>>());
    assert_eq!(a.osc_look_now(), OscLook::ALL[0], "and round again");
    assert!(a.layout.has(Widget::Scope), "v never swapped it away");
}

/// A Daemon from before the samples: today's drawing, with nothing that offers looks.
#[test]
fn an_older_daemon_keeps_the_drawing_from_the_bands() {
    let mut a = app(None);
    a.osc.asked();
    // silence says nothing about it, nor does a slow start
    (0..60).for_each(|_| a.hear(Event::Spectrum(SpectrumFrame { level: 0, ..spectrum() })));
    (0..5).for_each(|_| a.hear(Event::Spectrum(spectrum())));
    assert!(screen(&mut a).contains("osc · trace"));
    (0..15).for_each(|_| a.hear(Event::Spectrum(spectrum())));
    let s = screen(&mut a);
    assert!(s.contains(" osc ") && !s.contains("osc ·"), "{s}");
    assert!(a.hit_rect(&Hit::Osc).is_none());
    let r = Rect::new(0, 0, 60, 18);
    let th = a.theme.clone();
    let (mut old, mut new) = (Buffer::empty(r), Buffer::empty(r));
    crate::widgets::scope(&mut old, r, &mut a, &th);
    draw(&mut new, r, &mut a, &th);
    let lit = |b: &Buffer| b.content().iter().filter(|c| c.symbol() != " ").count();
    assert!(lit(&old) > 30 && lit(&new) > 30, "it draws the bands");
    // v swaps the Widget, as before
    a.focus_on(Widget::Scope);
    a.run(Action::NextLook);
    assert!(!a.layout.has(Widget::Scope));
    // and a newer Daemon after a restart brings the looks back
    let mut a = app(None);
    a.osc.asked();
    (0..20).for_each(|_| a.hear(Event::Spectrum(spectrum())));
    assert!(a.osc.old_daemon());
    a.hear(Event::Scope(frame(0)));
    assert!(screen(&mut a).contains("osc · trace"));
}

#[tokio::test]
async fn samples_are_asked_for_only_while_the_osc_is_on_screen() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let mut a = app(Some(tx));
    let mut asked = |a: &mut App| {
        a.want_widget_data();
        std::iter::from_fn(|| rx.try_recv().ok()).filter_map(|c| if let Command::Scope { on } = c { Some(on) } else { None }).collect::<Vec<_>>()
    };
    assert!(asked(&mut a).is_empty(), "not before there is a Daemon");
    a.link = crate::app::Link::Connected { version: String::new() };
    a.on_connected();
    assert_eq!(asked(&mut a), [true]);
    assert!(asked(&mut a).is_empty(), "once");
    let with = std::mem::replace(&mut a.layout, Node::pane(Widget::Home).into());
    assert_eq!(asked(&mut a), [false]);
    a.layout = with;
    assert_eq!(asked(&mut a), [true]);
    // the Daemon restarted: asked again
    a.on_connected();
    assert_eq!(asked(&mut a), [true]);
}

/// Every look, from the smallest Pane to a full screen, with sound and without, stays inside it.
#[test]
fn every_look_draws_at_every_size_and_stays_inside() {
    let whole = Rect::new(0, 0, 210, 60);
    for &look in OscLook::ALL {
        let mut a = app(None);
        a.config.osc.look = Some(look);
        let mut k = 0;
        // (one look going through the sizes: a Pane being resized)
        for (w, h) in [(20, 6), (22, 6), (58, 18), (33, 40), (150, 9), (200, 50), (24, 8), (1, 1), (4, 2), (5, 3), (58, 18)] {
            let r = Rect::new(3, 2, w, h);
            let mut buf = Buffer::empty(whole);
            buf.content.iter_mut().for_each(|c| _ = c.set_symbol("x"));
            play(&mut a, &mut buf, r, k, 12);
            k += 12;
            let lit = r.positions().filter(|p| buf[*p].symbol() != " ").count();
            assert!(lit * 20 > r.area() as usize || w < 20, "{} at {w}×{h}: only {lit} cells lit", look.name());
            assert!(whole.positions().filter(|p| !r.contains(*p)).all(|p| buf[p].symbol() == "x"), "{} at {w}×{h} drew outside", look.name());
        }
    }
}

/// The Client slows down once no cell changes: a paused look comes to that, soon, and starts moving again after.
#[test]
fn every_look_comes_exactly_to_rest_when_paused() {
    for (w, h) in [(58, 18), (22, 6), (198, 48)] {
        for &look in OscLook::ALL {
            let r = Rect::new(0, 0, w, h);
            let mut a = app(None);
            a.config.osc.look = Some(look);
            let th = a.theme.clone();
            let mut buf = Buffer::empty(r);
            play(&mut a, &mut buf, r, 0, 90);
            let playing = buf.clone();
            a.playback.status = PlayStatus::Paused;
            let mut last_change = 0;
            for i in 1..=150 {
                let before = buf.clone();
                clear(&mut buf, r);
                draw_after(&mut buf, r, &mut a, &th, FRAME);
                if buf != before {
                    last_change = i;
                }
            }
            assert!(last_change <= 75, "{} at {w}×{h}: still moving {last_change} frames after the pause", look.name());
            let rest = buf.clone();
            assert_ne!(rest, playing, "{}: the pause shows", look.name());
            a.playback.status = PlayStatus::Playing;
            play(&mut a, &mut buf, r, 90, 30);
            assert_ne!(buf, rest, "{}: it plays on", look.name());
        }
    }
}

/// The picture moves by the clock: a second of music in 15 frames or in 60 ends with the same strip written.
#[test]
fn the_strip_recorder_writes_as_much_at_any_frame_rate() {
    let r = Rect::new(0, 0, 60, 18);
    let written = |rate: u32| {
        let mut a = app(None);
        a.config.osc.look = Some(OscLook::Sweep);
        let th = a.theme.clone();
        let mut buf = Buffer::empty(r);
        let mut k = 0;
        for i in 0..rate * 2 {
            while k * rate <= i * 30 {
                a.hear(Event::Scope(frame(k)));
                k += 1;
            }
            clear(&mut buf, r);
            draw_after(&mut buf, r, &mut a, &th, 1.0 / rate as f32);
        }
        // where the writing line is
        (0..r.width).find(|x| buf[(*x, 0)].symbol() == "│").expect("the writing line")
    };
    let (slow, fast) = (written(15), written(60));
    // two seconds of six are a third of the picture
    assert!(slow.abs_diff(fast) <= 1 && (17..=21).contains(&fast), "{slow} and {fast} of {}", r.width);
}

/// The strip stands still: from frame to frame only a few cells change, so little goes to the terminal.
#[test]
fn the_strip_recorder_changes_few_cells_a_frame() {
    let r = Rect::new(0, 0, 198, 48);
    let mut a = app(None);
    a.config.osc.look = Some(OscLook::Sweep);
    let mut buf = Buffer::empty(r);
    play(&mut a, &mut buf, r, 0, 240);
    let (mut changed, mut lit) = (0, 0);
    for k in 240..300 {
        let before = buf.clone();
        play(&mut a, &mut buf, r, k, 1);
        changed += before.diff(&buf).len();
        lit += buf.content().iter().filter(|c| c.symbol() != " ").count();
    }
    assert!(changed * 5 < lit, "{changed} of {lit} lit cells changed");
}

/// Every beat gets one mark, at the same distance from the last, at 15 frames a second as at 60.
#[test]
fn a_beat_is_marked_once_at_any_frame_rate() {
    let r = Rect::new(0, 0, 120, 18);
    let marks = |rate: u32| {
        let mut a = app(None);
        a.config.osc.look = Some(OscLook::Sweep);
        let th = a.theme.clone();
        let mut buf = Buffer::empty(r);
        let mut k = 0;
        for i in 0..rate * 4 {
            while k * rate <= i * 30 {
                a.hear(Event::Scope(frame(k)));
                k += 1;
            }
            clear(&mut buf, r);
            draw_after(&mut buf, r, &mut a, &th, 1.0 / rate as f32);
        }
        // (the row above the readout)
        (0..r.width).filter(|x| buf[(*x, r.height - 2)].symbol() == "▴").collect::<Vec<_>>()
    };
    let (slow, fast) = (marks(15), marks(60));
    // half a second is ten of the 120 columns (the first note may count or not)
    assert!((7..=8).contains(&fast.len()) && slow.len().abs_diff(fast.len()) <= 1, "{slow:?} {fast:?}");
    assert!(fast.windows(2).chain(slow.windows(2)).all(|w| (8..=12).contains(&(w[1] - w[0]))), "{slow:?} {fast:?}");
}

/// Time to draw a frame of each look: `cargo test --release -p singularity osc_cpu -- --ignored --nocapture`.
#[test]
#[ignore]
fn osc_cpu() {
    for (w, h) in [(60, 20), (200, 50)] {
        for &look in OscLook::ALL {
            let r = Rect::new(0, 0, w, h);
            let mut a = app(None);
            a.config.osc.look = Some(look);
            let th = a.theme.clone();
            let mut buf = Buffer::empty(r);
            play(&mut a, &mut buf, r, 0, 60);
            let (mut each, mut hear) = (vec![], vec![]);
            for k in 60..660 {
                let f = frame(k);
                let t = Instant::now();
                a.osc.samples(&f);
                hear.push(t.elapsed().as_secs_f64() * 1e6);
                clear(&mut buf, r);
                let t = Instant::now();
                draw_after(&mut buf, r, &mut a, &th, FRAME);
                each.push(t.elapsed().as_secs_f64() * 1e6);
            }
            each.sort_by(f64::total_cmp);
            hear.sort_by(f64::total_cmp);
            println!("{:>8} {w}×{h}: median {:.0} µs, 99th {:.0} µs a frame; taking in the samples {:.0} µs", look.name(), each[300], each[594], hear[300]);
        }
    }
}
