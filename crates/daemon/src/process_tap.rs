//! The AudioTap's source on macOS for an Engine that is another process (the Spotify app, #67; Soloist, Q191): a Core
//! Audio process tap (macOS 14.2+) on its processes, so the audio Widgets see exactly what it plays and nothing else.
//!
//! - A `CATapDescription` (stereo mixdown of the app's process objects, private, unmuted), made into a tap and wrapped
//!   in a private aggregate device whose IO callback receives the tapped audio (Apple's AudioCap sample does the same).
//! - Needs the "record audio from other apps" permission, asked for once; macOS gives it to the app that started the
//!   Daemon (the terminal). Without it the buffers are silent: [`ProcessTap::heard`] tells the two apart over time.
//! - The callback runs on Core Audio's real-time thread: it only converts and hands the samples on.

use objc2::AllocAnyThread;
use objc2_core_audio::*;
use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use crate::tap::StreamOf;
use std::time::{Duration, Instant};

/// Interleaved stereo float samples and their sample rate, from the real-time thread.
pub type Sink = Box<dyn FnMut(&[f32], f64) + Send>;

/// When the IO callback last ran, and last brought sound: nanoseconds after the tap was made, plus one (0: never).
#[derive(Default)]
struct Stamps {
    call: AtomicU64,
    sound: AtomicU64,
}

struct Ctx {
    sink: Sink,
    rate: f64,
    made: Instant,
    stamps: Arc<Stamps>,
}

/// A running tap; stopped and torn down when dropped.
pub struct ProcessTap {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    proc_id: AudioDeviceIOProcID,
    _ctx: Box<Ctx>,
    made: Instant,
    rate: f64,
    stamps: Arc<Stamps>,
}

// (the ids are plain numbers; the context is only touched by Core Audio's thread until drop)
unsafe impl Send for ProcessTap {}

impl ProcessTap {
    /// Has anything but silence come through? (Silence for long while the app plays: no permission.)
    pub fn heard(&self) -> bool {
        self.last_sound().is_some()
    }

    /// When the IO callback last ran.
    pub fn last_call(&self) -> Option<Instant> {
        self.at(&self.stamps.call)
    }

    /// When the IO callback last brought anything but silence.
    pub fn last_sound(&self) -> Option<Instant> {
        self.at(&self.stamps.sound)
    }

    fn at(&self, stamp: &AtomicU64) -> Option<Instant> {
        match stamp.load(Ordering::Relaxed) {
            0 => None,
            n => Some(self.made + Duration::from_nanos(n - 1)),
        }
    }

    /// The sample rate the tap delivers at now (None: the tap is gone); it was [`Self::rate`] when made.
    pub fn rate_now(&self) -> Option<f64> {
        get::<AudioStreamBasicDescription>(self.tap, kAudioTapPropertyFormat).map(|f| f.mSampleRate)
    }

