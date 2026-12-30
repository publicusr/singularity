//! Frame pacing (owner, 2026-11-01: motion at the monitor's rate, up to 240 Hz). Frames are due on a steady grid,
//! one period after the last one was due rather than one period after its work ended, so the spacing doesn't drift
//! by however long a frame took. Input never waits for a slow idle frame: it brings the next frame forward to one
//! period of the input rate after the last. The loop sleeps until a frame is due or input arrives (no busy-wait), and
//! after falling behind by a whole period it starts the grid again from now instead of drawing a burst to catch up.

use ratatui::crossterm::event::{Event, MouseEventKind};
use std::time::{Duration, Instant};

pub fn period(fps: u64) -> Duration {
    Duration::from_secs_f64(1.0 / fps.clamp(1, 1000) as f64)
}

pub struct Pacer {
    /// when the last frame was due (its place on the grid)
    last: Instant,
    /// input asked for a frame by then
    hurry: Option<Instant>,
}

impl Pacer {
    pub fn new(now: Instant) -> Pacer {
        Pacer { last: now, hurry: None }
    }

    /// When the next frame is due at `fps`: a period after the last one was due, or sooner if input asked.
    pub fn due(&self, fps: u64) -> Instant {
        let d = self.last + period(fps);
        self.hurry.map_or(d, |h| h.min(d))
    }

    /// Input arrived: the next frame comes at most a period of `fps` after the last one.
    pub fn input(&mut self, fps: u64) {
        let h = self.last + period(fps);
        self.hurry = Some(self.hurry.map_or(h, |x| x.min(h)));
    }

    /// A frame due at `due` (at `fps`) starts at `now`: the next one is timed from `due` while we keep up, from `now`
    /// once we have fallen a whole period behind.
    pub fn begin(&mut self, now: Instant, due: Instant, fps: u64) {
        self.hurry = None;
        self.last = if now.saturating_duration_since(due) >= period(fps) { now } else { due };
    }
}

/// How long frames must change nothing before the Client slows down.
pub const STILL_AFTER: Duration = Duration::from_secs(1);
/// The rate while nothing plays and nothing on screen changes. Input and Daemon events bring the full rate back at
/// once, and so does a frame that changes something.
pub const QUIET_FPS: u64 = 10;

/// How long an unfocused Client with nothing playing is left alone before it draws at `AWAY_FPS` (#235: one forgotten
/// in a background terminal animated its Visuals at 30 frames a second for hours).
pub const AWAY_AFTER: Duration = Duration::from_secs(5 * 60);
/// The rate for that. The focus, input or music brings the full rate back.
pub const AWAY_FPS: u64 = 2;

/// Whether the screen has stood still (#187: a Client with nothing playing drew 30 frames a second that changed
/// nothing). Only while nothing plays: a playing song moves its clock and its lyrics glide, which mustn't wait for a
/// slow frame. A Visual that moves changes nearly every frame, so it never slows down (D62).
#[derive(Default)]
pub struct Still {
    /// the first of the frames in a row that changed nothing
    since: Option<Instant>,
}

impl Still {
    /// A frame was drawn at `now`; `changed`: it changed a cell, a picture or the pointer's shape.
    pub fn frame(&mut self, now: Instant, changed: bool) {
        if changed {
            self.since = None;
        } else {
            self.since.get_or_insert(now);
        }
    }

    /// Input arrived: full rate again.
    pub fn wake(&mut self) {
        self.since = None;
    }

    /// The rate to draw at, from the rate the App asks for; `playing`: a song plays.
    pub fn fps(&self, fps: u64, now: Instant, playing: bool) -> u64 {
        match self.since {
            Some(s) if !playing && now.saturating_duration_since(s) >= STILL_AFTER => fps.min(QUIET_FPS),
            _ => fps,
        }
    }
}

/// The most often a Visual's picture moves on, in steps a second.
pub const PICTURE_FPS: u64 = 30;

/// A Visual's own clock. The screen is drawn as often as whatever moves the fastest on it needs (up to 240 times a
/// second); a picture that asks this first moves on at most [`PICTURE_FPS`] times a second and shows the last one again
/// in between.
#[derive(Default)]
pub struct Steps {
    /// the grid the steps keep to, and when the last one was
    last: Option<(Pacer, Instant)>,
}

