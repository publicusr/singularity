//! The patch bay (D101): your devices as sockets with their volume, and a cable from the song to the one it plays on.
//! It is a Widget, and the picture in the devices popup (`popup`). The cable hangs, swings when it's moved and comes to
//! rest (`rope`); light runs along it while music plays. A Pane too small for the whole picture has the sockets, their
//! names and a short cable.

pub(crate) mod drag;
pub(crate) mod popup;
mod rope;

use crate::app::{App, Hit};
use crate::dots::Dots;
use crate::house::{self, clip};
use crate::pace::Steps;
use crate::theme::Theme;
use crate::ui::{blank, text};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use rope::{Hang, Rope, Spot};
use singularity_proto::{Device, PlayStatus};
use std::time::{Duration, Instant};

/// How long the plug waits in its new socket, unlit, for a move Spotify doesn't confirm, before it goes back.
const UNANSWERED: Duration = Duration::from_secs(8);
/// How long the popup stays open after a choice, so the plug is seen moving (Q313).
const LINGER: Duration = Duration::from_secs(1);
/// How long a volume set here stands against a device list that doesn't have it yet.
const VOLUME_HOLD: Duration = Duration::from_millis(2500);
/// How long the plug takes to another socket, in seconds.
const CARRY: f32 = 0.6;
/// A cable not drawn for this long (its Pane was off screen) is simply there again, hanging still.
const AWAY: f32 = 1.0;
/// Cells of the light's tail are this many shades: one that hardly changes isn't sent again.
const SHADES: f32 = 6.0;

#[derive(Default)]
pub struct State {
    /// the Pane's cable and the popup's
    pane: Cable,
    popup: Cable,
    /// the Pane's highlighted device
    pub sel: usize,
    /// the device playback was asked to move to, and when: the plug is out until it's there
    asked: Option<(String, Instant)>,
    /// when the popup closes by itself after a choice
    close_at: Option<Instant>,
    /// the popup shows the picture, not the plain list
    pictured: bool,
    volume: Option<VolumeHold>,
}

/// A device's volume just set here.
struct VolumeHold {
    id: String,
    v: u8,
    /// the last value asked for
    sent: Option<u8>,
    at: Instant,
}

impl State {
    pub fn asked(&mut self, id: &str) {
        self.asked = Some((id.into(), Instant::now()));
    }

    /// Playback was asked to move to `id`, and that hasn't been answered yet.
    pub fn is_asked(&self, id: &str) -> bool {
        self.waiting() && self.asked.as_ref().is_some_and(|(a, _)| a == id)
    }

    /// The popup opens, or is used again after a choice: it stays.
    pub fn stay(&mut self) {
        self.close_at = None;
    }

    /// A choice was made in the popup's picture: it closes in a moment.
    pub fn linger(&mut self) {
        self.close_at = Some(Instant::now() + LINGER);
    }

    pub fn pictured(&self) -> bool {
        self.pictured
    }

    /// A new list: a volume just set here stays until the list has it too.
    pub fn keep_volume(&mut self, devices: &mut [Device]) {
        let Some(h) = self.volume.as_ref() else { return };
        match devices.iter_mut().find(|d| d.id == h.id) {
            Some(d) if d.volume != Some(h.v) && h.at.elapsed() < VOLUME_HOLD => d.volume = Some(h.v),
            _ => self.volume = None,
        }
    }

    /// The list changed: the Pane's highlight stays on its device, and a move that was asked for may have happened.
    pub fn devices(&mut self, was: &[Device], now: &[Device]) {
        self.sel = if was.is_empty() { now.iter().position(|d| d.active).unwrap_or(0) } else { follow(was, now, self.sel) };
        if self.asked.as_ref().is_some_and(|(id, _)| now.iter().any(|d| d.active && d.id == *id)) {
            self.asked = None;
        }
    }

    fn waiting(&self) -> bool {
        self.asked.as_ref().is_some_and(|(_, at)| at.elapsed() < UNANSWERED)
    }
}

/// The sockets keep their places whatever plays: this computer first, then by name (the Daemon's list has the playing one
/// first).
pub fn in_order(devices: &mut [Device]) {
    devices.sort_by(|a, b| b.is_engine.cmp(&a.is_engine).then_with(|| a.name.cmp(&b.name)).then_with(|| a.id.cmp(&b.id)));
}