    /// The sample rate when it was made.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Tap the processes with these process objects (see [`objects_of`]).
    pub fn start(objects: &[AudioObjectID], sink: Sink) -> anyhow::Result<ProcessTap> {
        anyhow::ensure!(!objects.is_empty(), "no audio processes to tap");
        // SAFETY: Core Audio calls with valid pointers to locals or boxed data that outlive them; every id made here is
        // destroyed on the error paths and in Drop
        unsafe {
            let ids: Vec<objc2::rc::Retained<NSNumber>> = objects.iter().map(|o| NSNumber::new_u32(*o)).collect();
            let list = NSArray::from_retained_slice(&ids);
            let desc = CATapDescription::initStereoMixdownOfProcesses(CATapDescription::alloc(), &list);
            desc.setPrivate(true);
            desc.setMuteBehavior(CATapMuteBehavior::Unmuted);
            desc.setName(&NSString::from_str("Singularity"));
            let mut tap: AudioObjectID = 0;
            check(AudioHardwareCreateProcessTap(Some(&desc), &mut tap), "create the tap")?;
            let uuid = desc.UUID().UUIDString();
            let format: AudioStreamBasicDescription = match get(tap, kAudioTapPropertyFormat) {
                Some(f) => f,
                None => {
                    AudioHardwareDestroyProcessTap(tap);
                    anyhow::bail!("couldn't read the tap's format");
                }
            };
            // a private aggregate device holding only the tap
            let agg_uid = NSString::from_str(&format!("singularity-tap-{}", std::process::id()));
            let tap_entry = dict(&[("uid", obj(uuid)), ("drift", obj(NSNumber::new_bool(true)))]);
            let agg = dict(&[
                ("name", obj(NSString::from_str("Singularity tap"))),
                ("uid", obj(agg_uid)),
                ("private", obj(NSNumber::new_bool(true))),
                ("stacked", obj(NSNumber::new_bool(false))),
                ("tapautostart", obj(NSNumber::new_bool(true))),
                ("taps", obj(NSArray::from_retained_slice(&[tap_entry]))),
            ]);
            // (toll-free bridged)
            let cf: &objc2_core_foundation::CFDictionary = &*(objc2::rc::Retained::as_ptr(&agg) as *const objc2_core_foundation::CFDictionary);
            let mut aggregate: AudioObjectID = 0;
            if let Err(e) = check(AudioHardwareCreateAggregateDevice(cf, NonNull::from(&mut aggregate)), "create the aggregate device") {
                AudioHardwareDestroyProcessTap(tap);
                return Err(e);
            }
            let stamps = Arc::new(Stamps::default());
            let made = Instant::now();
            let mut ctx = Box::new(Ctx { sink, rate: format.mSampleRate, made, stamps: stamps.clone() });
            let mut proc_id: AudioDeviceIOProcID = None;
            let started = check(AudioDeviceCreateIOProcID(aggregate, Some(io_proc), (&mut *ctx as *mut Ctx).cast(), NonNull::from(&mut proc_id)), "add the IO callback")
                .and_then(|_| check(AudioDeviceStart(aggregate, proc_id), "start the aggregate device"));
            if let Err(e) = started {
                if proc_id.is_some() {
                    AudioDeviceDestroyIOProcID(aggregate, proc_id);
                }
                AudioHardwareDestroyAggregateDevice(aggregate);
                AudioHardwareDestroyProcessTap(tap);
                return Err(e);
            }
            Ok(ProcessTap { tap, aggregate, proc_id, _ctx: ctx, made, rate: format.mSampleRate, stamps })
        }
    }
}

impl Drop for ProcessTap {
    fn drop(&mut self) {
        // SAFETY: the ids were made in `start` and are destroyed once, the callback stopped first
        unsafe {
            AudioDeviceStop(self.aggregate, self.proc_id);
            AudioDeviceDestroyIOProcID(self.aggregate, self.proc_id);
            AudioHardwareDestroyAggregateDevice(self.aggregate);
            AudioHardwareDestroyProcessTap(self.tap);
        }
    }
}

unsafe extern "C-unwind" fn io_proc(_: AudioObjectID, _: NonNull<AudioTimeStamp>, input: NonNull<AudioBufferList>, _: NonNull<AudioTimeStamp>, _: NonNull<AudioBufferList>, _: NonNull<AudioTimeStamp>, data: *mut c_void) -> i32 {
    // SAFETY: `data` is the boxed Ctx registered with this callback; Core Audio's buffers are valid for the call
    unsafe {
        let ctx = &mut *(data as *mut Ctx);
        let now = ctx.made.elapsed().as_nanos() as u64 + 1;
        ctx.stamps.call.store(now, Ordering::Relaxed);
        let list = input.as_ref();
        if list.mNumberBuffers == 0 {
            return 0;
        }
        let b = &list.mBuffers[0];
        if b.mData.is_null() {
            return 0;
        }
        let samples = std::slice::from_raw_parts(b.mData as *const f32, b.mDataByteSize as usize / 4);
        if samples.iter().any(|s| s.abs() > 1e-4) {
            ctx.stamps.sound.store(now, Ordering::Relaxed);
        }
        // a panic must not unwind into Core Audio's thread: drop this buffer instead
        let rate = ctx.rate;
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (ctx.sink)(samples, rate)));
    }
    0
}