impl Steps {
    /// The picture is drawn at `now`: the seconds to move it on by, or None to show the last one again. The first step
    /// is a whole one.
    pub fn next(&mut self, now: Instant) -> Option<f32> {
        // (a frame a little early for its step takes it: at 30 frames a second each one is a step)
        let early = period(PICTURE_FPS) / 6;
        let Some((grid, last)) = &mut self.last else {
            self.last = Some((Pacer::new(now), now));
            return Some(1.0 / PICTURE_FPS as f32);
        };
        let due = grid.due(PICTURE_FPS);
        if now + early < due {
            return None;
        }
        grid.begin(now, due, PICTURE_FPS);
        Some((now - std::mem::replace(last, now)).as_secs_f32())
    }
}

/// Pointer moves wait for the frame: of a run of moves of the same kind (hovering, or dragging with the same button
/// and keys) only the last counts (a mouse sends hundreds a second). Any other event lets the waiting move through
/// first, so a release is never handled before the move that came ahead of it.
#[derive(Default)]
pub struct Moves {
    waiting: Option<(Instant, Event)>,
}

impl Moves {
    /// An event arrived at `at`: what to handle now, in order.
    pub fn push(&mut self, at: Instant, ev: Event) -> [Option<(Instant, Event)>; 2] {
        if is_move(&ev) {
            let before = self.waiting.take().filter(|(_, w)| !same_kind(w, &ev));
            self.waiting = Some((at, ev));
            return [before, None];
        }
        [self.waiting.take(), Some((at, ev))]
    }

    /// The frame is due: the move that waited for it.
    pub fn flush(&mut self) -> Option<(Instant, Event)> {
        self.waiting.take()
    }
}

/// A pointer move: hovering or dragging.
fn is_move(ev: &Event) -> bool {
    matches!(ev, Event::Mouse(m) if matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Drag(_)))
}

