//! The oscilloscope Widget (D96): the sound's own samples from the Daemon (`Event::Scope`), drawn in one of a few
//! looks. A click on the picture (or v) goes to the next look; `[osc]` in `config.toml` remembers it. Everything moves
//! by the clock, not by the frame count, and comes exactly to rest when the music pauses, so the Client can slow down.
//! A Daemon from before the samples answers nothing: then today's drawing from the bands stays (`widgets::scope`).

mod phosphor;
mod ridge;
mod ring;
mod stream;
mod sweep;
mod trace;

use crate::app::{App, Hit};
use crate::dots::{self, Dots};
use crate::theme::Theme;
use crate::ui::text;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use singularity_config::{Osc, OscLook};
use std::time::{Duration, Instant};
use stream::{Lock, Pitch, Stream};

/// Spectrum frames with sound in them, without one of samples, before the Daemon counts as too old for samples (half
/// a second of music).
const UNANSWERED: u32 = 15;
/// Samples this old are no longer the music (the tap stopped, or it fell silent).
const STALE: Duration = Duration::from_millis(300);
/// The longest step a picture takes at once: after a longer pause between frames it goes on from there.
const LONGEST: f32 = 1.0;

/// What a look draws one frame from.
pub(crate) struct Moment<'a> {
    stream: &'a Stream,
    /// seconds since the last frame
    dt: f32,
    /// music is coming in; false: ease to rest
    live: bool,
    /// where the picture goes
    plot: Rect,
    /// too small for a readout and fine marks
    small: bool,
    /// a cell's height over its width
    aspect: f32,
    set: &'a Osc,
    th: &'a Theme,
}

impl Moment<'_> {
    /// What is left after `dt` of something that keeps `share` of itself each thirtieth of a second.
    fn keep(&self, share: f32) -> f32 {
        share.powf(self.dt * 30.0)
    }

    /// What is left after `dt` of something that fades over about `secs` (0: nothing).
    fn fade(&self, secs: f32) -> f32 {
        if secs <= 0.0 { 0.0 } else { (-self.dt / secs).exp() }
    }

    /// The picture's size in braille dots.
    fn dots(&self) -> (usize, usize) {
        (self.plot.width as usize * 2, self.plot.height as usize * 4)
    }
}

/// One look: it keeps its picture between frames and draws the next. Returns its readout, for the row under it.
trait Look {
    fn draw(&mut self, buf: &mut Buffer, m: &Moment) -> Readout;
}

/// The line under the picture: what it shows, and the bass note where that means something and is sure.
struct Readout {
    left: String,
    hz: Option<u32>,
}

fn new_look(look: OscLook) -> Box<dyn Look> {
    match look {
        OscLook::Trace => Box::<trace::Trace>::default(),
        OscLook::Sweep => Box::<sweep::Sweep>::default(),
        OscLook::Ridge => Box::<ridge::Ridge>::default(),
        OscLook::Ring => Box::<ring::Ring>::default(),
        OscLook::Phosphor => Box::<phosphor::Phosphor>::default(),
    }
}

/// The oscilloscope's state across frames.
#[derive(Default)]
pub struct State {
    stream: Stream,
    look: Option<(OscLook, Box<dyn Look>)>,
    drawn: Option<Instant>,
    waiting: Waiting,
}

/// Whether this Daemon sends samples.
#[derive(Default)]
enum Waiting {
    #[default]
    Unasked,
    /// no answer yet, for this many spectrum frames with sound in them
    Asked(u32),
    Answered,
}

impl State {
    /// A new connection: another Daemon, maybe an older one.
    pub fn connected(&mut self) {
        self.waiting = Waiting::Unasked;
    }

    /// The Daemon was asked for samples.
    pub fn asked(&mut self) {
        if !matches!(self.waiting, Waiting::Answered) {
            self.waiting = Waiting::Asked(0);
        }
    }

    pub fn samples(&mut self, f: &singularity_proto::ScopeFrame) {
        self.waiting = Waiting::Answered;
        self.stream.push(f);
    }

    /// A spectrum frame came; `sound`: with something in it, while samples are asked for.
    pub fn bands(&mut self, sound: bool) {
        if let Waiting::Asked(n) = &mut self.waiting
            && sound
        {
            *n += 1;
        }
    }

