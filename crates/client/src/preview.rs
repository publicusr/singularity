//! The live preview in the Widget picker (D108): the highlighted Widget at work beside the list, before it is picked.
//! It is the Widget itself, drawn by the Widget catalogue with what it has to show now. One that moves with the music
//! moves with the owner's while it plays here; else with a silent test clip (`Clip`): a made-up bar of a song, as the
//! Daemon would describe it, never sound. The clip is only swapped in while the preview is drawn, so nothing else on
//! screen ever moves to it.
//!
//! A Widget that is on screen already isn't drawn a second time (the two would share their state): the preview says
//! so. Nor is a black hole: it bends what is around its Pane. Previews are drawn in cells, whatever the terminal: a
//! picture over a popup would leave the popup's order (D16). Nothing in one can be clicked.

use crate::app::{App, Link};
use crate::house;
use crate::layout::is_hole;
use crate::meters::Meters;
use crate::pace::{PICTURE_FPS, Steps};
use crate::pane::Widget;
use crate::theme::Theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use singularity_proto::{PlayStatus, SCOPE_HOP, SCOPE_RATE, ScopeFrame, SpectrumFrame};
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

/// How long the music that plays gets to send its first frame before the test clip takes over (it plays on another
/// device, or the Daemon can't hear it).
const PATIENCE: Duration = Duration::from_millis(700);

/// The open picker's preview.
#[derive(Default)]
pub struct State {
    /// the Widget drawn last, and since when
    of: Option<(Widget, Instant)>,
    clip: Option<Clip>,
}

/// The silent test clip: what the meters and the osc would hear.
struct Clip {
    steps: Steps,
    /// frames so far
    n: u32,
    meters: Meters,
    osc: crate::osc::State,
}

impl Clip {
    /// The clip, already playing for a while (the loudness Widget draws the last minute).
    fn new() -> Clip {
        let mut c = Clip { steps: Steps::default(), n: 0, meters: Meters::default(), osc: Default::default() };
        for _ in 0..PICTURE_FPS * 60 {
            c.meters.push(heard(c.n));
            c.n += 1;
        }
        c
    }

    /// On by the time since the last step.
    fn play(&mut self, now: Instant) {
        let Some(dt) = self.steps.next(now) else { return };
        // (a slow screen skips no sound, but never catches up on more than a moment)
        for _ in 0..((dt * PICTURE_FPS as f32).round() as u32).clamp(1, 8) {
            self.meters.push(heard(self.n));
            self.osc.samples(&ScopeFrame { seq: self.n, samples: sound(self.n) });
            self.n = self.n.wrapping_add(1);
        }
    }
}

/// Seconds into the beat (120 a minute) at `t`, and which beat of four it is.
fn beat(t: f32) -> (f32, u32) {
    ((t * 2.0).fract() / 2.0, (t * 2.0) as u32 % 4)
}

/// The notes of the clip's four chords, in Hz: one chord a bar.
const CHORDS: [[f32; 3]; 4] = [[220.0, 261.6, 329.6], [174.6, 220.0, 261.6], [261.6, 329.6, 392.0], [196.0, 246.9, 293.7]];

/// The spectrum of the clip's frame `n`.
fn heard(n: u32) -> SpectrumFrame {
    let t = n as f32 / PICTURE_FPS as f32;
    let (since, which) = beat(t);
    let (kick, snare) = ((-since * 9.0).exp(), if which % 2 == 1 { (-since * 12.0).exp() } else { 0.0 });
    let hat = (-(t * 4.0).fract() / 4.0 * 22.0).exp();
    // it swells and falls over eight bars
    let swell = 0.78 + 0.22 * (t * TAU / 16.0).sin();
    let bands: Vec<u8> = (0..64)
        .map(|i| {
            let x = i as f32 / 63.0;
            let bump = |at: f32, wide: f32| (-((x - at) / wide).powi(2)).exp();
            let tune = 0.40 + 0.16 * (t * 1.3).sin();
            let v = 0.95 * kick * bump(0.08, 0.10) + 0.55 * bump(0.16, 0.07) + 0.55 * snare * bump(0.55, 0.20) + 0.6 * bump(tune, 0.07) + 0.4 * bump(tune + 0.17, 0.05) + 0.5 * hat * bump(0.88, 0.10) + 0.12;
            ((v * swell).min(1.0) * 255.0) as u8
        })
        .collect();
    let level = ((0.45 + 0.35 * kick + 0.15 * snare) * swell * 255.0) as u8;
    let side = |p: f32| ((0.5 + 0.35 * kick + 0.1 * (t * 1.7 + p).sin()) * swell * 255.0) as u8;
    let vu = [side(0.0), side(1.6)];
    let third = |a: usize, b: usize| (bands[a..b].iter().map(|v| *v as u32).sum::<u32>() / (b - a) as u32) as u8;
    let out_bands = [third(0, 16), third(16, 44), third(44, 64)];
    SpectrumFrame { out_bands, bands, level, vu, beat: n.is_multiple_of(PICTURE_FPS as u32 / 2), out_level: level, out_vu: vu }
}

