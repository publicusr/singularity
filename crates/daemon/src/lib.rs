//! `singularityd`: owns playback (Engine), later the Catalogue session, the audio tap and local data.
//! Clients talk to it over the protocol in `singularity-proto` (ADR-0003).

pub mod app_engine;
pub mod assembly;
pub mod librespot;
pub mod backup;
pub mod catalogue;
pub mod connect;
pub mod daemon_log;
pub mod engine;
pub mod fds;
pub mod health;
pub mod jam;
pub mod last_seen;
pub mod library;
pub mod lyrics;
pub mod os_media;
#[cfg(target_os = "macos")]
pub mod process_tap;
pub mod playlists;
pub mod programs;
pub mod pathfinder;
pub mod playing;
pub mod queries;
pub mod secrets;
pub mod soloist;
/// The Spotify app as this OS installs and starts it (a Platform seam; the AppEngine asks it)
#[cfg_attr(target_os = "macos", path = "app_engine/macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "app_engine/linux.rs")]
pub mod spotify_app;
pub mod store;
pub mod tap;
pub mod update;

use catalogue::{CatCmd, CatEvent};
use engine::{Engine, EngineEvent};
use futures_util::FutureExt;
use singularity_proto::{self as proto, ClientMsg, Command, DaemonMsg, Event, PROTOCOL_VERSION, PlaybackState};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Mutex, broadcast, mpsc};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// How to restart the Daemon by hand, as the OS's service manager says it (packaging/systemd, packaging/launchd).
pub const RESTART: &str = if cfg!(target_os = "macos") {
    "`launchctl kickstart -k gui/$(id -u)/io.github.publicusr.singularityd`, or quit it: the next Client starts it"
} else {
    "`systemctl --user restart singularityd`"
};

/// The systemd user unit's name (packaging/systemd).
pub const SYSTEMD_UNIT: &str = "singularityd.service";

/// The LaunchAgent's label (packaging/launchd/singularityd.plist).
pub const LAUNCHD_LABEL: &str = "io.github.publicusr.singularityd";

/// Does this Daemon run under the OS's service manager, as our own unit (#145)? It says so in its welcome, so that when
/// it goes away Clients leave the next one to the service manager. Only our unit counts: a Daemon a Client started
/// from a terminal that itself runs under some unit (a terminal's D-Bus service, `systemd-run`) is not systemd's.
/// Linux: this process's cgroup is the unit's. macOS: launchd sets `XPC_SERVICE_NAME` to the job's label (a shell in a
/// terminal app has its own, `application.…`, or "0"; the Client doesn't pass it on, `conn.rs`).
pub fn run_by_service() -> bool {
    if cfg!(target_os = "macos") {
        launchd_job(std::env::var("XPC_SERVICE_NAME").ok().as_deref())
    } else {
        std::fs::read_to_string("/proc/self/cgroup").is_ok_and(|c| in_systemd_unit(&c))
    }
}

/// Does `/proc/self/cgroup` put this process in [`SYSTEMD_UNIT`] (`0::/user.slice/…/app.slice/singularityd.service`)?
fn in_systemd_unit(cgroup: &str) -> bool {
    cgroup.lines().any(|l| l.rsplit_once(':').is_some_and(|(_, path)| path.rsplit('/').next() == Some(SYSTEMD_UNIT)))
}

/// Is `XPC_SERVICE_NAME` our LaunchAgent's label?
fn launchd_job(xpc_service_name: Option<&str>) -> bool {
    xpc_service_name == Some(LAUNCHD_LABEL)
}

/// Shared Daemon state that every connection reads.
pub struct Hub {
    pub started_unix_ms: u64,
    /// which Engine this Daemon runs
    pub engine_kind: proto::EngineKind,
    /// what is playing and on which device (D80); never held across an await
    pub now: std::sync::Mutex<playing::NowPlaying>,
    pub engine_status: Mutex<Option<proto::EngineStatus>>,
    /// when librespot starts: it follows the Catalogue's login (#175, #185, #147); never held across an await
    pub follow_login: std::sync::Mutex<FollowLogin>,
    /// the Catalogue's start-up tries ended without the saved login (`CatEvent::NoSavedLogin`), and it has said nothing
    /// since: a Client connecting has it looked for once more (#182, Q215)
    pub login_never_found: std::sync::atomic::AtomicBool,
    pub catalogue_status: Mutex<Option<proto::CatalogueStatus>>,
    pub home: Mutex<Option<proto::HomeFeed>>,
    pub library: Mutex<Option<proto::Library>>,
    pub stream: Mutex<Option<proto::StreamInfo>>,
    /// the Engine's download speed and stalls (#45)
    pub delivery: Mutex<Option<proto::Delivery>>,
    pub devices: Mutex<Option<Vec<proto::Device>>>,
    /// the account's Jam (D64): `None` until the Catalogue has looked
    pub jam: Mutex<Option<Option<proto::Jam>>>,
    pub events: broadcast::Sender<Event>,
    pub commands: mpsc::Sender<Command>,
    pub catalogue: Option<mpsc::Sender<CatCmd>>,
    /// AudioTap frames, and how many Clients want them (the tap runs only while > 0)
    pub spectrum: broadcast::Sender<proto::SpectrumFrame>,
    pub spectrum_listeners: std::sync::atomic::AtomicUsize,
    pub spectrum_wake: tokio::sync::Notify,
    /// the tap's samples for the oscilloscope (D96), and how many Clients want those
    pub scope: broadcast::Sender<proto::ScopeFrame>,
    pub scope_listeners: std::sync::atomic::AtomicUsize,
    /// a Client asked this Daemon to make way for a newer one
    pub shutdown: tokio::sync::Notify,
    /// the listening log and library backups (LocalStore); None: off (tests, fake Daemons)
    pub store: Option<Arc<std::sync::Mutex<store::Store>>>,
    /// the demo Listening log beside it (D90): plays go there too while a demo Client is connected, and demo
    /// Clients' stats come from it
    pub demo_store: Option<Arc<std::sync::Mutex<store::Store>>>,
    /// how many demo Clients are connected
    pub demo_clients: std::sync::atomic::AtomicUsize,
    /// tracks a demo Client showed as playing (#128): only their plays go into the demo log; forgotten when the last
    /// demo Client leaves
    pub demo_shown: std::sync::Mutex<std::collections::HashSet<String>>,
    /// background tasks that stopped and haven't run for a while: the health view names them (A1)
    pub stopped_tasks: Mutex<BTreeSet<String>>,
    /// the last Home and library on disk (#81); None: off (tests, fake Daemons)
    pub last_seen: Option<last_seen::LastSeen>,
}

/// librespot plays as the Catalogue's login, and reads it only when the Hub restarts it while the Catalogue is logged
/// in (#185). What the Hub knows to decide that, under one lock: whichever of the two (librespot's "no login", the
/// Catalogue's `Ready`) comes second sees the first, so librespot is started exactly once.
#[derive(Default)]
pub struct FollowLogin {
    /// the Engine itself last said it waits for a login: no login found (`NotConfigured`), or it couldn't start without
    /// one (`Failed`, #175). Only its own word: `engine_status` also holds Connect's ("isn't on Spotify Connect")
    waiting: bool,
    /// the Catalogue's last status was `Ready`
    ready: bool,
    /// the Catalogue has a login, logged in or not: `Ready`, or `Unavailable` with one ("couldn't reach Spotify", also
    /// after Spotify refused librespot's, and "Spotify ended the session"). Not: `LoggedOut` (also `NoSavedLogin`),
    /// `LoginPending`, or `Unavailable` because the saved login can't be read (`NO_SAVED_LOGIN`). `Connecting` doesn't
    /// tell, and changes nothing
    has_login: bool,
    /// a Client's logout sent librespot a `Logout` (#147), and the Catalogue hasn't said `LoggedOut` yet. Meanwhile
    /// neither librespot's "no login" (the logout's answer, while the Catalogue may still say `Ready`) nor a `Ready` of
    /// the Catalogue's (a code login ending ahead of the logout) starts it as the account that's leaving, and the
    /// Catalogue's `LoggedOut` doesn't send it a second `Logout` (Q278), whichever comes first. Gone at the Catalogue's
    /// `LoggedOut`, when a code login starts (`LoginPending`), or when the Catalogue restarts (its `LoggedOut` won't
    /// come then)
    logging_out: bool,
}

/// How long a background task has to run before it counts as back (its health row goes).
const TASK_HEALTHY: Duration = Duration::from_secs(60);
/// The first pause before a stopped background task is started again, and the longest one.
const TASK_BACKOFF_MIN: Duration = Duration::from_secs(2);
const TASK_BACKOFF_MAX: Duration = Duration::from_secs(300);

/// The next restart delay: doubling, up to `TASK_BACKOFF_MAX`.
fn next_backoff(backoff: &mut Duration) -> Duration {
    let wait = *backoff;
    *backoff = (*backoff * 2).min(TASK_BACKOFF_MAX);
    wait
}

impl Hub {
    /// What Clients see playing now.
    pub fn playback(&self) -> PlaybackState {
        self.now().shown().clone()
    }

    fn now(&self) -> std::sync::MutexGuard<'_, playing::NowPlaying> {
        self.now.lock().expect("now playing lock")
    }

    fn follow_login(&self) -> std::sync::MutexGuard<'_, FollowLogin> {
        self.follow_login.lock().expect("follow login lock")
    }

    /// The Engine said how it is: does librespot start now? Once per "no login" (a librespot that still finds none
    /// isn't started round and round), when the Catalogue already logged in (#185), but not after a logout (#147).
    fn engine_said(&self, s: &proto::EngineStatus) -> bool {
        let mut f = self.follow_login();
        let was_waiting = std::mem::replace(&mut f.waiting, matches!(s, proto::EngineStatus::NotConfigured { .. } | proto::EngineStatus::Failed { .. }));
        let no_login = matches!(s, proto::EngineStatus::NotConfigured { .. }) && !was_waiting;
        if no_login && f.logging_out {
            return false;
        }
        self.engine_kind == proto::EngineKind::Librespot && no_login && f.ready
    }

    /// The Catalogue said how it is: what librespot is sent now. `RestartEngine` when it logged in while librespot
    /// waits for a login, whether none was found or it couldn't start itself without one (#175). `Logout` when it
    /// shows logged out without a Client's logout (the start-up tries ended without the saved login, or a code login
    /// ended without one while nothing was logged in): librespot stops as it does at a logout (Q278, #147), and the
    /// next login starts it.
    fn catalogue_said(&self, s: &proto::CatalogueStatus) -> Option<Command> {
        let mut f = self.follow_login();
        f.ready = matches!(s, proto::CatalogueStatus::Ready { .. });
        f.has_login = match s {
            proto::CatalogueStatus::Ready { .. } => true,
            proto::CatalogueStatus::Unavailable { message } => message != proto::NO_SAVED_LOGIN,
            proto::CatalogueStatus::LoggedOut | proto::CatalogueStatus::LoginPending { .. } => false,
            proto::CatalogueStatus::Connecting => f.has_login,
        };
        // (a Client's logout sent librespot its `Logout` already: `logging_out`)
        let on_its_own = matches!(s, proto::CatalogueStatus::LoggedOut) && !f.logging_out;
        if matches!(s, proto::CatalogueStatus::LoggedOut | proto::CatalogueStatus::LoginPending { .. }) {
            f.logging_out = false;
        }
        if self.engine_kind != proto::EngineKind::Librespot {
            return None;
        }
        // (not while a Client's logout is under way: a `Ready` before its `LoggedOut` is a code login that ended
        // ahead of it in the Catalogue, and the keyring still holds the login that's leaving)
        if f.ready && f.waiting && !f.logging_out {
            Some(Command::RestartEngine)
        } else if on_its_own {
            Some(Command::Logout)
        } else {
            None
        }
    }

    /// A Client's logout sends librespot a `Logout` (#147): its "no login" answer mustn't start it again, and the
    /// Catalogue's `LoggedOut` mustn't send a second one.
    fn logging_out(&self) {
        self.follow_login().logging_out = true;
    }

    /// The Catalogue restarted (it panicked): a logout it was working on never says `LoggedOut`, so librespot's
    /// logout guard goes; the Catalogue's next login starts librespot as usual.
    fn catalogue_restarted(&self) {
        self.follow_login().logging_out = false;
    }

    /// What the Engine is sent for `cmd`. librespot reads the saved login only while the Catalogue has one (#185): a
    /// restart from anywhere (Ctrl+K, the Hub's) while it has none stops librespot to wait for the Catalogue's login
    /// instead, as a logout does; the Catalogue's `Ready` starts it then. With one, even out of reach of Spotify or
    /// after Spotify refused librespot's, the restart goes as it is (Q223).
    fn for_the_engine(&self, cmd: Command) -> Command {
        if self.engine_kind == proto::EngineKind::Librespot && cmd == Command::RestartEngine && !self.follow_login().has_login {
            return Command::Logout;
        }
        cmd
    }

    /// Give Now playing one input and send on what it changed: the playback to Clients (sent under the lock, so
    /// Clients hear states in the order they were made), the tracks to name to the Catalogue.
    async fn feed(&self, input: impl FnOnce(&mut playing::NowPlaying) -> playing::Changed) {
        let ask = {
            let mut now = self.now();
            let changed = input(&mut now);
            if let Some(s) = changed.show {
                let _ = self.events.send(Event::Playback(s));
            }
            changed.ask
        };
        if !ask.is_empty()
            && let Some(c) = &self.catalogue
            && c.send(CatCmd::Describe(ask)).await.is_err()
        {
            self.report("the Catalogue has stopped; those tracks won't be named");
        }
    }

    /// Tell the Clients about a problem; a problem nobody hears about is at least in the log (Q11).
    pub fn report(&self, message: impl Into<String>) {
        let message = message.into();
        if self.events.send(Event::Error { message: message.clone() }).is_err() {
            tracing::debug!("nobody was told: {message}");
        }
    }

    /// A background task stopped: log it, name it in the health view, and tell the Clients once per outage (A1).
    pub async fn task_stopped(&self, name: &str, why: &str) {
        tracing::error!("{name} stopped: {why}");
        if self.stopped_tasks.lock().await.insert(name.to_string()) {
            self.report(format!("{name} stopped ({why}); the Daemon is starting it again"));
        }
    }

    /// A task that had stopped has run for a while: it's back, so its health row goes (A1).
    pub async fn task_running(&self, name: &str) {
        if self.stopped_tasks.lock().await.remove(name) {
            tracing::info!("{name} is running again");
        }
    }
}

/// What `serve` ended with.
#[derive(Debug, PartialEq, Eq)]
pub enum Served {
    /// asked to make way for a newer Daemon (exit non-zero, so systemd's `Restart=on-failure` starts the new one)
    Replaced,
}

/// A running Catalogue task (see `catalogue::spawn`); `None` disables it (tests, offline use).
pub type CatalogueHandle = (mpsc::Sender<CatCmd>, mpsc::Receiver<CatEvent>);

/// Bind the socket (replacing a stale one), in a directory that is ours and owner-only.
pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    if let Some(dir) = path.parent() {
        socket_dir(dir)?;
    }
    if path.exists() {
        // A live Daemon answers; a dead one leaves a stale socket file behind.
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another singularityd is already running"));
        }
        std::fs::remove_file(path)?;
    }
    UnixListener::bind(path)
}

/// The socket's directory: created owner-only from the start when it's missing, and never created or reached through
/// a symlink (A10/S5: a link anywhere on the way could put the socket where someone else chose). A directory that is
/// already there is accepted if it's ours, but its mode is left alone: the Daemon only tightens what it made itself.
fn socket_dir(dir: &Path) -> std::io::Result<()> {
    // before creating anything: creating directories follows a symlink, so it would end up behind one
    no_symlinks(dir)?;
    if !dir.exists() {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir)?;
    }
    private_dir(dir)
}

