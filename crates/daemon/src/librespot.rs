//! LibrespotEngine (D52): librespot inside the Daemon as this computer's Engine, the same on Linux and macOS.
//!
//! - The lightest Engine: no second app, tens of MB. The trade-off: Ogg Vorbis at 320 kbps at most, never lossless
//!   (Spotify keeps lossless to its own players), and it plays through the private API, like the Catalogue.
//! - A Spotify Connect receiver (librespot's Spirc) under its own name, logged in with the Catalogue's saved login.
//!   Commands go to the Catalogue (`CatCmd::Engine`) and reach the receiver over Connect, and what it plays comes
//!   back from the Connect cluster, exactly as with the Spotify app (D51): one code path for both.
//! - Audio goes to the system output through cpal (CoreAudio, ALSA), and the same samples go to the AudioTap
//!   in-process ([`Feed`]) while a Client shows audio Widgets: no capture, no permission prompt, no `/proc` lookups.
//! - If the session drops (a network change) the receiver is started again where it was.

use crate::catalogue::{CatCmd, Dirs};
use crate::engine::{Engine, EngineEvent, Identity};
use crate::tap::Feed;
use librespot_connect::{ConnectConfig, Spirc};
use librespot_core::{authentication::Credentials, config::DeviceType, config::SessionConfig, session::Session};
use librespot_playback::audio_backend::{Sink, SinkResult};
use librespot_playback::config::{AudioFormat, Bitrate, PlayerConfig};
use librespot_playback::convert::Converter;
use librespot_playback::decoder::AudioPacket;
use librespot_playback::mixer::{Mixer, MixerConfig, softmixer::SoftMixer};
use librespot_playback::player::{Player, PlayerEvent};
use singularity_proto::{Command, EngineStatus, StreamInfo};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

pub struct LibrespotEngine {
    pub identity: Identity,
    /// where commands go; None: this Daemon runs without the Catalogue (no login to play with)
    pub catalogue: Option<mpsc::Sender<CatCmd>>,
    /// where the saved Spotify login is
    pub dirs: Dirs,
    /// the AudioTap's side of the player's output
    pub feed: Arc<Feed>,
    /// read the saved login as it starts: the Daemon's first librespot does. One started again after its task ended
    /// waits for the Hub instead, which starts it only while the Catalogue is logged in (#185)
    pub read_at_start: bool,
}

/// Where the last volume is kept: Connect doesn't remember it for a receiver, and starting at 50% every time
/// would be a surprise either way (the catalogue dir: owner-only, next to the login it plays with).
fn volume_file(dirs: &Dirs) -> std::path::PathBuf {
    dirs.credentials.join("librespot-volume")
}

/// Is this an audiobook's chapter? (They are episodes; their metadata says so.)
async fn is_chapter(session: &Session, uri: &librespot_core::SpotifyUri) -> bool {
    use protobuf::Message;
    if !matches!(uri, librespot_core::SpotifyUri::Episode { .. }) {
        return false;
    }
    let Ok(bytes) = crate::spotify(session.spclient().get_episode_metadata(uri)).await else { return false };
    librespot_protocol::metadata::Episode::parse_from_bytes(&bytes).is_ok_and(|e| e.is_audiobook_chapter())
}

/// The volume to start at (librespot's 0–65535), as last set.
pub fn saved_volume(dirs: &Dirs) -> Option<u16> {
    std::fs::read_to_string(volume_file(dirs)).ok()?.trim().parse().ok()
}

/// What librespot streams: always this (it never gets anything better). As the Connect cluster says it, so the two
/// never flicker.
pub fn stream_info() -> StreamInfo {
    StreamInfo { codec: "vorbis".into(), bitrate: 320_000, average_bitrate: None, sample_rate: 44_100, sample_format: String::new() }
}

