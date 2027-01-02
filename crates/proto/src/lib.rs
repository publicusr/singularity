//! The Daemon↔Client protocol (ADR-0003, D27).
//!
//! Transport: a Unix socket in the user's runtime dir. Framing: a 4-byte big-endian length followed by a
//! JSON message. JSON keeps the wire debuggable; spectrum frames are small enough that it doesn't matter.
//!
//! Versioning: the first exchange is `Hello` → `Welcome` (or `Incompatible`). Bump [`PROTOCOL_VERSION`] on
//! any breaking change; additive changes (new optional fields, new variants the other side may ignore)
//! don't need a bump because unknown fields are ignored and unknown variants decode as `Unknown`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const PROTOCOL_VERSION: u32 = 1;
/// Upper bound for one frame; anything larger is a bug or an attack.
pub const MAX_FRAME: usize = 16 * 1024 * 1024;

/// Messages a Client sends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ClientMsg {
    Hello {
        protocol: u32,
        client: String,
        /// a Client in demo mode (D90): its stats come from the demo Listening log. Additive: older Clients leave it
        /// out, older Daemons ignore it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        demo: bool,
    },
    Ping { id: u64 },
    Command(Command),
    #[serde(other)]
    Unknown,
}

/// Messages the Daemon sends.
// Boxing the big variants (`Event::Playback`…) would change every construction and match site, and a message is
// short-lived; the JSON wire doesn't care about the enum's size.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum DaemonMsg {
    Welcome {
        protocol: u32,
        daemon_version: String,
        started_unix_ms: u64,
        /// which Engine this Daemon runs (#66; older Daemons ran Soloist)
        #[serde(default)]
        engine: EngineKind,
        /// the Client's Hello asked for demo mode and this Daemon runs it so (D90): its stats come from the demo log.
        /// A demo Client that isn't told (an older Daemon) shows no stats and refuses export and delete.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        demo: bool,
        /// to a demo Client only: the saved login's username, so it is redacted before the login is ready
        #[serde(default, skip_serializing_if = "String::is_empty")]
        account: String,
        /// this Daemon runs under systemd or launchd (#145): when it goes away, Clients leave starting the next one to
        /// the service manager for a few seconds. Older Daemons don't say: false (a Client starts one at once).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        service: bool,
    },
    Incompatible { protocol: u32, message: String },
    Pong { id: u64 },
    Event(Event),
    #[serde(other)]
    Unknown,
}

