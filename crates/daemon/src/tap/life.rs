//! When a macOS process tap is made, made again or closed, and when the missing-permission popup comes (#187, Q243,
//! Q197). Pure decisions, so they are tested on every OS (D49); `process_tap::manage` acts on them each second.

use std::time::{Duration, Instant};

/// How long after the Engine stops playing out the tap is closed (#187: an open tap keeps the Mac awake). Long enough
/// for a pause or the gap between two songs not to make it again.
pub const QUIET_CLOSE: Duration = Duration::from_secs(5);
/// A tap whose IO callback hasn't run this long while the Engine plays out is dead (its device went away: sleep and
/// wake, another output, Q243).
pub const STALLED: Duration = Duration::from_secs(2);
/// How long a tap that hears only silence while the Engine plays out is kept before it's made again: a tap gone deaf
/// (Q243), or the permission given since (it takes on a new tap without a restart). Once a tap has heard sound, the
/// permission is there, and a long silence is more likely the music (a very quiet Engine): it waits longer each time.
pub const RETAP: [Duration; 3] = [Duration::from_secs(10), Duration::from_secs(30), Duration::from_secs(60)];
/// How long in a row the Engine plays out with nothing ever heard before the permission popup (Q197): longer than a
/// silent intro.
pub const WARN_AFTER: Duration = Duration::from_secs(15);

/// What `manage` sees each second.
#[derive(Clone, Debug)]
pub struct Seen {
    /// the AudioTap wants samples (someone listens)
    pub wanted: bool,
    /// the Engine's processes, and the audio process objects among them (sorted)
    pub pids: Vec<i32>,
    pub objects: Vec<u32>,
    /// one of them plays out (Core Audio's own view, whatever the Daemon was told about playback)
    pub sounding: bool,
    /// the Engine's volume is 0: the tap (after the volume) can only hear silence
    pub muted: bool,
}

/// The open tap, as far as deciding goes.
#[derive(Clone, Debug)]
pub struct Tapped {
    /// the audio process objects it taps
    pub objects: Vec<u32>,
    /// its rate when made, and now (None: gone)
    pub rate: f64,
    pub rate_now: Option<f64>,
    pub opened: Instant,
    pub last_call: Option<Instant>,
    pub last_sound: Option<Instant>,
}