/// A stable Connect device id for `name`, so a restart is the same device, not a new one next to a stale one.
pub fn device_id(name: &str) -> String {
    // FNV-1a, twice with different offsets: 32 hex digits, the same in every build
    let fnv = |seed: u64| name.bytes().fold(seed, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("{:016x}{:016x}", fnv(0xcbf29ce484222325), fnv(0x84222325cbf29ce4 ^ 0x5349_4e47))
}

impl Engine for LibrespotEngine {
    fn kind(&self) -> singularity_proto::EngineKind {
        singularity_proto::EngineKind::Librespot
    }

    fn respawn(&self) -> Option<Box<dyn Engine>> {
        Some(Box::new(LibrespotEngine { identity: self.identity.clone(), catalogue: self.catalogue.clone(), dirs: self.dirs.clone(), feed: self.feed.clone(), read_at_start: false }))
    }

    fn spawn(self: Box<Self>) -> (mpsc::Sender<Command>, mpsc::Receiver<EngineEvent>) {
        let (cmd_tx, cmd_rx) = mpsc::channel::<Command>(16);
        let (ev_tx, ev_rx) = mpsc::channel(16);
        tokio::spawn(run(*self, cmd_rx, ev_tx));
        (cmd_tx, ev_rx)
    }
}

async fn status(ev: &mpsc::Sender<EngineEvent>, s: EngineStatus) {
    let _ = ev.send(EngineEvent::Status(s)).await;
}

/// How a receiver starts: `start`, or what a test makes Spotify answer.
pub(crate) type Starter = for<'a> fn(&'a LibrespotEngine, Credentials, Option<librespot_connect::SavedPlaybackState>) -> futures_util::future::BoxFuture<'a, anyhow::Result<Receiver>>;

/// How long a receiver that couldn't start waits before it tries again, unless a command comes first.
const START_AGAIN: Duration = Duration::from_secs(10);

async fn run(engine: LibrespotEngine, cmds: mpsc::Receiver<Command>, ev: mpsc::Sender<EngineEvent>) {
    run_with(engine, cmds, ev, |e, creds, saved| Box::pin(start(e, creds, saved)), START_AGAIN).await
}