/// Things a Client asks the Daemon to do.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    /// Resume, or start playing a Spotify URI (track, album, playlist, …).
    Play { uri: Option<String> },
    Pause,
    TogglePlay,
    Next,
    Previous,
    Seek { position_ms: u64 },
    SetVolume { percent: u8 },
    /// The volume of a Connect device, playing or not (`Event::Devices` has the ids).
    SetDeviceVolume { device_id: String, percent: u8 },
    SetShuffle { enabled: bool },
    SetRepeat { mode: RepeatMode },
    AddToQueue { uri: String },
    /// Queue a track to play right after the current one.
    PlayNext { uri: String },
    /// Take a queued track out of the queue (`uid` picks the entry when the same track is queued twice).
    RemoveFromQueue { uri: String, uid: Option<String> },
    /// Remove everything the user queued (the context and autoplay continue).
    ClearQueue,
    /// Move a track the user queued, or one coming up from the context, to place `to` among the tracks of its own
    /// kind (0 = first of them). Autoplay tracks don't move.
    /// `into_queue`: a context song goes up into the user's queue, at place `to` among the queued songs (#50).
    MoveInQueue {
        uri: String,
        uid: Option<String>,
        to: usize,
        #[serde(default)]
        into_queue: bool,
    },
    /// Ask for a full snapshot (sent automatically after `Welcome`).
    GetState,
    /// Start the Spotify login (device-code flow); progress arrives as `Event::Catalogue`.
    Login,
    Logout,
    /// Fetch (or refresh) the Home feed; arrives as `Event::Home`.
    GetHome,
    /// Fetch the library sidebar; arrives as `Event::Library`.
    GetLibrary,
    /// Fetch a track list (playlist, album, `spotify:collection` for Liked Songs, or a show's episodes); arrives page
    /// by page as `Event::Tracks`. A show sends its newest episodes only; `MoreTracks` asks for the next ones.
    GetTracks { uri: String },
    /// The next pages of a show's episodes from `offset` (#59), as `Event::Tracks`.
    MoreTracks { uri: String, offset: u32 },
    /// Which show an episode belongs to (#59); answered by `Event::EpisodeShow`.
    FindShow { uri: String },
    /// Play a context starting at its `index`-th track (`track_uri` guards against the list having changed).
    PlayFrom { context_uri: String, index: u32, track_uri: Option<String> },
    /// Store the Soloist API key (keyring, else an owner-only file) and (re)start the Engine with it.
    /// Restart the Engine (Soloist, or the Spotify app): for a player that's stuck, or gone from Connect.
    RestartEngine,
    SetSoloistKey { key: String },
    /// Like or unlike a track; save/unsave an album; follow/unfollow an artist or playlist. Answered by `Event::Saved`.
    SetSaved { uri: String, saved: bool },
    /// Ask whether these are in the library (liked, saved, followed); answered by `Event::Saved`.
    CheckSaved { uris: Vec<String> },
    /// List Spotify Connect devices; arrives as `Event::Devices` (and again whenever they change).
    GetDevices,
    /// Move playback to another Connect device.
    Transfer { device_id: String },
    /// Start a Jam hosted on Singularity's own device (D64); answered by `Event::Jam`.
    StartJam,
    /// End the Jam this account runs, for everyone; answered by `Event::Jam { jam: None }`.
    EndJam,
    /// Search everything; arrives as `Event::Search`.
    Search { query: String },
    /// Fetch an artist page; arrives as `Event::Artist`.
    GetArtist { uri: String },
    /// Demo mode's Home (#128): a playlist's first page or an artist's page, looked at quietly (no toast if it fails, no
    /// further pages); answered by `Event::Peeked`.
    Peek { uri: String },
    /// Demo mode (#128): a demo Client shows this track as playing, so the demo Listening log may count its plays (it
    /// logs no others).
    ShownInDemo { uri: String },
    /// Fetch lyrics for a track (Spotify's, else LRCLIB's); arrives as `Event::Lyrics`. `words`: a Karaoke Widget is
    /// on screen, so LRCLIB is also asked for word timing when Spotify's lyrics only time lines (D67), and LRCLIB's own
    /// line-timed best match leads to one search for a word-timed version of the same song (Q183). Additive: older
    /// Daemons ignore it, older Clients leave it out.
    GetLyrics {
        uri: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        words: bool,
    },
    /// Ask for a health report; arrives as `Event::Health`.
    GetHealth,
    /// Exit so a newer `singularityd` can take over (sent by a Client that's newer than this Daemon).
    Shutdown,
    /// Start or stop receiving `Event::Spectrum` frames (the tap runs only while someone listens).
    Spectrum { on: bool },
    /// Start or stop receiving `Event::Scope` frames: the sound's own samples, for the oscilloscope (D96). Additive:
    /// older Daemons answer nothing, older Clients never ask.
    Scope { on: bool },
    /// The listening log, summed up; arrives as `Event::Listening` (also sent after every logged play).
    GetListening,
    /// Stats for a calendar period from the listening log; arrives as `Event::Stats`. (Ask again after an
    /// `Event::Listening`: that's when a new Play was logged.)
    GetStats { period: StatsPeriod },
    /// Write the listening log and the latest library backup to one JSON file in the Downloads folder (`Notice`).
    ExportLocalData,
    /// Delete the listening log and every library backup (the Client confirms first).
    DeleteLocalData,
    /// Create a playlist of your own at the top of the library (#51); answered by `Event::PlaylistCreated` and a
    /// fresh `Event::Library`. With `uris`, they're added to it straight away (#53: "New playlist" in the picker),
    /// answered by `Event::AddedToPlaylist` too.
    CreatePlaylist {
        name: String,
        #[serde(default)]
        uris: Vec<String>,
    },
    /// Delete one of your playlists (Spotify's "delete": it leaves your library); a fresh `Event::Library` follows,
    /// with it still there if Spotify refused (the Client confirms first).
    DeletePlaylist { uri: String },
    /// Rename and re-describe one of your playlists (#52); an empty description clears it. Answered by
    /// `Event::PlaylistEdited`.
    EditPlaylist { uri: String, name: String, description: String },
    /// Add tracks at the end of one of your playlists (`name` is its name, for the duplicate check); unless
    /// `anyway`, a playlist that already has them answers `AlreadyThere` instead. Answered by `Event::AddedToPlaylist`.
    AddToPlaylist {
        playlist: String,
        name: String,
        uris: Vec<String>,
        #[serde(default)]
        anyway: bool,
    },
    /// Take rows (by their uid) out of one of your playlists; answered by `Event::RemovedFromPlaylist`.
    RemoveFromPlaylist { playlist: String, uids: Vec<String> },
    /// A new cover for one of your playlists (#56): a square JPEG of at most 256 KB, base64; None puts back Spotify's
    /// mosaic. Answered by `Event::PlaylistCoverSet` (and a fresh `Event::Library`).
    SetPlaylistCover { playlist: String, jpeg: Option<String> },
    /// Move rows of one of your playlists (#55): to just before the row `before`, else just after `after`.
    /// Answered by `Event::MovedInPlaylist`.
    MoveInPlaylist {
        playlist: String,
        uids: Vec<String>,
        #[serde(default)]
        before: Option<String>,
        #[serde(default)]
        after: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

/// How an `AddToPlaylist` went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddOutcome {
    Added,
    /// the playlist already has them; nothing was added (ask, then send again with `anyway`)
    AlreadyThere,
    /// Spotify refused (an `Event::Error` says why)
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatMode {
    #[default]
    Off,
    Context,
    Track,
}

/// Things the Daemon tells Clients.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum Event {
    /// Full playback snapshot; Clients replace their copy.
    Playback(PlaybackState),
    /// Engine health/status changes (starting, needs pairing, ready, error…).
    Engine(EngineStatus),
    /// Catalogue (private API) session status.
    Catalogue(CatalogueStatus),
    /// The Home feed, Shelf by Shelf.
    Home(HomeFeed),
    /// The library sidebar: Liked Songs, playlists (folders flattened with a depth), albums, artists.
    Library(Library),
    /// One page of a track list; pages arrive in order until `offset + tracks.len() == total`.
    Tracks(TrackPage),
    /// What the Engine is streaming right now (from Soloist's verbose log).
    Stream(StreamInfo),
    /// How well the stream keeps up: the Engine's download speed and its recent stalls (#45).
    Delivery(Delivery),
    /// Whether things are in the library, as Spotify says (after `SetSaved` this is the truth to settle on: on a
    /// failure it carries the old value back).
    Saved { entries: Vec<SavedFlag> },
    /// The account's Connect devices. (A struct variant: the tagged encoding can't hold a bare list.)
    Devices { devices: Vec<Device> },
    /// The account's Jam (D64), or none; sent again whenever it changes (a guest joins or leaves, it ends).
    Jam { jam: Option<Jam> },
    /// Search results (answer to `Search`).
    Search(SearchResults),
    /// An artist page (answer to `GetArtist`).
    Artist(ArtistPage),
    /// Lyrics for a track (answer to `GetLyrics`); `lines` is empty when there are none.
    Lyrics(Lyrics),
    /// Answer to `GetHealth`.
    Health(Health),
    /// Something worth telling the user that isn't an error.
    Notice { message: String },
    /// One frame of audio analysis (~30 Hz while audio plays), only to Clients that asked for it.
    Spectrum(SpectrumFrame),
    /// One frame of samples (~30 Hz while audio plays), only to Clients that asked for it with `Scope`.
    Scope(ScopeFrame),
    /// A command was refused or failed.
    Error { message: String },
    /// macOS: the audio Widgets hear only silence from `player` ("Soloist", "the Spotify app") because the terminal
    /// isn't allowed "System Audio Recording Only" (#85, Q197). Once per Daemon start. Older Clients skip it.
    NoAudioPermission { player: String },
    /// The listening log, summed up (answer to `GetListening`, and after every logged play).
    Listening(ListeningSummary),
    /// Stats for one period (answer to `GetStats`).
    Stats(Stats),
    /// A playlist was created (answer to `CreatePlaylist`; the Client that asked opens it).
    PlaylistCreated { uri: String, name: String },
    /// A playlist's name and description were saved (`ok`), or Spotify refused them (the Client that asked rolls
    /// back; the others ignore it).
    PlaylistEdited { uri: String, name: String, description: String, ok: bool },
    /// The answer to `AddToPlaylist` (and to `CreatePlaylist` with tracks).
    AddedToPlaylist { playlist: String, name: String, uris: Vec<String>, outcome: AddOutcome },
    /// The answer to `RemoveFromPlaylist`: gone (`ok`), or Spotify refused (the Client that asked puts them back).
    RemovedFromPlaylist { playlist: String, uids: Vec<String>, ok: bool },
    /// The answer to `SetPlaylistCover`.
    PlaylistCoverSet { playlist: String, ok: bool },
    /// The answer to `MoveInPlaylist` (the Client that asked moves them back if not `ok`).
    MovedInPlaylist { playlist: String, uids: Vec<String>, ok: bool },
    /// The answer to `FindShow`: the episode's show.
    EpisodeShow { episode: String, show: Link },
    /// The answer to `Peek`: a playlist's first page or an artist's page; neither when it failed.
    Peeked { uri: String, tracks: Option<TrackPage>, artist: Option<ArtistPage> },
    /// `GetTracks` or `GetArtist` for `uri` failed (an `Error` just before it says why): nothing more of it is coming.
    /// Older Clients skip it.
    PageFailed { uri: String },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PlaybackState {
    pub status: PlayStatus,
    pub item: Option<Item>,
    pub context_uri: Option<String>,
    pub context_name: Option<String>,
    /// Position anchor: `position_ms` at `timestamp_ms` (Unix ms), advancing at `speed` (0 when paused).
    pub position_ms: u64,
    pub timestamp_ms: u64,
    pub speed: f32,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub queue: Vec<QueueEntry>,
}

impl PlaybackState {
    /// Interpolated position at `now_ms` (Unix ms), clamped to the item's duration.
    pub fn position_at(&self, now_ms: u64) -> u64 {
        let elapsed = now_ms.saturating_sub(self.timestamp_ms) as f64 * self.speed as f64;
        let pos = self.position_ms as f64 + elapsed;
        let max = self.item.as_ref().map(|i| i.duration_ms).filter(|d| *d > 0).unwrap_or(u64::MAX);
        (pos.max(0.0) as u64).min(max)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayStatus {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Item {
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub cover_url: Option<String>,
    pub duration_ms: u64,
    pub explicit: bool,
    /// the artists' URIs, parallel to `artists` (for links)
    #[serde(default)]
    pub artist_uris: Vec<String>,
    #[serde(default)]
    pub album_uri: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueueEntry {
    pub item: Item,
    /// `context`, `queue` or `autoplay`.
    pub source: String,
    /// the player's id for this entry (tells apart the same track queued twice)
    #[serde(default)]
    pub uid: String,
}

/// Which Engine a Daemon runs (D51), so Clients set it up and describe it the right way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EngineKind {
    #[default]
    Soloist,
    /// the official Spotify app, driven over Connect
    SpotifyApp,
    /// librespot inside the Daemon (D52), driven over Connect like the app
    Librespot,
    /// `--fake-engine` (tests, UI work)
    Fake,
    #[serde(other)]
    Unknown,
}

impl EngineKind {
    /// Played over Spotify Connect (the app, librespot): set up and described alike.
    pub fn via_connect(self) -> bool {
        matches!(self, EngineKind::SpotifyApp | EngineKind::Librespot)
    }

    /// Can this Engine play lossless? (librespot can't: Spotify keeps lossless to its own players)
    pub fn lossless(self) -> bool {
        self != EngineKind::Librespot
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum EngineStatus {
    NotConfigured { reason: String },
    Starting,
    /// Running, but no Spotify Connect session yet: pick the device on a phone once.
    NeedsPairing { device_name: String },
    Ready { device_name: String, active: bool, version: String, expires_in_days: Option<u32> },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CatalogueStatus {
    LoggedOut,
    /// Open `url` (or go to spotify.com/pair) and enter `code`.
    LoginPending { url: String, code: String },
    Connecting,
    Ready { username: String, country: String, premium: bool },
    /// The private API is unreachable or changed; playback keeps working.
    Unavailable { message: String },
}

/// The Catalogue's `Unavailable` message when, logging in again, it couldn't read the saved login (a keyring that
/// didn't answer): not a network problem.
pub const NO_SAVED_LOGIN: &str = "couldn't read the saved Spotify login; trying again";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct HomeFeed {
    pub fetched_unix_ms: u64,
    pub shelves: Vec<Shelf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    /// the section's id on Spotify (`spotify:section:…`), when it has one. Additive: older Daemons leave it out.
    /// (D90's first demo mode hid personal Shelves by it; demo Home is now built from the Demo set, #128.)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub title: String,
    /// `shortcuts` (the grid at the top), `shelf` (a regular row) or `feed` (the endless tail)
    pub kind: String,
    pub cards: Vec<Card>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub uri: String,
    pub name: String,
    pub subtitle: String,
    pub image_url: Option<String>,
    /// `album`, `playlist`, `artist`, `episode`, `show` or `other`
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Library {
    pub items: Vec<LibraryItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryItem {
    pub uri: String,
    pub name: String,
    pub subtitle: String,
    /// `liked`, `playlist`, `folder`, `album`, `artist`, `show` or `other`
    pub kind: String,
    pub image_url: Option<String>,
    /// nesting inside folders (0 = top level)
    pub depth: u8,
    /// a playlist you own (you can edit or delete it)
    #[serde(default)]
    pub own: bool,
    /// who made it, each name whole (#56): an album's artists, a playlist's owner, a show's publisher, a book's
    /// authors. Empty where there's no one (Liked Songs, an artist, a folder) or the Daemon doesn't know.
    #[serde(default)]
    pub authors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackPage {
    /// the list this page belongs to (as requested)
    pub uri: String,
    pub offset: u32,
    pub total: u32,
    pub tracks: Vec<TrackRow>,
    /// only on the first page
    #[serde(default)]
    pub header: Option<ListHeader>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TrackRow {
    pub uri: String,
    pub name: String,
    pub artists: Vec<String>,
    pub album: String,
    /// when it was added to the list (ISO 8601), for playlists and Liked Songs
    pub added_at: Option<String>,
    pub duration_ms: u64,
    pub playable: bool,
    /// the artists' URIs, parallel to `artists` (for links)
    #[serde(default)]
    pub artist_uris: Vec<String>,
    #[serde(default)]
    pub album_uri: Option<String>,
    /// a playlist row's own id (a song can be in a playlist twice): what removing and moving name (#54, #55)
    #[serde(default)]
    pub uid: Option<String>,
    /// an episode's progress, as Spotify keeps it (#59); `added_at` is then its release date
    #[serde(default)]
    pub progress: Option<Progress>,
    /// the song's album cover, where the list says (playlists, Liked Songs): demo mode's Home builds album Cards from
    /// the Demo playlists' songs (#128). Additive: older Daemons leave it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

/// How far into an episode you are (Spotify's `playedState`; marks can't be set from here).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Progress {
    pub position_ms: u64,
    pub done: bool,
}

/// What a track list is, shown above it (sent with the first page).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ListHeader {
    /// "Album · 2023 · Fixture Records", "Playlist · Nova Drift · 1 234 likes"
    pub subtitle: String,
    /// the album's artists (for links)
    pub artists: Vec<Link>,
    pub cover_url: Option<String>,
    /// a playlist's description, as plain text (#52)
    #[serde(default)]
    pub description: String,
    /// an audiobook (#62): a show whose rows are chapters
    #[serde(default)]
    pub book: bool,
}

/// What a Client says when the Engine can't play audiobooks (D57: librespot is refused chapter keys).
pub const AUDIOBOOKS_NEED: &str = "Audiobooks need Soloist or the Spotify app: switch the player in Settings";

/// A name that opens something.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Link {
    pub name: String,
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SavedFlag {
    pub uri: String,
    pub saved: bool,
}

/// A Jam: Spotify's shared listening session, hosted by one Connect device (D64).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Jam {
    pub session_id: String,
    /// this account runs it (may end it); otherwise it joined someone else's
    pub owner: bool,
    /// the hosting device's name, when it is on the account's Connect list
    pub host: Option<String>,
    /// the host is Singularity's own Engine
    pub host_is_engine: bool,
    /// `https://open.spotify.com/socialsession/<token>`: the invitation itself (only the owner gets one)
    pub invite: Option<String>,
    /// guests may only add to the queue
    pub queue_only: bool,
    pub members: Vec<JamMember>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct JamMember {
    pub id: String,
    pub name: String,
    /// the one who runs the Jam
    pub owner: bool,
    pub listening: bool,
}

/// A Spotify Connect device.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    /// `computer`, `smartphone`, `speaker`, `tv`, `tablet`, …
    pub kind: String,
    /// playing (or paused) on this one right now
    pub active: bool,
    /// 0–100, when it has a volume
    pub volume: Option<u8>,
    /// this is Singularity's own Engine
    pub is_engine: bool,
}

/// What a search found, by type (each list in Spotify's relevance order).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SearchResults {
    pub query: String,
    /// the best matches across types
    pub top: Vec<Card>,
    pub tracks: Vec<TrackRow>,
    pub artists: Vec<Card>,
    pub albums: Vec<Card>,
    pub playlists: Vec<Card>,
    pub podcasts: Vec<Card>,
    /// episodes (#61), as rows: the show as their artist, Spotify's progress
    #[serde(default)]
    pub episodes: Vec<TrackRow>,
    /// audiobooks (#62): shows that are books, "Audiobook · authors · Spotify's access line"
    #[serde(default)]
    pub audiobooks: Vec<Card>,
    /// the search failed, and why (everything else is empty)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// An artist page: header, popular tracks, and Shelves of releases and related artists.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ArtistPage {
    pub uri: String,
    pub name: String,
    pub monthly_listeners: Option<u64>,
    pub image_url: Option<String>,
    pub top_tracks: Vec<TrackRow>,
    pub shelves: Vec<Shelf>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StreamInfo {
    /// `flac`, `vorbis`, …
    pub codec: String,
    /// nominal bitrate, bits/s
    pub bitrate: u32,
    /// the file's measured average, bits/s (when Soloist reports it)
    pub average_bitrate: Option<u32>,
    pub sample_rate: u32,
    /// what Soloist decodes to, e.g. `32-bit-float-pcm`
    pub sample_format: String,
}

impl StreamInfo {
    pub fn lossless(&self) -> bool {
        self.codec.eq_ignore_ascii_case("flac")
    }
}

/// How well the Engine's stream keeps up (#45), from its own measurements.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Delivery {
    /// the latest download speed, kB/s, and when it was measured (Unix ms)
    pub bandwidth_kbps: Option<u32>,
    pub measured_ms: u64,
    /// when playback ran dry recently (Unix ms, the last two minutes)
    pub stalls_ms: Vec<u64>,
}

impl Delivery {
    /// Stalls in the minute before `now_ms`.
    pub fn stalls_last_minute(&self, now_ms: u64) -> usize {
        self.stalls_ms.iter().filter(|t| now_ms.saturating_sub(**t) <= 60_000).count()
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Lyrics {
    pub uri: String,
    /// lines carry start times
    pub synced: bool,
    pub lines: Vec<LyricLine>,
    /// where they came from, for the credit line ("Musixmatch", "LRCLIB")
    pub source: String,
    /// why there are none, when `lines` is empty ("no lyrics on Spotify or LRCLIB")
    #[serde(default)]
    pub missing: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LyricLine {
    pub start_ms: u64,
    pub text: String,
    /// when each word is sung, when the source says so (LRCLIB's word-synced Lyricsfile, enhanced LRC); empty: only
    /// the line is timed (the Karaoke Widget lights it whole). Additive: older Clients ignore it, older Daemons
    /// leave it out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<LyricWord>,
}

/// One timed piece of a line: a word, or a syllable of one.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LyricWord {
    pub start_ms: u64,
    /// when it ends, if the source says
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<u64>,
    /// as the source has it, spacing included: "Hello " is a word, "beau" then "ti" are pieces of one
    pub text: String,
}

/// The local listening log, summed up for the listening Pane. Days are local calendar days.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ListeningSummary {
    /// minutes listened per day, oldest first, the last one today (`LISTENING_DAYS` of them)
    pub minutes: Vec<u32>,
    /// weekday of the last day (0 = Monday), so a heatmap can line its columns up by week
    pub today_weekday: u8,
    pub hours_this_year: f32,
    /// the artist with the most listening time this year
    pub top_artist: Option<String>,
    /// days in a row with any listening, up to today (or yesterday, if nothing yet today)
    pub streak_days: u32,
    /// plays in the whole log
    pub plays: u64,
    /// plays today
    #[serde(default)]
    pub plays_today: u32,
    /// the newest library backup, when some of its lists didn't come back whole (#144); `None`: it was whole, or
    /// there's none. Additive: older Daemons leave it out, older Clients ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_short: Option<BackupShort>,
}

/// The lists in the newest library backup that didn't come back whole (Settings shows one line about them).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct BackupShort {
    /// Liked Songs and owned playlists that came back short
    pub lists: u32,
    /// how many of them kept their last whole copy beside the newest backup's short one (the rest are saved marked incomplete)
    pub kept: u32,
}

/// A calendar period in local time (weeks start on Monday), for stats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatsPeriod {
    #[default]
    Week,
    Month,
    Year,
    All,
}

impl StatsPeriod {
    pub const ALL: [StatsPeriod; 4] = [StatsPeriod::Week, StatsPeriod::Month, StatsPeriod::Year, StatsPeriod::All];

    pub fn label(self) -> &'static str {
        match self {
            StatsPeriod::Week => "This week",
            StatsPeriod::Month => "This month",
            StatsPeriod::Year => "This year",
            StatsPeriod::All => "All time",
        }
    }

    /// The label when space is short.
    pub fn short(self) -> &'static str {
        match self {
            StatsPeriod::Week => "Week",
            StatsPeriod::Month => "Month",
            StatsPeriod::Year => "Year",
            StatsPeriod::All => "All",
        }
    }
}

/// The listening log for one period: a live "Wrapped". Rankings go by minutes, then plays.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Stats {
    pub period: StatsPeriod,
    /// the local days covered, as days since 1970-01-01 (the first is the period's start, the last today)
    pub from_day: i64,
    pub to_day: i64,
    pub minutes: u32,
    pub plays: u32,
    /// days in a row with a Play, up to today (or yesterday), and the longest run in the period
    pub streak_days: u32,
    pub longest_streak_days: u32,
    /// minutes listened per local hour of the day (24)
    pub by_hour: Vec<u32>,
    pub top_artists: Vec<StatsRow>,
    pub top_tracks: Vec<StatsRow>,
    pub top_albums: Vec<StatsRow>,
}

/// One ranked artist, track or album.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StatsRow {
    pub name: String,
    /// its own link, when the log has it (plays before 2026-10-18 lack album and artist links)
    pub uri: Option<String>,
    /// a track of it, to find the link through when `uri` is missing (and what a track row plays)
    pub track_uri: String,
    /// the artist, for tracks and albums
    pub subtitle: String,
    pub minutes: u32,
    pub plays: u32,
    /// tracks: plays in the whole log ("played N times")
    pub all_time_plays: u32,
}

/// How many days `ListeningSummary::minutes` covers: 26 weeks.
pub const LISTENING_DAYS: usize = 182;

/// What the Daemon knows about its own health (the rest comes from the status events).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Health {
    /// where the Soloist key lives: `keyring`, a file path, or `missing`
    pub soloist_key: String,
    /// where the Spotify login lives: `keyring`, a file path, or `missing`
    pub spotify_login: String,
    /// the PipeWire output the Engine plays to, if it's playing
    pub audio_output: Option<String>,
    /// days until this Soloist build expires (the Daemon updates it well before)
    pub engine_expires_in_days: Option<u32>,
    /// when the installed Soloist build was published (`2026-10-16`)
    #[serde(default)]
    pub engine_build: Option<String>,
    /// programs the Daemon needs on this OS but couldn't find at fixed system locations (`tar`, `pactl`…)
    #[serde(default)]
    pub missing_tools: Vec<String>,
    /// background tasks that stopped and haven't been back for a while: MPRIS, the audio tap, the listening log…
    /// (A1; the Daemon starts them again, and a name disappears once one has run for a while)
    #[serde(default)]
    pub stopped_tasks: Vec<String>,
    /// the Daemon's open file descriptors and its soft limit (#203: sockets it leaked used them all up)
    #[serde(default)]
    pub open_files: Option<(u64, u64)>,
}

/// What the AudioTap heard in the last ~33 ms. `bands`, `level` and `vu` are relative to the track's own recent
/// loudness (automatic gain), so Visuals look the same at any volume; the `out_*` meters follow the volume.
/// All values 0–255.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct SpectrumFrame {
    /// log-spaced bands, 35 Hz → 16 kHz, smoothed (fast rise, slow fall)
    pub bands: Vec<u8>,
    /// overall loudness
    pub level: u8,
    /// left/right peak meters
    pub vu: [u8; 2],
    /// an onset (beat) starts in this frame
    pub beat: bool,
    /// the real output level, without the automatic gain (so it follows the volume): loudness, left/right peaks,
    /// and bass / mid / treble, each on a fixed 60 dB scale ending at full scale
    #[serde(default)]
    pub out_level: u8,
    #[serde(default)]
    pub out_vu: [u8; 2],
    #[serde(default)]
    pub out_bands: [u8; 3],
}

/// Sample pairs a second in the `ScopeFrame`s: half the tap's 44.1 kHz.
pub const SCOPE_RATE: u32 = 22_050;
/// Sample pairs in a `ScopeFrame`: 30 frames a second.
pub const SCOPE_HOP: usize = SCOPE_RATE as usize / 30;

/// What the AudioTap heard in the last ~33 ms, sample by sample (D96): interleaved stereo at `SCOPE_RATE`, 8 bits each,
/// levelled by the track's recent peak so the picture looks the same at any volume. As base64 on the wire (~2 KB).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ScopeFrame {
    /// counts up by one a frame: a gap means a frame was dropped on the way
    pub seq: u32,
    #[serde(with = "samples_base64")]
    pub samples: Vec<i8>,
}

