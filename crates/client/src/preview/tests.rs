//! The preview as the picker shows it: whose music it moves to, what it asks the Daemon for, and that nothing else on
//! screen takes part.

use super::*;
use crate::app::Hit;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use singularity_proto::Command;
use tokio::sync::mpsc;

fn app() -> App {
    let mut a = App::new(None);
    a.set_layout(crate::layout::Node::eight_panes());
    a
}

/// Opens the picker on the stream's Pane with `w` highlighted.
fn highlight(a: &mut App, w: Widget) {
    let pane = a.layout.pane_of(Widget::Stream).unwrap();
    a.open_widget_picker(pane);
    let i = a.widget_choices().iter().position(|c| c.widget == w).unwrap_or_else(|| panic!("{w} isn't offered"));
    a.widget_picker_mut().unwrap().sel = i;
}

fn frame(a: &mut App, w: u16, h: u16) -> Buffer {
    a.tick();
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| crate::ui::frame(f, a)).unwrap();
    t.backend().buffer().clone()
}

fn words(b: &Buffer) -> String {
    b.content.iter().map(|c| c.symbol()).collect()
}

/// A Widget the layout doesn't show that moves with the music.
fn off_screen(a: &App) -> Widget {
    Widget::ALL.iter().copied().find(|w| crate::widget_catalogue::facts(*w).spectrum && !is_hole(Some(*w)) && !a.layout.has(*w)).unwrap()
}

#[test]
fn without_music_it_moves_to_the_test_clip_and_nothing_else_does() {
    let mut a = app();
    let w = off_screen(&a);
    highlight(&mut a, w);
    let b = frame(&mut a, 160, 48);
    assert!(words(&b).contains("a silent test clip"));
    assert!(a.preview.clip.as_ref().is_some_and(|c| c.meters.frame.as_ref().is_some_and(|f| f.level > 0)));
    // the rest of the screen hears nothing and isn't playing
    assert!(a.meters.frame.is_none() && a.meters.history.is_empty());
    assert_eq!(a.playback.status, App::new(None).playback.status);
    a.close_if_open(crate::app::Modal::WidgetPicker);
    frame(&mut a, 160, 48);
    assert!(a.preview.clip.is_none(), "the clip ends with the picker");
}

#[test]
fn it_moves_to_the_music_that_plays() {
    let mut a = app();
    let w = off_screen(&a);
    a.playback.status = PlayStatus::Playing;
    highlight(&mut a, w);
    // just opened: the music's first frame is on its way, no clip before it
    assert!(words(&frame(&mut a, 160, 48)).contains("your music"));
    a.preview.of = Some((w, Instant::now() - PATIENCE));
    assert!(words(&frame(&mut a, 160, 48)).contains("a silent test clip"), "it plays somewhere this computer can't hear");
    a.meters.push(heard(3));
    assert!(words(&frame(&mut a, 160, 48)).contains("your music"));
}

#[test]
fn the_daemon_sends_the_spectrum_only_while_the_preview_moves_with_it() {
    let (tx, mut rx) = mpsc::channel(64);
    let mut a = App::new(Some(tx));
    // (a layout without a meter)
    use crate::layout::{Axis, Node, Size};
    a.set_layout(Node::split(Axis::Horizontal, Size::Ratio(0.6), Node::pane(Widget::Home), Node::pane(Widget::Queue)));
    a.link = Link::Connected { version: String::new() };
    let mut sent = |a: &mut App| {
        frame(a, 160, 48);
        std::iter::from_fn(|| rx.try_recv().ok()).filter(|c| matches!(c, Command::Spectrum { .. } | Command::Scope { .. })).collect::<Vec<_>>()
    };
    sent(&mut a);
    a.open_widget_picker(a.layout.pane_of(Widget::Queue).unwrap());
    let at = |a: &App, w| a.widget_choices().iter().position(|c| c.widget == w).unwrap();
    a.widget_picker_mut().unwrap().sel = at(&a, Widget::Scope);
    assert_eq!(sent(&mut a), [Command::Spectrum { on: true }, Command::Scope { on: true }]);
    a.widget_picker_mut().unwrap().sel = at(&a, Widget::Marquee);
    assert_eq!(sent(&mut a), [Command::Spectrum { on: false }, Command::Scope { on: false }]);
    a.widget_picker_mut().unwrap().sel = at(&a, Widget::Fft);
    assert_eq!(sent(&mut a), [Command::Spectrum { on: true }]);
    a.close_if_open(crate::app::Modal::WidgetPicker);
    assert_eq!(sent(&mut a), [Command::Spectrum { on: false }]);
}

/// Every Widget draws inside the preview at every size, and a click there picks nothing.
#[test]
fn every_widget_previews_within_its_box_and_cant_be_clicked() {
    let mut a = app();
    let pane = a.layout.pane_of(Widget::Stream).unwrap();
    a.open_widget_picker(pane);
    for i in 0..a.widget_choices().len() {
        a.widget_picker_mut().unwrap().sel = i;
        for (w, h) in [(160, 48), (100, 24), (96, 16)] {
            // (the well says what it runs on when its size changes: a notice, over everything)
            frame(&mut a, w, h);
            a.toast = None;
            let b = frame(&mut a, w, h);
            let p = *a.overlays.iter().find(|o| o.width > 90).expect("the picker, with its preview");
            for y in p.y + 1..p.bottom() - 1 {
                assert_eq!(b[(p.right() - 1, y)].symbol(), "│", "row {i} at {w}×{h}: over the popup's frame");
                assert_eq!(b[(p.x + 59, y)].symbol(), "│", "row {i} at {w}×{h}: over the list");
            }
            let list = Rect { width: 60, ..p };
            let inside = a.hits.iter().filter(|(r, h)| matches!(h, Hit::PickWidget(_)) && r.intersects(p)).count();
            assert!(inside > 0);
            assert!(a.hits[a.hits_in_panes..].iter().all(|(r, h)| !matches!(h, Hit::PickWidget(_)) || list.union(*r) == list));
        }
    }
    // no room: the list alone, as before
    assert_eq!(crate::panemenu::rect(Rect::new(0, 0, 90, 30), &a).width, 60);
}

/// The clip is the same every time and has something in it for every meter, without ever clipping into a wall.
#[test]
fn the_clip_sounds_like_music() {
    let all: Vec<SpectrumFrame> = (0..480).map(heard).collect();
    assert_eq!(all.iter().filter(|f| f.beat).count(), 32, "two beats a second");
    let levels: Vec<u8> = all.iter().map(|f| f.level).collect();
    assert!(levels.iter().max().unwrap() - levels.iter().min().unwrap() > 60 && *levels.iter().max().unwrap() < 255);
    let s = sound(40);
    assert_eq!(s.len(), 2 * SCOPE_HOP);
    assert!(s.iter().any(|v| v.unsigned_abs() > 30) && s.iter().all(|v| v.unsigned_abs() < 127));
}