/// Every component of the way to `dir` that exists must be a real directory: a symlink anywhere could put the
/// socket (and its directory) where someone else chose. Root's own links are the system's layout (macOS: `/var` and
/// `/tmp` lead to `/private/…`, so its temp directory is behind one), and only root can make one.
fn no_symlinks(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let mut cur = PathBuf::new();
    for part in dir.components() {
        cur.push(part);
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if m.file_type().is_symlink() && m.uid() == 0 && std::fs::metadata(&cur).is_ok_and(|t| t.is_dir()) => {}
            Ok(m) if m.file_type().is_symlink() => {
                return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{} is a symlink: refusing to put the socket there", cur.display())));
            }
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{} isn't a directory: refusing to put the socket there", cur.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The socket's directory must be ours, and so must the one holding it (or root's): in a shared directory like
/// `/tmp`, another user who made either first could swap in a socket of their own.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let me = unsafe { libc::getuid() }; // SAFETY: getuid has no preconditions and can't fail
    let m = std::fs::symlink_metadata(dir)?;
    let parent_ok = dir.parent().and_then(|p| std::fs::metadata(p).ok()).is_none_or(|p| p.uid() == me || p.uid() == 0);
    if !m.is_dir() || m.uid() != me || !parent_ok {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("{} (or the directory holding it) isn't yours: refusing to put the socket there", dir.display())));
    }
    Ok(())
}

/// Only our own user's processes may talk to the Daemon (the directory's mode says so too; this doesn't rely on it).
fn same_user(stream: &UnixStream) -> bool {
    let me = unsafe { libc::getuid() }; // SAFETY: as above
    stream.peer_cred().is_ok_and(|c| c.uid() == me)
}

/// What a Daemon runs beyond playback and the Catalogue.
#[derive(Default)]
pub struct Extras {
    /// OS media integration: the desktop's media controls, media keys and track notifications
    pub os_media: Option<os_media::Options>,
    /// the LocalStore's directory: the listening log and nightly library backups
    pub store: Option<PathBuf>,
    /// the desktop-notification flag a background task keeps following `config.toml` (`notifications.track_change`)
    pub notify: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// where the last Home and library are kept for the next start (#81)
    pub last_seen: Option<PathBuf>,
}

/// Run the Daemon on `listener` with `engine` until the process ends.
pub async fn serve(listener: UnixListener, engine: Box<dyn Engine>, catalogue: Option<CatalogueHandle>, tap: Option<tap::TapSource>) -> anyhow::Result<Served> {
    serve_with(listener, engine, catalogue, tap, Extras::default()).await
}

/// `serve`, plus the `extras` asked for.
pub async fn serve_with(listener: UnixListener, engine: Box<dyn Engine>, catalogue: Option<CatalogueHandle>, tap: Option<tap::TapSource>, extras: Extras) -> anyhow::Result<Served> {
    let store = match extras.store.as_deref().map(store::Store::open) {
        Some(Ok(s)) => Some(Arc::new(std::sync::Mutex::new(s))),
        Some(Err(e)) => {
            tracing::warn!("the listening log is unavailable: {e}");
            None
        }
        None => None,
    };
    let demo_store = match extras.store.as_deref().filter(|_| store.is_some()).map(store::Store::open_demo) {
        Some(Ok(s)) => Some(Arc::new(std::sync::Mutex::new(s))),
        Some(Err(e)) => {
            tracing::warn!("the demo listening log is unavailable: {e}");
            None
        }
        None => None,
    };
    let (events, _) = broadcast::channel(256);
    let (commands, command_rx) = mpsc::channel(64);
    let (cat_tx, cat_rx) = match catalogue {
        Some((tx, rx)) => (Some(tx), Some(rx)),
        None => (None, None),
    };
    // without the Catalogue nothing would replace them
    let last_seen = extras.last_seen.filter(|_| cat_rx.is_some()).map(last_seen::LastSeen::at);
    // shown once the Catalogue names the account (`claim_last_seen`)
    if let Some(l) = &last_seen {
        l.read();
    }
    let hub = Arc::new(Hub {
        started_unix_ms: proto::now_ms(),
        engine_kind: engine.kind(),
        now: Default::default(),
        engine_status: Mutex::new(None),
        follow_login: Default::default(),
        login_never_found: Default::default(),
        catalogue_status: Mutex::new(None),
        home: Mutex::new(None),
        library: Mutex::new(None),
        stream: Mutex::new(None),
        delivery: Mutex::new(None),
        devices: Mutex::new(None),
        jam: Mutex::new(None),
        events,
        commands,
        catalogue: cat_tx,
        spectrum: broadcast::channel(8).0,
        spectrum_listeners: Default::default(),
        spectrum_wake: Default::default(),
        scope: broadcast::channel(8).0,
        scope_listeners: Default::default(),
        shutdown: Default::default(),
        store,
        demo_store,
        demo_clients: Default::default(),
        demo_shown: Default::default(),
        stopped_tasks: Default::default(),
        last_seen,
    });
    // the Daemon stops when this returns, or when it is dropped (a signal, in `main`)
    let _flush = FlushLastSeen(hub.clone());
    if hub.store.is_some() {
        let h = hub.clone();
        supervise(hub.clone(), "the listening log", move || log_plays(h.clone()));
        // nothing to back up without the Catalogue
        if hub.catalogue.is_some() {
            let h = hub.clone();
            supervise(hub.clone(), "library backups", move || backup::run(h.clone()));
        }
    }
    if let Some(source) = tap {
        let h = hub.clone();
        supervise(hub.clone(), "the audio tap", move || tap::run(h.clone(), tap_again(&source)));
    }
    if let Some(notify) = extras.notify.clone() {
        supervise(hub.clone(), "the config.toml follower", move || follow_config(notify.clone()));
    }
    tokio::spawn(run_engine(engine, hub.clone(), command_rx));
    if let Some(rx) = cat_rx {
        tokio::spawn(run_catalogue(rx, hub.clone()));
    }
    os_media::start(&hub, extras.os_media);
    loop {
        let stream = tokio::select! {
            r = listener.accept() => r?.0,
            _ = hub.shutdown.notified() => {
                tracing::info!("a newer Client asked this Daemon to make way");
                return Ok(Served::Replaced);
            }
        };
        if !same_user(&stream) {
            tracing::warn!("refused a connection from another user");
            continue;
        }
        let hub = hub.clone();
        tokio::spawn(async move {
            if let Err(e) = client_session(stream, hub).await {
                tracing::debug!("client session ended: {e}");
            }
        });
    }
}

/// Run a background task, and keep it running: when it ends or panics, say so (log, Clients, the health view) and
/// start it again after a growing pause (A1). `start` builds a fresh future each time: a restarted task keeps none of
/// the old one's state.
pub(crate) fn supervise<F, Fut>(hub: Arc<Hub>, name: &'static str, mut start: F) -> tokio::task::JoinHandle<()>
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: std::future::Future<Output = ()> + Send,
{
    tokio::spawn(async move {
        let mut backoff = TASK_BACKOFF_MIN;
        loop {
            let began = std::time::Instant::now();
            // the health row goes once the task has run for a while (a task that keeps dying keeps its row)
            let back = back_soon(hub.clone(), name);
            let done = std::panic::AssertUnwindSafe(start()).catch_unwind().await;
            back.abort();
            if began.elapsed() >= TASK_HEALTHY {
                backoff = TASK_BACKOFF_MIN;
            }
            hub.task_stopped(name, if done.is_err() { "it panicked" } else { "its task ended" }).await;
            tokio::time::sleep(next_backoff(&mut backoff)).await;
        }
    })
}

/// Drop a task's health row once it has been running for `TASK_HEALTHY`.
fn back_soon(hub: Arc<Hub>, name: &'static str) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(TASK_HEALTHY).await;
        hub.task_running(name).await;
    })
}

/// The tap's source for a restarted task: the Engine's `Feed` must stay the same one, or the tap hears nothing.
fn tap_again(source: &tap::TapSource) -> tap::TapSource {
    match source {
        tap::TapSource::PipeWire(of) => tap::TapSource::PipeWire(*of),
        tap::TapSource::Feed(feed) => tap::TapSource::Feed(feed.clone()),
        #[cfg(target_os = "macos")]
        tap::TapSource::Process(of, feed) => tap::TapSource::Process(*of, feed.clone()),
        tap::TapSource::Synthetic => tap::TapSource::Synthetic,
    }
}