/// Samples as a base64 string: a JSON list of numbers would be more than twice as long.
mod samples_base64 {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn serialize<S: Serializer>(v: &[i8], s: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(v.len().div_ceil(3) * 4);
        for c in v.chunks(3) {
            let b = |i: usize| c.get(i).map_or(0, |x| *x as u8 as u32);
            let n = b(0) << 16 | b(1) << 8 | b(2);
            for k in 0..4 {
                out.push(if k <= c.len() { ABC[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
            }
        }
        s.serialize_str(&out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<i8>, D::Error> {
        let text = String::deserialize(d)?;
        let mut out = Vec::with_capacity(text.len() / 4 * 3);
        let (mut n, mut bits) = (0u32, 0);
        for c in text.trim_end_matches('=').bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return Err(D::Error::custom("samples that aren't base64")),
            };
            n = n << 6 | v as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((n >> bits) as u8 as i8);
            }
        }
        Ok(out)
    }
}

/// Where the Daemon listens: `daemon.sock` in the App folders' socket folder, `$XDG_RUNTIME_DIR/singularity` (falls
/// back to /tmp/singularity-$UID/singularity); `SINGULARITY_SOCKET` names another.
pub fn socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("SINGULARITY_SOCKET") {
        return PathBuf::from(p);
    }
    singularity_config::app_folders::socket_dir().join("daemon.sock")
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Write one frame.
pub async fn write_msg<W: AsyncWriteExt + Unpin, T: Serialize>(w: &mut W, msg: &T) -> std::io::Result<()> {
    let body = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
    if body.len() > MAX_FRAME {
        return Err(std::io::Error::other("frame too large"));
    }
    w.write_all(&(body.len() as u32).to_be_bytes()).await?;
    w.write_all(&body).await?;
    w.flush().await
}

/// Read one frame. `Ok(None)` means the peer closed the connection cleanly.
pub async fn read_msg<R: AsyncReadExt + Unpin, T: for<'de> Deserialize<'de>>(r: &mut R) -> std::io::Result<Option<T>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_FRAME {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).await?;
    serde_json::from_slice(&body).map(Some).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn frames_round_trip() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let msg = ClientMsg::Command(Command::Seek { position_ms: 42_000 });
        write_msg(&mut a, &msg).await.unwrap();
        let got: ClientMsg = read_msg(&mut b).await.unwrap().unwrap();
        assert_eq!(got, msg);
    }