/// Where a highlight on row `sel` of `was` is in `now`: on the same device, or on the one that took its place.
pub fn follow(was: &[Device], now: &[Device], sel: usize) -> usize {
    let id = was.get(sel).map(|d| &d.id);
    now.iter().position(|d| Some(&d.id) == id).unwrap_or(sel.min(now.len().saturating_sub(1)))
}

/// Draws the Widget in `r`, inside its Pane's frame.
pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    let sel = app.is_focused(crate::pane::Widget::PatchBay).then_some(app.patchbay.sel);
    let show = app.patchbay.sel;
    let mut cable = std::mem::take(&mut app.patchbay.pane);
    let dt = cable.steps.next(Instant::now());
    cable.draw(buf, r, app, th, sel, show, dt);
    app.patchbay.pane = cable;
}

impl App {
    /// Every tick: the popup closes a moment after a choice.
    pub(crate) fn patchbay_tick(&mut self) {
        if self.patchbay.close_at.is_some_and(|t| Instant::now() >= t) {
            self.patchbay.close_at = None;
            self.close_if_open(crate::app::Modal::Devices);
        }
    }

    /// Keys for the focused patch bay; false for those it doesn't use.
    pub(crate) fn patchbay_key(&mut self, k: KeyEvent) -> bool {
        let n = self.devices.len();
        let sel = self.patchbay.sel;
        match k.code {
            _ if n == 0 => return false,
            KeyCode::Up => self.patchbay.sel = crate::scroll::moved(sel, -1, n),
            KeyCode::Down => self.patchbay.sel = crate::scroll::moved(sel, 1, n),
            KeyCode::Enter => self.transfer_to(sel),
            _ => return false,
        }
        true
    }
}

/// Where things go in a picture of a given size, for a number of devices.
struct Plan {
    /// the song's own corner, volumes and kinds; else only the sockets and a short cable
    big: bool,
    /// the sockets' column and the end of their rows
    x: u16,
    right: u16,
    /// the first socket's row, the rows from one to the next, and the rows each has
    y: u16,
    step: u16,
    lines: u16,
    /// how many show at once
    shown: usize,
    /// the song's first row
    song: u16,
}

/// The smallest picture with the song beside the sockets.
const BIG: (u16, u16) = (54, 10);
/// The rows of the song's corner, from its name to its jack.
const SONG: u16 = 6;

impl Plan {
    fn new(r: Rect, devices: usize) -> Plan {
        let (w, h) = (r.width, r.height);
        let big = w >= BIG.0 && h >= BIG.1;
        // a spare row above and below where there's room
        let room = if h >= 12 { h - 2 } else { h };
        let n = devices.max(1) as u16;
        let lines = if big && n * 2 <= room { 2 } else { 1 };
        let step = if lines == 2 { (room / n).clamp(2, 6) } else { 1 };
        let shown = n.min(room);
        let y = (h - (step * (shown - 1) + lines).min(h)) / 2;
        let (x, right) = if big { (w - (w * 2 / 5).clamp(29, 44), w - 1) } else { (6, (w - 1).min(50)) };
        Plan { big, x, right, y, step, lines, shown: shown as usize, song: y.min(h.saturating_sub(SONG + 4)) }
    }

    /// The first row of the socket shown at place `i`.
    fn row(&self, i: usize) -> u16 {
        self.y + i as u16 * self.step
    }

    /// The cable, hanging from the song to the socket `to` rows down the list (negative or past the end: it isn't on
    /// show, and the cable leaves the picture on that side).
    fn hang(&self, r: Rect, to: Option<i64>) -> Hang {
        let floor = r.height as f32 * 4.0 - 2.5;
        let from = if self.big { (5.0, (self.song + SONG + 1) as f32 * 4.0) } else { (1.0, self.y as f32 * 4.0 + 1.0) };
        let x = self.x as f32 * 2.0 - 1.0;
        let to = to.map(|i| match usize::try_from(i) {
            Err(_) => (x, -3.0),
            Ok(i) if i >= self.shown => (x, floor + 5.0),
            Ok(i) => (x, self.row(i) as f32 * 4.0 + 2.0),
        });
        // long enough for any socket, with some to spare
        let far = [0.0, floor].map(|y| (x - from.0).hypot(y - from.1)).into_iter().fold(0.0, f32::max);
        // (a low picture has no room for a long loop: it would lie in a heap under the jack)
        let room = (floor - from.1) + (x - from.0) + floor / 2.0;
        let length = if self.big { (far * 1.15).max(room.min(128.0)) } else { (far * 1.25).max(34.0) };
        Hang { from, to, length, floor }
    }
}