    /// The Daemon plays but sends no samples: it is from before them.
    pub fn old_daemon(&self) -> bool {
        matches!(self.waiting, Waiting::Asked(n) if n >= UNANSWERED)
    }
}

/// Draws the oscilloscope in `r`, inside its Pane's frame.
pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    if app.osc.old_daemon() {
        return crate::widgets::scope(buf, r, app, th);
    }
    let now = Instant::now();
    let dt = app.osc.drawn.replace(now).map_or(1.0 / 30.0, |t| (now - t).as_secs_f32());
    draw_after(buf, r, app, th, dt);
    app.hit(r, Hit::Osc);
}

/// [`draw`], `dt` seconds after the last time.
fn draw_after(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme, dt: f32) {
    if r.width < 4 || r.height < 2 {
        return;
    }
    let dt = dt.clamp(0.0, LONGEST);
    let playing = matches!(app.playback.status, singularity_proto::PlayStatus::Playing | singularity_proto::PlayStatus::Buffering);
    let aspect = app.cell_px.map_or(2.0, |(w, h)| (h / w) as f32);
    let wanted = app.osc_look_now();
    let State { stream, look, .. } = &mut app.osc;
    let live = playing && stream.age().is_some_and(|a| a < STALE);
    if live {
        stream.advance(dt);
    } else {
        stream.rest();
    }
    let set = &app.config.osc;
    if look.as_ref().is_none_or(|(l, _)| *l != wanted) {
        *look = Some((wanted, new_look(wanted)));
    }
    let Some((_, look)) = look else { return };
    let small = r.height < 10 || r.width < 34;
    // the last row is the readout when there's room
    let plot = if small { r } else { Rect { height: r.height - 1, ..r } };
    let out = look.draw(buf, &Moment { stream, dt, live, plot, small, aspect, set, th });
    if !small {
        let y = r.bottom() - 1;
        let right = if !playing { "hold".to_string() } else { out.hz.filter(|_| live).map_or(String::new(), |f| format!("{f} Hz")) };
        let w = right.chars().count() as u16;
        text(buf, r.x + 1, y, r.width - 3 - w, &out.left, th.s(th.dim));
        text(buf, r.right() - 1 - w, y, w, &right, th.s(th.dim));
    }
}

impl App {
    /// The look it draws: config.toml's, else the Design's own (D102).
    pub(crate) fn osc_look_now(&self) -> OscLook {
        self.config.osc.look.unwrap_or(self.shown.built_in().osc)
    }

    /// The osc's look as its Pane's title says it; None with a Daemon too old for looks.
    pub(crate) fn osc_look(&self) -> Option<&'static str> {
        (!self.osc.old_daemon()).then(|| self.osc_look_now().name())
    }

    /// The next look, remembered in `config.toml`.
    pub(crate) fn osc_next_look(&mut self) {
        let look = self.osc_look_now().next();
        if self.remember_look("osc.look", look.name()) {
            self.config.osc.look = Some(look);
            self.say(format!("Osc look: {}", look.name()));
        }
    }

    /// Write a Widget's look to `config.toml`; false (and it says why) if it can't be.
    pub(crate) fn remember_look(&mut self, key: &str, name: &str) -> bool {
        if let Some(p) = self.config_path()
            && let Err(e) = singularity_config::set(&p, singularity_config::DEFAULT_CONFIG, key, name.into())
        {
            self.say(format!("Couldn't change config.toml: {e}"));
            return false;
        }
        self.config_written();
        self.read_config_text();
        true
    }
}

/// `src` stretched or squeezed over `out` (linear; the sources are low-passed for the widths they are drawn at).
fn fit(src: &[f32], out: &mut [f32]) {
    let (n, w) = (src.len(), out.len());
    if n < 2 || w < 2 {
        return out.fill(src.first().copied().unwrap_or(0.0));
    }
    let step = (n - 1) as f32 / (w - 1) as f32;
    for (i, o) in out.iter_mut().enumerate() {
        let x = i as f32 * step;
        let k = (x as usize).min(n - 2);
        *o = src[k] + (src[k + 1] - src[k]) * (x - k as f32);
    }
}

/// The largest swing in `v`.
fn swing(v: &[f32]) -> f32 {
    v.iter().fold(0.0, |a, x| a.max(x.abs()))
}

#[cfg(test)]
mod tests;
