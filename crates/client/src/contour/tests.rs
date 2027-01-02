//! The contour map, driven through the App with the Daemon's spectrum frames.

use super::*;
use crate::layout::{Axis, Node, Size};
use crate::pane::Widget;
use singularity_proto::Event;

const FRAME: f32 = 1.0 / 30.0;

/// Frame `k` of a groove: bass on the beat, a pad in the middle, hats between, as the Daemon's bands show them.
fn frame(k: u32) -> SpectrumFrame {
    let beat = k % 15;
    let thump = (-(beat as f32) / 5.0).exp();
    let hat = (-(((k + 7) % 15) as f32) / 3.0).exp();
    let band = |b: usize| match b {
        0..=16 => 0.35 + 0.55 * thump,
        17..=40 => 0.45 + 0.15 * (k as f32 / 40.0 + b as f32 / 6.0).sin(),
        _ => 0.12 + 0.45 * hat,
    };
    SpectrumFrame { bands: (0..64).map(|b| (band(b) * 255.0) as u8).collect(), level: 150, vu: [150; 2], beat: beat == 0, out_level: 150, out_vu: [150; 2], out_bands: [120; 3] }
}

fn app() -> App {
    let mut a = App::new(None);
    a.layout = Node::split(Axis::Horizontal, Size::Ratio(0.5), Node::pane(Widget::Home), Node::pane(Widget::Contour)).into();
    a.playback.status = PlayStatus::Playing;
    a
}

fn again(a: &mut App, buf: &mut Buffer, r: Rect) {
    let th = a.theme.clone();
    r.positions().for_each(|p| buf[p].reset());
    draw_after(buf, r, a, &th, Some(FRAME));
}

/// `n` frames of music from `from` on into `buf`'s `r`.
fn play(a: &mut App, buf: &mut Buffer, r: Rect, from: u32, n: u32) {
    for k in from..from + n {
        a.hear(Event::Spectrum(frame(k)));
        again(a, buf, r);
    }
}

fn lit(buf: &Buffer, r: Rect) -> usize {
    r.positions().filter(|p| buf[*p].symbol() != " ").count()
}

/// One map going through the sizes, as a Pane being resized does, wide, tall and tiny.
#[test]
fn it_draws_at_every_size_and_stays_inside() {
    let whole = Rect::new(0, 0, 210, 60);
    let mut a = app();
    for (i, (w, h)) in [(14, 3), (22, 6), (58, 18), (28, 50), (150, 7), (200, 50), (1, 1), (4, 2), (5, 3), (58, 18)].into_iter().enumerate() {
        let r = Rect::new(3, 2, w, h);
        let mut buf = Buffer::empty(whole);
        buf.content.iter_mut().for_each(|c| _ = c.set_symbol("x"));
        play(&mut a, &mut buf, r, i as u32 * 30, 30);
        assert!(lit(&buf, r) * 20 > r.area() as usize || w < 14, "{w}×{h}: only {} cells lit", lit(&buf, r));
        assert!(whole.positions().filter(|p| !r.contains(*p)).all(|p| buf[p].symbol() == "x"), "{w}×{h} drew outside");
    }
}

/// The Client slows down once no cell changes: a paused map comes to that within three seconds, always to the same plain,
/// and the hills rise again after.
#[test]
fn it_comes_exactly_to_rest_when_paused() {
    for (w, h) in [(58, 18), (22, 6), (198, 48), (28, 50)] {
        let r = Rect::new(0, 0, w, h);
        let mut plain = Buffer::empty(r);
        let mut fresh = app();
        fresh.playback.status = PlayStatus::Idle;
        again(&mut fresh, &mut plain, r);
        assert!(lit(&plain, r) > 0, "{w}×{h}: the plain shows without music");
        let mut a = app();
        let mut buf = Buffer::empty(r);
        play(&mut a, &mut buf, r, 0, 200);
        assert_ne!(buf, plain);
        a.playback.status = PlayStatus::Paused;
        let mut last_change = 0;
        for i in 1..=240 {
            let before = buf.clone();
            again(&mut a, &mut buf, r);
            if buf != before {
                last_change = i;
            }
        }
        assert!((10..=90).contains(&last_change), "{w}×{h}: the last change came {last_change} frames after the pause");
        assert_eq!(buf, plain, "{w}×{h}");
        a.playback.status = PlayStatus::Playing;
        play(&mut a, &mut buf, r, 200, 30);
        assert_ne!(buf, plain, "{w}×{h}: it plays on");
    }
}

/// The hills rise by the clock: half a second of the same sound in 5 frames or in 30 ends at the same height.
#[test]
fn it_moves_by_the_clock() {
    let after = |frames: u32| {
        let mut a = app();
        let f = SpectrumFrame { beat: false, ..frame(3) };
        for _ in 0..frames {
            let s = &mut a.contour;
            step(&mut s.parts, &mut s.beat, &mut s.drift, Some(&f), 0.5 / frames as f32);
        }
        (a.contour.parts, a.contour.drift)
    };
    let (slow, fast) = (after(5), after(30));
    assert!(slow.0.iter().zip(fast.0).all(|(a, b)| (a - b).abs() < 1e-3) && (slow.1 - fast.1).abs() < 1e-3, "{slow:?} {fast:?}");
    assert!(slow.0[0] > 0.3);
}

/// Drawn more often than it steps (a divider being dragged), it shows the same map, all of it.
#[test]
fn between_steps_it_shows_the_same_map() {
    let r = Rect::new(0, 0, 58, 18);
    let mut a = app();
    let mut buf = Buffer::empty(r);
    play(&mut a, &mut buf, r, 0, 60);
    let shown = buf.clone();
    a.hear(Event::Spectrum(frame(60)));
    r.positions().for_each(|p| buf[p].reset());
    let th = a.theme.clone();
    draw_after(&mut buf, r, &mut a, &th, None);
    assert_eq!(buf, shown);
}

/// Time to draw a frame and the cells it changes: `cargo test --release -p singularity contour_cpu -- --ignored --nocapture`.
#[test]
#[ignore]
fn contour_cpu() {
    for (w, h) in [(24, 8), (60, 20), (200, 50)] {
        let r = Rect::new(0, 0, w - 2, h - 2);
        let mut a = app();
        let th = a.theme.clone();
        let mut buf = Buffer::empty(r);
        play(&mut a, &mut buf, r, 0, 60);
        let (mut each, mut changed, mut shown) = (vec![], 0, 0);
        for k in 60..660 {
            a.hear(Event::Spectrum(frame(k)));
            let before = buf.clone();
            r.positions().for_each(|p| buf[p].reset());
            let t = Instant::now();
            draw_after(&mut buf, r, &mut a, &th, Some(FRAME));
            each.push(t.elapsed().as_secs_f64() * 1e6);
            changed += before.diff(&buf).len();
            shown += lit(&buf, r);
        }
        each.sort_by(f64::total_cmp);
        println!("contour {w}×{h}: median {:.0} µs, 99th {:.0} µs a frame; {} of {} cells changed a frame ({} lit)", each[300], each[594], changed / 600, r.area(), shown / 600);
    }
}