/// A place on the screen (a fractional column, a row) in the dots of the picture at `r`, kept inside it.
fn in_dots(r: Rect, x: f64, y: u16) -> Spot {
    let (w, h) = (r.width as f32 * 2.0, r.height as f32 * 4.0);
    (((x - r.x as f64) as f32 * 2.0).clamp(1.0, w - 1.0), ((y as f32 - r.y as f32) * 4.0 + 2.0).clamp(1.0, h - 2.5))
}

/// One cable and how it hangs now.
#[derive(Default)]
struct Cable {
    /// the popup's, not the Pane's
    popup: bool,
    /// the part of a step that's due (frames may come faster than steps)
    due: f32,
    steps: Steps,
    size: (u16, u16),
    /// the first device shown
    top: usize,
    rope: Rope,
    /// the device it's plugged into
    into: Option<String>,
    /// on its way to another socket: from where, and for how long (seconds)
    carried: Option<(Spot, f32)>,
    /// how far the lights are along the cable (0..1 is one light's place to the next's)
    light: f32,
    wire: Dots,
    glow: Vec<f32>,
}

impl Cable {
    /// Draws the picture in `r`: the highlight on `sel`, the list scrolled so that device `show` is in it, `dt` seconds
    /// after the last step (None: the cable as it was).
    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme, sel: Option<usize>, show: usize, dt: Option<f32>) {
        if r.width < 12 || r.height == 0 {
            return;
        }
        let n = app.devices.len();
        if n == 0 {
            return house::empty(buf, r, "looking for devices…", th);
        }
        let plan = Plan::new(r, n);
        self.top = crate::scroll::reveal(show, self.top, plan.shown, n);
        let active = app.devices.iter().position(|d| d.active);
        let waiting = app.patchbay.waiting();
        let held = app.plug_held(self.popup, r);
        // a move asked for: the plug goes there at once, and is lit when it has happened
        let asked = app.patchbay.asked.as_ref().filter(|_| waiting).and_then(|(id, _)| app.devices.iter().position(|d| d.id == *id));
        let plugged = asked.or(active).filter(|_| held.is_none());
        let playing = matches!(app.playback.status, PlayStatus::Playing | PlayStatus::Buffering);
        self.hang(r, &plan, plugged.map(|i| (i as i64 - self.top as i64, app.devices[i].id.as_str())), held, dt, playing);

        let own = r;
        let flows = playing && plugged.is_some() && !waiting && self.carried.is_none();
        self.draw_wire(buf, own, th, &plan, playing, flows);
        let lit = if playing { th.accent } else { th.dim.lerp(th.fg, 0.3) };
        let moving = waiting || held.is_some() || self.carried.is_some();
        if plan.big {
            self.draw_song(buf, r, app, th, &plan, lit, moving);
        }
        let mut hits = vec![];
        for (i, d) in app.devices.iter().enumerate().skip(self.top).take(plan.shown) {
            let row = Rect::new(r.x + plan.x, r.y + plan.row(i - self.top), plan.right - plan.x + 1, plan.lines).intersection(r);
            let bar = socket(buf, row, d, &plan, d.active && !moving, lit, sel == Some(i), th);
            hits.push((row, Hit::DeviceRow(i)));
            hits.extend(bar.map(|b| (b, Hit::DeviceVolume(i, b))));
        }
        hits.into_iter().for_each(|(row, hit)| app.hit(row, hit));
        if moving || plugged.is_none() {
            self.draw_plug(buf, r, th, lit);
        }
    }

    /// Moves the cable on. `to`: the place of the socket it goes into, counted from the first one shown, and its device.
    /// `held`: where the pointer holds the plug.
    fn hang(&mut self, r: Rect, plan: &Plan, to: Option<(i64, &str)>, held: Option<Spot>, dt: Option<f32>, playing: bool) {
        let mut hang = plan.hang(r, to.map(|(i, _)| i));
        let into = to.map(|(_, id)| id);
        if self.size != (r.width, r.height) || dt.is_some_and(|dt| dt > AWAY) {
            self.size = (r.width, r.height);
            self.into = into.map(Into::into);
            self.carried = None;
            let points = if plan.big { (r.width as usize / 3).clamp(36, 64) } else { 24 };
            return self.rope.settle(points, hang);
        }
        if self.into.as_deref() != into {
            self.into = into.map(Into::into);
            self.carried = into.map(|_| (self.rope.end(), 0.0));
        }
        let Some(dt) = dt else { return };
        if playing {
            // from the song to the device in about 4 s, whatever the cable's length
            self.light = (self.light + dt * if plan.big { 0.675 } else { 0.45 }).fract();
        }
        if let Some(at) = held {
            hang.to = Some(hang.reach(at));
        }
        let to = hang.to;
        self.due += dt * rope::RATE;
        let steps = (self.due + 0.01).floor().max(0.0);
        self.due -= steps;
        for _ in 0..steps as usize {
            hang.to = to;
            if let (Some((from, t)), Some(to)) = (&mut self.carried, to) {
                *t += 1.0 / rope::RATE;
                let u = (*t / CARRY).min(1.0);
                let s = u * u * (3.0 - 2.0 * u);
                // (out of the socket, along, and in again)
                let far = (to.0 - from.0).hypot(to.1 - from.1);
                let out = (std::f32::consts::PI * s).sin() * if plan.big { 13.0 } else { 3.0f32 }.min(far * 0.5);
                hang.to = Some((from.0 + (to.0 - from.0) * s - out, from.1 + (to.1 - from.1) * s));
                if u >= 1.0 {
                    self.carried = None;
                }
            }
            self.rope.step(hang);
        }
        // (between steps too, the plug is where the pointer is)
        if let (Some(_), Some(to)) = (held, to) {
            self.rope.hold(to);
        }
    }

    fn draw_wire(&mut self, buf: &mut Buffer, r: Rect, th: &Theme, plan: &Plan, playing: bool, flows: bool) {
        let w = r.width as usize;
        self.wire.clear(r);
        self.glow.clear();
        self.glow.resize(w * r.height as usize, 0.0);
        let points = self.rope.points();
        let last = (points.len() - 1) as f32;
        // the lights' heads and their tails, in shares of the cable
        let lights = if plan.big { 3.0 } else { 1.0 };
        let tail = 0.11;
        for (i, p) in points.windows(2).enumerate() {
            let (a, b) = (p[0], p[1]);
            let n = ((b.0 - a.0).abs().max((b.1 - a.1).abs()) * 1.5) as usize + 1;
            for k in 0..n {
                let t = k as f32 / n as f32;
                let (x, y) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                if x < 0.0 || y < 0.0 {
                    continue;
                }
                let (x, y) = (x as usize, y as usize);
                self.wire.set(x, y);
                self.wire.set(x, y + 1);
                if flows {
                    let behind = (self.light - (i as f32 + t) / last * lights).rem_euclid(1.0) / lights;
                    let glow = ((1.0 - behind / tail).max(0.0) * SHADES).ceil() / SHADES;
                    for y in [y, y + 1] {
                        if let Some(g) = self.glow.get_mut(y / 4 * w + x / 2).filter(|_| x / 2 < w) {
                            *g = g.max(glow);
                        }
                    }
                }
            }
        }
        let wire = if playing { th.ramp_at(0.33).lerp(th.ramp_at(0.6), 0.25) } else { th.border.lerp(th.dim, 0.8) };
        self.wire.put(buf, r, |cx, cy| wire.lerp(th.accent, self.glow[cy * w + cx]));
    }

    /// The song's corner: its name and artist, what is streamed, and the jack the cable comes from.
    #[allow(clippy::too_many_arguments)]
    fn draw_song(&self, buf: &mut Buffer, r: Rect, app: &App, th: &Theme, plan: &Plan, lit: crate::theme::Rgb, moving: bool) {
        // (the cable goes up to its socket beside the column)
        let (x, y, w) = (r.x + 1, r.y + plan.song, plan.x.saturating_sub(6));
        match &app.playback.item {
            Some(i) => {
                text(buf, x, y, w, &clip(&i.name, w), th.s(th.fg).add_modifier(Modifier::BOLD));
                text(buf, x, y + 1, w, &clip(&i.artists.join(", "), w), th.s(th.dim));
            }
            None => text(buf, x, y, w, "nothing playing", th.s(th.dim)),
        }
        let active = app.devices.iter().find(|d| d.active);
        let note = match (active, &app.stream) {
            _ if moving => "moving…",
            (None, _) => "plugged in nowhere",
            (Some(d), Some(s)) if d.is_engine => {
                let codec = s.codec.to_uppercase();
                text(buf, x, y + 3, w, &codec, th.s(th.accent2).add_modifier(Modifier::BOLD));
                let at = codec.chars().count() as u16 + 1;
                text(buf, x + at, y + 3, w.saturating_sub(at), &format!("{:.1} kHz", s.sample_rate as f64 / 1000.0), th.s(th.fg));
                text(buf, x, y + 4, w, &kbits(s.average_bitrate.unwrap_or(s.bitrate) / 1000), th.s(th.dim));
                ""
            }
            (Some(d), None) if d.is_engine => "",
            _ => "streams itself",
        };
        text(buf, x, y + 3, w, &clip(note, w), th.s(th.dim));
        text(buf, x, y + SONG, 3, "(●)", th.s(lit));
    }

    /// The plug while it's in no socket.
    fn draw_plug(&self, buf: &mut Buffer, r: Rect, th: &Theme, lit: crate::theme::Rgb) {
        let (x, y) = self.rope.end();
        let (x, y) = ((x / 2.0).max(0.0) as u16, (y / 4.0).max(0.0) as u16);
        if x < r.width && y < r.height {
            text(buf, r.x + x, r.y + y, 1, "●", th.s(lit));
        }
    }
}