/// Any Objective-C object, as a dictionary value.
fn obj<T: objc2::Message>(r: objc2::rc::Retained<T>) -> objc2::rc::Retained<objc2::runtime::AnyObject> {
    // SAFETY: every Objective-C object is an AnyObject
    unsafe { objc2::rc::Retained::cast_unchecked(r) }
}

fn dict(entries: &[(&str, objc2::rc::Retained<objc2::runtime::AnyObject>)]) -> objc2::rc::Retained<NSDictionary<NSString, objc2::runtime::AnyObject>> {
    let keys: Vec<objc2::rc::Retained<NSString>> = entries.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let key_refs: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<_> = entries.iter().map(|(_, v)| v.clone()).collect();
    NSDictionary::from_retained_objects(&key_refs, &values)
}

fn check(status: i32, what: &str) -> anyhow::Result<()> {
    if status == 0 { Ok(()) } else { anyhow::bail!("couldn't {what} (Core Audio error {status})") }
}

/// A fixed-size property of an audio object.
fn get<T: Copy>(object: AudioObjectID, selector: AudioObjectPropertySelector) -> Option<T> {
    let addr = AudioObjectPropertyAddress { mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain };
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut size = std::mem::size_of::<T>() as u32;
    // SAFETY: the buffer is as large as said
    let st = unsafe { AudioObjectGetPropertyData(object, NonNull::from(&addr), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::new_unchecked(value.as_mut_ptr().cast())) };
    // SAFETY: Core Audio filled it (status 0, full size)
    (st == 0 && size as usize == std::mem::size_of::<T>()).then(|| unsafe { value.assume_init() })
}

/// The audio process objects of the processes with these pids that are known to Core Audio.
pub fn objects_of(pids: &[i32]) -> Vec<AudioObjectID> {
    let addr = AudioObjectPropertyAddress { mSelector: kAudioHardwarePropertyProcessObjectList, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain };
    let mut size = 0u32;
    // SAFETY: size query, then a buffer of that size
    unsafe {
        if AudioObjectGetPropertyDataSize(kAudioObjectSystemObject as AudioObjectID, NonNull::from(&addr), 0, std::ptr::null(), NonNull::from(&mut size)) != 0 || size == 0 {
            return vec![];
        }
        let mut all = vec![0 as AudioObjectID; size as usize / 4];
        if AudioObjectGetPropertyData(kAudioObjectSystemObject as AudioObjectID, NonNull::from(&addr), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::new_unchecked(all.as_mut_ptr().cast())) != 0 {
            return vec![];
        }
        all.truncate(size as usize / 4);
        all.into_iter().filter(|o| get::<i32>(*o, kAudioProcessPropertyPID).is_some_and(|p| pids.contains(&p))).collect()
    }
}

/// Is one of these audio process objects playing out now? (Core Audio's own view: true while the Engine's audio
/// runs, whatever the Daemon was told about playback.)
pub fn sounding(objects: &[AudioObjectID]) -> bool {
    objects.iter().any(|o| get::<u32>(*o, kAudioProcessPropertyIsRunningOutput).is_some_and(|r| r != 0))
}

/// Is a process of this name one of the Engine's? The Spotify app's ("Spotify", "Spotify Helper (…)": which of them
/// plays isn't fixed, so all are tapped), or Soloist's.
fn is_engine(of: StreamOf, name: &str) -> bool {
    match of {
        StreamOf::SpotifyApp => name == "Spotify" || name.starts_with("Spotify Helper"),
        StreamOf::Soloist => name == "soloist",
        // an Engine inside the Daemon feeds the tap itself
        StreamOf::Daemon => false,
    }
}

/// The Engine's processes now.
pub fn pids_of(of: StreamOf) -> Vec<i32> {
    let mut out: Vec<i32> = singularity_config::host::Host::this()
        .processes()
        .into_iter()
        .filter(|p| is_engine(of, &p.name))
        .filter_map(|p| i32::try_from(p.pid).ok())
        .collect();
    out.sort_unstable();
    out
}

/// The Engine as the user knows it.
fn engine_name(of: StreamOf) -> &'static str {
    match of {
        StreamOf::Soloist => "Soloist",
        _ => "the Spotify app",
    }
}