/// Follow `config.toml` (`notifications.track_change`) as it's saved, so a Settings change applies without a restart.
async fn follow_config(notify: Arc<std::sync::atomic::AtomicBool>) {
    let path = singularity_config::config_path();
    let mut watched = singularity_config::Watched::new(path.clone());
    let mut first = true;
    loop {
        if first || watched.changed() {
            // (a missing file is waited for a moment: off the async workers)
            let at = path.clone();
            let r = match tokio::task::spawn_blocking(move || singularity_config::load_config(&at)).await {
                Ok(r) => r,
                // a panic stays a panic, for the supervisor
                Err(e) => std::panic::resume_unwind(e.into_panic()),
            };
            // the start's problems the Daemon logged with its Engine assembly; a save's are new
            for p in r.problems.iter().filter(|_| !first) {
                tracing::warn!("{p}");
            }
            first = false;
            notify.store(r.value.notifications.track_change, std::sync::atomic::Ordering::Relaxed);
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

/// Engine events update the shared state and fan out to Clients; Client commands go to the Engine.
async fn run_engine(engine: Box<dyn Engine>, hub: Arc<Hub>, mut commands: mpsc::Receiver<Command>) {
    // A fresh Engine for after this one's task ends. A stand-in that can't make one (a test) is only reported.
    let mut spare = engine.respawn();
    let mut up = Some(engine.spawn());
    let mut backoff = TASK_BACKOFF_MIN;
    let mut restart_at: Option<tokio::time::Instant> = None;
    loop {
        let Some((engine_tx, mut events)) = up.take() else {
            // down: commands fail loudly, and the next Engine starts when the pause is over (A1). A logout isn't one
            // the user sent the player: a librespot started again waits for the Catalogue's login anyway (#147)
            let undelivered = |cmd: &Command| {
                if *cmd != Command::Logout {
                    hub.report("the player has stopped; that command wasn't delivered");
                }
            };
            let Some(at) = restart_at else {
                while let Some(cmd) = commands.recv().await {
                    undelivered(&cmd);
                }
                return;
            };
            tokio::select! {
                _ = tokio::time::sleep_until(at) => match spare.take() {
                    Some(next) => {
                        // another spare: an Engine that dies twice is started again as well
                        spare = next.respawn();
                        up = Some(next.spawn());
                        restart_at = None;
                        back_soon(hub.clone(), "the player");
                    }
                    None => {
                        hub.report("the player has stopped, and this Daemon can't start it again");
                        restart_at = None;
                    }
                },
                cmd = commands.recv() => match cmd {
                    Some(cmd) => undelivered(&cmd),
                    None => return,
                }
            }
            continue;
        };
        let began = tokio::time::Instant::now();
        let died = tokio::select! {
            ev = events.recv() => match ev {
                Some(ev) => {
                    // the Engine's own word on how it is (the Catalogue's Connect view comes through `run_catalogue`)
                    // (librespot found no login, but the Catalogue logged in before the Hub heard it, #185)
                    if let EngineEvent::Status(s) = &ev
                        && hub.engine_said(s)
                    {
                        // (not awaited here: this task is the one that passes commands on to the Engine)
                        let hub = hub.clone();
                        tokio::spawn(async move { to_player(&hub, Command::RestartEngine).await });
                    }
                    on_engine_event(&hub, ev, &engine_tx).await;
                    false
                }
                None => true,
            },
            cmd = commands.recv() => match cmd {
                Some(cmd) => {
                    // a failed send means the Engine's task is gone; the event channel closes too, so the next
                    // round reports it
                    let _ = engine_tx.send(hub.for_the_engine(cmd)).await;
                    false
                }
                None => return,
            },
        };
        if died {
            // the Engine's task ended (a panic, or one of its own error paths): say so, then start it again
            if began.elapsed() >= TASK_HEALTHY {
                backoff = TASK_BACKOFF_MIN;
            }
            // (it no longer waits for a login: the one started again says "no login" afresh, and is started then if the
            // Catalogue is logged in, #185; a `Ready` while it's down mustn't restart a player that isn't there)
            hub.follow_login().waiting = false;
            let message = "the player stopped; the Daemon is starting it again".to_string();
            *hub.engine_status.lock().await = Some(proto::EngineStatus::Failed { message: message.clone() });
            let _ = hub.events.send(Event::Engine(proto::EngineStatus::Failed { message }));
            hub.task_stopped("the player", "its task ended").await;
            restart_at = Some(tokio::time::Instant::now() + next_backoff(&mut backoff));
            // the engine's channels went with it
        } else {
            up = Some((engine_tx, events));
        }
    }
}

/// What the Engine reports (Soloist itself, or the Catalogue for the Spotify app, D51), into the shared state.
async fn on_engine_event(hub: &Arc<Hub>, ev: EngineEvent, engine_tx: &mpsc::Sender<Command>) {
    match ev {
        // (while another device plays, Clients follow that one)
        EngineEvent::Playback(state) => hub.feed(|now| now.engine(state)).await,
        EngineEvent::Status(status) => {
            // (the app's status comes with every Connect update: Clients hear only changes)
            let mut current = hub.engine_status.lock().await;
            if current.as_ref() != Some(&status) {
                *current = Some(status.clone());
                let _ = hub.events.send(Event::Engine(status));
            }
        }
        EngineEvent::Stream(info) => {
            let mut current = hub.stream.lock().await;
            if current.as_ref() != Some(&info) {
                *current = Some(info.clone());
                let _ = hub.events.send(Event::Stream(info));
            }
        }
        EngineEvent::Delivery(d) => {
            *hub.delivery.lock().await = Some(d.clone());
            let _ = hub.events.send(Event::Delivery(d));
        }
        EngineEvent::Error(message) => hub.report(message),
        EngineEvent::Notice(message) => {
            let _ = hub.events.send(Event::Notice { message });
        }
        // a task inside the Engine stopped (or came back): the health view follows it (A1)
        EngineEvent::TaskStopped(name, why) => hub.task_stopped(name, &why).await,
        EngineEvent::TaskStarted(name) => hub.task_running(name).await,
        // the Engine restarted for an update: the context goes back on through Connect (position, paused),
        // else the track alone through the Engine
        EngineEvent::Resume(r) => match &hub.catalogue {
            Some(c) => {
                if c.send(CatCmd::Resume(r)).await.is_err() {
                    hub.report("the Catalogue has stopped; playback wasn't picked up again");
                }
            }
            None => {
                engine_cmd(hub, engine_tx, Command::Play { uri: Some(r.track_uri) }).await;
                engine_cmd(hub, engine_tx, Command::Seek { position_ms: r.position_ms }).await;
                if r.paused {
                    engine_cmd(hub, engine_tx, Command::Pause).await;
                }
            }
        },
    }
}

/// A command straight to the Engine's channel; a dead Engine is reported, not swallowed (A1).
async fn engine_cmd(hub: &Hub, engine_tx: &mpsc::Sender<Command>, cmd: Command) {
    if engine_tx.send(cmd).await.is_err() {
        hub.report("the player has stopped; that command wasn't delivered");
    }
}

/// The listening log: plays as the Clients see them (this computer's Engine, or the Connect device being followed).
async fn log_plays(hub: Arc<Hub>) {
    let Some(store) = hub.store.clone() else { return };
    let mut events = hub.events.subscribe();
    let mut rec = store::Recorder::default();
    loop {
        let state = match events.recv().await {
            Ok(Event::Playback(s)) => s,
            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let device = device_name(&hub).await;
        let now = proto::now_ms();
        if let Some(play) = rec.observe(&state, &device, now) {
            let summary = {
                let mut s = store.lock().expect("store lock");
                if let Err(e) = s.record(&play) {
                    tracing::warn!("couldn't log a play: {e}");
                }
                s.summary(now)
            };
            // while a demo Client is connected, its own log gets the play too (D90; the real one keeps it as well), if
            // that Client showed the track: a hidden one (the song left from before, one queued elsewhere) stays out
            // of demo stats (#128)
            if demo_logs(&hub, &play)
                && let Some(d) = &hub.demo_store
                && let Err(e) = d.lock().expect("demo store lock").record(&play)
            {
                tracing::warn!("couldn't log a play in the demo log: {e}");
            }
            if let Ok(summary) = summary {
                let _ = hub.events.send(Event::Listening(summary));
            }
        }
    }
}

/// Does this play go into the demo Listening log: a demo Client is connected and showed its track (#128)?
fn demo_logs(hub: &Hub, play: &store::Play) -> bool {
    hub.demo_clients.load(std::sync::atomic::Ordering::SeqCst) > 0 && hub.demo_shown.lock().expect("demo shown lock").contains(&play.item.uri)
}

/// Where playback is happening, for the listening log.
async fn device_name(hub: &Hub) -> String {
    let elsewhere = hub.now().elsewhere();
    if elsewhere
        && let Some(d) = hub.devices.lock().await.iter().flatten().find(|d| d.active && !d.is_engine)
    {
        return d.name.clone();
    }
    match hub.engine_status.lock().await.clone() {
        Some(proto::EngineStatus::Ready { device_name, .. }) => device_name,
        _ => "this computer".into(),
    }
}

/// The demo Listening log summed up, for a demo Client (D90), in place of the real one's summary.
fn demo_summary(hub: &Hub) -> Option<Event> {
    let s = hub.demo_store.as_ref()?.lock().expect("demo store lock");
    s.summary(proto::now_ms()).ok().map(Event::Listening)
}

/// Answer a LocalStore command (`GetListening`, `GetStats`, `ExportLocalData`, `DeleteLocalData`). A demo Client's
/// questions and its "delete" go to the demo Listening log (D90).
async fn local_data(hub: &Hub, cmd: Command, out: &mpsc::Sender<DaemonMsg>, demo: bool) {
    let store = if demo { hub.demo_store.clone() } else { hub.store.clone() };
    let Some(store) = store else {
        // questions go unanswered (Widgets keep waiting quietly); asking to export or delete is told
        if matches!(cmd, Command::ExportLocalData | Command::DeleteLocalData) {
            let _ = out.send(DaemonMsg::Event(Event::Error { message: "the listening log is off in this Daemon".into() })).await;
        }
        return;
    };
    let deleting = !demo && matches!(cmd, Command::DeleteLocalData);
    let now = proto::now_ms();
    let (reply, everyone) = {
        let mut s = store.lock().expect("store lock");
        match cmd {
            Command::GetListening => (s.summary(now).map(Event::Listening), None),
            Command::GetStats { period } => {
                // plays logged before links were kept get them from the Catalogue, a few at a time (see Described)
                if !demo && let Some(c) = &hub.catalogue
                    && let Ok(uris) = s.unlinked_tracks(20)
                    && !uris.is_empty()
                {
                    let _ = c.try_send(CatCmd::Describe(uris));
                }
                (s.stats(period, now).map(Event::Stats), None)
            }
            Command::ExportLocalData => (store::downloads_dir().and_then(|d| s.export(&d, now)).map(|p| Event::Notice { message: format!("Listening data exported to {}", p.display()) }), None),
            // (the real log's summary goes to everyone: demo Clients swap it for theirs)
            _ if demo => match s.delete_all() {
                Ok(()) => (Ok(Event::Notice { message: "Deleted the demo listening log".into() }), hub.store.as_ref().and_then(|r| r.lock().expect("store lock").summary(now).ok()).map(Event::Listening)),
                Err(e) => (Err(e), None),
            },
            _ => match s.delete_all() {
                Ok(()) => (Ok(Event::Notice { message: "Deleted the listening log and every library backup".into() }), s.summary(now).ok().map(Event::Listening)),
                Err(e) => (Err(e), None),
            },
        }
    };
    // the real "delete" also takes the fast-start copy of Home and the library and the demo Listening log, files and
    // all (#167), after the real log (a failure here can't leave that one); every part is tried, each failure told
    let reply = if deleting {
        match (reply, delete_the_rest(hub, &store)) {
            (Ok(_), Err(e)) => Err(e),
            (Err(a), Err(b)) => Err(anyhow::anyhow!("{a}; {b}")),
            (r, Ok(())) => r,
        }
    } else {
        reply
    };
    let ev = reply.unwrap_or_else(|e| Event::Error { message: format!("Local data: {e}") });
    let _ = out.send(DaemonMsg::Event(ev)).await;
    if let Some(ev) = everyone {
        let _ = hub.events.send(ev);
    }
}

/// What "Delete listening data" takes besides the real log (#167): the fast-start copy (not written again in this
/// run until a logout and a login, or another account) and the demo Listening log, by its path beside `store` when
/// this Daemon couldn't open it.
fn delete_the_rest(hub: &Hub, store: &std::sync::Mutex<store::Store>) -> anyhow::Result<()> {
    if let Some(l) = &hub.last_seen {
        l.delete();
    }
    match &hub.demo_store {
        Some(d) => d.lock().expect("demo store lock").remove(),
        None => store.lock().expect("store lock").remove_demo_files(),
    }
    .map_err(|e| anyhow::anyhow!("the demo listening log: {e}"))
}

async fn run_catalogue(mut events: mpsc::Receiver<CatEvent>, hub: Arc<Hub>) {
    while let Some(ev) = events.recv().await {
        match ev {
            CatEvent::Described(items) => {
                // old plays of these tracks get their links; Clients showing stats then ask again
                if let Some(store) = hub.store.clone() {
                    let summary = {
                        let s = store.lock().expect("store lock");
                        s.backfill(&items).ok().filter(|n| *n > 0).and_then(|_| s.summary(proto::now_ms()).ok())
                    };
                    if let Some(summary) = summary {
                        let _ = hub.events.send(Event::Listening(summary));
                    }
                }
                // shown at once
                hub.feed(|now| now.described(items)).await;
            }
            CatEvent::Saved(entries) => {
                let _ = hub.events.send(Event::Saved { entries });
            }
            CatEvent::Created { uri, name } => {
                let _ = hub.events.send(Event::PlaylistCreated { uri, name });
            }
            CatEvent::Added { playlist, name, uris, outcome } => {
                let _ = hub.events.send(Event::AddedToPlaylist { playlist, name, uris, outcome });
            }
            CatEvent::CoverSet { playlist, ok } => {
                let _ = hub.events.send(Event::PlaylistCoverSet { playlist, ok });
            }
            CatEvent::Moved { playlist, uids, ok } => {
                let _ = hub.events.send(Event::MovedInPlaylist { playlist, uids, ok });
            }
            CatEvent::Removed { playlist, uids, ok } => {
                let _ = hub.events.send(Event::RemovedFromPlaylist { playlist, uids, ok });
            }
            CatEvent::Edited { uri, name, description, ok } => {
                let _ = hub.events.send(Event::PlaylistEdited { uri, name, description, ok });
            }
            CatEvent::Devices(d) => {
                *hub.devices.lock().await = Some(d.clone());
                let _ = hub.events.send(Event::Devices { devices: d });
            }
            CatEvent::Jam(jam) => {
                let mut known = hub.jam.lock().await;
                if known.as_ref() != Some(&jam) {
                    *known = Some(jam.clone());
                    let _ = hub.events.send(Event::Jam { jam });
                }
            }
            CatEvent::Remote(r) => hub.feed(|now| now.remote(r)).await,
            ev @ (CatEvent::Status(_) | CatEvent::NoSavedLogin) => {
                // a saved login the keyring never gave (#175) shows as logged out, but forgets nothing on disk
                let (s, forget) = match ev {
                    CatEvent::Status(s) => (s, true),
                    _ => (proto::CatalogueStatus::LoggedOut, false),
                };
                // (until the Catalogue says anything else, a Client connecting has it look again, #182)
                hub.login_never_found.store(!forget, std::sync::atomic::Ordering::SeqCst);
                // librespot plays as the Catalogue's login: waiting for one, or failed to start itself without one (no
                // network at boot; not Connect's "isn't on Spotify Connect"), it starts as soon as there is one, ahead
                // of a play that waited for that login (#175); logged out without a Client's logout, it stops (Q278)
                if let Some(cmd) = hub.catalogue_said(&s) {
                    to_player(&hub, cmd).await;
                }
                // logged out, or the session gone, no other device is ours to follow or control any more (C5)
                if matches!(s, proto::CatalogueStatus::LoggedOut | proto::CatalogueStatus::Unavailable { .. }) {
                    hub.feed(|now| now.gone()).await;
                }
                // Home and the library were the account's that left (#81), on disk or not: a Client that connects
                // now isn't shown them, and they aren't written back
                if matches!(s, proto::CatalogueStatus::LoggedOut) {
                    *hub.home.lock().await = None;
                    *hub.library.lock().await = None;
                    if let (true, Some(l)) = (forget, &hub.last_seen) {
                        l.forget();
                    }
                }
                if let proto::CatalogueStatus::Ready { username, .. } = &s {
                    claim_last_seen(&hub, username).await;
                }
                // the listening summary speaks of the logged-in account's backups only, and of none while logged out
                let account = match &s {
                    proto::CatalogueStatus::Ready { username, .. } => Some(Some(username.clone())),
                    proto::CatalogueStatus::LoggedOut | proto::CatalogueStatus::LoginPending { .. } => Some(None),
                    _ => None,
                };
                if let (Some(account), Some(store)) = (account, &hub.store) {
                    let summary = {
                        let mut st = store.lock().expect("store lock");
                        st.set_account(account).then(|| st.summary(proto::now_ms()).ok()).flatten()
                    };
                    if let Some(summary) = summary {
                        let _ = hub.events.send(Event::Listening(summary));
                    }
                }
                *hub.catalogue_status.lock().await = Some(s.clone());
                let _ = hub.events.send(Event::Catalogue(s));
            }
            CatEvent::Home(h) => {
                *hub.home.lock().await = Some(h.clone());
                let _ = hub.events.send(Event::Home(h));
                keep_last_seen(&hub).await;
            }
            CatEvent::Library(l) => {
                *hub.library.lock().await = Some(l.clone());
                let _ = hub.events.send(Event::Library(l));
                keep_last_seen(&hub).await;
            }
            CatEvent::Account(name) => claim_last_seen(&hub, &name).await,
            CatEvent::Search(r) => {
                let _ = hub.events.send(Event::Search(r));
            }
            CatEvent::Artist(p) => {
                let _ = hub.events.send(Event::Artist(p));
            }
            CatEvent::PageFailed(uri) => {
                let _ = hub.events.send(Event::PageFailed { uri });
            }
            CatEvent::Peeked { uri, tracks, artist } => {
                let _ = hub.events.send(Event::Peeked { uri, tracks, artist });
            }
            CatEvent::Lyrics(l) => {
                let _ = hub.events.send(Event::Lyrics(l));
            }
            CatEvent::Tracks(t) => {
                let _ = hub.events.send(Event::Tracks(t));
            }
            CatEvent::EpisodeShow { episode, show } => {
                let _ = hub.events.send(Event::EpisodeShow { episode, show });
            }
            CatEvent::Engine(e) => on_engine_event(&hub, e, &hub.commands).await,
            CatEvent::ToEngine(cmd) => to_player(&hub, cmd).await,
            CatEvent::Error(message) => hub.report(message),
            // tasks inside the Catalogue report their own deaths; the health view names them (A1)
            CatEvent::TaskStopped(name, why) => {
                // with the Catalogue gone, so is what Connect told us (C5); it says again once it's back
                if name == catalogue::TASK {
                    hub.catalogue_restarted();
                    hub.feed(|now| now.gone()).await;
                }
                hub.task_stopped(name, &why).await
            }
            CatEvent::TaskStarted(name) => hub.task_running(name).await,
            // these couldn't be looked up: clear the marks so a later playback state asks again (A8; the Catalogue
            // keeps them from being asked about too often)
            CatEvent::DescribeFailed(uris) => hub.feed(|now| now.describe_failed(uris)).await,
            // a change the Clients showed early didn't happen: the last real state puts it back
            CatEvent::Resync => hub.feed(|now| now.resync()).await,
        }
    }
}

/// Keep the Hub's Home and library for the next start, as the named account's (#81). A logout empties both, so what
/// the Hub holds is always the current account's.
async fn keep_last_seen(hub: &Hub) {
    let Some(l) = &hub.last_seen else { return };
    l.write(hub.home.lock().await.clone(), hub.library.lock().await.clone());
}

/// The Catalogue named its account (#81): the last copy on disk is shown when it is that account's (and nothing fresher
/// is in yet); another account's Home and library, on disk or held, go.
async fn claim_last_seen(hub: &Hub, account: &str) {
    let Some(l) = &hub.last_seen else { return };
    let claimed = l.claim(account);
    if claimed.switched {
        *hub.home.lock().await = None;
        *hub.library.lock().await = None;
    }
    let Some(seen) = claimed.seen else { return };
    if let Some(h) = seen.home {
        let mut home = hub.home.lock().await;
        if home.is_none() {
            *home = Some(h.clone());
            let _ = hub.events.send(Event::Home(h));
        }
    }
    if let Some(lib) = seen.library {
        let mut library = hub.library.lock().await;
        if library.is_none() {
            *library = Some(lib.clone());
            let _ = hub.events.send(Event::Library(lib));
        }
    }
}

/// Is this playback event older than the snapshot just sent? Such an event is already in the snapshot, so
/// forwarding it would put a freshly connected Client back in time (B6/C12). A state without an anchor is always
/// forwarded: it carries no time to compare.
fn superseded(state: &PlaybackState, snapshot_at: u64) -> bool {
    state.timestamp_ms > 0 && state.timestamp_ms < snapshot_at
}

/// The Catalogue command a Client command asks for, if the Catalogue is the one who answers it (Q3: this used to be
/// two hand-kept lists, with everything unmatched silently answering by fetching Home). `Err`: the command itself is
/// unusable (a cover that isn't base64 JPEG); `None`: a player command.
fn catalogue_cmd(cmd: &Command) -> Option<Result<CatCmd, &'static str>> {
    let c = match cmd {
        Command::Login => CatCmd::Login,
        Command::Logout => CatCmd::Logout,
        Command::GetHome => CatCmd::Home,
        Command::GetLibrary => CatCmd::Library,
        Command::GetTracks { uri } => CatCmd::Tracks(uri.clone()),
        Command::MoreTracks { uri, offset } => CatCmd::MoreTracks { uri: uri.clone(), offset: *offset },
        Command::FindShow { uri } => CatCmd::FindShow(uri.clone()),
        Command::PlayFrom { context_uri, index, track_uri } => CatCmd::PlayFrom { context_uri: context_uri.clone(), index: *index, track_uri: track_uri.clone() },
        Command::PlayNext { uri } => CatCmd::Queue(connect::QueueEdit::PlayNext(uri.clone())),
        Command::RemoveFromQueue { uri, uid } => CatCmd::Queue(connect::QueueEdit::Remove { uri: uri.clone(), uid: uid.clone() }),
        Command::ClearQueue => CatCmd::Queue(connect::QueueEdit::Clear),
        Command::MoveInQueue { uri, uid, to, into_queue } => CatCmd::Queue(connect::QueueEdit::Move { uri: uri.clone(), uid: uid.clone(), to: *to, into_queue: *into_queue }),
        Command::GetArtist { uri } => CatCmd::Artist(uri.clone()),
        Command::Peek { uri } => CatCmd::Peek(uri.clone()),
        Command::Search { query } => CatCmd::Search(query.clone()),
        Command::GetDevices => CatCmd::Devices,
        Command::Transfer { device_id } => CatCmd::Transfer(device_id.clone()),
        Command::SetDeviceVolume { device_id, percent } => CatCmd::DeviceVolume { device: device_id.clone(), percent: (*percent).min(100) },
        Command::StartJam => CatCmd::StartJam,
        Command::EndJam => CatCmd::EndJam,
        Command::SetSaved { uri, saved } => CatCmd::SetSaved { uri: uri.clone(), saved: *saved },
        Command::CheckSaved { uris } => CatCmd::CheckSaved(uris.clone()),
        Command::CreatePlaylist { name, uris } => CatCmd::CreatePlaylist { name: name.clone(), uris: uris.clone() },
        Command::AddToPlaylist { playlist, name, uris, anyway } => CatCmd::AddToPlaylist { playlist: playlist.clone(), name: name.clone(), uris: uris.clone(), anyway: *anyway },
        Command::RemoveFromPlaylist { playlist, uids } => CatCmd::RemoveFromPlaylist { playlist: playlist.clone(), uids: uids.clone() },
        Command::MoveInPlaylist { playlist, uids, before, after } => CatCmd::MoveInPlaylist { playlist: playlist.clone(), uids: uids.clone(), before: before.clone(), after: after.clone() },
        Command::SetPlaylistCover { playlist, jpeg } => {
            let jpeg = match jpeg.as_ref().map(|j| crate::playlists::base64_decode(j)) {
                Some(None) => return Some(Err("That cover wasn't readable")),
                jpeg => jpeg.flatten(),
            };
            CatCmd::SetCover { playlist: playlist.clone(), jpeg }
        }
        Command::DeletePlaylist { uri } => CatCmd::DeletePlaylist(uri.clone()),
        Command::EditPlaylist { uri, name, description } => CatCmd::EditPlaylist { uri: uri.clone(), name: name.clone(), description: description.clone() },
        _ => return None,
    };
    Some(Ok(c))
}

/// Turn a Client's subscription to one kind of the tap's frames `on` or off: `task` forwards them to it, and
/// `listeners` tells the tap whether anyone wants them (`wake` starts an idle one).
fn subscribe<T: Clone + Send + 'static>(
    on: bool,
    task: &mut Option<tokio::task::JoinHandle<()>>,
    frames: &broadcast::Sender<T>,
    listeners: &std::sync::atomic::AtomicUsize,
    wake: &tokio::sync::Notify,
    out: &mpsc::Sender<DaemonMsg>,
    event: fn(T) -> Event,
) {
    use std::sync::atomic::Ordering;
    if on && task.is_none() {
        let mut frames = frames.subscribe();
        let tx = out.clone();
        *task = Some(tokio::spawn(async move {
            loop {
                match frames.recv().await {
                    // frames are disposable: a slow Client skips some rather than queueing them
                    Ok(f) => {
                        if let Err(mpsc::error::TrySendError::Closed(_)) = tx.try_send(DaemonMsg::Event(event(f))) {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                }
            }
        }));
        listeners.fetch_add(1, Ordering::SeqCst);
        wake.notify_waiters();
    } else if !on && let Some(t) = task.take() {
        t.abort();
        listeners.fetch_sub(1, Ordering::SeqCst);
    }
}

async fn client_session(stream: UnixStream, hub: Arc<Hub>) -> std::io::Result<()> {
    let (mut rd, mut wr) = stream.into_split();
    let hello: Option<ClientMsg> = proto::read_msg(&mut rd).await?;
    // a demo Client (D90): its stats come from the demo Listening log, which logs plays while it's connected
    let demo = matches!(hello, Some(ClientMsg::Hello { demo: true, .. }));
    match hello {
        Some(ClientMsg::Hello { protocol, client, demo: d }) if protocol == PROTOCOL_VERSION => {
            tracing::info!("client connected: {client}{}", if d { " (demo mode)" } else { "" });
            let account = if d { demo_account(&hub).await } else { String::new() };
            let welcome = DaemonMsg::Welcome { protocol: PROTOCOL_VERSION, daemon_version: VERSION.into(), started_unix_ms: hub.started_unix_ms, engine: hub.engine_kind, demo: d, account, service: run_by_service() };
            proto::write_msg(&mut wr, &welcome).await?;
        }
        Some(ClientMsg::Hello { protocol, .. }) => {
            let message = format!("this singularityd speaks protocol {PROTOCOL_VERSION}, the Client speaks {protocol}. Restart the Daemon ({RESTART}) after updating.");
            proto::write_msg(&mut wr, &DaemonMsg::Incompatible { protocol: PROTOCOL_VERSION, message }).await?;
            return Ok(());
        }
        _ => return Ok(()),
    }
    let _demo_client = demo.then(|| DemoClient::new(hub.clone()));
    // while one is here, a session Spotify ended is replaced in the background (Q171)
    let _here = catalogue::ClientHere::new();
    // and a start-up login is tried at once (#168, #175), if Spotify isn't ready; nothing waits for it
    let _ = login_wanted(&hub).await;
    // or, once those tries ended without the saved login, the keyring is looked at once more (#182, Q215)
    if hub.login_never_found.load(std::sync::atomic::Ordering::SeqCst)
        && let Some(c) = &hub.catalogue
    {
        let _ = c.send(CatCmd::LookForLogin).await;
    }
    // everything to this Client goes through one writer; a Client that takes nothing for WRITE_DEADLINE has stopped
    // reading, and its session ends (#71: it used to stay, blocked, for as long as it was connected)
    let (out_tx, mut out_rx) = mpsc::channel::<DaemonMsg>(64);
    let mut writer = tokio::spawn(async move {
        while let Some(m) = out_rx.recv().await {
            match tokio::time::timeout(WRITE_DEADLINE, proto::write_msg(&mut wr, &m)).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => break,
                Err(_) => {
                    tracing::warn!("a Client stopped reading; closing its session");
                    break;
                }
            }
        }
    });
    // Subscribe before the snapshot is built (B6/C12): a change made while it's read is then queued here rather than
    // in neither the snapshot nor the subscription. Everything queued before the snapshot is old news, except a
    // playback state that's newer than the snapshot's anchor, which is forwarded below.
    let mut events = hub.events.subscribe();
    let mut snapshot = vec![];
    if let Some(st) = hub.engine_status.lock().await.clone() {
        snapshot.push(Event::Engine(st));
    }
    let playback = hub.playback();
    let mut newest = playback.timestamp_ms;
    snapshot.push(Event::Playback(playback));
    snapshot.extend(hub.catalogue_status.lock().await.clone().map(Event::Catalogue));
    snapshot.extend(hub.home.lock().await.clone().map(Event::Home));
    snapshot.extend(hub.library.lock().await.clone().map(Event::Library));
    snapshot.extend(hub.devices.lock().await.clone().map(|devices| Event::Devices { devices }));
    snapshot.extend(hub.jam.lock().await.clone().map(|jam| Event::Jam { jam }));
    snapshot.extend(hub.stream.lock().await.clone().map(Event::Stream));
    snapshot.extend(hub.delivery.lock().await.clone().map(Event::Delivery));
    // what was queued while the snapshot was read: only these can be older than it. Everything after is news in the
    // order it happened, whatever its anchor says (a remote device's states are stamped when they arrive, the
    // computer's own player keeps its last anchor, so going back to it must not be taken for going back in time)
    let mut early = events.len();
    for ev in snapshot {
        let _ = out_tx.send(DaemonMsg::Event(ev)).await;
    }

    let fwd_tx = out_tx.clone();
    let fwd_hub = hub.clone();
    let forwarder = tokio::spawn(async move {
        loop {
            let ev = match events.recv().await {
                Ok(ev) => ev,
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    early = early.min(events.len());
                    continue;
                }
                Err(_) => break,
            };
            let queued_early = early > 0;
            early = early.saturating_sub(1);
            if let Event::Playback(p) = &ev
                && queued_early
            {
                // older than what the snapshot already showed: it would put the Client back in time (B6)
                if superseded(p, newest) {
                    continue;
                }
                newest = newest.max(p.timestamp_ms);
            }
            // a demo Client never sees the real log's summary: its own instead (D90)
            let ev = match ev {
                Event::Listening(_) if demo => match demo_summary(&fwd_hub) {
                    Some(ev) => ev,
                    None => continue,
                },
                ev => ev,
            };
            if fwd_tx.send(DaemonMsg::Event(ev)).await.is_err() {
                break;
            }
        }
    });
    // this Client's subscriptions to the tap's frames (spectrum, samples): a forwarder task while one is on
    let mut spectrum: Option<tokio::task::JoinHandle<()>> = None;
    let mut scope: Option<tokio::task::JoinHandle<()>> = None;
    let reading = async {
        while let Some(msg) = proto::read_msg::<_, ClientMsg>(&mut rd).await? {
            // asked to play: a start-up login is tried at once (#168, #175), and the play waits for it if it needs it
            if let ClientMsg::Command(cmd @ (Command::Play { .. } | Command::TogglePlay | Command::PlayFrom { .. })) = &msg {
                play_wants_login(&hub, cmd).await;
            }
            // librespot plays as the Catalogue's login: a logout stops it too, until the next login (#147)
            if matches!(msg, ClientMsg::Command(Command::Logout)) && hub.engine_kind == proto::EngineKind::Librespot {
                hub.logging_out();
                to_player(&hub, Command::Logout).await;
            }
            match msg {
                ClientMsg::Command(Command::Spectrum { on }) => subscribe(on, &mut spectrum, &hub.spectrum, &hub.spectrum_listeners, &hub.spectrum_wake, &out_tx, Event::Spectrum),
                ClientMsg::Command(Command::Scope { on }) => subscribe(on, &mut scope, &hub.scope, &hub.scope_listeners, &hub.spectrum_wake, &out_tx, Event::Scope),
                ClientMsg::Ping { id } => {
                    let _ = out_tx.send(DaemonMsg::Pong { id }).await;
                }
                // (SINGULARITY_IGNORE_SHUTDOWN: tests play a Daemon too old to know `Shutdown`)
                ClientMsg::Command(Command::Shutdown) if std::env::var_os("SINGULARITY_IGNORE_SHUTDOWN").is_none() => hub.shutdown.notify_one(),
                ClientMsg::Command(Command::Shutdown) => {}
                ClientMsg::Command(Command::GetLyrics { uri, words }) => match &hub.catalogue {
                    Some(c) => {
                        // what we know about the track helps the fallback search
                        let meta = hub.now().lyrics_hint(&uri);
                        if c.send(CatCmd::Lyrics { uri, meta, words }).await.is_err() {
                            let _ = out_tx.send(DaemonMsg::Event(Event::Error { message: "the Catalogue has stopped; no lyrics".into() })).await;
                        }
                    }
                    None => {
                        let _ = out_tx.send(DaemonMsg::Event(Event::Lyrics(proto::Lyrics { uri, missing: "no lyrics: the Daemon runs without the Catalogue".into(), ..Default::default() }))).await;
                    }
                },
                ClientMsg::Command(Command::GetHealth) => {
                    let expires = match hub.engine_status.lock().await.clone() {
                        Some(proto::EngineStatus::Ready { expires_in_days, .. }) => expires_in_days,
                        _ => None,
                    };
                    let kind = hub.engine_kind;
                    let mut h = tokio::task::spawn_blocking(move || health::report(kind)).await.unwrap_or_default();
                    h.engine_expires_in_days = expires;
                    // background tasks that stopped and haven't run for a while (A1)
                    h.stopped_tasks = hub.stopped_tasks.lock().await.iter().cloned().collect();
                    let _ = out_tx.send(DaemonMsg::Event(Event::Health(h))).await;
                }
                ClientMsg::Command(cmd @ (Command::GetListening | Command::GetStats { .. } | Command::ExportLocalData | Command::DeleteLocalData)) => local_data(&hub, cmd, &out_tx, demo).await,
                // (only a demo Client's word counts)
                ClientMsg::Command(Command::ShownInDemo { uri }) => {
                    if demo {
                        hub.demo_shown.lock().expect("demo shown lock").insert(uri);
                    }
                }
                ClientMsg::Command(Command::GetState) => {
                    let s = hub.playback();
                    let _ = out_tx.send(DaemonMsg::Event(Event::Playback(s))).await;
                }
                // one list of what goes to the Catalogue (Q3): a command can't silently fall through to Home
                ClientMsg::Command(cmd) => match catalogue_cmd(&cmd) {
                    None => transport(&hub, cmd).await,
                    Some(Err(message)) => {
                        let _ = out_tx.send(DaemonMsg::Event(Event::Error { message: message.into() })).await;
                    }
                    Some(Ok(c)) => match &hub.catalogue {
                        Some(tx) => {
                            if tx.send(c).await.is_err() {
                                let _ = out_tx.send(DaemonMsg::Event(Event::Error { message: "the Catalogue has stopped; that did nothing".into() })).await;
                            }
                        }
                        // without a Catalogue the Engine still plays the track itself (and appends instead of "next")
                        None if matches!(cmd, Command::PlayFrom { .. } | Command::PlayNext { .. }) => to_player(&hub, cmd).await,
                        None => {
                            let _ = out_tx.send(DaemonMsg::Event(Event::Error { message: "the Catalogue is disabled in this Daemon".into() })).await;
                        }
                    },
                },
                ClientMsg::Hello { .. } | ClientMsg::Unknown => {}
            }
        }
        Ok::<(), std::io::Error>(())
    };
    // the session ends when the Client goes, or when its writer gave up on it
    let result = tokio::select! {
        r = reading => r,
        _ = &mut writer => Ok(()),
    };
    subscribe(false, &mut spectrum, &hub.spectrum, &hub.spectrum_listeners, &hub.spectrum_wake, &out_tx, Event::Spectrum);
    subscribe(false, &mut scope, &hub.scope, &hub.scope_listeners, &hub.spectrum_wake, &out_tx, Event::Scope);
    forwarder.abort();
    writer.abort();
    result
}

/// A Client connected or asked to play while the Catalogue isn't ready (`Unavailable`), is logging in (`Connecting`) or
/// hasn't said yet: it tries a start-up login at once, during its tries (#175) or once more after they stopped (#168).
/// What comes back hears whether a session is in once that try, or the one under way, is over. Ready, logged out or
/// waiting for the user's code, nothing is sent: browsing and searches don't see it.
async fn login_wanted(hub: &Hub) -> Option<tokio::sync::oneshot::Receiver<bool>> {
    let unready = matches!(*hub.catalogue_status.lock().await, None | Some(proto::CatalogueStatus::Unavailable { .. } | proto::CatalogueStatus::Connecting));
    let c = hub.catalogue.as_ref().filter(|_| unready)?;
    let (then, done) = tokio::sync::oneshot::channel();
    c.send(CatCmd::LoginWanted { asked: std::time::Instant::now(), then: Some(then) }).await.ok()?;
    Some(done)
}

/// How long a play waits for a login under way before it goes on anyway (#175, Q202).
const PLAY_WAITS_FOR_LOGIN: Duration = Duration::from_secs(10);

/// A play while the Catalogue isn't ready sets off a login (`login_wanted`). When the play needs that login (a play
/// from a list goes over Connect; play and play/pause too with an Engine driven over Connect), it waits for it, up to
/// `PLAY_WAITS_FOR_LOGIN`, so one press plays (#175, Q202). It watches the Hub's own Catalogue status, not browsing's
/// queue: it plays as soon as the Hub has taken a `Ready` in (librespot starts on it), and goes on at once, to fail as
/// it always has, when the login is over without one (an `Unavailable` after the ask), the user is logged out or
/// asked for a code, or the Catalogue answers that no login is in (it does at once when there's none to try).
async fn play_wants_login(hub: &Hub, cmd: &Command) {
    // (before the ask, so a status can't come in between)
    let mut events = hub.events.subscribe();
    let Some(mut done) = login_wanted(hub).await else { return };
    if !(matches!(cmd, Command::PlayFrom { .. }) || hub.engine_kind.via_connect()) {
        return;
    }
    let wait = async {
        let mut answered = false;
        loop {
            if matches!(*hub.catalogue_status.lock().await, Some(proto::CatalogueStatus::Ready { .. } | proto::CatalogueStatus::LoggedOut | proto::CatalogueStatus::LoginPending { .. })) {
                return;
            }
            tokio::select! {
                said = &mut done, if !answered => {
                    answered = true;
                    if said != Ok(true) {
                        return;
                    }
                }
                ev = events.recv() => match ev {
                    Ok(Event::Catalogue(proto::CatalogueStatus::Unavailable { .. })) | Err(broadcast::error::RecvError::Closed) => return,
                    _ => {}
                },
            }
        }
    };
    if tokio::time::timeout(PLAY_WAITS_FOR_LOGIN, wait).await.is_err() {
        tracing::info!("a play waited {} s for the login and goes on without it", PLAY_WAITS_FOR_LOGIN.as_secs());
    }
}

/// The account's username for a demo Client to redact (D90): the logged-in one, else the saved login's.
async fn demo_account(hub: &Hub) -> String {
    if let Some(proto::CatalogueStatus::Ready { username, .. }) = hub.catalogue_status.lock().await.clone() {
        return username;
    }
    if hub.catalogue.is_none() {
        return String::new();
    }
    tokio::task::spawn_blocking(|| catalogue::saved_credentials(&catalogue::Dirs::from_env()).and_then(|c| c.username)).await.ok().flatten().unwrap_or_default()
}

/// The last Home and library reach the disk before the Daemon stops: the writes queued for the next start are done
/// (they're on a thread of their own, which the process's end would cut short), waiting at most [`LAST_SEEN_FLUSH`].
struct FlushLastSeen(Arc<Hub>);

/// How long a stopping Daemon waits for the last Home and library to be written: a slow or hung disk mustn't keep
/// Ctrl+C or a takeover from ending it.
const LAST_SEEN_FLUSH: Duration = Duration::from_secs(2);

impl Drop for FlushLastSeen {
    fn drop(&mut self) {
        if let Some(l) = &self.0.last_seen {
            l.flush_within(LAST_SEEN_FLUSH);
        }
    }
}

/// A demo Client's session, counted while it lasts (D90: plays go to the demo Listening log meanwhile).
struct DemoClient(Arc<Hub>);

impl DemoClient {
    fn new(hub: Arc<Hub>) -> DemoClient {
        hub.demo_clients.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        DemoClient(hub)
    }
}

impl Drop for DemoClient {
    fn drop(&mut self) {
        if self.0.demo_clients.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            self.0.demo_shown.lock().expect("demo shown lock").clear();
        }
    }
}

/// How long one request to Spotify may take. librespot's HTTP client has no timeout of its own: a request on a
/// connection that died quietly (the dealer's "Websocket peer does not respond") waits minutes for the OS, and holds
/// whatever awaits it — for the Catalogue, every search, page and Connect command queued behind it.
pub(crate) const SPOTIFY_DEADLINE: std::time::Duration = std::time::Duration::from_secs(12);

/// A call to Spotify, given up after [`SPOTIFY_DEADLINE`] (as librespot's "deadline exceeded").
pub(crate) async fn spotify<T>(call: impl std::future::Future<Output = Result<T, librespot_core::Error>>) -> Result<T, librespot_core::Error> {
    match tokio::time::timeout(SPOTIFY_DEADLINE, call).await {
        Ok(r) => r,
        Err(_) => Err(librespot_core::Error::deadline_exceeded(format!("Spotify didn't answer within {} s", SPOTIFY_DEADLINE.as_secs()))),
    }
}

/// How long a Client may take to accept one message before its session is closed.
const WRITE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// A command for the player: to the Engine, or over Connect while another device plays.
pub(crate) async fn transport(hub: &Hub, cmd: Command) {
    // (without the Catalogue no other device is followed: the command goes to the Engine as it is)
    let Some(c) = &hub.catalogue else { return to_player(hub, cmd).await };
    let route = hub.now().route(cmd);
    match route {
        playing::Route::Connect(cmd) => {
            if c.send(CatCmd::Remote(cmd)).await.is_err() {
                hub.report("the Catalogue has stopped; that command wasn't delivered");
            }
        }
        playing::Route::Engine(cmd) => to_player(hub, cmd).await,
    }
}

/// A command for the Engine; one the Engine can't take is reported, never swallowed (A1).
async fn to_player(hub: &Hub, cmd: Command) {
    if hub.commands.send(cmd).await.is_err() {
        hub.report("the player has stopped; that command wasn't delivered");
    }
}


/// Default socket location (see `singularity_proto::socket_path`).
pub fn default_socket() -> PathBuf {
    proto::socket_path()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #128: while a demo Client is connected, the demo Listening log gets only the plays of tracks it showed; a
    /// hidden one (the song left from before) goes only into the real log.
    #[tokio::test]
    async fn the_demo_log_gets_only_the_tracks_a_demo_client_showed() {
        let dir = tempfile::tempdir().unwrap();
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        hub.store = Some(Arc::new(std::sync::Mutex::new(store::Store::open(dir.path()).unwrap())));
        hub.demo_store = Some(Arc::new(std::sync::Mutex::new(store::Store::open_demo(dir.path()).unwrap())));
        let hub = Arc::new(hub);
        hub.demo_clients.store(1, std::sync::atomic::Ordering::SeqCst);
        hub.demo_shown.lock().unwrap().insert("spotify:track:shown".into());
        tokio::spawn(log_plays(hub.clone()));
        tokio::task::yield_now().await;
        let playing = |uri: &str| PlaybackState { status: proto::PlayStatus::Playing, item: Some(proto::Item { uri: uri.into(), name: "T".into(), artists: vec!["A".into()], duration_ms: 400, ..Default::default() }), speed: 1.0, ..Default::default() };
        for uri in ["spotify:track:hidden", "spotify:track:shown", "spotify:track:last"] {
            let _ = hub.events.send(Event::Playback(playing(uri)));
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        }
        let now = proto::now_ms();
        assert_eq!(hub.store.as_ref().unwrap().lock().unwrap().summary(now).unwrap().plays, 2, "the real log: both");
        assert_eq!(hub.demo_store.as_ref().unwrap().lock().unwrap().summary(now).unwrap().plays, 1, "the demo log: only the shown one");
    }

    /// #145: the Daemon knows it runs under the service manager from what systemd or launchd put in its environment.
    /// #145: only our own unit counts, never a unit the terminal (and so the Client) runs under.
    #[test]
    fn a_daemon_under_its_systemd_unit_knows_it() {
        assert!(in_systemd_unit("0::/user.slice/user-1000.slice/user@1000.service/app.slice/singularityd.service\n"));
        assert!(in_systemd_unit("1:name=systemd:/user.slice/user-1000.slice/user@1000.service/app.slice/singularityd.service\n0::/\n"), "cgroup v1");
        // started by a Client in a terminal: the terminal's scope or service, a systemd-run unit, a login session
        for other in [
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-ghostty-surface-transient-6202.scope\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-gnome\\x2dterminal\\x2dserver.service\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/run-u42.service\n",
            "0::/user.slice/user-1000.slice/session-2.scope\n",
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/not-singularityd.service\n",
            "",
        ] {
            assert!(!in_systemd_unit(other), "{other}");
        }
    }

    #[test]
    fn a_daemon_under_its_launchagent_knows_it() {
        assert!(launchd_job(Some("io.github.publicusr.singularityd")));
        // a shell in Terminal, iTerm2 or Ghostty passes on its own value (the Client drops it, but an older one won't)
        for other in [None, Some("0"), Some(""), Some("application.com.googlecode.iterm2.1234.5678"), Some("application.com.mitchellh.ghostty.1.2")] {
            assert!(!launchd_job(other), "{other:?}");
        }
    }

    /// Run by `tools/tap-relink.sh`: 3 kHz is the Engine, 200 Hz the microphone. The Engine plays 7 s, its stream is
    /// gone for 7 s, then it plays on a new one.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn the_tap_follows_the_engines_stream() {
        let hub = test_hub();
        hub.now().engine(PlaybackState { status: proto::PlayStatus::Playing, volume: 66, ..Default::default() });
        hub.spectrum_listeners.store(1, std::sync::atomic::Ordering::SeqCst);
        let mut frames = hub.spectrum.subscribe();
        tokio::spawn(tap::run(hub.clone(), tap::TapSource::PipeWire(tap::StreamOf::Soloist)));
        // per second: frames of the Engine, frames of the microphone
        let mut heard = [[0u32; 2]; 21];
        let began = std::time::Instant::now();
        while let Some(left) = std::time::Duration::from_secs(21).checked_sub(began.elapsed()) {
            match tokio::time::timeout(left, frames.recv()).await {
                Ok(Ok(f)) if f.level > 0 => {
                    let top = (0..f.bands.len()).max_by_key(|b| f.bands[*b]).unwrap();
                    heard[(began.elapsed().as_secs() as usize).min(20)][usize::from(top < 32)] += 1;
                }
                Ok(Err(broadcast::error::RecvError::Closed)) => break,
                _ => {}
            }
        }
        println!("second: Engine, microphone frames\n{}", heard.iter().enumerate().map(|(s, h)| format!("{s:>4}: {:>3} {:>3}\n", h[0], h[1])).collect::<String>());
        assert!(heard[..6].iter().map(|h| h[0]).sum::<u32>() > 60, "the first stream is heard");
        assert_eq!(heard.iter().map(|h| h[1]).sum::<u32>(), 0, "the microphone never is");
        assert!(heard[18..].iter().map(|h| h[0]).sum::<u32>() > 60, "the new stream is heard within 4 s");
    }

    fn test_hub() -> Arc<Hub> {
        let (events, _) = broadcast::channel(8);
        let (commands, _) = mpsc::channel(4);
        Arc::new(Hub {
            started_unix_ms: 0,
            engine_kind: proto::EngineKind::Fake,
            now: Default::default(),
            engine_status: Mutex::new(None),
            follow_login: Default::default(),
            login_never_found: Default::default(),
            catalogue_status: Mutex::new(None),
            home: Mutex::new(None),
            library: Mutex::new(None),
            stream: Mutex::new(None),
            delivery: Mutex::new(None),
            devices: Mutex::new(None),
            jam: Mutex::new(None),
            events,
            commands,
            catalogue: None,
            spectrum: broadcast::channel(1).0,
            spectrum_listeners: Default::default(),
            spectrum_wake: Default::default(),
            scope: broadcast::channel(1).0,
            scope_listeners: Default::default(),
            shutdown: Default::default(),
            store: None,
            demo_store: None,
            demo_clients: Default::default(),
            demo_shown: Default::default(),
            stopped_tasks: Default::default(),
            last_seen: None,
        })
    }

    /// Q3: every command the Catalogue answers has its own arm here, so a new one can't quietly answer by fetching
    /// Home (the old inner match ended in `_ => CatCmd::Home`).
    #[test]
    fn catalogue_commands_map_one_to_one() {
        assert!(matches!(catalogue_cmd(&Command::GetHome), Some(Ok(CatCmd::Home))));
        assert!(matches!(catalogue_cmd(&Command::GetLibrary), Some(Ok(CatCmd::Library))));
        assert!(matches!(catalogue_cmd(&Command::Search { query: "x".into() }), Some(Ok(CatCmd::Search(q))) if q == "x"));
        assert!(matches!(catalogue_cmd(&Command::PlayNext { uri: "spotify:track:x".into() }), Some(Ok(CatCmd::Queue(connect::QueueEdit::PlayNext(u)))) if u == "spotify:track:x"));
        assert!(matches!(catalogue_cmd(&Command::SetPlaylistCover { playlist: "p".into(), jpeg: Some("not base64!".into()) }), Some(Err(_))), "an unreadable cover is refused, not turned into a Home fetch");
        assert!(matches!(catalogue_cmd(&Command::SetPlaylistCover { playlist: "p".into(), jpeg: None }), Some(Ok(CatCmd::SetCover { jpeg: None, .. }))));
        // the player's own commands don't go to the Catalogue at all
        assert!(catalogue_cmd(&Command::Pause).is_none());
        assert!(catalogue_cmd(&Command::Seek { position_ms: 1 }).is_none());
    }

    /// B6/C12: a playback event that the snapshot already contains is not forwarded to the new Client.
    /// macOS keeps its temp directory behind root's `/var` link: refusing every link kept the Daemon from making its
    /// socket there at all. Root's own links are the system's; anyone else's is still refused (protocol tests).
    #[test]
    fn root_s_own_symlinks_are_the_system_s_layout() {
        use std::os::unix::fs::MetadataExt;
        // a root-owned link to a directory: `/bin` on merged-/usr Linux, `/var` and `/tmp` on macOS
        let Some(link) = ["/var", "/tmp", "/bin"].into_iter().map(Path::new).find(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink() && m.uid() == 0)) else { return };
        assert!(no_symlinks(&link.join("sgl-none/singularity")).is_ok(), "{} is root's", link.display());
    }

    #[test]
    fn playback_older_than_the_snapshot_is_superseded() {
        let at = |ms| PlaybackState { timestamp_ms: ms, ..Default::default() };
        assert!(superseded(&at(500), 1_000), "queued before the snapshot: it's in it already");
        assert!(!superseded(&at(1_000), 1_000), "the same moment: a duplicate is harmless, and it may be the last word");
        assert!(!superseded(&at(1_500), 1_000), "newer than the snapshot: the Client has to see it");
        assert!(!superseded(&at(0), 1_000), "a state without an anchor carries no time to compare");
    }

    /// C5 (2026-11-20 bug hunt): logged out, "another device is playing" stayed, so the bar kept showing that device's
    /// song and our transport buttons kept going to it.
    #[tokio::test]
    async fn logging_out_lets_go_of_the_other_device() {
        let hub = test_hub();
        let phone = PlaybackState { context_uri: Some("spotify:playlist:on-the-phone".into()), ..Default::default() };
        let ours = PlaybackState { context_uri: Some("spotify:playlist:here".into()), ..Default::default() };
        hub.now().engine(ours.clone());
        hub.now().remote(Some(phone));
        let (tx, rx) = mpsc::channel(4);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        tx.send(CatEvent::Status(proto::CatalogueStatus::LoggedOut)).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while hub.now().elsewhere() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the other device is still remembered after logout");
        assert_eq!(hub.playback(), ours, "the bar is back on this computer");
    }

    /// What the Catalogue is sent, by name, for a Client that connects and asks for Home, then to play from a list,
    /// while the Catalogue's status is `status`.
    async fn sent_for_a_client(status: proto::CatalogueStatus, n: usize) -> Vec<String> {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (tx, cat) = mpsc::channel(16);
        hub.catalogue = Some(tx);
        hub.catalogue_status = Mutex::new(Some(status));
        sent_for_a_client_of(Arc::new(hub), cat, n).await
    }

    /// `sent_for_a_client`, once the Hub has taken in what the Catalogue `said`.
    async fn sent_for_a_client_after(said: Vec<CatEvent>, n: usize) -> Vec<String> {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (tx, cat) = mpsc::channel(16);
        hub.catalogue = Some(tx);
        let hub = Arc::new(hub);
        let (said_tx, said_rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(said_rx, hub.clone()));
        let mut events = hub.events.subscribe();
        for e in said {
            said_tx.send(e).await.unwrap();
            next_catalogue(&mut events).await;
        }
        sent_for_a_client_of(hub, cat, n).await
    }

    async fn sent_for_a_client_of(hub: Arc<Hub>, mut cat: mpsc::Receiver<CatCmd>, n: usize) -> Vec<String> {
        let (mut client, daemon) = UnixStream::pair().unwrap();
        tokio::spawn(client_session(daemon, hub.clone()));
        proto::write_msg(&mut client, &ClientMsg::Hello { protocol: PROTOCOL_VERSION, client: "test".into(), demo: false }).await.unwrap();
        let play = Command::PlayFrom { context_uri: "spotify:playlist:p".into(), index: 0, track_uri: None };
        for cmd in [Command::GetHome, play] {
            proto::write_msg(&mut client, &ClientMsg::Command(cmd)).await.unwrap();
        }
        let mut got = vec![];
        for _ in 0..n {
            let c = tokio::time::timeout(std::time::Duration::from_secs(2), cat.recv()).await.expect("the Catalogue wasn't told").unwrap();
            got.push(format!("{c:?}").split(|ch: char| !ch.is_alphanumeric()).next().unwrap_or_default().to_string());
        }
        assert!(tokio::time::timeout(std::time::Duration::from_millis(200), cat.recv()).await.is_err(), "more was sent: {got:?}");
        got
    }

    /// #168: while the Catalogue isn't ready, a Client connecting and a Client asking to play each give it a
    /// `LoginWanted` (a start-up login whose tries ran out is tried once more), sent ahead of the play; other commands
    /// don't. Ready, nothing is sent, so searches never wait behind one (#126).
    #[tokio::test]
    async fn a_client_connecting_or_asking_to_play_wants_the_login() {
        let unready = proto::CatalogueStatus::Unavailable { message: "couldn't reach Spotify".into() };
        assert_eq!(sent_for_a_client(unready, 4).await, ["LoginWanted", "Home", "LoginWanted", "PlayFrom"]);
        let ready = proto::CatalogueStatus::Ready { username: "someone".into(), country: "XX".into(), premium: true };
        assert_eq!(sent_for_a_client(ready, 2).await, ["Home", "PlayFrom"]);
    }

    /// #182 (Q215): once the Catalogue's start-up tries ended without the saved login (`NoSavedLogin`), a Client
    /// connecting has it look once more (`LookForLogin`), ahead of what the Client asks; a play doesn't (it's shown
    /// logged out). After a real logout, or a `NoSavedLogin` followed by anything the Catalogue says, nothing is sent.
    #[tokio::test]
    async fn after_no_saved_login_a_client_connecting_has_the_login_looked_for() {
        assert_eq!(sent_for_a_client_after(vec![CatEvent::NoSavedLogin], 3).await, ["LookForLogin", "Home", "PlayFrom"]);
        let logged_out = || CatEvent::Status(proto::CatalogueStatus::LoggedOut);
        assert_eq!(sent_for_a_client_after(vec![logged_out()], 2).await, ["Home", "PlayFrom"]);
        assert_eq!(sent_for_a_client_after(vec![CatEvent::NoSavedLogin, logged_out()], 2).await, ["Home", "PlayFrom"]);
    }

    /// A Client's session on a Hub with an Engine of `kind`, whose Catalogue isn't ready yet (`Unavailable`): the
    /// Client's end, the Hub, and what the Catalogue and the Engine are sent.
    async fn waiting_for_a_login(kind: proto::EngineKind) -> (UnixStream, Arc<Hub>, mpsc::Receiver<CatCmd>, mpsc::Receiver<Command>) {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (tx, cat) = mpsc::channel(16);
        let (commands, engine) = mpsc::channel(16);
        hub.catalogue = Some(tx);
        hub.commands = commands;
        hub.engine_kind = kind;
        hub.catalogue_status = Mutex::new(Some(proto::CatalogueStatus::Unavailable { message: "couldn't reach Spotify".into() }));
        let hub = Arc::new(hub);
        let (mut client, daemon) = UnixStream::pair().unwrap();
        tokio::spawn(client_session(daemon, hub.clone()));
        proto::write_msg(&mut client, &ClientMsg::Hello { protocol: PROTOCOL_VERSION, client: "test".into(), demo: false }).await.unwrap();
        (client, hub, cat, engine)
    }

    /// The next command for the Catalogue within `wait`, if one comes.
    async fn cat_within(cat: &mut mpsc::Receiver<CatCmd>, wait: std::time::Duration) -> Option<CatCmd> {
        tokio::time::timeout(wait, cat.recv()).await.ok().flatten()
    }

    /// The `then` of the next `LoginWanted`, past any other command.
    async fn next_login_wanted(cat: &mut mpsc::Receiver<CatCmd>) -> tokio::sync::oneshot::Sender<bool> {
        loop {
            match cat_within(cat, std::time::Duration::from_secs(2)).await.expect("no LoginWanted") {
                CatCmd::LoginWanted { then, .. } => return then.expect("nothing waits on it"),
                _ => continue,
            }
        }
    }

    /// #175 (Q202): a play from a list pressed while the Catalogue isn't ready sets off a login and waits for it: it
    /// reaches Connect only once the login is in and the Hub has taken the `Ready` in. So one press plays. A login that
    /// fails ends the wait at once: the play goes on and fails as before.
    #[tokio::test]
    async fn a_play_from_a_list_waits_for_the_login_it_set_off() {
        let (mut client, hub, mut cat, _engine) = waiting_for_a_login(proto::EngineKind::Soloist).await;
        let _ = next_login_wanted(&mut cat).await; // the one for connecting
        let play = Command::PlayFrom { context_uri: "spotify:playlist:p".into(), index: 0, track_uri: None };
        proto::write_msg(&mut client, &ClientMsg::Command(play.clone())).await.unwrap();
        let then = next_login_wanted(&mut cat).await;
        assert!(cat_within(&mut cat, std::time::Duration::from_millis(300)).await.is_none(), "the play didn't wait");
        then.send(true).unwrap();
        assert!(cat_within(&mut cat, std::time::Duration::from_millis(300)).await.is_none(), "the play went before the Hub had the Ready");
        let ready = proto::CatalogueStatus::Ready { username: "someone".into(), country: "XX".into(), premium: true };
        *hub.catalogue_status.lock().await = Some(ready.clone());
        let _ = hub.events.send(Event::Catalogue(ready));
        assert!(matches!(cat_within(&mut cat, std::time::Duration::from_secs(2)).await, Some(CatCmd::PlayFrom { .. })), "the play after the login");
        // the login failed: the play goes on at once
        *hub.catalogue_status.lock().await = Some(proto::CatalogueStatus::Unavailable { message: "couldn't reach Spotify".into() });
        proto::write_msg(&mut client, &ClientMsg::Command(play)).await.unwrap();
        next_login_wanted(&mut cat).await.send(false).unwrap();
        assert!(matches!(cat_within(&mut cat, std::time::Duration::from_secs(2)).await, Some(CatCmd::PlayFrom { .. })), "the play after a failed login");
    }

    /// #175 (Q202, review): the play watches the Hub's status, not browsing's answer, which can come only after all
    /// browsing has queued. A `Ready` lets it go though browsing never answered; a logout, a code login, or the login
    /// under way failing (an `Unavailable` after the ask) end the wait at once.
    #[tokio::test]
    async fn a_waiting_play_follows_the_hub_s_status() {
        let play = Command::PlayFrom { context_uri: "spotify:playlist:p".into(), index: 0, track_uri: None };
        let unavailable = proto::CatalogueStatus::Unavailable { message: "couldn't reach Spotify".into() };
        let code = proto::CatalogueStatus::LoginPending { url: "https://example.invalid".into(), code: "ABCD".into() };
        for end in [ready_status(), proto::CatalogueStatus::LoggedOut, code, unavailable] {
            let (mut client, hub, mut cat, _engine) = waiting_for_a_login(proto::EngineKind::Soloist).await;
            let _ = next_login_wanted(&mut cat).await;
            proto::write_msg(&mut client, &ClientMsg::Command(play.clone())).await.unwrap();
            // never answered
            let _then = next_login_wanted(&mut cat).await;
            assert!(cat_within(&mut cat, std::time::Duration::from_millis(300)).await.is_none(), "the play didn't wait");
            let began = std::time::Instant::now();
            *hub.catalogue_status.lock().await = Some(end.clone());
            let _ = hub.events.send(Event::Catalogue(end.clone()));
            assert!(matches!(cat_within(&mut cat, std::time::Duration::from_secs(2)).await, Some(CatCmd::PlayFrom { .. })), "{end:?}");
            assert!(began.elapsed() < std::time::Duration::from_secs(1), "{end:?}: the play waited on");
        }
    }

    /// #175 (Q202): play and play/pause wait for the login only with an Engine driven over Connect (librespot, the
    /// Spotify app); Soloist plays without it, so its play goes at once (the login is still tried, Q198).
    #[tokio::test]
    async fn play_waits_for_the_login_only_with_an_engine_driven_over_connect() {
        for (kind, waits) in [(proto::EngineKind::Soloist, false), (proto::EngineKind::Librespot, true), (proto::EngineKind::SpotifyApp, true)] {
            let (mut client, hub, mut cat, mut engine) = waiting_for_a_login(kind).await;
            let _ = next_login_wanted(&mut cat).await;
            proto::write_msg(&mut client, &ClientMsg::Command(Command::TogglePlay)).await.unwrap();
            let then = next_login_wanted(&mut cat).await;
            let early = tokio::time::timeout(std::time::Duration::from_millis(300), engine.recv()).await.ok().flatten();
            assert_eq!(early.is_none(), waits, "{kind:?}: {early:?}");
            if waits {
                then.send(true).unwrap();
                let ready = proto::CatalogueStatus::Ready { username: "someone".into(), country: "XX".into(), premium: true };
                *hub.catalogue_status.lock().await = Some(ready.clone());
                let _ = hub.events.send(Event::Catalogue(ready));
                let late = tokio::time::timeout(std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten();
                assert_eq!(late, Some(Command::TogglePlay), "{kind:?}");
            }
        }
    }

    /// An Engine that says how it is (`status`, as librespot does itself), and passes on what it's sent.
    struct Says(proto::EngineStatus, mpsc::Sender<Command>);

    impl Engine for Says {
        fn spawn(self: Box<Self>) -> (mpsc::Sender<Command>, mpsc::Receiver<EngineEvent>) {
            let (ev_tx, ev_rx) = mpsc::channel(4);
            let (cmd_tx, mut cmd_rx) = mpsc::channel(4);
            let Says(status, seen) = *self;
            tokio::spawn(async move {
                let _ = ev_tx.send(EngineEvent::Status(status)).await;
                while let Some(c) = cmd_rx.recv().await {
                    let _ = seen.send(c).await;
                }
            });
            (cmd_tx, ev_rx)
        }
    }

    fn ready_status() -> proto::CatalogueStatus {
        proto::CatalogueStatus::Ready { username: "someone".into(), country: "XX".into(), premium: true }
    }

    /// The next Catalogue status the Hub tells Clients.
    async fn next_catalogue(events: &mut broadcast::Receiver<Event>) -> proto::CatalogueStatus {
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                if let Ok(Event::Catalogue(s)) = events.recv().await {
                    return s;
                }
            }
        })
        .await
        .expect("no Catalogue status")
    }

    /// #175: librespot that said itself it couldn't start (no network at boot), or found no login (`NotConfigured`), is
    /// started when the Catalogue logs in, so a play that waited for that login finds it starting.
    #[tokio::test]
    async fn librespot_waiting_for_a_login_starts_when_the_catalogue_logs_in() {
        // its own word, through the Engine's task
        for status in [proto::EngineStatus::Failed { message: "librespot couldn't start: no network".into() }, proto::EngineStatus::NotConfigured { reason: "log in to Spotify first".into() }] {
            let mut hub = Arc::into_inner(test_hub()).expect("one owner");
            let (commands, to_engine) = mpsc::channel(16);
            hub.commands = commands;
            hub.engine_kind = proto::EngineKind::Librespot;
            let hub = Arc::new(hub);
            let (seen, mut engine) = mpsc::channel(16);
            tokio::spawn(run_engine(Box::new(Says(status.clone(), seen)), hub.clone(), to_engine));
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while hub.engine_status.lock().await.as_ref() != Some(&status) {
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("librespot never said how it is");
            let (tx, rx) = mpsc::channel(16);
            tokio::spawn(run_catalogue(rx, hub.clone()));
            tx.send(CatEvent::Status(ready_status())).await.unwrap();
            let sent = tokio::time::timeout(std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten();
            assert_eq!(sent, Some(Command::RestartEngine), "{status:?}");
        }
    }

    /// #175 (review): a librespot that runs isn't restarted when the Catalogue logs in, also not when Connect said
    /// "isn't on Spotify Connect" (a `Failed` from the cluster, not from librespot).
    #[tokio::test]
    async fn a_running_librespot_is_not_restarted_on_a_login() {
        let on_connect = proto::EngineStatus::Ready { device_name: "D".into(), active: true, version: "v".into(), expires_in_days: None };
        let off_connect = proto::EngineStatus::Failed { message: "\"D\" isn't on Spotify Connect: Ctrl+K → \"Restart the player\"".into() };
        for status in [on_connect, off_connect] {
            let mut hub = Arc::into_inner(test_hub()).expect("one owner");
            let (commands, mut engine) = mpsc::channel(16);
            hub.commands = commands;
            hub.engine_kind = proto::EngineKind::Librespot;
            let hub = Arc::new(hub);
            let (tx, rx) = mpsc::channel(16);
            tokio::spawn(run_catalogue(rx, hub.clone()));
            // as Connect says it, through the Catalogue
            tx.send(CatEvent::Engine(EngineEvent::Status(status.clone()))).await.unwrap();
            tx.send(CatEvent::Status(ready_status())).await.unwrap();
            let sent = tokio::time::timeout(std::time::Duration::from_millis(500), engine.recv()).await.ok().flatten();
            assert_eq!(sent, None, "{status:?}");
            assert_eq!(*hub.engine_status.lock().await, Some(status));
        }
    }

    /// #185: the Catalogue logged in before the Hub had librespot's "no login" (its start read the keyring a moment
    /// before the Catalogue's did): librespot is started all the same, as librespot no longer looks again on its own.
    #[tokio::test]
    async fn librespot_without_a_login_after_the_catalogue_logged_in_starts() {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (commands, to_engine) = mpsc::channel(16);
        hub.commands = commands;
        hub.engine_kind = proto::EngineKind::Librespot;
        let hub = Arc::new(hub);
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        let mut events = hub.events.subscribe();
        tx.send(CatEvent::Status(ready_status())).await.unwrap();
        assert_eq!(next_catalogue(&mut events).await, ready_status());
        let (seen, mut engine) = mpsc::channel(16);
        tokio::spawn(run_engine(Box::new(Says(proto::EngineStatus::NotConfigured { reason: "log in to Spotify first".into() }, seen)), hub.clone(), to_engine));
        let sent = tokio::time::timeout(std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten();
        assert_eq!(sent, Some(Command::RestartEngine));
        // once per "no login": a librespot that still finds none isn't started round and round
        assert!(tokio::time::timeout(std::time::Duration::from_millis(300), engine.recv()).await.is_err());
    }

    /// #185 (review): the Catalogue's `Ready` and librespot's "no login" arriving at the same moment, on two threads,
    /// through `run_catalogue` and `run_engine`: whichever the Hub takes second sees the first, so librespot is started
    /// exactly once, never left waiting with the Catalogue logged in, and never twice.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_catalogue_s_login_and_librespot_s_no_login_at_once_start_it_once() {
        for round in 0..40 {
            let mut hub = Arc::into_inner(test_hub()).expect("one owner");
            let (commands, to_engine) = mpsc::channel(16);
            hub.commands = commands;
            hub.engine_kind = proto::EngineKind::Librespot;
            let hub = Arc::new(hub);
            let (tx, rx) = mpsc::channel(16);
            tokio::spawn(run_catalogue(rx, hub.clone()));
            let (seen, mut engine) = mpsc::channel(16);
            let go = Arc::new(tokio::sync::Barrier::new(2));
            let (h, g) = (hub.clone(), go.clone());
            let librespot = tokio::spawn(async move {
                g.wait().await;
                run_engine(Box::new(Says(proto::EngineStatus::NotConfigured { reason: "log in to Spotify first".into() }, seen)), h, to_engine).await
            });
            go.wait().await;
            tx.send(CatEvent::Status(ready_status())).await.unwrap();
            let first = tokio::time::timeout(std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten();
            assert_eq!(first, Some(Command::RestartEngine), "round {round}: left waiting");
            let second = tokio::time::timeout(std::time::Duration::from_millis(50), engine.recv()).await.ok().flatten();
            assert_eq!(second, None, "round {round}: started twice");
            librespot.abort();
        }
    }

    /// #185 (review): a restart from anywhere (Ctrl+K, the Hub's) while the Catalogue has no login doesn't have librespot
    /// read the keyring: it stops it to wait for the Catalogue's login (as a logout does). While it has one, logged in
    /// or out of reach of Spotify (also after Spotify refused librespot's login, Q223, or ended the session), the
    /// restart goes as it is.
    #[tokio::test]
    async fn a_restart_waits_for_a_login_only_when_the_catalogue_has_none() {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (commands, to_engine) = mpsc::channel(16);
        hub.commands = commands.clone();
        hub.engine_kind = proto::EngineKind::Librespot;
        let hub = Arc::new(hub);
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        let mut events = hub.events.subscribe();
        let (seen, mut engine) = mpsc::channel(16);
        tokio::spawn(run_engine(Box::new(Says(proto::EngineStatus::Starting, seen)), hub.clone(), to_engine));
        let unavailable = |message: &str| CatEvent::Status(proto::CatalogueStatus::Unavailable { message: message.into() });
        let cases = [
            // no login: waits
            (CatEvent::Status(proto::CatalogueStatus::LoggedOut), Command::Logout),
            (CatEvent::NoSavedLogin, Command::Logout),
            (CatEvent::Status(proto::CatalogueStatus::LoginPending { url: "https://example.invalid".into(), code: "ABCD".into() }), Command::Logout),
            (unavailable(proto::NO_SAVED_LOGIN), Command::Logout),
            // a login: restarts
            (CatEvent::Status(ready_status()), Command::RestartEngine),
            (unavailable("couldn't reach Spotify: Permission denied { Login failed with reason: Bad credentials }"), Command::RestartEngine),
            (unavailable("Spotify ended the session; logging in again"), Command::RestartEngine),
            // `Connecting` doesn't tell: it keeps what was known
            (CatEvent::Status(proto::CatalogueStatus::Connecting), Command::RestartEngine),
            (CatEvent::Status(proto::CatalogueStatus::LoggedOut), Command::Logout),
            (CatEvent::Status(proto::CatalogueStatus::Connecting), Command::Logout),
        ];
        for (said, sent) in cases {
            let label = format!("{said:?}");
            tx.send(said).await.unwrap();
            // showing logged out stops librespot by itself (Q278): that comes before the restart's answer
            if matches!(next_catalogue(&mut events).await, proto::CatalogueStatus::LoggedOut) {
                let stopped = tokio::time::timeout(std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten();
                assert_eq!(stopped, Some(Command::Logout), "{label}: logged out");
            }
            commands.send(Command::RestartEngine).await.unwrap();
            let got = tokio::time::timeout(std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten();
            assert_eq!(got, Some(sent), "{label}");
        }
    }

    /// Spotify refuses librespot's login: its receiver can't start (no real session, no sound).
    const REFUSED: librespot::Starter = |_, _, _| Box::pin(async { Err(librespot_core::Error::permission_denied("Login failed with reason: Bad credentials").into()) });

    /// #182 (Q223), kept by #185: after Spotify refused librespot's saved login, the Catalogue says "couldn't reach
    /// Spotify" with that login; Ctrl+K ("Restart the player") still has librespot try it once more.
    #[tokio::test]
    async fn restart_the_player_still_retries_a_refused_login() {
        crate::catalogue::no_real_login();
        let dir = tempfile::tempdir().unwrap();
        librespot::tests::save_login(dir.path());
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (commands, to_engine) = mpsc::channel(16);
        hub.commands = commands;
        hub.engine_kind = proto::EngineKind::Librespot;
        let hub = Arc::new(hub);
        let mut events = hub.events.subscribe();
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        tokio::spawn(run_engine(Box::new(ScratchLibrespot(dir, REFUSED)), hub.clone(), to_engine));
        assert!(starting_within(&mut events, std::time::Duration::from_secs(2)).await, "it didn't try the saved login");
        tx.send(CatEvent::Status(proto::CatalogueStatus::Unavailable { message: "couldn't reach Spotify: Permission denied { Login failed with reason: Bad credentials }".into() })).await.unwrap();
        assert!(!starting_within(&mut events, std::time::Duration::from_millis(300)).await, "it tried a refused login again on its own");
        to_player(&hub, Command::RestartEngine).await;
        assert!(starting_within(&mut events, std::time::Duration::from_secs(2)).await, "Ctrl+K didn't try it again");
    }

    /// An Engine that says it waits for a login and then ends (a panic, say); started again, it's `Says`.
    struct DiesWaiting(mpsc::Sender<Command>);

    impl Engine for DiesWaiting {
        fn spawn(self: Box<Self>) -> (mpsc::Sender<Command>, mpsc::Receiver<EngineEvent>) {
            let (ev_tx, ev_rx) = mpsc::channel(4);
            let (cmd_tx, _) = mpsc::channel(4);
            tokio::spawn(async move {
                let _ = ev_tx.send(EngineEvent::Status(proto::EngineStatus::NotConfigured { reason: "log in to Spotify first".into() })).await;
            });
            (cmd_tx, ev_rx)
        }

        fn respawn(&self) -> Option<Box<dyn Engine>> {
            Some(Box::new(Says(proto::EngineStatus::NotConfigured { reason: "log in to Spotify first".into() }, self.0.clone())))
        }
    }

    /// #185 (review): a librespot that ended while waiting for a login, the Catalogue logging in while it's down, is
    /// started when it's back and says it has no login.
    #[tokio::test]
    async fn librespot_started_again_after_it_ended_starts_with_the_catalogue_s_login() {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (commands, to_engine) = mpsc::channel(16);
        hub.commands = commands;
        hub.engine_kind = proto::EngineKind::Librespot;
        let hub = Arc::new(hub);
        let mut events = hub.events.subscribe();
        let (seen, mut engine) = mpsc::channel(16);
        tokio::spawn(run_engine(Box::new(DiesWaiting(seen)), hub.clone(), to_engine));
        // down: the Hub says it's starting it again
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !matches!(events.recv().await, Ok(Event::Engine(proto::EngineStatus::Failed { .. }))) {}
        })
        .await
        .expect("the Engine never ended");
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        tx.send(CatEvent::Status(ready_status())).await.unwrap();
        let sent = tokio::time::timeout(TASK_BACKOFF_MIN + std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten();
        assert_eq!(sent, Some(Command::RestartEngine));
    }

    /// librespot as it runs in the Daemon, in `dir` (its saved login, the stand-in keyring), its receiver starting as
    /// the `Starter` says (no real session, no sound): it says `Starting` each time it found a login.
    struct ScratchLibrespot(tempfile::TempDir, librespot::Starter);

    impl Engine for ScratchLibrespot {
        fn kind(&self) -> proto::EngineKind {
            proto::EngineKind::Librespot
        }

        fn spawn(self: Box<Self>) -> (mpsc::Sender<Command>, mpsc::Receiver<EngineEvent>) {
            let dirs = catalogue::Dirs { credentials: self.0.path().join("creds"), queries: self.0.path().join("q.json") };
            let engine = librespot::LibrespotEngine { identity: Default::default(), catalogue: Some(mpsc::channel(1).0), dirs, feed: tap::Feed::new(), read_at_start: true };
            let (cmd_tx, cmd_rx) = mpsc::channel(16);
            let (ev_tx, ev_rx) = mpsc::channel(16);
            tokio::spawn(async move {
                let _dir = self.0;
                librespot::run_with(engine, cmd_rx, ev_tx, self.1, std::time::Duration::from_secs(60)).await
            });
            (cmd_tx, ev_rx)
        }
    }

    /// Whether the Hub heard the Engine say `Starting` within `wait`.
    async fn starting_within(events: &mut broadcast::Receiver<Event>, wait: std::time::Duration) -> bool {
        tokio::time::timeout(wait, async {
            loop {
                if let Ok(Event::Engine(proto::EngineStatus::Starting)) = events.recv().await {
                    return;
                }
            }
        })
        .await
        .is_ok()
    }

    /// #185, the whole chain through the Hub: the Catalogue's start-up tries end without the saved login
    /// (`NoSavedLogin`), then the keyring gets it. librespot doesn't start on its own, also not at a command. The
    /// Catalogue logs in: librespot starts.
    #[tokio::test]
    async fn librespot_waits_through_no_saved_login_and_starts_with_the_catalogue_s_login() {
        crate::catalogue::no_real_login();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (commands, to_engine) = mpsc::channel(16);
        hub.commands = commands;
        hub.engine_kind = proto::EngineKind::Librespot;
        let hub = Arc::new(hub);
        let mut events = hub.events.subscribe();
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        tokio::spawn(run_engine(Box::new(ScratchLibrespot(dir, librespot::tests::UNREACHABLE)), hub.clone(), to_engine));
        tx.send(CatEvent::NoSavedLogin).await.unwrap();
        assert!(!starting_within(&mut events, std::time::Duration::from_millis(200)).await, "started with no login");
        // the keyring opens
        librespot::tests::save_login(&path);
        to_player(&hub, Command::Pause).await;
        assert!(!starting_within(&mut events, std::time::Duration::from_millis(300)).await, "librespot read the keyring on its own");
        tx.send(CatEvent::Status(ready_status())).await.unwrap();
        assert!(starting_within(&mut events, std::time::Duration::from_secs(2)).await, "the Catalogue's login didn't start it");
    }

    /// An Engine that passes on what it's sent. Sent a logout, it says `Starting` (a session-ended restart's, landing
    /// between the Hub's logout mark and the logout's answer) and then that it has no login, as librespot does.
    struct LogsOut(mpsc::Sender<Command>);

    impl Engine for LogsOut {
        fn spawn(self: Box<Self>) -> (mpsc::Sender<Command>, mpsc::Receiver<EngineEvent>) {
            let (ev_tx, ev_rx) = mpsc::channel(4);
            let (cmd_tx, mut cmd_rx) = mpsc::channel(4);
            let LogsOut(seen) = *self;
            tokio::spawn(async move {
                let _ = ev_tx.send(EngineEvent::Status(proto::EngineStatus::Starting)).await;
                while let Some(c) = cmd_rx.recv().await {
                    if c == Command::Logout {
                        let _ = ev_tx.send(EngineEvent::Status(proto::EngineStatus::Starting)).await;
                        let _ = ev_tx.send(EngineEvent::Status(proto::EngineStatus::NotConfigured { reason: "log in to Spotify first".into() })).await;
                    }
                    let _ = seen.send(c).await;
                }
            });
            (cmd_tx, ev_rx)
        }
    }

    /// #147, #185: librespot's "no login" after a logout, which comes while the Catalogue may still say `Ready`, doesn't
    /// start it again as the account that left, also when a `Starting` of its own lands in between (review).
    #[tokio::test]
    async fn a_logout_does_not_start_librespot_again() {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (tx, mut cat) = mpsc::channel(16);
        let (commands, to_engine) = mpsc::channel(16);
        hub.catalogue = Some(tx);
        hub.commands = commands;
        hub.engine_kind = proto::EngineKind::Librespot;
        hub.catalogue_status = Mutex::new(Some(ready_status()));
        hub.follow_login = std::sync::Mutex::new(FollowLogin { ready: true, ..Default::default() });
        let hub = Arc::new(hub);
        let (seen, mut engine) = mpsc::channel(16);
        tokio::spawn(run_engine(Box::new(LogsOut(seen)), hub.clone(), to_engine));
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while hub.engine_status.lock().await.as_ref() != Some(&proto::EngineStatus::Starting) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the Engine never said how it is");
        let (mut client, daemon) = UnixStream::pair().unwrap();
        tokio::spawn(client_session(daemon, hub.clone()));
        proto::write_msg(&mut client, &ClientMsg::Hello { protocol: PROTOCOL_VERSION, client: "test".into(), demo: false }).await.unwrap();
        proto::write_msg(&mut client, &ClientMsg::Command(Command::Logout)).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), async { while !matches!(cat.recv().await, Some(CatCmd::Logout)) {} }).await.expect("no logout for the Catalogue");
        assert_eq!(tokio::time::timeout(std::time::Duration::from_secs(2), engine.recv()).await.ok().flatten(), Some(Command::Logout));
        let after = tokio::time::timeout(std::time::Duration::from_millis(300), engine.recv()).await.ok().flatten();
        assert_eq!(after, None, "started again after the logout");
    }

    /// #147: a Client's logout reaches librespot too, which plays as the Catalogue's login; the other Engines aren't
    /// sent it (Soloist and the Spotify app have their own logins).
    #[tokio::test]
    async fn a_logout_reaches_librespot_too() {
        for (kind, reaches) in [(proto::EngineKind::Librespot, true), (proto::EngineKind::Soloist, false), (proto::EngineKind::SpotifyApp, false)] {
            let (mut client, _hub, mut cat, mut engine) = waiting_for_a_login(kind).await;
            proto::write_msg(&mut client, &ClientMsg::Command(Command::Logout)).await.unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(2), async {
                while !matches!(cat.recv().await, Some(CatCmd::Logout)) {}
            })
            .await
            .expect("the Catalogue wasn't sent the logout");
            let sent = tokio::time::timeout(std::time::Duration::from_millis(300), engine.recv()).await.ok().flatten();
            assert_eq!(sent, reaches.then_some(Command::Logout), "{kind:?}");
        }
    }

    /// What the Engine is sent within `ms`, if anything.
    async fn sent_within(engine: &mut mpsc::Receiver<Command>, ms: u64) -> Option<Command> {
        tokio::time::timeout(std::time::Duration::from_millis(ms), engine.recv()).await.ok().flatten()
    }

    /// Everything the Engine is sent within `ms`.
    async fn all_sent_within(engine: &mut mpsc::Receiver<Command>, ms: u64) -> Vec<Command> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(ms);
        let mut sent = vec![];
        while let Ok(Some(c)) = tokio::time::timeout_at(deadline, engine.recv()).await {
            sent.push(c);
        }
        sent
    }

    /// A Hub whose Catalogue is logged in, with `kind` as the Engine (`LogsOut`: playing, and sent a logout it waits for
    /// a login, as librespot does) and `catalogue` as where its Catalogue commands go: the Hub, the Catalogue's events,
    /// Clients' events, and what the Engine is sent.
    async fn logged_in_with(kind: proto::EngineKind, catalogue: Option<mpsc::Sender<CatCmd>>) -> (Arc<Hub>, mpsc::Sender<CatEvent>, broadcast::Receiver<Event>, mpsc::Receiver<Command>) {
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        let (commands, to_engine) = mpsc::channel(16);
        hub.commands = commands;
        hub.engine_kind = kind;
        hub.catalogue = catalogue;
        let hub = Arc::new(hub);
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        let mut events = hub.events.subscribe();
        let (seen, engine) = mpsc::channel(16);
        tokio::spawn(run_engine(Box::new(LogsOut(seen)), hub.clone(), to_engine));
        tx.send(CatEvent::Status(ready_status())).await.unwrap();
        next_catalogue(&mut events).await;
        (hub, tx, events, engine)
    }

    /// Wait until the Engine says it waits for a login (`NotConfigured`).
    async fn engine_waits(hub: &Hub) {
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while !matches!(*hub.engine_status.lock().await, Some(proto::EngineStatus::NotConfigured { .. })) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the Engine never said it waits for a login");
    }

    /// Q278: the Catalogue showing logged out on its own, with no Client's logout (the start-up tries ending without
    /// the saved login, `NoSavedLogin`; a code login ending without one while nothing was logged in), stops a playing
    /// librespot as a logout does (#147). Soloist and the Spotify app play as their own logins and aren't sent it.
    #[tokio::test]
    async fn the_catalogue_logging_itself_out_stops_librespot() {
        for logged_out in [CatEvent::Status(proto::CatalogueStatus::LoggedOut), CatEvent::NoSavedLogin] {
            for (kind, stops) in [(proto::EngineKind::Librespot, true), (proto::EngineKind::Soloist, false), (proto::EngineKind::SpotifyApp, false)] {
                let label = format!("{logged_out:?}, {kind:?}");
                let (hub, tx, mut events, mut engine) = logged_in_with(kind, None).await;
                tx.send(logged_out.clone()).await.unwrap();
                next_catalogue(&mut events).await;
                assert_eq!(sent_within(&mut engine, 300).await, stops.then_some(Command::Logout), "{label}");
                if !stops {
                    continue;
                }
                // the next login starts it again: librespot said it waits for a login, and the Catalogue's `Ready`
                // restarts it (`catalogue_said`, #175), not its own "no login" (the Catalogue wasn't logged in then)
                engine_waits(&hub).await;
                assert_eq!(sent_within(&mut engine, 100).await, None, "{label}: started while logged out");
                tx.send(CatEvent::Status(ready_status())).await.unwrap();
                next_catalogue(&mut events).await;
                assert_eq!(all_sent_within(&mut engine, 300).await, [Command::RestartEngine], "{label}: after the next login");
            }
        }
    }

    /// Q278 (review): only showing logged out stops librespot. A Catalogue out of reach of Spotify still has its login;
    /// one whose reconnect can't read the saved login (`NO_SAVED_LOGIN`) hasn't logged out; and "Log in to Spotify"
    /// while logged in, whose code runs out, is `LoginPending` and then `Ready` again with the same login.
    #[tokio::test]
    async fn only_showing_logged_out_stops_librespot() {
        let (_hub, tx, mut events, mut engine) = logged_in_with(proto::EngineKind::Librespot, None).await;
        let unavailable = |message: &str| proto::CatalogueStatus::Unavailable { message: message.into() };
        for said in [
            unavailable("couldn't reach Spotify: network unreachable"),
            unavailable("Spotify ended the session; logging in again"),
            unavailable(proto::NO_SAVED_LOGIN),
            proto::CatalogueStatus::LoginPending { url: "https://example.invalid".into(), code: "ABCD".into() },
        ] {
            let label = format!("{said:?}");
            tx.send(CatEvent::Status(said)).await.unwrap();
            next_catalogue(&mut events).await;
            tx.send(CatEvent::Status(ready_status())).await.unwrap();
            next_catalogue(&mut events).await;
            assert_eq!(all_sent_within(&mut engine, 200).await, [], "{label}");
        }
    }

    /// A stand-in Catalogue: asked to log out, it waits `delay` ms and then says `answers`, as the real one would.
    fn answers_a_logout(mut cat: mpsc::Receiver<CatCmd>, says: mpsc::Sender<CatEvent>, delay: u64, answers: Vec<CatEvent>) {
        tokio::spawn(async move {
            while let Some(c) = cat.recv().await {
                if matches!(c, CatCmd::Logout) {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    for a in answers.clone() {
                        let _ = says.send(a).await;
                    }
                }
            }
        });
    }

    /// A Client connects and logs out; its end of the socket, kept open.
    async fn a_client_logs_out(hub: &Arc<Hub>) -> UnixStream {
        let (mut client, daemon) = UnixStream::pair().unwrap();
        tokio::spawn(client_session(daemon, hub.clone()));
        proto::write_msg(&mut client, &ClientMsg::Hello { protocol: PROTOCOL_VERSION, client: "test".into(), demo: false }).await.unwrap();
        proto::write_msg(&mut client, &ClientMsg::Command(Command::Logout)).await.unwrap();
        client
    }

    /// #147, Q278 (review): a Client's logout, through the real `run_catalogue`, sends librespot one `Logout`, whether
    /// the Catalogue's `LoggedOut` comes before or after librespot's "no login"; the next login starts it once.
    #[tokio::test]
    async fn a_client_s_logout_stops_librespot_once() {
        for delay in [0, 100] {
            let (cat_tx, cat) = mpsc::channel(16);
            let (hub, tx, mut events, mut engine) = logged_in_with(proto::EngineKind::Librespot, Some(cat_tx)).await;
            answers_a_logout(cat, tx.clone(), delay, vec![CatEvent::Status(proto::CatalogueStatus::LoggedOut)]);
            let _client = a_client_logs_out(&hub).await;
            assert_eq!(all_sent_within(&mut engine, 400).await, [Command::Logout], "LoggedOut after {delay} ms");
            assert!(matches!(next_catalogue(&mut events).await, proto::CatalogueStatus::LoggedOut));
            engine_waits(&hub).await;
            tx.send(CatEvent::Status(ready_status())).await.unwrap();
            next_catalogue(&mut events).await;
            assert_eq!(all_sent_within(&mut engine, 300).await, [Command::RestartEngine], "the next login, after {delay} ms");
        }
    }

    /// Q278 (re-review): a Client's logout while a code login is under way waits behind it in the Catalogue. The code
    /// login ending says `Ready` first (the login it held, its code having run out; or the new account), and only then
    /// `LoggedOut`. That `Ready` doesn't start librespot, which would read the keyring before the logout clears it and
    /// play as an account that's logging out; the next real login does.
    #[tokio::test]
    async fn a_logout_during_a_code_login_does_not_start_librespot_before_it_ends() {
        let new_account = proto::CatalogueStatus::Ready { username: "someone else".into(), country: "XX".into(), premium: true };
        for ended_with in [ready_status(), new_account] {
            let label = format!("{ended_with:?}");
            let (cat_tx, cat) = mpsc::channel(16);
            let (hub, tx, mut events, mut engine) = logged_in_with(proto::EngineKind::Librespot, Some(cat_tx)).await;
            tx.send(CatEvent::Status(proto::CatalogueStatus::LoginPending { url: "https://example.invalid".into(), code: "ABCD".into() })).await.unwrap();
            next_catalogue(&mut events).await;
            // (librespot has said it waits for a login by the time the code login ends)
            answers_a_logout(cat, tx.clone(), 100, vec![CatEvent::Status(ended_with), CatEvent::Status(proto::CatalogueStatus::LoggedOut)]);
            let _client = a_client_logs_out(&hub).await;
            assert_eq!(all_sent_within(&mut engine, 500).await, [Command::Logout], "{label}");
            assert!(matches!(next_catalogue(&mut events).await, proto::CatalogueStatus::Ready { .. }), "{label}");
            assert!(matches!(next_catalogue(&mut events).await, proto::CatalogueStatus::LoggedOut), "{label}");
            tx.send(CatEvent::Status(ready_status())).await.unwrap();
            next_catalogue(&mut events).await;
            assert_eq!(all_sent_within(&mut engine, 300).await, [Command::RestartEngine], "{label}: the next login");
        }
    }

    /// Q278 (re-review): the Catalogue restarting (a panic) during a logout, so its `LoggedOut` never comes, doesn't leave
    /// librespot's logout guard on: the Catalogue's next login starts librespot again.
    #[tokio::test]
    async fn a_catalogue_restart_during_a_logout_clears_the_logout_guard() {
        let (cat_tx, cat) = mpsc::channel(16);
        let (hub, tx, mut events, mut engine) = logged_in_with(proto::EngineKind::Librespot, Some(cat_tx)).await;
        // what the Catalogue's supervisor says when it restarts it
        let restarted = vec![
            CatEvent::Status(proto::CatalogueStatus::Unavailable { message: "the Catalogue stopped; it's starting again".into() }),
            CatEvent::TaskStopped(catalogue::TASK, "it panicked".into()),
        ];
        answers_a_logout(cat, tx.clone(), 100, restarted);
        let _client = a_client_logs_out(&hub).await;
        assert_eq!(all_sent_within(&mut engine, 400).await, [Command::Logout]);
        next_catalogue(&mut events).await;
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            while hub.follow_login().logging_out {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the logout guard stuck after the Catalogue's restart");
        tx.send(CatEvent::Status(ready_status())).await.unwrap();
        next_catalogue(&mut events).await;
        assert_eq!(all_sent_within(&mut engine, 300).await, [Command::RestartEngine], "the Catalogue's next login");
    }

    /// #175 (Q200, review): a saved login the keyring never gave shows as logged out (Home and the library go from what
    /// Clients are shown), but the copy on disk stays for the next start; a real logout removes it.
    #[tokio::test]
    async fn a_login_never_found_keeps_the_copy_on_disk_and_a_logout_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("home-and-library.json");
        let l = last_seen::LastSeen::at(file.clone());
        l.claim("someone");
        l.write(Some(proto::HomeFeed::default()), None);
        l.flush();
        assert!(file.exists());
        let mut hub = Arc::into_inner(test_hub()).expect("one owner");
        hub.last_seen = Some(l);
        hub.home = Mutex::new(Some(proto::HomeFeed::default()));
        let hub = Arc::new(hub);
        let (tx, rx) = mpsc::channel(16);
        tokio::spawn(run_catalogue(rx, hub.clone()));
        let mut events = hub.events.subscribe();
        tx.send(CatEvent::NoSavedLogin).await.unwrap();
        assert_eq!(next_catalogue(&mut events).await, proto::CatalogueStatus::LoggedOut, "shown as logged out");
        assert!(hub.home.lock().await.is_none(), "Clients aren't shown Home");
        hub.last_seen.as_ref().unwrap().flush();
        assert!(file.exists(), "the copy on disk went");
        tx.send(CatEvent::Status(proto::CatalogueStatus::LoggedOut)).await.unwrap();
        next_catalogue(&mut events).await;
        hub.last_seen.as_ref().unwrap().flush();
        assert!(!file.exists(), "a real logout keeps it");
    }

    /// #147: with no D-Bus to serve on (a headless box), MPRIS is off, quietly: not a task that stopped, restarted again
    /// and again with a health row and an error each time.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn mpris_without_a_bus_is_off_quietly() {
        let hub = test_hub();
        let mut events = hub.events.subscribe();
        let dir = tempfile::tempdir().unwrap();
        let address = format!("unix:path={}", dir.path().join("no-bus").display());
        os_media::start(&hub, Some(os_media::Options { address: Some(address), notify: Default::default() }));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(hub.stopped_tasks.lock().await.is_empty(), "a missing bus put MPRIS in the health view as a stopped task");
        assert!(!std::iter::from_fn(|| events.try_recv().ok()).any(|e| matches!(e, Event::Error { .. })), "a missing bus sent the Clients an error");
    }

    /// #147: a bus that turns up later (the Daemon started over SSH, then a desktop login) is served once it's there.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn mpris_serves_a_bus_that_turns_up_later() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bus");
        let address = format!("unix:path={}", path.display());
        let opts = os_media::Options { address: Some(address.clone()), notify: Default::default() };
        let task = tokio::spawn(os_media::mpris::run_rechecking(test_hub(), opts, Duration::from_millis(100)));
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!task.is_finished(), "a missing bus ended the task");
        // the bus starts at another path and moves here once it listens: a socket that's there but refuses is the next
        // test's case, and would end the task
        let starting = dir.path().join("starting");
        let conf = dir.path().join("bus.conf");
        std::fs::write(
            &conf,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={}</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
                starting.display()
            ),
        )
        .unwrap();
        let Ok(mut bus) = std::process::Command::new("dbus-daemon").arg(format!("--config-file={}", conf.display())).arg("--nofork").stdout(std::process::Stdio::null()).spawn() else {
            eprintln!("no dbus-daemon here: skipped");
            task.abort();
            return;
        };
        let served = tokio::time::timeout(Duration::from_secs(10), async {
            while tokio::net::UnixStream::connect(&starting).await.is_err() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            std::fs::rename(&starting, &path).unwrap();
            loop {
                if let Ok(c) = zbus::connection::Builder::address(address.as_str()).build().await
                    && let Ok(dbus) = zbus::fdo::DBusProxy::new(&c).await
                    && dbus.name_has_owner(os_media::mpris::BUS_NAME.try_into().unwrap()).await.unwrap_or(false)
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        task.abort();
        let _ = bus.kill();
        let _ = bus.wait();
        assert!(served.is_ok(), "MPRIS never served the bus that turned up");
    }

    /// #147: a bus that's there but refuses (being restarted, not listening yet) isn't "no bus": MPRIS goes back to the
    /// supervisor's backoff as before.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn mpris_on_a_bus_that_refuses_is_restarted() {
        let hub = test_hub();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("refuses");
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        let address = format!("unix:path={}", path.display());
        os_media::start(&hub, Some(os_media::Options { address: Some(address), notify: Default::default() }));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(hub.stopped_tasks.lock().await.contains(os_media::mpris::NAME), "a refused connection was taken for a missing bus");
    }

    /// A1: a background task that panics is named in the health view and started again.
    #[tokio::test]
    async fn a_background_task_that_panics_is_restarted_and_named() {
        let hub = test_hub();
        let mut events = hub.events.subscribe();
        let runs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = runs.clone();
        let task = supervise(hub.clone(), "the doomed task", move || {
            let n = counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move {
                if n == 0 {
                    panic!("boom");
                }
                // the second run stays up, like the real tasks
                std::future::pending::<()>().await
            }
        });
        // the first run panics; the restart comes after the first backoff
        tokio::time::timeout(Duration::from_secs(10), async {
            while runs.load(std::sync::atomic::Ordering::SeqCst) < 2 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("the task was never started again");
        // an outage is one health row, and one error to the Clients
        let mut told = false;
        while let Ok(ev) = events.try_recv() {
            told |= matches!(ev, Event::Error { .. });
        }
        assert!(told, "no Client was told the task had stopped");
        assert!(hub.stopped_tasks.lock().await.contains("the doomed task"), "the health view doesn't name it");
        // once it has run for a while the row goes (the timer `supervise` sets)
        hub.task_running("the doomed task").await;
        assert!(hub.stopped_tasks.lock().await.is_empty());
        task.abort();
    }
}