    /// The welcome round-trips; an older Daemon's still decodes, its word on the Soloist VM (Q94, gone with the VM:
    /// Q189) skipped, and an older Client skips what it doesn't know.
    #[tokio::test]
    async fn the_welcome_round_trips_and_older_ones_decode() {
        let (mut a, mut b) = tokio::io::duplex(1024);
        let msg = DaemonMsg::Welcome { protocol: PROTOCOL_VERSION, daemon_version: "1".into(), started_unix_ms: 5, engine: EngineKind::Soloist, demo: false, account: String::new(), service: true };
        write_msg(&mut a, &msg).await.unwrap();
        let got: DaemonMsg = read_msg(&mut b).await.unwrap().unwrap();
        assert_eq!(got, msg);
        let old: DaemonMsg = serde_json::from_str(r#"{"t":"welcome","protocol":1,"daemon_version":"1","started_unix_ms":5,"engine":"soloist","soloist_in_vm":true}"#).unwrap();
        assert!(matches!(old, DaemonMsg::Welcome { demo: false, service: false, .. }), "{old:?}: an older Daemon confirms no demo mode, and no service");
        #[derive(Deserialize)]
        #[serde(tag = "t", rename_all = "snake_case")]
        #[allow(dead_code)]
        enum OldDaemonMsg {
            Welcome { protocol: u32, daemon_version: String, started_unix_ms: u64, engine: EngineKind },
        }
        let OldDaemonMsg::Welcome { engine, .. } = serde_json::from_str(&serde_json::to_string(&msg).unwrap()).unwrap();
        assert_eq!(engine, EngineKind::Soloist);
    }

    /// #144: a summary from an older Daemon (no `backup_short`) still decodes, and a whole backup's `None` isn't sent.
    #[test]
    fn a_summary_without_a_backup_note_decodes_and_none_is_left_out() {
        let old: Event = serde_json::from_str(r#"{"ev":"listening","minutes":[1],"today_weekday":2,"hours_this_year":1.5,"top_artist":null,"streak_days":1,"plays":3}"#).unwrap();
        let Event::Listening(s) = old else { panic!("{old:?}") };
        assert_eq!((s.plays, &s.backup_short), (3, &None));
        let json = serde_json::to_string(&Event::Listening(s.clone())).unwrap();
        assert!(!json.contains("backup_short"), "{json}");
        let short = ListeningSummary { backup_short: Some(BackupShort { lists: 2, kept: 1 }), ..s };
        let back: Event = serde_json::from_str(&serde_json::to_string(&Event::Listening(short.clone())).unwrap()).unwrap();
        assert_eq!(back, Event::Listening(short));
    }

    #[test]
    fn unknown_variants_do_not_break_old_peers() {
        let m: DaemonMsg = serde_json::from_str(r#"{"t":"something_new","x":1}"#).unwrap();
        assert_eq!(m, DaemonMsg::Unknown);
        let c: Command = serde_json::from_str(r#"{"cmd":"teleport"}"#).unwrap();
        assert_eq!(c, Command::Unknown);
    }

    /// `page_failed` as it goes over the socket; a peer that doesn't know an event reads it as `Unknown`.
    #[test]
    fn a_failed_page_names_itself_and_an_unknown_event_is_skipped() {
        let m = DaemonMsg::Event(Event::PageFailed { uri: "spotify:playlist:p".into() });
        let json = serde_json::to_string(&m).unwrap();
        assert!(json.contains(r#""ev":"page_failed""#) && json.contains(r#""uri":"spotify:playlist:p""#), "{json}");
        assert_eq!(serde_json::from_str::<DaemonMsg>(&json).unwrap(), m);
        let newer: DaemonMsg = serde_json::from_str(&json.replace("page_failed", "page_exploded")).unwrap();
        assert_eq!(newer, DaemonMsg::Event(Event::Unknown));
    }

    /// D96: every sample value comes back, whatever the length; older peers skip the command and the event.
    #[test]
    fn scope_frames_round_trip_and_older_peers_skip_them() {
        for n in [0usize, 1, 2, 3, 4, 255, 2 * SCOPE_HOP] {
            let e = Event::Scope(ScopeFrame { seq: 7, samples: (0..n).map(|i| i as u8 as i8).collect() });
            let json = serde_json::to_string(&e).unwrap();
            assert_eq!(serde_json::from_str::<Event>(&json).unwrap(), e);
            assert!(json.len() < 60 + n * 4 / 3 + 4, "{} bytes for {n} samples", json.len());
        }
        assert!(serde_json::from_str::<Event>(r#"{"ev":"scope","seq":1,"samples":"a?=="}"#).is_err());
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "cmd", rename_all = "snake_case")]
        enum OldCommand {
            Spectrum { on: bool },
            #[serde(other)]
            Unknown,
        }
        let json = serde_json::to_string(&Command::Scope { on: true }).unwrap();
        assert_eq!(serde_json::from_str::<OldCommand>(&json).unwrap(), OldCommand::Unknown);
        let json = serde_json::to_string(&Command::Spectrum { on: true }).unwrap();
        assert_eq!(serde_json::from_str::<OldCommand>(&json).unwrap(), OldCommand::Spectrum { on: true });
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(tag = "ev", rename_all = "snake_case")]
        enum OldEvent {
            #[serde(other)]
            Unknown,
        }
        let json = serde_json::to_string(&Event::Scope(ScopeFrame { seq: 1, samples: vec![1, -1] })).unwrap();
        assert_eq!(serde_json::from_str::<OldEvent>(&json).unwrap(), OldEvent::Unknown);
    }

    #[test]
    fn position_interpolates_and_clamps() {
        let s = PlaybackState {
            position_ms: 10_000,
            timestamp_ms: 1_000,
            speed: 1.0,
            item: Some(Item { duration_ms: 12_000, ..Default::default() }),
            ..Default::default()
        };
        assert_eq!(s.position_at(2_000), 11_000);
        assert_eq!(s.position_at(60_000), 12_000);
        let paused = PlaybackState { speed: 0.0, ..s };
        assert_eq!(paused.position_at(60_000), 10_000);
    }

    #[test]
    fn list_carrying_events_encode() {
        // internally tagged enums can't hold a bare sequence; this caught Devices once
        let e = Event::Devices { devices: vec![Device::default()] };
        let back: Event = serde_json::from_str(&serde_json::to_string(&e).unwrap()).unwrap();
        assert_eq!(back, e);
    }
}