pub(crate) async fn run_with(engine: LibrespotEngine, mut cmds: mpsc::Receiver<Command>, ev: mpsc::Sender<EngineEvent>, start: Starter, again: Duration) {
    let Some(cat) = engine.catalogue.clone() else {
        let reason = "librespot plays as your Spotify login, and this Daemon runs without the Catalogue".to_string();
        status(&ev, EngineStatus::NotConfigured { reason: reason.clone() }).await;
        while cmds.recv().await.is_some() {
            let _ = ev.send(EngineEvent::Error(format!("No playback engine: {reason}"))).await;
        }
        return;
    };
    let mut saved = None;
    // how many times in a row Spotify was out of reach while a saved state waited for it
    let mut unreachable = 0;
    // the keyring isn't read until the Hub starts it (#185): after a logout (#147: the keyring may still hold the old
    // login for a moment), or started again after its task ended
    let mut wait_for_login = !engine.read_at_start;
    loop {
        // the Catalogue's login; until there is one, wait for the Catalogue to log in (the Hub sends `RestartEngine`
        // then, #175): never read on its own, so it can't play as a login the Catalogue shows logged out (#185)
        let creds = if wait_for_login { None } else { crate::catalogue::saved_credentials(&engine.dirs) };
        let Some(creds) = creds else {
            status(&ev, EngineStatus::NotConfigured { reason: "log in to Spotify first: librespot plays as your account".into() }).await;
            if next_login(&mut cmds).await.is_break() {
                return;
            }
            wait_for_login = false;
            continue;
        };
        status(&ev, EngineStatus::Starting).await;
        // a new Spirc consumes the saved state even when it then can't connect (after a sleep the network is often
        // not back yet): hand it over only once Spotify answers, and give up waiting after about two minutes (B3)
        if saved.is_some() && unreachable < 12 && !reachable(&engine.identity.device_name).await {
            unreachable += 1;
            match tokio::time::timeout(Duration::from_secs(10), cmds.recv()).await {
                Ok(None) => return,
                Ok(Some(Command::Logout)) => {
                    (wait_for_login, saved) = (true, None);
                    continue;
                }
                _ => continue,
            }
        }
        unreachable = 0;
        let receiver = match start(&engine, creds, saved.take()).await {
            Ok(r) => r,
            Err(e) => {
                crate::fds::warn_if_ran_out("librespot", e.as_ref());
                tracing::warn!("librespot: couldn't start: {e}");
                status(&ev, EngineStatus::Failed { message: format!("librespot couldn't start: {e}") }).await;
                // Spotify refused the login (bad or revoked credentials, #182, Q217): not tried again, like the
                // Catalogue's tries, until a new login (the Hub restarts the Engine when the Catalogue logs in)
                if e.downcast_ref().is_some_and(crate::catalogue::spotify_refused) {
                    tracing::info!("librespot: Spotify refused the login; not trying again until a new login");
                    if next_login(&mut cmds).await.is_break() {
                        return;
                    }
                    continue;
                }
                // anything else (no network yet): try again in a while, or at the next command
                match tokio::time::timeout(again, cmds.recv()).await {
                    Ok(None) => return,
                    Ok(Some(Command::Logout)) => {
                        wait_for_login = true;
                        continue;
                    }
                    _ => continue,
                }
            }
        };
        tracing::info!("librespot: {:?} is on Connect", engine.identity.device_name);
        // the Catalogue says Ready once Connect shows the device
        let Receiver { spirc, mut task, player, mut events, session } = receiver;
        let mut told_stream = false;
        // librespot's Connect loop only notices a dead session between events: when the connection to Spotify closes
        // while nothing happens (2026-10-20, 01:13), it waits forever. Look every 5 s.
        let mut watchdog = tokio::time::interval(Duration::from_secs(5));
        watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let restart = loop {
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    None => {
                        let _ = spirc.shutdown();
                        return;
                    }
                    Some(Command::RestartEngine) => {
                        let _ = ev.send(EngineEvent::Notice("Restarting librespot…".into())).await;
                        stop(&spirc, &mut task).await;
                        break false;
                    }
                    // logged out (#147): it stops playing as the account that left, and waits for the next login
                    Some(Command::Logout) => {
                        stop(&spirc, &mut task).await;
                        wait_for_login = true;
                        break false;
                    }
                    Some(cmd) => {
                        if cat.send(CatCmd::Engine(cmd)).await.is_err() {
                            return;
                        }
                    }
                },
                e = events.recv() => match e {
                    Some(PlayerEvent::Playing { .. }) if !told_stream => {
                        told_stream = true;
                        let _ = ev.send(EngineEvent::Stream(stream_info())).await;
                    }
                    Some(PlayerEvent::VolumeChanged { volume }) => {
                        let _ = std::fs::write(volume_file(&engine.dirs), volume.to_string());
                    }
                    Some(PlayerEvent::Unavailable { track_id, .. }) => {
                        // an audiobook chapter: Spotify won't give librespot its key (D57); say what plays them
                        let (session, ev) = (session.clone(), ev.clone());
                        tokio::spawn(async move {
                            let message = if is_chapter(&session, &track_id).await {
                                singularity_proto::AUDIOBOOKS_NEED.to_string()
                            } else {
                                format!("librespot can't play {track_id}: not available to it")
                            };
                            let _ = ev.send(EngineEvent::Error(message)).await;
                        });
                    }
                    Some(_) => {}
                    None => break true,
                },
                // the session ended (a network change, a logout elsewhere): start again where it was
                r = &mut task => {
                    saved = r.ok().flatten();
                    break true;
                }
                _ = watchdog.tick() => {
                    if session.is_invalid() {
                        tracing::warn!("librespot: the connection to Spotify closed; reconnecting");
                        saved = stop(&spirc, &mut task).await;
                        break true;
                    }
                }
            }
        };
        drop(player);
        // the Spirc closes its dealer only when it ends in time; one aborted by `stop` (stuck on a dead connection)
        // left it, and its session with every socket, retrying for ever (#203)
        crate::catalogue::retire(session);
        if restart {
            tracing::info!("librespot: the session ended; starting again");
            status(&ev, EngineStatus::Starting).await;
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}