/// Two pointer moves of the same kind (both hovering, or dragging with the same button and keys): the later one
/// replaces the earlier.
fn same_kind(a: &Event, b: &Event) -> bool {
    matches!((a, b), (Event::Mouse(x), Event::Mouse(y)) if x.kind == y.kind && x.modifiers == y.modifiers)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    /// Frames drawn over `secs` at `fps` when each takes `work`: their start times.
    fn frames(fps: u64, work: Duration, secs: u64) -> Vec<Instant> {
        let t0 = Instant::now();
        let mut p = Pacer::new(t0);
        let mut now = t0;
        let mut starts = vec![];
        while now < t0 + Duration::from_secs(secs) {
            let due = p.due(fps);
            // sleep until due (never before), then work
            now = now.max(due);
            p.begin(now, due, fps);
            starts.push(now);
            now += work;
        }
        starts
    }

    #[test]
    fn frames_keep_a_steady_grid_whatever_the_work_takes() {
        for (fps, work) in [(240u64, MS), (240, 3 * MS), (120, 7 * MS), (30, 20 * MS)] {
            let f = frames(fps, work, 1);
            let gaps: Vec<Duration> = f.windows(2).map(|w| w[1] - w[0]).collect();
            assert!(gaps.iter().all(|g| *g == period(fps)), "{fps} fps with {work:?} of work: {gaps:?}");
            assert!((f.len() as i64 - fps as i64).abs() <= 1, "{fps}: {} frames in a second", f.len());
        }
        // sleeping after the work instead would have drifted: 240 fps with 3 ms of work is then only ~140 fps
        let naive = (1000.0 / (1000.0 / 240.0 + 3.0)) as u64;
        assert!(naive < 150);
    }

    #[test]
    fn a_frame_that_takes_too_long_restarts_the_grid_instead_of_a_burst() {
        let t0 = Instant::now();
        let mut p = Pacer::new(t0);
        let due = p.due(240);
        // this frame started 30 ms late (a stall)
        p.begin(due + 30 * MS, due, 240);
        assert_eq!(p.due(240), due + 30 * MS + period(240), "the next is a period later, not at once");
        // slightly late (less than a period): the grid holds
        let due = p.due(240);
        p.begin(due + MS, due, 240);
        assert_eq!(p.due(240), due + period(240));
    }

    #[test]
    fn input_brings_a_slow_frame_forward_but_never_back() {
        let t0 = Instant::now();
        let mut p = Pacer::new(t0);
        assert_eq!(p.due(30), t0 + period(30));
        p.input(120);
        assert_eq!(p.due(30), t0 + period(120), "a key at 30 fps is drawn within 8 ms, not 33");
        // more input doesn't push it later, a slower input rate doesn't either
        p.input(60);
        assert_eq!(p.due(30), t0 + period(120));
        // the frame after that is back on the slow grid, from the hurried one
        let due = p.due(30);
        p.begin(due, due, 30);
        assert_eq!(p.due(30), due + period(30));
        // a fast rate's own grid is never slowed by input at a lower rate
        p.input(60);
        assert_eq!(p.due(240), due + period(240));
    }

    #[test]
    fn rates_switch_at_once() {
        let t0 = Instant::now();
        let p = Pacer::new(t0);
        // idle at 30, a drag starts: the next frame is a 240 fps period after the last, not a 30 fps one
        assert_eq!(p.due(240), t0 + period(240));
        assert!(period(240) < Duration::from_micros(4200) && period(30) > Duration::from_millis(33));
    }

    #[test]
    fn a_picture_steps_thirty_times_a_second_however_often_it_is_drawn() {
        let t0 = Instant::now();
        // (`shake`: every other frame comes a little late)
        let steps = |fps: u64, shake: Duration| {
            let mut s = Steps::default();
            (0..fps * 2).filter_map(|i| s.next(t0 + period(fps) * i as u32 + if i % 2 == 1 { shake } else { Duration::ZERO })).collect::<Vec<_>>()
        };
        for fps in [30, 60, 120, 240] {
            for shake in [Duration::ZERO, 2 * MS] {
                let dts = steps(fps, shake);
                assert!((58..=61).contains(&dts.len()), "{fps} frames a second: {} steps in two", dts.len());
                assert!((dts.iter().sum::<f32>() - 2.0).abs() < 0.08, "{fps}: the steps add up to the time that went by");
            }
        }
        // slower than that, every frame is a step
        assert_eq!(steps(10, Duration::ZERO).len(), 20);
    }

    /// Frames at `fps` for `secs`, each changing the screen or not by `changed(i)`: the rate asked for after each.
    fn still_rates(fps: u64, secs: f64, changed: impl Fn(usize) -> bool) -> Vec<u64> {
        let t0 = Instant::now();
        let mut s = Still::default();
        (0..(secs * fps as f64) as usize)
            .map(|i| {
                let now = t0 + period(fps) * i as u32;
                s.frame(now, changed(i));
                s.fps(fps, now, false)
            })
            .collect()
    }

    #[test]
    fn a_screen_that_keeps_changing_keeps_its_rate() {
        // a Visual that moves every frame, and one (the gravity well) that leaves every third frame as it was
        assert!(still_rates(30, 5.0, |_| true).iter().all(|&f| f == 30));
        assert!(still_rates(30, 5.0, |i| i % 3 != 0).iter().all(|&f| f == 30));
        assert!(still_rates(240, 5.0, |i| i % 3 != 0).iter().all(|&f| f == 240));
    }

    #[test]
    fn a_screen_that_stays_the_same_slows_down_after_a_while() {
        let r = still_rates(30, 3.0, |_| false);
        let before = (STILL_AFTER.as_secs_f64() * 30.0) as usize;
        assert!(r[..before].iter().all(|&f| f == 30), "{r:?}");
        assert!(r[before + 1..].iter().all(|&f| f == QUIET_FPS), "{r:?}");
        // a rate already below the quiet one stays where it is (`visuals.unfocused_fps = 5`)
        assert!(still_rates(5, 3.0, |_| false).iter().all(|&f| f == 5));
    }

    #[test]
    fn a_change_or_input_brings_the_rate_back_at_once() {
        let t0 = Instant::now();
        let mut s = Still::default();
        let late = t0 + 2 * STILL_AFTER;
        s.frame(t0, false);
        assert_eq!(s.fps(30, late, false), QUIET_FPS);
        // a frame that changed something (a Daemon event, the song's clock)
        s.frame(late, true);
        assert_eq!(s.fps(30, late, false), 30);
        s.frame(late, false);
        assert_eq!(s.fps(30, late + STILL_AFTER / 2, false), 30, "not quiet again before a whole while");
        assert_eq!(s.fps(30, late + STILL_AFTER, false), QUIET_FPS);
        // a song playing: its clock and lyrics move, never at the quiet rate
        assert_eq!(s.fps(30, late + STILL_AFTER, true), 30);
        // input, or a Daemon event
        s.wake();
        assert_eq!(s.fps(30, late + 2 * STILL_AFTER, false), 30);
    }
}