/// `1 411 kb/s`.
fn kbits(k: u32) -> String {
    if k >= 1000 { format!("{} {:03} kb/s", k / 1000, k % 1000) } else { format!("{k} kb/s") }
}

/// One device's socket: its name, its kind under it where it has two rows, and its volume. Returns where the volume's
/// bar is, if it has one.
#[allow(clippy::too_many_arguments)]
fn socket(buf: &mut Buffer, row: Rect, d: &Device, plan: &Plan, plugged: bool, lit: crate::theme::Rgb, sel: bool, th: &Theme) -> Option<Rect> {
    let bg = if sel { th.selection.color() } else { th.bg.color() };
    if sel {
        (row.y..row.bottom()).for_each(|y| blank(buf, row.x, y, row.width, th.base().bg(bg)));
    }
    let put = |buf: &mut Buffer, x: u16, y: u16, w: u16, s: &str, c: crate::theme::Rgb| text(buf, x, y, w, s, th.s(c).bg(bg));
    let end = row.right() - 1;
    // the volume: a bar and a number on the last row; in a narrow column only the playing one's number
    let bar = plan.big || row.width >= 34;
    let volume = d.volume.filter(|_| bar || plugged);
    let y = row.bottom() - 1;
    if let Some(v) = volume {
        let v = v.min(100);
        put(buf, end - 3, y, 3, &format!("{v:>3}"), if plugged && bar { th.fg } else { th.dim });
        if bar {
            for j in 0..6 {
                let on = j as f32 * 100.0 < v as f32 * 6.0;
                put(buf, end - 10 + j, y, 1, "━", if !on { th.border } else if plugged { lit } else { th.dim });
            }
        }
    }
    let used = if volume.is_none() { 0 } else if bar { 11 } else { 4 };
    let words = row.width.saturating_sub(5);
    let name = if plan.lines == 2 { words } else { words.saturating_sub(used) };
    put(buf, row.x, row.y, 3, if plugged { "(●)" } else { "( )" }, if plugged { lit } else { th.dim });
    let strong = if plugged { Modifier::BOLD } else { Modifier::empty() };
    text(buf, row.x + 4, row.y, name, &clip(&d.name, name), th.s(if plugged { lit } else { th.fg }).bg(bg).add_modifier(strong));
    if plan.lines == 2 {
        let kind = if d.is_engine { "this computer" } else { d.kind.as_str() };
        let w = words.saturating_sub(used);
        put(buf, row.x + 4, y, w, &clip(kind, w), th.dim);
    }
    volume.filter(|_| bar).map(|_| Rect::new(end - 10, y, 6, 1))
}

#[cfg(test)]
mod tests;