/// Shut the receiver down and wait for it, up to 5 s: a Spirc stuck on a dead connection may never end, so then its
/// task is aborted. What it was playing, to pick up where it was, if it ended in time.
async fn stop(spirc: &Spirc, task: &mut tokio::task::JoinHandle<Option<librespot_connect::SavedPlaybackState>>) -> Option<librespot_connect::SavedPlaybackState> {
    let _ = spirc.shutdown();
    match tokio::time::timeout(Duration::from_secs(5), &mut *task).await {
        Ok(r) => r.ok().flatten(),
        Err(_) => {
            task.abort();
            None
        }
    }
}

/// Wait for the Catalogue's next login: the Hub's `RestartEngine`, which it sends only while the Catalogue is logged in
/// (#175, #185); other commands do nothing meanwhile. `Break`: the Engine is being stopped.
async fn next_login(cmds: &mut mpsc::Receiver<Command>) -> std::ops::ControlFlow<()> {
    loop {
        match cmds.recv().await {
            None => return std::ops::ControlFlow::Break(()),
            Some(Command::RestartEngine) => return std::ops::ControlFlow::Continue(()),
            Some(_) => {}
        }
    }
}

/// Does Spotify answer? Asks its access-point resolver, as a new session does first.
async fn reachable(name: &str) -> bool {
    let session = Session::new(SessionConfig { device_id: device_id(name), ..SessionConfig::default() }, None);
    matches!(tokio::time::timeout(Duration::from_secs(10), session.apresolver().try_apresolve()).await, Ok(Ok(_)))
}

pub(crate) struct Receiver {
    session: Session,
    spirc: Spirc,
    task: tokio::task::JoinHandle<Option<librespot_connect::SavedPlaybackState>>,
    player: Arc<Player>,
    events: mpsc::UnboundedReceiver<PlayerEvent>,
}

/// A new session, player and Connect receiver (picking up `saved`, after a reconnect).
async fn start(engine: &LibrespotEngine, creds: Credentials, saved: Option<librespot_connect::SavedPlaybackState>) -> anyhow::Result<Receiver> {
    let name = engine.identity.device_name.clone();
    let session = Session::new(SessionConfig { device_id: device_id(&name), ..SessionConfig::default() }, None);
    let mixer: Arc<dyn Mixer> = Arc::new(SoftMixer::open(MixerConfig::default())?);
    let config = PlayerConfig { bitrate: Bitrate::Bitrate320, ..PlayerConfig::default() };
    let feed = engine.feed.clone();
    let sink = librespot_playback::audio_backend::find(None).ok_or_else(|| anyhow::anyhow!("no audio backend in this build"))?;
    let player = Player::new(config, session.clone(), mixer.get_soft_volume(), move || Box::new(Tee { inner: sink(None, AudioFormat::F32), feed }) as Box<dyn Sink>);
    let events = player.get_player_event_channel();
    let defaults = ConnectConfig::default();
    let initial_volume = saved_volume(&engine.dirs).unwrap_or(defaults.initial_volume);
    let connect = ConnectConfig { name, device_type: DeviceType::Computer, initial_volume, ..defaults };
    let (spirc, task) = Spirc::with_saved_state(connect, session.clone(), creds, player.clone(), mixer, saved).await?;
    Ok(Receiver { session, spirc, task: tokio::spawn(task), player, events })
}

/// The system output, and the same samples to the AudioTap while it wants them.
struct Tee {
    inner: Box<dyn Sink>,
    feed: Arc<Feed>,
}

impl Sink for Tee {
    fn start(&mut self) -> SinkResult<()> {
        self.inner.start()
    }

    fn stop(&mut self) -> SinkResult<()> {
        self.inner.stop()
    }