/// The samples of the clip's frame `n`, left and right in turn: the same chords with a soft bass, a little wider than
/// mono.
fn sound(n: u32) -> Vec<i8> {
    let from = n as u64 * SCOPE_HOP as u64;
    (0..SCOPE_HOP as u64)
        .flat_map(|k| {
            // (f64: an f32 runs out of digits within minutes)
            let t = (from + k) as f64 / SCOPE_RATE as f64;
            let (since, _) = beat((t % 8.0) as f32);
            let chord = &CHORDS[(t / 2.0) as usize % 4];
            let tone = |hz: f32, turn: f32| ((t * hz as f64).fract() as f32 * TAU + turn).sin();
            let side = |wide: f32| {
                let notes: f32 = chord.iter().enumerate().map(|(i, hz)| tone(*hz, wide * i as f32)).sum::<f32>() * 0.16;
                let v = notes + 0.34 * tone(chord[0] / 4.0, 0.0) * (1.0 - 0.4 * since) + 0.2 * tone(52.0, 0.0) * (-since * 9.0).exp();
                (v.clamp(-1.0, 1.0) * 120.0) as i8
            };
            [side(0.0), side(0.5)]
        })
        .collect()
}

impl App {
    /// The Widget the open picker previews: its highlighted one, unless that is on screen or a black hole.
    pub fn previewed(&self) -> Option<Widget> {
        let c = *self.widget_choices().get(self.widget_picker()?.sel)?;
        (c.from.is_none() && !is_hole(Some(c.widget))).then_some(c.widget)
    }

    /// Called every frame: what the preview needs from the Daemon is asked for when it changes (the spectrum only
    /// while the picker shows a Widget that moves with it).
    pub(crate) fn preview_tick(&mut self) {
        // (the common case, each frame: no picker, and none just closed)
        if self.widget_picker().is_none() && self.preview.of.is_none() {
            return;
        }
        let now = self.previewed();
        if now == self.preview.of.map(|(w, _)| w) {
            return;
        }
        self.preview.of = now.map(|w| (w, Instant::now()));
        if self.widget_picker().is_none() {
            self.preview = State::default();
        }
        if matches!(self.link, Link::Connected { .. }) {
            self.want_widget_data();
        }
    }

    /// Whether the preview moves to the music that plays, not to the test clip.
    fn preview_hears_music(&self) -> bool {
        let playing = matches!(self.playback.status, PlayStatus::Playing | PlayStatus::Buffering);
        playing && (self.meters.frame.is_some() || self.preview.of.is_some_and(|(_, t)| t.elapsed() < PATIENCE))
    }
}

/// The preview of the picker's highlighted row in `r`: its name over a hairline, the Widget, and what it moves to.
pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    let Some(c) = app.widget_picker().map(|p| p.sel).and_then(|i| app.widget_choices().get(i).copied()) else { return };
    if r.width < 12 || r.height < 6 {
        return;
    }
    let (x, w) = house::sides(r);
    house::heading(buf, x, r.y, w, &crate::ui::pane_name(app.shown.design(), c.widget), "", th);
    let body = Rect { y: r.y + 1, height: r.height - 2, ..r };
    let Some(widget) = app.previewed() else {
        let why = if c.from.is_some() { "it is on screen already" } else { "it bends the light around its pane: pick it to see it" };
        return house::empty(buf, body, why, th);
    };
    let moves = crate::widget_catalogue::facts(widget).spectrum;
    let clip = moves && !app.preview_hears_music();
    if moves {
        let note = if clip { "a silent test clip" } else { "your music" };
        crate::ui::text(buf, x, r.bottom() - 1, w, note, th.s(th.dim));
    }
    // in cells, and nothing in it to click
    let (kitty, hits) = (app.kitty.take(), app.hits.len());
    if clip {
        let mut c = app.preview.clip.take().unwrap_or_else(Clip::new);
        c.play(Instant::now());
        let status = std::mem::replace(&mut app.playback.status, PlayStatus::Playing);
        std::mem::swap(&mut app.meters, &mut c.meters);
        std::mem::swap(&mut app.osc, &mut c.osc);
        crate::widget_catalogue::draw(buf, body, body, widget, app, th);
        std::mem::swap(&mut app.osc, &mut c.osc);
        std::mem::swap(&mut app.meters, &mut c.meters);
        app.playback.status = status;
        app.preview.clip = Some(c);
    } else {
        crate::widget_catalogue::draw(buf, body, body, widget, app, th);
    }
    app.hits.truncate(hits);
    app.kitty = kitty;
}

#[cfg(test)]
mod tests;