/// Why a tap is made again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    Processes,
    Format,
    Stalled,
    Silence,
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Why::Processes => "the Engine's audio processes changed",
            Why::Format => "its format changed",
            Why::Stalled => "it stopped delivering",
            Why::Silence => "it hears only silence",
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Step {
    Keep,
    Open,
    Close(&'static str),
    /// close it and make a new one
    Reopen(Why),
}

/// What to do with the tap now. `quiet_since`: when the Engine last stopped playing out (None: it plays); `retap`:
/// how long only silence is kept ([`Retaps::after`]).
pub fn step(now: Instant, seen: &Seen, tap: Option<&Tapped>, quiet_since: Option<Instant>, retap: Duration) -> Step {
    let Some(t) = tap else {
        let open = seen.wanted && seen.sounding && !seen.objects.is_empty();
        return if open { Step::Open } else { Step::Keep };
    };
    if !seen.wanted {
        return Step::Close("nobody listens");
    }
    if seen.pids.is_empty() {
        return Step::Close("the Engine isn't running");
    }
    if !seen.sounding {
        return match quiet_since {
            Some(q) if now.saturating_duration_since(q) >= QUIET_CLOSE => Step::Close("the Engine stopped playing"),
            _ => Step::Keep,
        };
    }
    // (the objects, not the pids: the Spotify app starts and ends helper processes that play nothing)
    if t.objects != seen.objects {
        return Step::Reopen(Why::Processes);
    }
    if t.rate_now.is_none_or(|r| (r - t.rate).abs() > 1.0) {
        return Step::Reopen(Why::Format);
    }
    let since = |at: Option<Instant>| now.saturating_duration_since(at.unwrap_or(t.opened));
    if since(t.last_call) >= STALLED {
        return Step::Reopen(Why::Stalled);
    }
    if !seen.muted && since(t.last_sound) >= retap {
        return Step::Reopen(Why::Silence);
    }
    Step::Keep
}

/// How long a silent tap is kept: [`RETAP`]'s first while nothing was ever heard (the permission, once given, takes
/// within 10 s), longer after each silence re-tap in a row once something was.
#[derive(Default)]
pub struct Retaps {
    heard: bool,
    /// silence re-taps since a tap last heard sound
    silent: usize,
}

impl Retaps {
    pub fn after(&self) -> Duration {
        if self.heard { RETAP[self.silent.min(RETAP.len() - 1)] } else { RETAP[0] }
    }

    /// The open tap has heard sound.
    pub fn heard(&mut self) {
        self.heard = true;
        self.silent = 0;
    }

    /// A tap was made again for silence: is it one in a row (log it quietly)?
    pub fn silence(&mut self) -> bool {
        self.silent += 1;
        self.silent > 1
    }
}

/// Could the open tap hear the Engine this second? It plays out, isn't muted (the tap hears after the volume), and a
/// tap is open. Only such seconds count towards the permission popup.
pub fn hearable(seen: &Seen, open: bool) -> bool {
    seen.sounding && !seen.muted && open
}

/// When to say the audio permission is missing (Q197): once per Daemon start, after the Engine has played out for
/// [`WARN_AFTER`] in a row with only silence heard, and never once anything was heard.
#[derive(Default)]
pub struct Warning {
    heard: bool,
    silent: Duration,
    asked: bool,
}

impl Warning {
    /// Another second went by: was the Engine playing out, did the tap hear anything? True: ask now.
    pub fn second(&mut self, sounding: bool, heard: bool) -> bool {
        self.heard |= heard;
        if !sounding {
            self.silent = Duration::ZERO;
        }
        if self.heard || self.asked || !sounding {
            return false;
        }
        self.silent += Duration::from_secs(1);
        self.asked = self.silent >= WARN_AFTER;
        self.asked
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);
    const R: Duration = RETAP[0];

    /// The Engine with one process (pid 7, audio object 70), listened to and playing.
    fn seen() -> Seen {
        Seen { wanted: true, pids: vec![7], objects: vec![70], sounding: true, muted: false }
    }

    /// A tap made at `opened` on that process, at 48 kHz, delivering sound until `last`.
    fn tapped(opened: Instant, last: Instant) -> Tapped {
        Tapped { objects: vec![70], rate: 48000.0, rate_now: Some(48000.0), opened, last_call: Some(last), last_sound: Some(last) }
    }

    /// #187: the tap is made while the Engine plays out and closed a few seconds after it stops, so the Mac can sleep.
    #[test]
    fn the_tap_follows_the_engine_playing() {
        let t0 = Instant::now();
        assert_eq!(step(t0, &seen(), None, None, R), Step::Open);
        let tap = tapped(t0, t0 + 20 * S);
        let quiet = Seen { sounding: false, ..seen() };
        // paused: kept a little (a pause, the gap between songs)...
        assert_eq!(step(t0 + 21 * S, &quiet, Some(&tap), Some(t0 + 20 * S), R), Step::Keep);
        // ...then closed
        assert!(matches!(step(t0 + 20 * S + QUIET_CLOSE, &quiet, Some(&tap), Some(t0 + 20 * S), R), Step::Close(_)));
        // nothing is made while nothing plays, or before the Engine has opened audio
        assert_eq!(step(t0, &quiet, None, Some(t0), R), Step::Keep);
        assert_eq!(step(t0, &Seen { objects: vec![], ..seen() }, None, None, R), Step::Keep);
        // nobody listening, or the Engine gone: closed at once
        assert!(matches!(step(t0 + 21 * S, &Seen { wanted: false, ..seen() }, Some(&tap), None, R), Step::Close(_)));
        assert!(matches!(step(t0 + 21 * S, &Seen { pids: vec![], objects: vec![], ..seen() }, Some(&tap), None, R), Step::Close(_)));
    }

    /// Q243: a tap that stops delivering, or delivers only silence while the Engine plays out (after sleep and wake),
    /// is made again instead of leaving the audio Widgets still.
    #[test]
    fn a_tap_that_goes_dead_while_the_engine_plays_is_made_again() {
        let t0 = Instant::now();
        let healthy = tapped(t0, t0 + 30 * S);
        assert_eq!(step(t0 + 30 * S + S / 2, &seen(), Some(&healthy), None, R), Step::Keep);
        // the IO callback stopped
        assert_eq!(step(t0 + 30 * S + STALLED, &seen(), Some(&healthy), None, R), Step::Reopen(Why::Stalled));
        // it runs, but only silence comes through
        let silent = Tapped { last_call: Some(t0 + 60 * S), last_sound: Some(t0 + 30 * S), ..healthy.clone() };
        assert_eq!(step(t0 + 30 * S + R - S, &seen(), Some(&silent), None, R), Step::Keep, "a quiet passage is no reason");
        assert_eq!(step(t0 + 30 * S + R, &seen(), Some(&silent), None, R), Step::Reopen(Why::Silence));
        // a tap that never heard anything counts from when it was made
        let never = Tapped { last_call: Some(t0 + 60 * S), last_sound: None, ..healthy.clone() };
        assert_eq!(step(t0 + R, &seen(), Some(&never), None, R), Step::Reopen(Why::Silence));
        // the output's format changed (another device), or the tap is gone
        let moved = Tapped { rate_now: Some(44100.0), ..healthy.clone() };
        assert_eq!(step(t0 + 30 * S, &seen(), Some(&moved), None, R), Step::Reopen(Why::Format));
        let gone = Tapped { rate_now: None, ..healthy.clone() };
        assert_eq!(step(t0 + 30 * S, &seen(), Some(&gone), None, R), Step::Reopen(Why::Format));
    }

    /// #197 review: a muted Engine (the tap hears after the volume) is never made again for its silence; a dead tap
    /// still is.
    #[test]
    fn a_muted_engine_is_not_tapped_again_for_silence() {
        let t0 = Instant::now();
        let muted = Seen { muted: true, ..seen() };
        let silent = Tapped { last_call: Some(t0 + 600 * S), last_sound: None, ..tapped(t0, t0) };
        assert_eq!(step(t0 + 600 * S, &muted, Some(&silent), None, R), Step::Keep);
        let stalled = tapped(t0, t0);
        assert_eq!(step(t0 + STALLED, &muted, Some(&stalled), None, R), Step::Reopen(Why::Stalled));
    }

    /// #197 review: once something was heard, silence re-taps in a row wait longer each time (a quiet Engine), and
    /// sound starts them over; while nothing was ever heard they stay at 10 s (the permission takes quickly).
    #[test]
    fn silence_re_taps_back_off_once_something_was_heard() {
        let mut r = Retaps::default();
        assert_eq!(r.after(), RETAP[0]);
        assert!(!r.silence());
        assert!(r.silence(), "the second in a row is logged quietly");
        assert_eq!(r.after(), RETAP[0], "never heard: the permission may come any moment");
        r.heard();
        assert_eq!(r.after(), RETAP[0]);
        r.silence();
        assert_eq!(r.after(), RETAP[1]);
        r.silence();
        r.silence();
        assert_eq!(r.after(), RETAP[2]);
        r.heard();
        assert_eq!(r.after(), RETAP[0]);
    }

    /// Q243: Spotify or Soloist restarted, or a process opened audio after the tap was made; but the Spotify app's
    /// helper processes coming and going without audio change nothing (#197 review).
    #[test]
    fn new_engine_audio_is_tapped_again_but_helper_churn_is_not() {
        let t0 = Instant::now();
        let tap = tapped(t0, t0 + 5 * S);
        assert_eq!(step(t0 + 5 * S, &Seen { pids: vec![8], objects: vec![80], ..seen() }, Some(&tap), None, R), Step::Reopen(Why::Processes));
        assert_eq!(step(t0 + 5 * S, &Seen { objects: vec![70, 71], ..seen() }, Some(&tap), None, R), Step::Reopen(Why::Processes));
        assert_eq!(step(t0 + 5 * S, &Seen { pids: vec![7, 9, 12], ..seen() }, Some(&tap), None, R), Step::Keep);
    }

    /// Q197: the permission popup comes only after the Engine has played out a while in a row with nothing heard,
    /// never for a silent intro once something was heard, and once.
    #[test]
    fn the_permission_warning_waits_for_long_silence() {
        let mut w = Warning::default();
        // a silent intro of 12 s at the first play: no popup
        assert!(!(0..12).any(|_| w.second(true, false)));
        // the music starts: heard, and never asked after that
        assert!(!w.second(true, true));
        assert!(!(0..60).any(|_| w.second(true, false)));
        // no permission: only silence while it plays, asked once
        let mut w = Warning::default();
        let asked: Vec<bool> = (0..40).map(|_| w.second(true, false)).collect();
        assert_eq!(asked.iter().filter(|a| **a).count(), 1);
        assert_eq!(asked.iter().position(|a| *a), Some(WARN_AFTER.as_secs() as usize - 1));
        // seconds while nothing plays out don't count, and they break a run: 10 s, a pause, 10 s is no popup
        let mut w = Warning::default();
        assert!(!(0..60).any(|_| w.second(false, false)));
        assert!(!(0..10).any(|_| w.second(true, false)));
        assert!(!w.second(false, false));
        assert!(!(0..10).any(|_| w.second(true, false)));
        // #197 review: playing at volume 0 for a long while is silence by design, never a popup
        let mut w = Warning::default();
        let muted = Seen { muted: true, ..seen() };
        assert!(!(0..60).any(|_| w.second(hearable(&muted, true), false)));
        assert!(!hearable(&Seen { sounding: false, ..seen() }, true) && !hearable(&seen(), false) && hearable(&seen(), true));
    }
}