    fn write(&mut self, packet: AudioPacket, converter: &mut Converter) -> SinkResult<()> {
        if self.feed.wanted()
            && let AudioPacket::Samples(s) = &packet
        {
            self.feed.push(converter.f64_to_f32(s).to_vec());
        }
        self.inner.write(packet, converter)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_device_id_is_stable_and_differs_per_name() {
        let a = device_id("Singularity on Mac");
        assert_eq!(a, device_id("Singularity on Mac"));
        assert_ne!(a, device_id("Singularity on desk"));
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn it_never_claims_lossless() {
        assert!(!stream_info().lossless());
    }

    /// librespot with a saved login in a scratch dir, its receiver starting as `start` says (no real session, no
    /// sound), trying again 20 ms after a failure.
    fn librespot(start: Starter) -> (mpsc::Sender<Command>, mpsc::Receiver<EngineEvent>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        save_login(dir.path());
        librespot_in(dir, start, true)
    }

    /// The stand-in keyring (librespot's cache file in the scratch dir) gets a login.
    pub(crate) fn save_login(dir: &std::path::Path) {
        let credentials = dir.join("creds");
        librespot_core::cache::Cache::new(Some(&credentials), None, None, None).unwrap().save_credentials(&Credentials::with_access_token("not a real token"));
    }

    /// librespot in `dir`, with whatever login is saved there.
    fn librespot_in(dir: tempfile::TempDir, start: Starter, read_at_start: bool) -> (mpsc::Sender<Command>, mpsc::Receiver<EngineEvent>, tempfile::TempDir) {
        crate::catalogue::no_real_login();
        let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
        let engine = LibrespotEngine { identity: Identity::default(), catalogue: Some(mpsc::channel(1).0), dirs, feed: Feed::new(), read_at_start };
        let (cmds, cmd_rx) = mpsc::channel(16);
        let (ev_tx, ev) = mpsc::channel(256);
        tokio::spawn(run_with(engine, cmd_rx, ev_tx, start, Duration::from_millis(20)));
        (cmds, ev, dir)
    }

    /// How many times it said it couldn't start within `wait`.
    async fn failures_within(ev: &mut mpsc::Receiver<EngineEvent>, wait: Duration) -> usize {
        let deadline = tokio::time::Instant::now() + wait;
        let mut n = 0;
        while let Ok(Some(e)) = tokio::time::timeout_at(deadline, ev.recv()).await {
            if matches!(e, EngineEvent::Status(EngineStatus::Failed { .. })) {
                n += 1;
            }
        }
        n
    }

    /// #182 (Q217): a login Spotify refused isn't tried again by librespot's own loop, on its timer or at a command,
    /// like the Catalogue's tries; a new login (the Hub's `RestartEngine` when the Catalogue logs in) starts it again.
    #[tokio::test]
    async fn a_refused_login_stops_librespot_s_tries() {
        let (cmds, mut ev, _dir) = librespot(|_, _, _| Box::pin(async { Err(librespot_core::Error::permission_denied("Login failed with reason: Bad credentials").into()) }));
        assert_eq!(failures_within(&mut ev, Duration::from_millis(300)).await, 1, "tried again after a refusal");
        cmds.send(Command::Pause).await.unwrap();
        assert_eq!(failures_within(&mut ev, Duration::from_millis(200)).await, 0, "a command tried again");
        cmds.send(Command::RestartEngine).await.unwrap();
        assert_eq!(failures_within(&mut ev, Duration::from_millis(200)).await, 1, "a new login didn't start it again");
    }

    /// How many times it began to start a receiver (it found a login) within `wait`, and its last status.
    async fn starts_within(ev: &mut mpsc::Receiver<EngineEvent>, wait: Duration) -> (usize, Option<EngineStatus>) {
        let deadline = tokio::time::Instant::now() + wait;
        let (mut n, mut last) = (0, None);
        while let Ok(Some(e)) = tokio::time::timeout_at(deadline, ev.recv()).await {
            if let EngineEvent::Status(s) = e {
                n += usize::from(s == EngineStatus::Starting);
                last = Some(s);
            }
        }
        (n, last)
    }

    /// Spotify out of reach: librespot keeps trying, so the test sees each start.
    pub(crate) const UNREACHABLE: Starter = |_, _, _| Box::pin(async { Err(librespot_core::Error::unavailable("couldn't connect: network is unreachable").into()) });

    /// #185: librespot follows the Catalogue's login. With no login at start it waits; a login that turns up in the
    /// keyring later (the Catalogue shows logged out, `NoSavedLogin`) isn't read by librespot on its own, at a command
    /// or on a timer. It starts when the Catalogue logs in (the Hub's `RestartEngine`, #175).
    #[tokio::test]
    async fn librespot_waits_for_the_catalogue_s_login_not_the_keyring() {
        let (cmds, mut ev, dir) = librespot_in(tempfile::tempdir().unwrap(), UNREACHABLE, true);
        let (n, last) = starts_within(&mut ev, Duration::from_millis(200)).await;
        assert_eq!(n, 0);
        assert!(matches!(last, Some(EngineStatus::NotConfigured { .. })), "{last:?}");
        save_login(dir.path());
        cmds.send(Command::Pause).await.unwrap();
        assert_eq!(starts_within(&mut ev, Duration::from_millis(300)).await.0, 0, "librespot read the keyring on its own");
        cmds.send(Command::RestartEngine).await.unwrap();
        assert!(starts_within(&mut ev, Duration::from_millis(300)).await.0 >= 1, "the Catalogue's login didn't start it");
    }

    /// #185: a librespot started again after its task ended (`respawn`) doesn't read the keyring as it starts, though a
    /// login is there: it waits for the Hub, which starts it only while the Catalogue is logged in.
    #[tokio::test]
    async fn a_librespot_started_again_waits_for_the_hub() {
        let dir = tempfile::tempdir().unwrap();
        save_login(dir.path());
        let (cmds, mut ev, _dir) = librespot_in(dir, UNREACHABLE, false);
        let (n, last) = starts_within(&mut ev, Duration::from_millis(200)).await;
        assert_eq!(n, 0, "it read the keyring as it started");
        assert!(matches!(last, Some(EngineStatus::NotConfigured { .. })), "{last:?}");
        cmds.send(Command::RestartEngine).await.unwrap();
        assert!(starts_within(&mut ev, Duration::from_millis(300)).await.0 >= 1, "the Hub's restart didn't start it");
    }

    /// #147: a logout stops librespot, and it goes back to waiting for a login, though the keyring may still hold the
    /// old one for a moment (the Catalogue clears it); the next login (`RestartEngine`) starts it again.
    #[tokio::test]
    async fn a_logout_stops_librespot_until_the_next_login() {
        let (cmds, mut ev, _dir) = librespot(UNREACHABLE);
        assert!(starts_within(&mut ev, Duration::from_millis(200)).await.0 >= 1);
        cmds.send(Command::Logout).await.unwrap();
        let (_, last) = starts_within(&mut ev, Duration::from_millis(100)).await;
        assert!(matches!(last, Some(EngineStatus::NotConfigured { .. })), "{last:?}");
        cmds.send(Command::Pause).await.unwrap();
        assert_eq!(starts_within(&mut ev, Duration::from_millis(300)).await.0, 0, "started again after the logout");
        cmds.send(Command::RestartEngine).await.unwrap();
        assert!(starts_within(&mut ev, Duration::from_millis(300)).await.0 >= 1, "the next login didn't start it");
    }

    /// #182: Spotify out of reach, or a connection this computer blocks (a firewall or a VPN's kill switch at boot,
    /// which librespot passes on as `PermissionDenied` too), is tried again as before.
    #[tokio::test]
    async fn librespot_tries_again_when_spotify_is_out_of_reach() {
        let unreachable: Starter = |_, _, _| Box::pin(async { Err(librespot_core::Error::unavailable("couldn't connect: network is unreachable").into()) });
        let blocked: Starter = |_, _, _| Box::pin(async { Err(librespot_core::Error::from(std::io::Error::from(std::io::ErrorKind::PermissionDenied)).into()) });
        for start in [unreachable, blocked] {
            let (_cmds, mut ev, _dir) = librespot(start);
            let n = failures_within(&mut ev, Duration::from_millis(500)).await;
            assert!(n >= 3, "tried {n} times");
        }
    }
}