/// How long after the Engine stops playing out the tap is closed (#187: an open tap keeps the Mac awake). Long enough
/// for a pause or the gap between two songs not to make it again.
const QUIET_CLOSE: Duration = Duration::from_secs(5);
/// A tap whose IO callback hasn't run this long while the Engine plays out is dead (its device went away: sleep and
/// wake, another output, Q243).
const STALLED: Duration = Duration::from_secs(2);
/// How long a tap that hears only silence while the Engine plays out is kept before it's made again: a tap gone deaf
/// (Q243), or the permission given since (it takes on a new tap without a restart).
const RETAP: Duration = Duration::from_secs(10);
/// How long the Engine plays out with nothing ever heard before the permission popup (Q197): longer than a silent
/// intro.
const WARN_AFTER: Duration = Duration::from_secs(15);

/// What `manage` sees each second.
#[derive(Clone, Debug)]
struct Seen {
    /// the AudioTap wants samples (someone listens)
    wanted: bool,
    /// the Engine's processes, and their audio process objects
    pids: Vec<i32>,
    objects: Vec<AudioObjectID>,
    /// one of them plays out ([`sounding`])
    sounding: bool,
}

/// The open tap, as far as deciding goes.
#[derive(Clone, Debug)]
struct Tapped {
    pids: Vec<i32>,
    objects: Vec<AudioObjectID>,
    /// its rate when made, and now (None: gone)
    rate: f64,
    rate_now: Option<f64>,
    opened: Instant,
    last_call: Option<Instant>,
    last_sound: Option<Instant>,
}

#[derive(Debug, PartialEq)]
enum Step {
    Keep,
    Open,
    Close(&'static str),
    /// close it and make a new one, saying why
    Reopen(&'static str),
}

/// What to do with the tap now. `quiet_since`: when the Engine last stopped playing out (None: it plays).
fn step(now: Instant, seen: &Seen, tap: Option<&Tapped>, quiet_since: Option<Instant>) -> Step {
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
    if t.pids != seen.pids || t.objects != seen.objects {
        return Step::Reopen("the Engine's processes changed");
    }
    if t.rate_now.is_none_or(|r| (r - t.rate).abs() > 1.0) {
        return Step::Reopen("its format changed");
    }
    let since = |at: Option<Instant>| now.saturating_duration_since(at.unwrap_or(t.opened));
    if since(t.last_call) >= STALLED {
        return Step::Reopen("it stopped delivering");
    }
    if since(t.last_sound) >= RETAP {
        return Step::Reopen("it hears only silence");
    }
    Step::Keep
}

/// When to say the audio permission is missing (Q197): once per Daemon start, after the Engine has played out for
/// [`WARN_AFTER`] with only silence heard, and never once anything was heard.
#[derive(Default)]
struct Warning {
    heard: bool,
    silent: Duration,
    asked: bool,
}

impl Warning {
    /// Another second went by: was the Engine playing out, did the tap hear anything? True: ask now.
    fn second(&mut self, sounding: bool, heard: bool) -> bool {
        self.heard |= heard;
        if self.heard || self.asked || !sounding {
            return false;
        }
        self.silent += Duration::from_secs(1);
        self.asked = self.silent >= WARN_AFTER;
        self.asked
    }
}

/// While the AudioTap wants samples and the Engine plays out, keep a tap on it feeding `feed` (resampled to 44.1 kHz):
/// closed a few seconds after the Engine stops (#187), made again if the Engine restarts or the tap goes dead or deaf
/// (Q243). If macOS hands over only silence while it plays, say once where the permission is.
pub async fn manage(hub: Arc<crate::Hub>, of: StreamOf, feed: Arc<crate::tap::Feed>) {
    let mut open: Option<(ProcessTap, Vec<i32>, Vec<AudioObjectID>)> = None;
    let mut quiet_since = None;
    let mut warning = Warning::default();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let now = Instant::now();
        let wanted = feed.wanted();
        let pids = if wanted { pids_of(of) } else { vec![] };
        let objects = if pids.is_empty() { vec![] } else { objects_of(&pids) };
        let seen = Seen { wanted, sounding: sounding(&objects), pids, objects };
        if seen.sounding {
            quiet_since = None;
        } else {
            quiet_since.get_or_insert(now);
        }
        let tapped = open.as_ref().map(|(t, pids, objects)| Tapped {
            pids: pids.clone(),
            objects: objects.clone(),
            rate: t.rate(),
            rate_now: t.rate_now(),
            opened: t.made,
            last_call: t.last_call(),
            last_sound: t.last_sound(),
        });
        let what = step(now, &seen, tapped.as_ref(), quiet_since);
        match what {
            Step::Keep => {}
            Step::Close(why) => {
                tracing::info!("audio tap on {} closed: {why}", engine_name(of));
                open = None;
            }
            Step::Open | Step::Reopen(_) => {
                if let Step::Reopen(why) = what {
                    tracing::info!("audio tap on {}: made again, {why}", engine_name(of));
                }
                // the old one first: its private aggregate device has the same name, and a second can't be made
                // while it exists (Core Audio's 'nope')
                open = None;
                let f = feed.clone();
                let mut resampler = crate::tap::Resampler::default();
                let mut out = Vec::with_capacity(4096);
                let sink: Sink = Box::new(move |samples, rate| {
                    out.clear();
                    resampler.push(samples, rate, &mut out);
                    if f.wanted() {
                        f.push(out.clone());
                    }
                });
                match ProcessTap::start(&seen.objects, sink) {
                    Ok(t) => {
                        tracing::info!("audio tap on {} ({} processes)", engine_name(of), seen.pids.len());
                        open = Some((t, seen.pids.clone(), seen.objects.clone()));
                    }
                    Err(e) => tracing::warn!("audio tap on {}: {e}", engine_name(of)),
                }
            }
        }
        let heard = open.as_ref().is_some_and(|(t, ..)| t.heard());
        if warning.second(seen.sounding && open.is_some(), heard) {
            // once per Daemon start: the Clients open a popup that opens System Settings (Q197)
            tracing::warn!("{}", no_permission(of));
            let _ = hub.events.send(singularity_proto::Event::NoAudioPermission { player: engine_name(of).into() });
        }
    }
}

/// What to do when the tap gets only silence: macOS gives the permission to the app Singularity runs in.
pub fn no_permission(of: StreamOf) -> String {
    format!("The audio Widgets can't hear {}: macOS needs your terminal app allowed in System Settings → Privacy & Security → Screen & System Audio Recording → System Audio Recording Only", engine_name(of))
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: Duration = Duration::from_secs(1);

    /// The Engine with one process (pid 7, audio object 70), listened to and playing.
    fn seen() -> Seen {
        Seen { wanted: true, pids: vec![7], objects: vec![70], sounding: true }
    }

    /// A tap made at `opened` on that process, at 48 kHz, delivering sound until `last`.
    fn tapped(opened: Instant, last: Instant) -> Tapped {
        Tapped { pids: vec![7], objects: vec![70], rate: 48000.0, rate_now: Some(48000.0), opened, last_call: Some(last), last_sound: Some(last) }
    }

    /// #187: the tap is made while the Engine plays out and closed a few seconds after it stops, so the Mac can sleep.
    #[test]
    fn the_tap_follows_the_engine_playing() {
        let t0 = Instant::now();
        assert_eq!(step(t0, &seen(), None, None), Step::Open);
        let tap = tapped(t0, t0 + 20 * S);
        let quiet = Seen { sounding: false, ..seen() };
        // paused: kept a little (a pause, the gap between songs)...
        assert_eq!(step(t0 + 21 * S, &quiet, Some(&tap), Some(t0 + 20 * S)), Step::Keep);
        // ...then closed
        assert!(matches!(step(t0 + 20 * S + QUIET_CLOSE, &quiet, Some(&tap), Some(t0 + 20 * S)), Step::Close(_)));
        // nothing is made while nothing plays, or before the Engine has opened audio
        assert_eq!(step(t0, &quiet, None, Some(t0)), Step::Keep);
        assert_eq!(step(t0, &Seen { objects: vec![], ..seen() }, None, None), Step::Keep);
        // nobody listening, or the Engine gone: closed at once
        assert!(matches!(step(t0 + 21 * S, &Seen { wanted: false, ..seen() }, Some(&tap), None), Step::Close(_)));
        assert!(matches!(step(t0 + 21 * S, &Seen { pids: vec![], objects: vec![], ..seen() }, Some(&tap), None), Step::Close(_)));
    }

    /// Q243: a tap that stops delivering, or delivers only silence while the Engine plays out (after sleep and wake),
    /// is made again instead of leaving the audio Widgets still.
    #[test]
    fn a_tap_that_goes_dead_while_the_engine_plays_is_made_again() {
        let t0 = Instant::now();
        let healthy = tapped(t0, t0 + 30 * S);
        assert_eq!(step(t0 + 30 * S + S / 2, &seen(), Some(&healthy), None), Step::Keep);
        // the IO callback stopped
        let stalled = Tapped { last_call: Some(t0 + 30 * S), last_sound: Some(t0 + 30 * S), ..healthy.clone() };
        assert!(matches!(step(t0 + 30 * S + STALLED, &seen(), Some(&stalled), None), Step::Reopen(_)));
        // it runs, but only silence comes through
        let silent = Tapped { last_call: Some(t0 + 60 * S), last_sound: Some(t0 + 30 * S), ..healthy.clone() };
        assert_eq!(step(t0 + 30 * S + RETAP - S, &seen(), Some(&silent), None), Step::Keep, "a quiet passage is no reason");
        assert!(matches!(step(t0 + 30 * S + RETAP, &seen(), Some(&silent), None), Step::Reopen(_)));
        // a tap that never heard anything counts from when it was made
        let never = Tapped { last_call: Some(t0 + 60 * S), last_sound: None, ..healthy.clone() };
        assert!(matches!(step(t0 + RETAP, &seen(), Some(&never), None), Step::Reopen(_)));
        // the output's format changed (another device), or the tap is gone
        let moved = Tapped { rate_now: Some(44100.0), ..healthy.clone() };
        assert!(matches!(step(t0 + 30 * S, &seen(), Some(&moved), None), Step::Reopen(_)));
        let gone = Tapped { rate_now: None, ..healthy.clone() };
        assert!(matches!(step(t0 + 30 * S, &seen(), Some(&gone), None), Step::Reopen(_)));
    }

    /// Q243: Spotify or Soloist restarted (a new pid), or a process opened audio after the tap was made.
    #[test]
    fn new_engine_processes_are_tapped_again() {
        let t0 = Instant::now();
        let tap = tapped(t0, t0 + 5 * S);
        assert!(matches!(step(t0 + 5 * S, &Seen { pids: vec![8], objects: vec![80], ..seen() }, Some(&tap), None), Step::Reopen(_)));
        assert!(matches!(step(t0 + 5 * S, &Seen { pids: vec![7], objects: vec![70, 71], ..seen() }, Some(&tap), None), Step::Reopen(_)));
    }

    /// Q197: the permission popup comes only after the Engine has played out a while with nothing heard, never for a
    /// silent intro once something was heard, and once.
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
        // seconds while nothing plays out don't count
        let mut w = Warning::default();
        assert!(!(0..60).any(|_| w.second(false, false)));
    }

    /// Q191: the tap finds Soloist's process as well as the Spotify app's, and never another's.
    #[test]
    fn each_engine_is_found_by_its_process_names() {
        let names = ["Spotify", "Spotify Helper (Renderer)", "soloist", "singularityd", "Soloist Helper", "spotifyd"];
        let found = |of| names.iter().filter(|n| is_engine(of, n)).copied().collect::<Vec<_>>();
        assert_eq!(found(StreamOf::SpotifyApp), ["Spotify", "Spotify Helper (Renderer)"]);
        assert_eq!(found(StreamOf::Soloist), ["soloist"]);
        assert!(found(StreamOf::Daemon).is_empty());
        assert!(no_permission(StreamOf::Soloist).starts_with("The audio Widgets can't hear Soloist: "));
        assert!(no_permission(StreamOf::SpotifyApp).starts_with("The audio Widgets can't hear the Spotify app: "));
    }
}
