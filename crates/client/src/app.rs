//! Client state and input. Rendering lives in `ui`; the connection in `conn`.
//! Every interactive element registers a hit-box while drawing, so the mouse works everywhere.

use crate::covers::Covers;
use crate::gesture::{Clicked, Gesture, Held};
use crate::gfx::Kitty;
use crate::home::{CardId, CardRef, HomeView};
use crate::layout::{Node, PaneId, Widget};
use crate::meters::Meters;
use crate::visual::BlackHole;
use crate::visual::well::Hole;
use crate::scrub::{Bar, Scrub};
use crate::sidebar::Sidebar;
use crate::tracks::{Col, TrackView};
use std::collections::HashMap;
use crate::theme::Theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use singularity_proto::{CatalogueStatus, Command, EngineStatus, HomeFeed, PlaybackState};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Connecting,
    Connected { version: String },
    Incompatible(String),
}

/// How long a pressed play/pause is shown before the player has said so.
const PLAY_HOLD: Duration = Duration::from_millis(1500);

/// What "Delete listening data" says before it deletes: everything it removes (#175, Q203).
const DELETE_HINT: &str = "Again within 10 s deletes the log, every backup, the library copy and the demo stats";

/// Everything a user can do. The palette lists these; keys and buttons trigger them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    TogglePlay,
    Next,
    Previous,
    SeekForward,
    SeekBack,
    SeekForwardFine,
    SeekBackFine,
    VolumeUp,
    VolumeDown,
    Shuffle,
    Repeat,
    Like,
    NextVariant,
    PickDesign,
    PickTheme,
    SaveLayout,
    NewPlaylist,
    EditPlaylist,
    DeletePlaylist,
    AddPlayingToPlaylist,
    ChangeCover,
    ToggleIdle,
    IdlePreview,
    ToggleNotifications,
    Login,
    Logout,
    RestartEngine,
    RefreshHome,
    GoHome,
    ShowLibrary,
    ShowQueue,
    Back,
    Forward,
    Search,
    Filter,
    SortTitle,
    SortArtist,
    SortAlbum,
    SortAdded,
    SortDuration,
    NextLook,
    Devices,
    Jam,
    ClearQueue,
    Health,
    Stats,
    Settings,
    ExportListening,
    DeleteListening,
    Setup,
    FocusNext,
    ReplaceWidget,
    SplitLeft,
    SplitRight,
    SplitUp,
    SplitDown,
    ClosePane,
    Arrange,
    NewDesign,
    DiscardNewDesign,
    DeleteDesign,
    UndoLayout,
    RedoLayout,
    Palette,
    Help,
    Quit,
}

impl Action {
    /// Not offered (and their keys do nothing) while a New design… is built (#42): each would swap or save the Design
    /// under the build. Done names it.
    pub const NOT_WHILE_BUILDING: [Action; 3] = [Action::PickDesign, Action::SaveLayout, Action::DeleteDesign];

    pub const ALL: [Action; 66] = [
        Action::TogglePlay,
        Action::Next,
        Action::Previous,
        Action::SeekForward,
        Action::SeekBack,
        Action::SeekForwardFine,
        Action::SeekBackFine,
        Action::VolumeUp,
        Action::VolumeDown,
        Action::Shuffle,
        Action::Repeat,
        Action::Like,
        Action::NextVariant,
        Action::PickDesign,
        Action::PickTheme,
        Action::SaveLayout,
        Action::NewPlaylist,
        Action::EditPlaylist,
        Action::DeletePlaylist,
        Action::AddPlayingToPlaylist,
        Action::ChangeCover,
        Action::ToggleIdle,
        Action::IdlePreview,
        Action::ToggleNotifications,
        Action::Login,
        Action::Logout,
        Action::RestartEngine,
        Action::RefreshHome,
        Action::GoHome,
        Action::ShowLibrary,
        Action::ShowQueue,
        Action::Back,
        Action::Forward,
        Action::Search,
        Action::Filter,
        Action::SortTitle,
        Action::SortArtist,
        Action::SortAlbum,
        Action::SortAdded,
        Action::SortDuration,
        Action::NextLook,
        Action::Devices,
        Action::Jam,
        Action::ClearQueue,
        Action::Health,
        Action::Stats,
        Action::Settings,
        Action::ExportListening,
        Action::DeleteListening,
        Action::Setup,
        Action::FocusNext,
        Action::ReplaceWidget,
        Action::SplitLeft,
        Action::SplitRight,
        Action::SplitUp,
        Action::SplitDown,
        Action::ClosePane,
        Action::Arrange,
        Action::NewDesign,
        Action::DiscardNewDesign,
        Action::DeleteDesign,
        Action::UndoLayout,
        Action::RedoLayout,
        Action::Palette,
        Action::Help,
        Action::Quit,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Action::TogglePlay => "Play / pause",
            Action::Next => "Next track",
            Action::Previous => "Previous track",
            Action::SeekForward => "Seek forward 5 s",
            Action::SeekBack => "Seek back 5 s",
            Action::SeekForwardFine => "Seek forward 1 s",
            Action::SeekBackFine => "Seek back 1 s",
            Action::VolumeUp => "Volume up",
            Action::VolumeDown => "Volume down",
            Action::Shuffle => "Toggle shuffle",
            Action::Repeat => "Cycle repeat",
            Action::Like => "Like / unlike",
            Action::NextVariant => "Next theme",
            Action::PickDesign => "Pick a design",
            Action::PickTheme => "Pick a theme",
            Action::SaveLayout => "Save design as…",
            Action::NewPlaylist => "New playlist…",
            Action::EditPlaylist => "Edit playlist details…",
            Action::DeletePlaylist => "Delete playlist…",
            Action::AddPlayingToPlaylist => "Add song to playlist…",
            Action::ChangeCover => "Change playlist cover…",
            Action::ToggleIdle => "Idle takeover on / off",
            Action::IdlePreview => "Idle takeover now",
            Action::ToggleNotifications => "Track notifications on / off",
            Action::Login => "Log in to Spotify",
            Action::Logout => "Log out of Spotify",
            Action::RestartEngine => "Restart the player",
            Action::RefreshHome => "Refresh Home",
            Action::GoHome => "Go to Home",
            Action::ShowLibrary => "Your Library",
            Action::ShowQueue => "Queue",
            Action::Back => "Back",
            Action::Forward => "Forward",
            Action::Search => "Search",
            Action::Filter => "Filter this list",
            Action::SortTitle => "Sort by title",
            Action::SortArtist => "Sort by artist",
            Action::SortAlbum => "Sort by album",
            Action::SortAdded => "Sort by date added",
            Action::SortDuration => "Sort by length",
            Action::NextLook => "Swap widget / next look",
            Action::ClearQueue => "Clear the queue",
            Action::Devices => "Play on another device",
            Action::Jam => "Start or end a Jam",
            Action::Health => "Health check",
            Action::Stats => "Listening stats",
            Action::Settings => "Settings",
            Action::ExportListening => "Export listening data",
            Action::DeleteListening => "Delete listening data…",
            Action::Setup => "Run setup",
            Action::FocusNext => "Focus next pane",
            Action::ReplaceWidget => "Replace widget…",
            Action::SplitLeft => "Split left",
            Action::SplitRight => "Split right",
            Action::SplitUp => "Split up",
            Action::SplitDown => "Split down",
            Action::ClosePane => "Close pane",
            Action::Arrange => "Arrange",
            Action::NewDesign => "New design…",
            Action::DiscardNewDesign => "Discard new design",
            Action::DeleteDesign => "Delete design…",
            Action::UndoLayout => "Undo layout",
            Action::RedoLayout => "Redo layout",
            Action::Palette => "Command palette",
            Action::Help => "Help",
            Action::Quit => "Quit",
        }
    }
    /// Plain words that also find the action in the palette (the label alone isn't all people type).
    pub fn keywords(self) -> &'static str {
        match self {
            Action::NextVariant => "palette colours colors cycle",
            Action::PickDesign => "layout colours colors look",
            Action::PickTheme => "palette colours colors",
            Action::SaveLayout => "layout keep",
            Action::ReplaceWidget => "swap change pane widget pick choose",
            Action::SplitLeft => "tile add pane widget beside",
            Action::SplitRight => "tile add pane widget beside",
            Action::SplitUp => "tile add pane widget above",
            Action::SplitDown => "tile add pane widget below",
            Action::ClosePane => "tile remove delete widget",
            Action::Arrange => "tray tile move swap drag layout split close pane widget",
            Action::DeleteDesign => "layout remove reset original",
            Action::UndoLayout => "tiling pane change back revert move drop close split",
            Action::RedoLayout => "tiling pane change again forward",
            Action::EditPlaylist => "name description rename",
            Action::DeletePlaylist => "remove",
            Action::AddPlayingToPlaylist => "current playing track",
            Action::ChangeCover => "image picture",
            Action::ToggleIdle => "screensaver hole",
            Action::IdlePreview => "screensaver hole show preview",
            Action::ToggleNotifications => "track change",
            Action::Like => "heart favourite save",
            Action::Login => "sign in",
            Action::Logout => "sign out",
            Action::RestartEngine => "engine soloist spotify app",
            Action::NextLook => "pane disk black hole",
            Action::Devices => "speaker phone connect",
            Action::Jam => "invite session",
            Action::ShowLibrary => "playlists liked songs albums artists sidebar",
            Action::ShowQueue => "up next songs reorder",
            Action::Health => "engine login audio stream quality",
            Action::Stats => "wrapped top artists tracks albums",
            Action::Settings => "config toml",
            Action::ExportListening => "log backup download",
            Action::DeleteListening => "log backups remove",
            Action::Setup => "key pairing login audio",
            Action::Quit => "exit close",
            Action::Repeat => "off all one",
            _ => "",
        }
    }
/// The name `keys.toml` uses.
    pub fn id(self) -> &'static str {
        match self {
            Action::TogglePlay => "play_pause",
            Action::Next => "next",
            Action::Previous => "previous",
            Action::SeekForward => "seek_forward",
            Action::SeekBack => "seek_back",
            Action::SeekForwardFine => "seek_forward_fine",
            Action::SeekBackFine => "seek_back_fine",
            Action::VolumeUp => "volume_up",
            Action::VolumeDown => "volume_down",
            Action::Shuffle => "shuffle",
            Action::Repeat => "repeat",
            Action::Like => "like",
            Action::NextVariant => "next_palette",
            Action::PickDesign => "design",
            Action::PickTheme => "theme",
            Action::SaveLayout => "save_layout",
            Action::NewPlaylist => "new_playlist",
            Action::EditPlaylist => "edit_playlist",
            Action::DeletePlaylist => "delete_playlist",
            Action::AddPlayingToPlaylist => "add_to_playlist",
            Action::ChangeCover => "change_cover",
            Action::ToggleIdle => "idle",
            Action::IdlePreview => "idle_preview",
            Action::ToggleNotifications => "notifications",
            Action::Login => "login",
            Action::Logout => "logout",
            Action::RestartEngine => "restart_player",
            Action::RefreshHome => "refresh_home",
            Action::GoHome => "home",
            Action::ShowLibrary => "library",
            Action::ShowQueue => "queue",
            Action::Back => "back",
            Action::Forward => "forward",
            Action::Search => "search",
            Action::Filter => "filter",
            Action::SortTitle => "sort_title",
            Action::SortArtist => "sort_artist",
            Action::SortAlbum => "sort_album",
            Action::SortAdded => "sort_added",
            Action::SortDuration => "sort_duration",
            Action::NextLook => "next_look",
            Action::Devices => "devices",
            Action::Jam => "jam",
            Action::ClearQueue => "clear_queue",
            Action::Health => "health",
            Action::Stats => "stats",
            Action::Settings => "settings",
            Action::ExportListening => "export_listening",
            Action::DeleteListening => "delete_listening",
            Action::Setup => "setup",
            Action::FocusNext => "focus_next",
            Action::ReplaceWidget => "replace_widget",
            Action::SplitLeft => "split_left",
            Action::SplitRight => "split_right",
            Action::SplitUp => "split_up",
            Action::SplitDown => "split_down",
            Action::ClosePane => "close_pane",
            Action::Arrange => "arrange",
            Action::NewDesign => "new_design",
            Action::DiscardNewDesign => "discard_new_design",
            Action::DeleteDesign => "delete_design",
            Action::UndoLayout => "undo_layout",
            Action::RedoLayout => "redo_layout",
            Action::Palette => "palette",
            Action::Help => "help",
            Action::Quit => "quit",
        }
    }

    /// (`move_pane`, Move mode's, is another name for `arrange` since Move mode folded into it: #43; `reset_layout`,
    /// Reset design's, for `delete_design` since Delete design replaced it: #80)
    pub fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id).or(match id {
            "move_pane" => Some(Action::Arrange),
            "reset_layout" => Some(Action::DeleteDesign),
            _ => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    /// a Pane, where the layout puts it (a click focuses it)
    Focus(PaneId),
    /// the Widget's name in a Pane's title: a click opens the Widget picker (a drag moves the Pane, as from the title)
    TitleName(PaneId),
    /// a row of the Widget picker
    PickWidget(usize),
    Divider(usize),
    Action(Action),
    PaletteItem(usize),
    Bar(Bar, Rect),
    Card(CardRef),
    /// a Shelf's ‹ › buttons: row index, direction
    ShelfScroll(usize, i32),
    /// Home's search bar (D70): opens Search
    SearchBar,
    MenuItem(usize),
    /// an arrow of a Pane menu's Split row: a new empty Pane on that side
    MenuSplit(crate::tiling::Side),
    /// Arrange mode (D87): a Pane's split button (the way the Pane menu's Split row splits it first)
    SplitPane(PaneId),
    /// a Widget waiting in the Tray: drag it onto a Pane (by the Widget, so a burst of clicks can't reach the next)
    TrayItem(Widget),
    /// the × of a Widget in the Tray: it is removed
    TrayRemove(Widget),
    /// Clear Tray
    ClearTray,
    /// the Tray's "+ Widget": the Widget picker, adding to the Tray (#42)
    TrayAdd,
    /// the Tray's ‹ ›, when it holds more than fits
    TrayScroll(i32),
    /// Done: Arrange mode ends
    ArrangeDone,
    /// a sidebar row (0 = Home)
    Side(usize),
    /// a track-list row, by position in the view
    Track(usize),
    SortCol(Col),
    /// the gravity well: a click cycles the Disk look
    Well,
    /// the oscilloscope's picture: a click goes to its next look
    Osc,
    /// ▶ Play on the open track list
    PlayView,
    /// a search filter chip
    Chip(usize),
    /// a row in the device picker; the one after the last device is the Jam's
    DeviceRow(usize),
    /// a device's volume bar in the patch bay, and where it is
    DeviceVolume(usize, Rect),
    /// a recent search
    Recent(usize),
    /// a song in the search results
    SearchTrack(usize),
    /// a queue entry, by index in `playback.queue`
    QueueRow(usize),
    /// a song listed beside the record (or flat without pictures), and the record itself: a click on a ring is its song
    RecordRow(usize),
    /// an artist close to the one playing
    NearRow(usize),
    /// a star or a song of the star chart, and its period's arrows (-1, 1)
    Star(usize),
    StarPeriod(i32),
    /// the sand: a click is the next figure
    Sand,
    /// an album of the crate
    Crate(usize),
    /// a preset's number
    Preset(usize),
    Disc,
    /// a synced lyric line: where it starts (ms)
    Lyric(u64),
    /// a name that opens its artist, album or playlist
    Link(singularity_proto::Link),
    /// ▶ Play on an artist page
    PlayArtist,
    /// a popular track on an artist page
    TopTrack(usize),
    /// ♥ / Save / Follow: toggles whether this is in the library
    Save(singularity_proto::Link),
    /// a row of the design or theme picker
    PickerItem(usize),
    /// the Design picker's Undo, after a Design of the user's was deleted (Q151)
    PickerUndo,
    /// Delete design's yes (true) or no (#80)
    DeleteAnswer(bool),
    /// the audio popup's "open System Settings" (true) or "not now" (Q197)
    AudioAskAnswer(bool),
    /// a row of the "Add to playlist" picker (#53)
    AddPick(usize),
    /// a Pane's ◂ ▸: the Pane, and which way to swap its Widget
    Swap(PaneId, i32),
    /// the main Pane's ◂ ▸: back / forward through the pages seen
    History(i32),
    /// a Pane's title bar (D66): drag it to move the Pane
    Title(PaneId),
    /// a Pane's ×
    Close(PaneId),
    /// a period tab on the Stats page
    StatsPeriod(singularity_proto::StatsPeriod),
    /// a ranked row on the Stats page, by its place in `stats::entries`
    StatsRow(usize),
    /// a row of the "top this week" Widget
    TopWeek(usize),
    /// the "top this week" Widget's title: artists ⇄ tracks
    TopWeekToggle,
    /// a setting's row on the Settings page, by its place in `singularity_config::SETTINGS`
    Setting(usize),
    /// a setting's ◂ ▸
    SettingStep(usize, i64),
    /// the Settings page's tabs
    SettingsTab(crate::settings::Tab),
    /// an action's row on the keys tab, by its place in `Action::ALL`
    KeyRow(usize),
}

/// Two clicks on the same row within this time play it.
pub(crate) const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// What a context-menu entry does to its target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAct {
    Play,
    /// play the open track list from this row
    PlayHere,
    PlayNext,
    Queue,
    Dequeue,
    ClearQueue,
    GoTo,
    CopyLink,
    /// like/unlike, save/remove, follow/unfollow
    Save,
    AddToPlaylist,
    RemoveFromPlaylist,
    NewPlaylist,
    EditPlaylist,
    ChangeCover,
    RemoveCover,
    DeletePlaylist,
    /// demo mode (D90): an album, artist, podcast or audiobook into `demo.toml`'s Demo set
    AddToDemo,
    /// the Pane menu (right-click on a title, or a body without a menu of its own)
    ReplaceWidget,
    /// the Split row: ← → ↑ ↓, each clickable; the side is the lit arrow, the one the word Split (and Enter) splits
    /// toward: the Pane's longer side at first (`App::default_split`), then wherever ← → move it
    Split(crate::tiling::Side),
    Arrange,
    ClosePane,
}

/// What a context menu is about.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// a Card, by identity (#23: recorded when the menu opens, found again when it acts)
    Card(CardId),
    /// a row of the open track list, by identity (D81: recorded when the menu opens, found again when it acts)
    Row(crate::openlist::RowId),
    /// a queue entry: its URI and uid, and whether the user queued it
    Queued { uri: String, uid: String, name: String, queued: bool },
    /// any other track (an artist's popular tracks)
    Track { uri: String, name: String },
    /// a song or episode of Search's results: using its menu keeps the search as a recent search (#181)
    Found { uri: String, name: String },
    /// a sidebar row: a playlist, album, artist or folder of the library
    Library { uri: String, name: String },
    /// a Pane, by its identity
    Pane(PaneId),
}

/// The naming popup: a name being typed, and what it's for.
#[derive(Clone, Debug, PartialEq)]
pub struct Naming {
    pub text: String,
    pub purpose: NameFor,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NameFor {
    /// "Save layout as…" (#19)
    Layout,
    /// "New playlist…" (#51)
    NewPlaylist,
    /// Done in Arrange mode asks what to call the changes kept as "<Design> (edited)" (Q33; was D66's first edit)
    Fork,
    /// Done on a New design… asks what to call it (#42)
    NewDesign,
}

impl Naming {
    pub fn layout() -> Naming {
        Naming { text: String::new(), purpose: NameFor::Layout }
    }
    /// Prefilled with a free suggestion.
    pub fn fork(text: String) -> Naming {
        Naming { text, purpose: NameFor::Fork }
    }
    pub fn new_design() -> Naming {
        Naming { text: String::new(), purpose: NameFor::NewDesign }
    }
    pub fn playlist() -> Naming {
        Naming { text: String::new(), purpose: NameFor::NewPlaylist }
    }
}

/// What the main Pane shows, one at a time (D88), each page holding its view: keys, drawing, the wheel and history
/// match on it, so a page can't leave a view behind. A list's view stays in [`OpenList`](crate::openlist::OpenList)
/// (D81) and Search's words and results in [`Search`](crate::search::Search) (D74): those pages only say they show.
pub enum Page {
    Home,
    /// a Track list (a playlist, album, Liked Songs, a Show or Book page), by name
    List { uri: String, title: String, subtitle: String },
    /// (boxed: it holds the artist's Shelves)
    Artist(Box<crate::artist::ArtistView>),
    Search,
    Stats(crate::stats::StatsView),
    Settings(crate::settings::SettingsView),
}

/// A page by name, as back and forward keep it: going there again shows a list or Search as you left it, Home where
/// you were and Stats on its period; an artist page and Settings start fresh (Q84).
#[derive(Clone, Debug, PartialEq)]
pub enum PageName {
    Home,
    List { uri: String, title: String, subtitle: String },
    Artist { uri: String, name: String },
    Search,
    Stats,
    Settings,
}

impl Page {
    pub fn name(&self) -> PageName {
        match self {
            Page::Home => PageName::Home,
            Page::List { uri, title, subtitle } => PageName::List { uri: uri.clone(), title: title.clone(), subtitle: subtitle.clone() },
            Page::Artist(a) => PageName::Artist { uri: a.uri.clone(), name: a.name.clone() },
            Page::Search => PageName::Search,
            Page::Stats(_) => PageName::Stats,
            Page::Settings(_) => PageName::Settings,
        }
    }

    /// The list shown, if a list is.
    pub fn list(&self) -> Option<&str> {
        match self {
            Page::List { uri, .. } => Some(uri),
            _ => None,
        }
    }

    pub fn artist(&self) -> Option<&crate::artist::ArtistView> {
        match self {
            Page::Artist(a) => Some(a),
            _ => None,
        }
    }

    pub fn artist_mut(&mut self) -> Option<&mut crate::artist::ArtistView> {
        match self {
            Page::Artist(a) => Some(a),
            _ => None,
        }
    }

    pub fn stats(&self) -> Option<&crate::stats::StatsView> {
        match self {
            Page::Stats(v) => Some(v),
            _ => None,
        }
    }

    pub fn stats_mut(&mut self) -> Option<&mut crate::stats::StatsView> {
        match self {
            Page::Stats(v) => Some(v),
            _ => None,
        }
    }

    pub fn settings(&self) -> Option<&crate::settings::SettingsView> {
        match self {
            Page::Settings(v) => Some(v),
            _ => None,
        }
    }

    pub fn settings_mut(&mut self) -> Option<&mut crate::settings::SettingsView> {
        match self {
            Page::Settings(v) => Some(v),
            _ => None,
        }
    }
}

pub struct Menu {
    /// where it opened (the pointer, or the selected item)
    pub at: (u16, u16),
    pub target: Target,
    pub items: Vec<(String, MenuAct)>,
    pub selected: usize,
}

/// Wheel and key nudges are coalesced: the bar moves at once, the command goes out once the nudging pauses.
pub(crate) const NUDGE_SETTLE: Duration = Duration::from_millis(180);

/// How long the focused Pane stays highlighted after it was chosen or used (#236).
const FOCUS_SHOWN: Duration = Duration::from_secs(4);

/// How long the idle takeover's hole stays out before it goes back to its Pane (D95).
const IDLE_OUT_SECS: f32 = 120.0;

#[derive(Default)]
struct Nudge {
    seek: Option<u64>,
    volume: Option<u8>,
    due: Option<Instant>,
}

pub struct Palette {
    pub query: String,
    pub selected: usize,
}

/// The config files being watched for saves.
struct ConfigFiles {
    config: singularity_config::Watched,
    keys: singularity_config::Watched,
    polled: Instant,
}

/// How long a list or artist page the Client has stays fresh: as long as the Daemon's cache keeps it.
const KEPT_FOR: Duration = Duration::from_secs(10 * 60);
/// How many lists and artist pages the Client keeps while you browse elsewhere.
const KEPT: usize = 64;

pub struct App {
    /// shared with each frame, which holds it while it draws (a clone per frame was the whole Theme: audit Q1)
    pub theme: std::rc::Rc<Theme>,
    /// the floor plan and which Widget is in which Pane: changed only through its edits
    pub layout: crate::arrangement::Arrangement,
    pub link: Link,
    pub engine: Option<EngineStatus>,
    /// which Engine the Daemon runs (Soloist, the Spotify app): the setup wizard and health view follow it
    pub engine_kind: singularity_proto::EngineKind,
    pub playback: PlaybackState,
    pub catalogue: Option<CatalogueStatus>,
    pub home: Option<HomeFeed>,
    /// the focused Pane (None: none of the layout's; `focused` says what it shows)
    pub focus: Option<PaneId>,
    /// the popup open, if any (D83): one at a time
    pub(crate) popup: Option<Popup>,
    /// how far the wizard is scrolled (when taller than the screen)
    pub wizard_scroll: crate::scroll::TextScroll,
    pub toast: Option<(String, Instant)>,
    pub quit: bool,
    /// the user dismissed the login overlay (the login itself keeps waiting)
    pub login_hidden: bool,
    /// what the last frame drew where (the Widgets' own rows, cards, buttons, and what's over the Panes); the Panes,
    /// their titles and the dividers are the Screen plan's (`App::plan`)
    pub(crate) hits: Vec<(Rect, Hit)>,
    /// how many of `hits` the Widgets drew inside their Panes (under the Panes' titles and dividers); the rest is over
    /// them
    pub(crate) hits_in_panes: usize,
    /// the one press or drag in progress (D89): seeking, the volume, a queued song or a list row dragged, a divider,
    /// a Widget carried in Arrange mode
    pub gesture: Option<Gesture>,
    nudge: Nudge,
    /// the volume just set here, until the player confirms it (a Connect device reports its new volume ~0.5 s late:
    /// updates meanwhile would snap the slider back)
    volume_hold: Option<(u8, Instant)>,
    /// play/pause as pressed, shown at once and held until the Daemon agrees (or [`PLAY_HOLD`] passes)
    play_hold: Option<(singularity_proto::PlayStatus, Instant)>,
    /// the player's last word while the hold overrode it: shown once the hold passes, so a press the player answered
    /// differently (or a state that changed under it) can't stay on screen inverted (the owner, 2026-11-05)
    held_answer: Option<singularity_proto::PlaybackState>,
    pub home_view: HomeView,
    pub covers: Covers,
    /// the pixel tier, when the terminal speaks the kitty graphics protocol
    pub kitty: Option<Kitty>,
    /// one cell's size in pixels, when the terminal reports it
    pub cell_px: Option<(f64, f64)>,
    /// screen areas covered by popups this frame: pixel images there fall back to cells
    pub overlays: Vec<Rect>,
    /// the Engine's download speed and stalls (#45), and when we last said it's too slow
    pub delivery: Option<singularity_proto::Delivery>,
    /// the download speeds measured while this Client ran (kB/s, the newest last), for the stream Pane's graph
    pub delivery_hist: std::collections::VecDeque<u32>,
    delivery_warned: Option<Instant>,
    /// text to put on the system clipboard (OSC 52), written by the main loop
    pub clipboard: Option<String>,
    /// a page to open in the browser (a login's pairing page), opened by the main loop
    pub open_url: Option<String>,
    /// the audio popup waiting for nothing else to be on top (Q197): the player it's about
    pub(crate) audio_ask_due: Option<String>,
    pub library: Option<singularity_proto::Library>,
    pub sidebar: Sidebar,
    /// what the main Pane shows (D88)
    pub page: Page,
    /// the Track lists received so far and each one's view (D81); `page` says which shows
    pub open: crate::openlist::OpenList,
    /// Search (D74): kept as it was while you browse its results, so back returns to them; `page` says when it shows
    pub search: crate::search::Search,
    /// an episode card was opened: its show is being looked up (#59); going to another page cancels it (Q87)
    pub pending_episode: Option<String>,
    /// `config.toml` as it is now (the Settings page is built from it), and what's wrong with it
    pub config_text: String,
    pub config_problems: Vec<String>,
    /// what's wrong with `keys.toml` (the keys tab lists it)
    pub keys_problems: Vec<String>,
    /// the period the Stats page last showed
    stats_period: singularity_proto::StatsPeriod,
    /// the Daemon's latest answer per period
    pub stats: std::collections::HashMap<singularity_proto::StatsPeriod, singularity_proto::Stats>,
    /// the "top this week" Widget shows tracks (else artists)
    pub top_week_tracks: bool,
    /// how far the wheel has scrolled its entries
    pub top_week_scroll: crate::scroll::TextScroll,
    pub devices: Vec<singularity_proto::Device>,
    /// the account's Jam (D64)
    pub jam: Option<singularity_proto::Jam>,
    /// ending a Jam asks again within 10 s
    confirm_end_jam: Option<Instant>,
    artist_pages: HashMap<String, singularity_proto::ArtistPage>,
    /// when each list and artist page last arrived: one older than [`KEPT_FOR`] is fetched again when opened, and only
    /// the newest [`KEPT`] are kept (B6: a Client left open for days showed last week's lists)
    fetched: HashMap<String, Instant>,
    /// lists and artist pages asked for whose request failed: they say so instead of "loading…" until asked for again
    failed_pages: std::collections::HashSet<String>,
    /// the account the lists, hearts and artist pages kept are of (the last `Ready`'s; None: logged out, or not known yet)
    pub(crate) account: Option<String>,
    /// history: pages to go back and forward to
    pub back: Vec<PageName>,
    pub forward: Vec<PageName>,
    /// the last click that a second one soon after makes a double click, and what it was on
    pub(crate) last_click: Option<(Instant, Clicked)>,
    pub meters: Meters,
    pub stream: Option<singularity_proto::StreamInfo>,
    pub health: Option<singularity_proto::Health>,
    /// the local listening log, summed up (#23)
    pub listening: Option<singularity_proto::ListeningSummary>,
    confirm_delete: Option<Instant>,
    health_asked: Option<Instant>,
    pub setup: crate::setup::Setup,
    pub hole: BlackHole,
    /// how covers are coloured this frame: the Theme's tint, or None for real colours
    pub art_tint: Option<crate::theme::Tint>,
    pub queue_view: crate::queue::QueueView,
    /// the playing song's lyrics: what was asked for, what arrived, and the lyrics and Karaoke Widgets' views of them
    pub lyrics: crate::songlyrics::SongLyrics,
    /// where the hole was drawn this frame (for bending the neighbouring borders)
    pub hole_at: Option<Hole>,
    /// what's liked, saved and followed (#22)
    pub(crate) saved: crate::saved::Saved,
    /// a saved playlist's Saved button was clicked once: a second click soon after removes it
    confirm_remove: Option<(String, Instant)>,
    /// creating and deleting playlists (#51)
    pub(crate) playlists: crate::playlists::Playlists,
    /// `config.toml` and `keys.toml` (#20), and the files they came from (None in tests)
    pub config: singularity_config::Config,
    pub keymap: crate::keymap::Keymap,
    config_files: Option<ConfigFiles>,
    /// the Design on screen, its file and the user's own Designs (D89), and the user's themes (#18)
    pub shown: crate::shown::ShownDesign,
    /// a Design of the user's that Ctrl+K just deleted, while Ctrl+Z can bring it back (Q151, `App::undo_layout`)
    pub(crate) undelete: Option<crate::looks::Undelete>,
    pub user_themes: Vec<crate::theme::Theme>,
    pub theme_dir: Option<crate::looks::ThemeDir>,
    /// state of the Widgets other designs bring (rain, scope, top)
    pub widgets: crate::widgets::State,
    /// the ambient Widgets' own state (starfield, marquee, glow)
    pub ambient: crate::ambient::State,
    /// the oscilloscope's samples and picture (D96)
    pub osc: crate::osc::State,
    /// the contour map (D100)
    pub contour: crate::contour::State,
    /// the record: its songs, highlight and turning label (D104)
    pub record: crate::record::State,
    /// the artists close to the one playing (D107)
    pub nearby: crate::nearby::State,
    /// the artists you heard most, as stars (D109)
    pub starchart: crate::starchart::State,
    /// the sand's grains (D110)
    pub sand: crate::sand::State,
    /// the Widget picker's live preview (D108)
    pub preview: crate::preview::State,
    /// the crate of saved albums (D106)
    pub album_crate: crate::album_crate::State,
    /// the nine presets (D105)
    pub presets: crate::presets::State,
    /// what Widgets looked up by themselves
    pub peeks: crate::peeks::Peeks,
    /// the departure board's turning letters (D103)
    pub departures: crate::departures::State,
    /// the patch bay's cables and highlight (D101)
    pub patchbay: crate::patchbay::State,
    /// Arrange mode (D87, its own module since D89): on or off, a Widget held by its Pane's title or picked up with
    /// Enter, a divider held, and layout undo
    pub arrange: crate::arrange::Arrange,
    /// the window is too small for the Panes: the mini player shows, and Arrange mode waits behind it (its keys and
    /// clicks are the player's)
    pub mini: bool,
    pub body: Rect,
    /// the whole window, as last drawn or resized to (the Panes' area follows it and Arrange mode)
    pub window: Rect,
    /// the divider whose grip is under the pointer (lit, and a resize pointer where the terminal has one)
    pub(crate) grip_hover: Option<usize>,
    /// the pointer shape last sent to the terminal (OSC 22)
    pub pointer_shape_sent: &'static str,
    /// when the input event being handled arrived (stamped by the input thread; None: now)
    pub input_at: Option<Instant>,
    /// covers shown before Spotify answered (#56): (library's, header's) to put back
    pub covers_was: HashMap<String, (Option<String>, Option<String>)>,
    /// whether we asked the Daemon for spectrum frames
    spectrum_on: bool,
    /// whether we asked it for samples (the osc)
    scope_on: bool,
    /// the idle takeover (#17): the last input, since when the hole is out, a preview asked for, and where the hole
    /// sat in its Pane (where it breaks out from)
    last_input: Instant,
    pub(crate) idle_since: Option<Instant>,
    idle_preview: bool,
    /// the terminal's window can't be seen (minimised, another desktop, covered): `sight.rs` (#235)
    pub out_of_sight: bool,
    pub hole_origin: Option<crate::visual::idle::Origin>,
    last_tick: Instant,
    /// when the focused Pane was last chosen or used: it is drawn highlighted for `FOCUS_SHOWN` after (#236)
    focus_lit: Option<Instant>,
    /// the focus at the last tick (None: before the first), to tell when it moves
    focus_seen: Option<Option<PaneId>>,
    told_backend: bool,
    /// demo mode (D90): what this Client hides and replaces; None: everything shows
    pub demo: Option<crate::demo::Demo>,
    /// `demo.toml`, for "Add to demo" (None in tests)
    pub demo_file: Option<std::path::PathBuf>,
    commands: Option<mpsc::Sender<Command>>,
}

impl App {
    pub fn new(commands: Option<mpsc::Sender<Command>>) -> App {
        App {
            theme: std::rc::Rc::new(Theme::singularity()),
            layout: Node::singularity().into(),
            link: Link::Connecting,
            engine: None,
            engine_kind: Default::default(),
            playback: PlaybackState::default(),
            catalogue: None,
            home: None,
            focus: Node::singularity().pane_of(Widget::Home),
            popup: None,
            wizard_scroll: Default::default(),
            toast: None,
            quit: false,
            login_hidden: false,
            hits: vec![],
            hits_in_panes: 0,
            gesture: None,
            nudge: Nudge::default(),
            volume_hold: None,
            play_hold: None,
            held_answer: None,
            home_view: HomeView::default(),
            covers: Covers::offline(),
            kitty: None,
            cell_px: None,
            overlays: vec![],
            delivery: None,
            delivery_hist: Default::default(),
            delivery_warned: None,
            clipboard: None,
            open_url: None,
            audio_ask_due: None,
            library: None,
            sidebar: Sidebar::default(),
            page: Page::Home,
            open: Default::default(),
            search: Default::default(),
            pending_episode: None,
            config_text: String::new(),
            config_problems: vec![],
            keys_problems: vec![],
            stats_period: Default::default(),
            stats: Default::default(),
            top_week_tracks: false,
            top_week_scroll: Default::default(),
            devices: vec![],
            jam: None,
            confirm_end_jam: None,
            artist_pages: HashMap::new(),
            failed_pages: Default::default(),
            account: None,
            fetched: HashMap::new(),
            back: vec![],
            forward: vec![],
            last_click: None,
            meters: Meters::default(),
            stream: None,
            health: None,
            listening: None,
            confirm_delete: None,
            health_asked: None,
            setup: Default::default(),
            hole: BlackHole::default(),
            art_tint: None,
            queue_view: Default::default(),
            lyrics: Default::default(),
            hole_at: None,
            saved: Default::default(),
            confirm_remove: None,
            playlists: Default::default(),
            config: Default::default(),
            keymap: Default::default(),
            config_files: None,
            shown: Default::default(),
            undelete: None,
            user_themes: vec![],
            theme_dir: None,
            widgets: Default::default(),
            ambient: Default::default(),
            osc: Default::default(),
            contour: Default::default(),
            record: Default::default(),
            nearby: Default::default(),
            starchart: Default::default(),
            sand: Default::default(),
            preview: Default::default(),
            album_crate: Default::default(),
            presets: Default::default(),
            peeks: Default::default(),
            departures: Default::default(),
            patchbay: Default::default(),
            arrange: Default::default(),
            mini: false,
            body: Rect::default(),
            window: Rect::default(),
            grip_hover: None,
            pointer_shape_sent: "",
            input_at: None,
            covers_was: HashMap::new(),
            spectrum_on: false,
            scope_on: false,
            last_input: Instant::now(),
            idle_since: None,
            idle_preview: false,
            out_of_sight: false,
            hole_origin: None,
            last_tick: Instant::now(),
            focus_lit: None,
            focus_seen: None,
            told_backend: false,
            demo: None,
            demo_file: None,
            commands,
        }
    }

    /// "Add to demo" for an album, artist, podcast or audiobook not yet in the Demo set (demo mode only).
    pub(crate) fn demo_entry(&self, kind: &str, uri: &str) -> Option<(String, MenuAct)> {
        let d = self.demo.as_ref()?;
        (matches!(kind, "album" | "artist" | "show") && !d.file.library.iter().any(|u| u == uri)).then(|| ("Add to demo".to_string(), MenuAct::AddToDemo))
    }

    /// "Add to demo": into `demo.toml`, and into the library at once if it's saved there.
    pub(crate) fn add_to_demo(&mut self, uri: &str, name: &str) {
        let Some(path) = self.demo_file.clone() else { return };
        match crate::demo::add_to_file(&path, uri) {
            Ok(_) => {
                if let Some(d) = self.demo.as_mut() {
                    d.file.library.push(uri.to_string());
                }
                if let Some(l) = self.demo.as_mut().and_then(|d| d.library_again()) {
                    self.change_library(|lib| *lib = Some(l));
                }
                self.say(format!("Added {name} to demo.toml"));
            }
            Err(e) => self.say(format!("Couldn't write demo.toml: {e}")),
        }
    }

    /// Demo mode (D90), with the Demo set's allow-list from `file` and the redactor knowing this computer.
    pub fn start_demo(&mut self, file: std::path::PathBuf) {
        let (f, problem) = crate::demo::load(&file);
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let mut redactor = crate::demo::Redactor::from_env(env("HOME"), env("USER").or_else(|| env("LOGNAME")), Some(singularity_config::host::Host::this().computer()));
        redactor.learn_device(&self.config.engine.device, crate::demo::ENGINE);
        self.demo = Some(crate::demo::Demo::new(f, redactor));
        self.demo_file = Some(file);
        if let Some(p) = problem {
            self.say(p);
        }
    }

    // ── config & keys ─────────────────────────────────────────────────

    /// Read `config.toml` and `keys.toml` (written with comments if missing) and keep watching them.
    pub fn load_config(&mut self) {
        self.load_config_from(singularity_config::config_path(), singularity_config::keys_path());
    }

    pub fn load_config_from(&mut self, cp: std::path::PathBuf, kp: std::path::PathBuf) {
        // the user's themes first, so a theme named in config.toml can be found
        if let Some(dir) = cp.parent() {
            self.init_theme_dir(dir.join("themes"));
            self.shown.set_store(Box::new(crate::shown::Folder(dir.join("layouts"))));
            self.reload_layouts();
        }
        let c = singularity_config::load_config(&cp);
        let k = singularity_config::load_keys(&kp);
        self.config_files = Some(ConfigFiles { config: singularity_config::Watched::new(cp), keys: singularity_config::Watched::new(kp), polled: Instant::now() });
        self.apply_config(c);
        self.apply_keys(k);
        self.read_config_text();
    }

    /// A config as read: applied live, its problems shown.
    pub fn apply_config(&mut self, r: singularity_config::Read<singularity_config::Config>) {
        let high = r.value.visuals.gpu == singularity_config::GpuPower::HighPerformance;
        if high != self.hole.high_performance {
            // the next frame picks the adapter again, and says which
            self.hole.set_high_performance(high);
            self.told_backend = false;
        }
        let ui = r.value.ui.clone();
        let was = self.kept_ui();
        self.config = r.value;
        // demo mode: a device name of the owner's own choosing, before the Engine reports it
        if let Some(d) = self.demo.as_mut() {
            d.redactor.learn_device(&self.config.engine.device, crate::demo::ENGINE);
        }
        self.apply_ui(&ui);
        // (another Design named in the file by hand: the one before it is remembered, as for a pick)
        let now = self.kept_ui();
        self.shown.remember_shown(was, &now);
        self.config_problems = r.problems.clone();
        if !r.problems.is_empty() {
            self.say(r.problems.join(" · "));
        }
    }

    /// We wrote `config.toml` ourselves and apply it now: the watcher needn't notice (its toast would come twice).
    pub fn config_written(&mut self) {
        if let Some(f) = self.config_files.as_mut() {
            f.config.changed();
        }
    }

    pub fn keys_path(&self) -> Option<std::path::PathBuf> {
        self.config_files.as_ref().map(|f| f.keys.path.clone())
    }

    pub fn config_path(&self) -> Option<std::path::PathBuf> {
        self.config_files.as_ref().map(|f| f.config.path.clone())
    }

    pub fn apply_keys(&mut self, r: singularity_config::Read<singularity_config::Keys>) {
        let mut problems = r.problems;
        self.keymap = crate::keymap::Keymap::from_keys(&r.value);
        problems.append(&mut self.keymap.problems.clone());
        self.keys_problems = problems.clone();
        if !problems.is_empty() {
            self.say(problems.join(" · "));
        }
    }

    /// Saved files apply at once (checked about once a second).
    fn poll_config(&mut self) {
        let Some(f) = self.config_files.as_mut().filter(|f| f.polled.elapsed() >= Duration::from_secs(1)) else { return };
        f.polled = Instant::now();
        let (config, keys) = (f.config.changed(), f.keys.changed());
        let (cp, kp) = (f.config.path.clone(), f.keys.path.clone());
        if config {
            self.apply_config(singularity_config::load_config(&cp));
            self.read_config_text();
        }
        if keys {
            self.apply_keys(singularity_config::load_keys(&kp));
        }
    }

    /// Flip track-change notifications, in `config.toml` (the Daemon picks it up from there).
    fn toggle_notifications(&mut self) {
        let on = !self.config.notifications.track_change;
        if let Some(f) = &self.config_files
            && let Err(e) = singularity_config::set(&f.config.path, singularity_config::DEFAULT_CONFIG, "notifications.track_change", on.into())
        {
            return self.say(format!("Couldn't change config.toml: {e}"));
        }
        self.config_written();
        self.read_config_text();
        self.config.notifications.track_change = on;
        self.say(if on { "Track notifications on" } else { "Track notifications off" });
    }

    /// Typing goes to a text field, so letters aren't shortcuts.
    fn typing(&self) -> bool {
        matches!(self.modal(), Some(Modal::Palette | Modal::Picker | Modal::Naming | Modal::WidgetPicker | Modal::Details | Modal::Adding | Modal::Cover))
            || (self.modal() == Some(Modal::Wizard) && crate::setup::step(self) == crate::setup::Step::Key)
            || self.settings_typing()
            || self.list_view().is_some_and(|v| v.filtering)
            || (matches!(self.page, Page::Search) && self.is_focused(Widget::Home))
    }

    // ── idle takeover ─────────────────────────────────────────────────

    /// Seconds the hole has been out of its Pane, while the UI is idle.
    pub fn idle_secs(&self) -> Option<f32> {
        self.idle_since.map(|t| t.elapsed().as_secs_f32())
    }

    /// Tests: the hole has been out for `secs`.
    #[cfg(test)]
    pub(crate) fn idle_for(&mut self, secs: f32) {
        self.idle_since = Some(Instant::now() - Duration::from_secs_f32(secs));
    }

    /// Input arrived: the idle clock starts over. True if the UI was idle (that input is then swallowed).
    fn wake(&mut self) -> bool {
        self.last_input = Instant::now();
        self.idle_preview = false;
        self.idle_since.take().is_some()
    }

    /// Shift+I: the takeover off or on, in config.toml.
    fn toggle_idle(&mut self) {
        let on = !self.config.idle.enabled;
        if let Some(path) = self.config_path()
            && let Err(e) = singularity_config::set(&path, singularity_config::DEFAULT_CONFIG, "idle.enabled", on.into())
        {
            return self.say(format!("Couldn't change config.toml: {e}"));
        }
        self.config_written();
        self.read_config_text();
        self.config.idle.enabled = on;
        let mins = self.config.idle.minutes;
        self.say(if on { format!("Idle takeover on (after {mins} min)") } else { "Idle takeover off".into() });
    }

    /// The focused Pane was chosen or used: highlight it for a while.
    pub(crate) fn light_focus(&mut self) {
        self.focus_lit = Some(Instant::now());
    }

    /// No Pane is highlighted (the terminal lost the focus). The focus itself stays where it is.
    pub fn dim_focus(&mut self) {
        self.focus_lit = None;
    }

    /// The Pane drawn highlighted: the focused one, for `FOCUS_SHOWN` after it was chosen or used, and all through
    /// Arrange mode, whose keys act on it (#236).
    pub fn highlighted(&self) -> Option<PaneId> {
        let lit = self.arrange.is_on() || self.focus_lit.is_some_and(|t| t.elapsed() < FOCUS_SHOWN);
        self.focus.filter(|_| lit)
    }

    // ── frame bookkeeping ─────────────────────────────────────────────

    pub fn begin_frame(&mut self) {
        self.hits.clear();
        self.hits_in_panes = 0;
        self.overlays.clear();
        self.hole_at = None;
        self.covers.poll();
        if self.toast.as_ref().is_some_and(|(_, t)| t.elapsed() > Duration::from_millis(2500)) {
            self.toast = None;
        }
    }

    pub fn hit(&mut self, r: Rect, h: Hit) {
        self.hits.push((r, h));
    }

    /// The Pane under a point (the Screen plan's).
    fn pane_at(&self, x: u16, y: u16) -> Option<PaneId> {
        self.plan().pane_at(x, y)
    }

    /// What a click at (x, y) is on: what the last frame drew over the Panes (the player bar, the Tray, a popup…),
    /// else a Pane's title part or a divider (the Screen plan's, as things are now), else what a Widget drew there,
    /// else the Pane.
    pub(crate) fn hit_at(&self, x: u16, y: u16) -> Option<Hit> {
        let at = |(r, _): &&(Rect, Hit)| x >= r.x && x < r.right() && y >= r.y && y < r.bottom();
        let (inside, over) = self.hits.split_at(self.hits_in_panes.min(self.hits.len()));
        if let Some((_, h)) = over.iter().rev().find(at) {
            return Some(h.clone());
        }
        let plan = self.plan();
        plan.title_hit(x, y).or_else(|| plan.divider_at(x, y).map(Hit::Divider)).or_else(|| inside.iter().rev().find(at).map(|(_, h)| h.clone())).or_else(|| plan.pane_at(x, y).map(Hit::Focus))
    }

    /// Every hit box, the Screen plan's and the last frame's, in the order they win from last to first.
    #[cfg(test)]
    pub(crate) fn all_hits(&self) -> Vec<(Rect, Hit)> {
        let plan = self.plan();
        let (inside, over) = self.hits.split_at(self.hits_in_panes.min(self.hits.len()));
        let panes = plan.panes.iter().map(|p| (p.rect, Hit::Focus(p.pane.id)));
        let dividers = plan.dividers.iter().enumerate().map(|(i, d)| (d.grip, Hit::Divider(i)));
        panes.chain(inside.iter().cloned()).chain(dividers).chain(plan.chrome()).chain(over.iter().cloned()).collect()
    }

    /// The pixel tier's cell size, if `r` can be drawn with it this frame.
    pub fn pixel_tier_for(&self, r: Rect) -> Option<(f64, f64)> {
        let px = self.cell_px?;
        // under cell backgrounds (kitty), a popup simply covers an image; elsewhere the image steps down to cells
        let k = self.kitty.as_ref()?;
        (k.below_backgrounds || !self.overlays.iter().any(|o| o.intersects(r))).then_some(px)
    }

    /// The pixel tier's cell size, if big text (`bigtext`) can be placed over `r` this frame: text sits over the
    /// cells' backgrounds even in kitty, so a popup over `r` (whose cells couldn't hide it) means terminal text. So does
    /// a start whose fonts are still being found (Q243: the frame would wait for the scan).
    pub fn pixel_text_for(&self, r: Rect) -> Option<(f64, f64)> {
        self.pixel_over_for(r).filter(|_| crate::bigtext::ready())
    }

    /// The pixel tier's cell size, if a picture of `place_rgba` with no letters in it can be placed over `r` this frame
    /// (`pixel_text_for` without the fonts).
    pub fn pixel_over_for(&self, r: Rect) -> Option<(f64, f64)> {
        let px = self.cell_px?;
        self.kitty.as_ref()?;
        (!self.overlays.iter().any(|o| o.intersects(r))).then_some(px)
    }

    /// What the playing stream needs, kB/s (its measured average, else its nominal bitrate).
    pub fn need_kbps(&self) -> Option<u32> {
        let s = self.stream.as_ref()?;
        let bits = s.average_bitrate.unwrap_or(s.bitrate);
        (bits > 0).then(|| (bits as f64 / 8.0 / 1000.0).round() as u32)
    }

    /// Lyrics from the Daemon (kept if they are the playing song's).
    pub fn lyrics_event(&mut self, l: singularity_proto::Lyrics) {
        let playing = self.playback.item.as_ref().map(|i| i.uri.as_str());
        self.lyrics.receive(l, playing);
    }

    /// The Engine's latest download speed and stalls. When playback keeps running dry on a slow connection, say so
    /// once (not once per stall): music that "keeps pausing" shouldn't look like a Singularity bug (#45).
    pub fn delivery_event(&mut self, d: singularity_proto::Delivery) {
        let now = singularity_proto::now_ms();
        let need = self.need_kbps();
        let slow = d.bandwidth_kbps.filter(|_| now.saturating_sub(d.measured_ms) < 180_000);
        let starving = d.stalls_last_minute(now) >= 2 && match (slow, need) {
            (Some(k), Some(n)) => k < n,
            _ => true,
        };
        if starving && self.delivery_warned.is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
            self.delivery_warned = Some(Instant::now());
            let lossless = self.stream.as_ref().is_some_and(|s| s.lossless());
            let what = if lossless { "lossless" } else { "this stream" };
            self.say(match (slow, need) {
                (Some(k), Some(n)) => format!("Connection too slow for {what} right now: {k} kB/s, about {n} needed; is something else using it?"),
                _ => "Playback keeps running dry: the connection is too slow right now; is something else using it?".to_string(),
            });
        }
        if let Some(k) = d.bandwidth_kbps
            && self.delivery.as_ref().is_none_or(|p| p.measured_ms != d.measured_ms)
        {
            if self.delivery_hist.len() == 120 {
                self.delivery_hist.pop_front();
            }
            self.delivery_hist.push_back(k);
        }
        self.delivery = Some(d);
    }

    /// Clear the cells an image is placed under: blank, and with the terminal's default background when images sit
    /// under backgrounds (else the cells would hide it).
    pub fn under_image(&self, buf: &mut ratatui::buffer::Buffer, r: Rect, th: &crate::theme::Theme) {
        let below = self.kitty.as_ref().is_some_and(|k| k.below_backgrounds);
        let st = if below { th.s(th.fg).bg(ratatui::style::Color::Reset) } else { th.base() };
        for y in r.top()..r.bottom() {
            for x in r.left()..r.right() {
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_char(' ').set_style(st);
                }
            }
        }
    }

    /// After (re)connecting: ask for spectrum frames if an audio Widget is on screen.
    pub fn on_connected(&mut self) {
        self.spectrum_on = false;
        self.scope_on = false;
        self.osc.connected();
        self.lyrics.reconnected();
        self.search.reconnected();
        self.ask_unfinished_page();
        self.want_widget_data();
        self.send(Command::GetListening);
    }

    /// The link to the Daemon came back: what the page on screen (and the "Edit details" form) still waited for was lost
    /// with it, so it is asked for again.
    fn ask_unfinished_page(&mut self) {
        if let Some(uri) = self.page.list().map(String::from) {
            // (a show shows its newest episodes and asks for older ones as you scroll: never "complete")
            let show = uri.starts_with("spotify:show:");
            if self.open.list(&uri).is_none_or(|l| !show && !l.complete()) {
                self.refetch(&uri);
            } else if let Some(v) = self.list_view_mut() {
                v.more_for = None;
            }
        } else if let Some(uri) = self.page.artist().filter(|a| a.page.is_none()).map(|a| a.uri.clone()) {
            self.failed_pages.remove(&uri);
            self.send(Command::GetArtist { uri });
        }
        if let Some(uri) = self.details().filter(|d| !d.known).map(|d| d.uri.clone()).filter(|u| !self.shows_list(u)) {
            self.send(Command::GetTracks { uri });
        }
    }

    /// `Event::PageFailed`: no (more) pages of `uri` are coming.
    pub(crate) fn page_failed(&mut self, uri: String) {
        self.failed_pages.insert(uri);
    }

    /// Whether `uri`'s list or artist page failed to load since it was last asked for.
    pub fn page_has_failed(&self, uri: &str) -> bool {
        self.failed_pages.contains(uri)
    }

    /// What the Widgets on screen need from the Daemon: spectrum frames, this week's stats. Called on connect and
    /// whenever the layout changes.
    pub fn want_widget_data(&mut self) {
        self.want_spectrum();
        if !self.stats.contains_key(&singularity_proto::StatsPeriod::Week) && self.shows(Widget::TopWeek) {
            self.send(Command::GetStats { period: singularity_proto::StatsPeriod::Week });
        }
        // (who you have ever played)
        if !self.stats.contains_key(&singularity_proto::StatsPeriod::All) && self.shows(Widget::Nearby) {
            self.send(Command::GetStats { period: singularity_proto::StatsPeriod::All });
        }
        if !self.stats.contains_key(&self.starchart.period) && self.shows(Widget::StarChart) {
            self.send(Command::GetStats { period: self.starchart.period });
        }
        if self.devices.is_empty() && self.shows(Widget::PatchBay) {
            self.send(Command::GetDevices);
        }
    }

    /// Whether `w` is on screen: in a Pane, or previewed by the Widget picker.
    pub(crate) fn shows(&self, w: Widget) -> bool {
        self.layout.has(w) || self.previewed() == Some(w)
    }

    /// Spectrum frames flow only while a Widget that moves with the music is on screen (the Daemon's tap idles
    /// otherwise); called on connect and whenever the layout changes.
    pub fn want_spectrum(&mut self) {
        let moves = |w: &Widget| crate::widget_catalogue::facts(*w).spectrum;
        let on = self.layout.widgets().iter().any(moves) || self.previewed().as_ref().is_some_and(moves);
        if on != self.spectrum_on && matches!(self.link, Link::Connected { .. }) {
            self.spectrum_on = on;
            self.send(Command::Spectrum { on });
        }
        // the osc draws the sound's own samples (D96)
        let on = self.shows(Widget::Scope);
        if on != self.scope_on && matches!(self.link, Link::Connected { .. }) {
            self.scope_on = on;
            self.send(Command::Scope { on });
            if on {
                self.osc.asked();
            }
        }
    }

    pub fn say(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        // demo mode: whatever it says, nothing personal (D90)
        let msg = match &self.demo {
            Some(d) => d.redact(&msg),
            None => msg,
        };
        self.toast = Some((msg, Instant::now()));
    }

    pub(crate) fn send(&mut self, c: Command) {
        self.send_ok(c);
    }

    /// [`App::send`], saying whether it went to the connection. What shows a change at once, or says it's done, asks
    /// this first: a command that didn't go is never sent later.
    pub(crate) fn send_ok(&mut self, c: Command) -> bool {
        // demo mode with a Daemon that didn't confirm it: these would export or delete the real listening log
        if self.demo.as_ref().is_some_and(|d| !d.confirmed) && matches!(c, Command::ExportLocalData | Command::DeleteLocalData) {
            self.say(crate::demo::TOO_OLD);
            return false;
        }
        // demo mode: what this Client plays shows in the player (Q156)
        if let Some(d) = self.demo.as_mut() {
            d.sent(&c);
        }
        // A full queue is the connection task being busy, not the Daemon being gone: say the true thing, so a Play or
        // Pause isn't thrown away under a message that sends the user to restart a Daemon that runs fine.
        let sent = match (&self.link, &self.commands) {
            (Link::Connected { .. }, Some(tx)) => Some(tx.try_send(c)),
            _ => None,
        };
        match sent {
            Some(Ok(())) => return true,
            Some(Err(mpsc::error::TrySendError::Full(_))) => self.say("singularityd is busy — that didn't go through; try again"),
            Some(Err(mpsc::error::TrySendError::Closed(_))) | None => self.say("Not connected to singularityd"),
        }
        false
    }

    // ── actions ───────────────────────────────────────────────────────

    pub fn run(&mut self, a: Action) {
        if self.building() && Action::NOT_WHILE_BUILDING.contains(&a) {
            return;
        }
        // these act on the focused Pane: show which one that is
        if matches!(a, Action::FocusNext | Action::ReplaceWidget | Action::NextLook | Action::SplitLeft | Action::SplitRight | Action::SplitUp | Action::SplitDown | Action::ClosePane) {
            self.light_focus();
        }
        match a {
            Action::TogglePlay => self.toggle_play(),
            Action::Next => self.send(Command::Next),
            Action::Previous => self.send(Command::Previous),
            Action::SeekForward => self.nudge_seek(5000),
            Action::SeekBack => self.nudge_seek(-5000),
            Action::SeekForwardFine => self.nudge_seek(1000),
            Action::SeekBackFine => self.nudge_seek(-1000),
            Action::VolumeUp => self.nudge_volume(5),
            Action::VolumeDown => self.nudge_volume(-5),
            Action::Shuffle => self.send(Command::SetShuffle { enabled: !self.playback.shuffle }),
            Action::Repeat => {
                use singularity_proto::RepeatMode::*;
                let mode = match self.playback.repeat { Off => Context, Context => Track, Track => Off };
                self.send(Command::SetRepeat { mode });
            }
            Action::Like => self.toggle_current(),
            Action::ToggleNotifications => self.toggle_notifications(),
            Action::NextVariant => self.next_variant(),
            Action::PickDesign => self.open_picker(crate::looks::PickerKind::Design),
            Action::PickTheme => self.open_picker(crate::looks::PickerKind::Theme),
            Action::SaveLayout => self.open_popup(Popup::Naming(Naming::layout())),
            Action::NewPlaylist => self.ask_new_playlist(),
            Action::EditPlaylist => self.edit_this_playlist(),
            Action::ChangeCover => self.cover_this_playlist(),
            Action::AddPlayingToPlaylist => match self.playback.item.clone() {
                Some(i) => self.ask_add(vec![i.uri], &i.name),
                None => self.say("Nothing is playing"),
            },
            Action::DeletePlaylist => self.delete_this_playlist(),
            Action::ToggleIdle => self.toggle_idle(),
            Action::IdlePreview => self.idle_preview = true,
            Action::Login => self.send(Command::Login),
            Action::RestartEngine => self.send(Command::RestartEngine),
            Action::Logout => self.send(Command::Logout),
            Action::RefreshHome => self.send(Command::GetHome),
            Action::GoHome => self.navigate(PageName::Home),
            Action::ShowLibrary => self.show_library(),
            Action::ShowQueue => self.show_queue(),
            Action::Back => self.go_back(),
            Action::Search => self.navigate(PageName::Search),
            Action::Stats => self.navigate(PageName::Stats),
            Action::Settings => self.navigate(PageName::Settings),
            Action::Forward => self.go_forward(),
            Action::Filter => match self.list_view_mut() {
                Some(v) => {
                    v.filtering = true;
                    self.focus_on(Widget::Home);
                }
                None => self.say("Open a playlist, album or Liked Songs to filter it"),
            },
            Action::SortTitle => self.sort(Col::Title),
            Action::SortArtist => self.sort(Col::Artist),
            Action::SortAlbum => self.sort(Col::Album),
            Action::SortAdded => self.sort(Col::Added),
            Action::SortDuration => self.sort(Col::Duration),
            Action::Devices | Action::Jam => {
                self.patchbay.stay();
                let sel = if a == Action::Jam { self.devices.len() } else { self.devices.iter().position(|d| d.active).unwrap_or(0) };
                self.open_popup(Popup::Devices { sel, jam: a == Action::Jam });
                if matches!(self.link, Link::Connected { .. }) {
                    self.send(Command::GetDevices);
                }
            }
            Action::ClearQueue => {
                if self.playback.queue.iter().any(|q| q.source == "queue") {
                    if self.send_ok(Command::ClearQueue) {
                        self.say("Queue cleared");
                    }
                } else {
                    self.say("Nothing queued");
                }
            }
            Action::ExportListening => self.send(Command::ExportLocalData),
            Action::DeleteListening => {
                // a second time within 10 s confirms
                if self.confirm_delete.take().is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
                    self.send(Command::DeleteLocalData);
                } else {
                    self.confirm_delete = Some(Instant::now());
                    self.say(DELETE_HINT);
                }
            }
            Action::Health => {
                self.open_popup(Popup::Health { scroll: Default::default() });
                self.health_asked = None;
            }
            Action::Setup => {
                self.setup.forced = true;
                self.setup.dismissed = false;
            }
            Action::NextLook => {
                // an empty Pane has nothing to swap, and isn't the hole's: nothing happens
                let empty = self.focus.and_then(|p| self.layout.get(p)).is_some_and(|p| p.widget.is_none());
                // the osc's own looks, as the hole's (its ◂ ▸ swap it)
                if self.is_focused(Widget::Scope) && self.osc_look().is_some() {
                    self.osc_next_look();
                } else if self.is_focused(Widget::Queue) {
                    self.queue_next_look();
                } else if self.is_focused(Widget::NowPlaying) {
                    self.nowplaying_next_look();
                } else if !empty && !self.focus.is_some_and(|p| self.swap_widget(p, 1)) {
                    self.hole.next_look();
                    self.say(format!("Disk look: {}", self.hole.look().name));
                }
            }
            Action::FocusNext => {
                let panes = self.layout.panes();
                let i = panes.iter().position(|p| Some(p.id) == self.focus).map(|i| (i + 1) % panes.len()).unwrap_or(0);
                self.focus = Some(panes[i].id);
            }
            Action::ReplaceWidget => self.replace_focused(""),
            Action::SplitLeft => self.split_focused(crate::tiling::Side::Left),
            Action::SplitRight => self.split_focused(crate::tiling::Side::Right),
            Action::SplitUp => self.split_focused(crate::tiling::Side::Top),
            Action::SplitDown => self.split_focused(crate::tiling::Side::Bottom),
            Action::ClosePane => {
                if let Some(p) = self.focused_pane() {
                    self.close_pane(p);
                }
            }
            // (while arranging, the key that came in leaves as Esc does, Q70: also one bound with Ctrl or Alt)
            Action::Arrange if self.arrange.is_on() => self.arrange_leave(),
            Action::Arrange => self.enter_arrange(),
            Action::NewDesign => self.new_design(),
            Action::DiscardNewDesign => self.discard_new_design(),
            Action::DeleteDesign => self.ask_delete_design(),
            Action::UndoLayout => self.undo_layout(),
            Action::RedoLayout => self.redo_layout(),
            Action::Palette => self.open_popup(Popup::Palette(Palette { query: String::new(), selected: 0 })),
            Action::Help => self.open_popup(Popup::Help { scroll: Default::default() }),
            Action::Quit => self.quit_now(),
        }
    }

    pub fn palette_items(&self) -> Vec<Action> {
        let q = self.palette().map(|p| p.query.to_lowercase()).unwrap_or_default();
        let building = self.building();
        // (Discard new design only while one is built, Q78; Delete design… only on a Design that isn't built in, #80)
        let mut items: Vec<Action> = Action::ALL.into_iter().filter(|a| *a != Action::Palette && !(building && Action::NOT_WHILE_BUILDING.contains(a)) && (building || *a != Action::DiscardNewDesign) && (*a != Action::DeleteDesign || self.shown.file().is_some()) && (fuzzy(&format!("{} {}", a.label(), a.keywords()).to_lowercase(), &q) || (*a == Action::ReplaceWidget && self.names_a_widget(q.trim())))).collect();
        // what you typed, as typed: at the start first, then anywhere, then loose matches
        let q = q.trim();
        items.sort_by_key(|a| {
            let l = a.label().to_lowercase();
            if l.starts_with(q) { 0 } else if l.contains(q) { 1 } else if *a == Action::ReplaceWidget && self.names_a_widget(q) { 2 } else { 3 }
        });
        items
    }

    /// Run row `i` of the palette. "Replace widget…" found by a Widget's name takes that name along (#238).
    fn palette_run(&mut self, i: usize) {
        let Some(a) = self.palette_items().get(i).copied() else { return };
        let q = self.palette().map(|p| p.query.trim().to_lowercase()).unwrap_or_default();
        self.close_if_open(Modal::Palette);
        if a == Action::ReplaceWidget && !format!("{} {}", a.label(), a.keywords()).to_lowercase().contains(&q) && self.names_a_widget(&q) {
            self.light_focus();
            return self.replace_focused(&q);
        }
        self.run(a);
    }

    // ── keyboard ──────────────────────────────────────────────────────

    pub fn key(&mut self, k: KeyEvent) {
        // the key that wakes the idle UI only wakes it
        if self.wake() {
            return;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            self.quit_now();
            return;
        }
        // the vim preset's movement keys (j is ↓), unless typing
        let k = match self.keymap.nav(k) {
            Some(code) if !self.typing() => KeyEvent::new(code, KeyModifiers::NONE),
            _ => k,
        };
        // what's on top takes the keys (D83)
        match self.modal() {
            Some(Modal::Palette) => return self.palette_key(k),
            Some(Modal::Picker) => return self.picker_key(k),
            Some(Modal::DeleteDesign) => return self.delete_ask_key(k),
            Some(Modal::AudioPermission) => return self.audio_ask_key(k),
            Some(Modal::Naming) => return self.naming_key(k),
            Some(Modal::WidgetPicker) => return self.widget_picker_key(k),
            Some(Modal::Library) => return self.library_popup_key(k),
            Some(Modal::Queue) => return self.queue_popup_key(k),
            Some(Modal::Details) => return self.details_key(k),
            Some(Modal::Adding) => return self.adding_key(k),
            Some(Modal::Cover) => return self.cover_key(k),
            Some(Modal::Devices) => return self.devices_key(k),
            Some(Modal::Health) => {
                match k.code {
                    KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => self.close_if_open(Modal::Health),
                    code => {
                        if let Some(s) = self.text_scroll(Modal::Health) {
                            s.by(text_rows(code));
                        }
                    }
                }
                return;
            }
            Some(Modal::Menu) => return self.menu_key(k),
            // any key closes the help, but the ones that scroll it when it's taller than the screen
            Some(Modal::Help) => {
                match (text_rows(k.code), self.text_scroll(Modal::Help)) {
                    (0, _) | (_, None) => self.close_if_open(Modal::Help),
                    (rows, Some(s)) => s.by(rows),
                }
                return;
            }
            Some(Modal::Wizard) => return self.wizard_key(k),
            // the login code isn't typed into: Esc hides it, other keys go on to what's under it
            Some(Modal::Login) if k.code == KeyCode::Esc => {
                self.login_hidden = true;
                return;
            }
            // (Arrange mode: its keys come below, after a held Widget's Esc and the shortcuts that work everywhere)
            Some(Modal::Login | Modal::Arrange) | None => {}
        }
        // a Pane being dragged: Esc puts it back, nothing else gets through (one picked up with Enter is Arrange
        // mode's, below)
        if crate::arrange::Arrange::holds_keys(&mut self.gesture, k, self.mini) {
            return;
        }
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        // (not under Arrange mode, which keeps the keys: a filter left open on the page must not take them)
        if self.list_view().is_some_and(|v| v.filtering) && self.modal() != Some(Modal::Arrange) {
            return self.filter_key(k);
        }
        // Ctrl+Shift+Z redoes, where the terminal tells it from Ctrl+Z (the keymap reads both as Ctrl+Z)
        if ctrl && matches!(k.code, KeyCode::Char('z' | 'Z')) && (shift || k.code == KeyCode::Char('Z')) && self.keymap.action(k) == Some(Action::UndoLayout) {
            return self.run(Action::RedoLayout);
        }
        // shortcuts with Ctrl or Alt work everywhere (a Pane's own keys are plain)
        if k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            && let Some(a) = self.keymap.action(k)
        {
            return self.run(a);
        }
        if self.arrange.is_on() && !self.mini {
            return self.arrange_key(k);
        }
        // a focused Pane showing its needs line has no keys of its own: they'd act on what it hides (#36)
        let shown = !self.focus.is_some_and(|p| self.pane_is_short(p));
        if shown && self.is_focused(Widget::Home) && self.page_key(k, shift) {
            self.light_focus();
            return;
        }
        // Esc on an artist, search, Stats or Settings page goes back, never quits
        let goes_back = match self.page {
            Page::Home | Page::List { .. } => false,
            Page::Artist(_) | Page::Search | Page::Stats(_) | Page::Settings(_) => true,
        };
        if goes_back && matches!(k.code, KeyCode::Esc | KeyCode::Backspace) {
            return self.run(Action::Back);
        }
        if shown && self.is_focused(Widget::Library) && !shift && self.side_key(k) {
            self.light_focus();
            return;
        }
        if shown && self.is_focused(Widget::Queue) && !shift && self.queue_key(k) {
            self.light_focus();
            return;
        }
        if shown && self.is_focused(Widget::Sand) && k.code == KeyCode::Char('a') && k.modifiers.is_empty() {
            return self.sand_next();
        }
        if shown && self.is_focused(Widget::StarChart) && !shift && self.star_key(k) {
            return;
        }
        if shown && self.is_focused(Widget::Nearby) && !shift && self.nearby_key(k) {
            self.light_focus();
            return;
        }
        if shown && self.is_focused(Widget::Crate) && !shift && self.crate_key(k) {
            self.light_focus();
            return;
        }
        if shown && self.is_focused(Widget::Presets) && !shift && self.presets_key(k) {
            self.light_focus();
            return;
        }
        if shown && self.is_focused(Widget::NowPlaying) && !shift && self.record_key(k) {
            self.light_focus();
            return;
        }
        if shown && self.is_focused(Widget::PatchBay) && !shift && self.patchbay_key(k) {
            self.light_focus();
            return;
        }
        // the keymap (keys.toml); arrows a focused Pane didn't use fall through to here and seek
        if let Some(a) = self.keymap.action(k) {
            self.run(a);
        }
    }

    /// Keys for the focused main Pane: the page shown takes them, and only it (no catch-all arm); false for keys it
    /// doesn't use.
    fn page_key(&mut self, k: KeyEvent, shift: bool) -> bool {
        match self.page {
            Page::Home => !shift && self.home_key(k),
            // Enter plays the popular track the wheel or the pointer lit last (D93); other keys go to the Shelves
            Page::Artist(ref a) if !shift && a.top_lit && k.code == KeyCode::Enter => {
                let i = a.top_sel;
                self.play_top(i);
                true
            }
            Page::Artist(_) => {
                let used = !shift && self.home_key(k);
                if let Some(a) = self.page.artist_mut().filter(|_| used) {
                    a.top_lit = false;
                }
                used
            }
            Page::List { .. } => !shift && self.tracks_key(k),
            Page::Search => self.search_key(k),
            Page::Stats(_) => !shift && self.stats_key(k),
            Page::Settings(_) => (self.settings_typing() || !shift) && self.settings_key(k),
        }
    }

    // ── Stats page (#36) ───────────────────────────────────────────

    /// Ask the Daemon again for the stats on screen (after a Play was logged): the page's period, and the week for
    /// the "top this week" Widget.
    pub fn refresh_stats(&mut self) {
        use singularity_proto::StatsPeriod;
        let page = self.page.stats().map(|v| v.period);
        if let Some(period) = page {
            self.send(Command::GetStats { period });
        }
        if page != Some(StatsPeriod::Week) && self.layout.has(Widget::TopWeek) {
            self.send(Command::GetStats { period: StatsPeriod::Week });
        }
        let stars = self.starchart.period;
        if page != Some(stars) && self.layout.has(Widget::StarChart) && !(stars == StatsPeriod::Week && self.layout.has(Widget::TopWeek)) {
            self.send(Command::GetStats { period: stars });
        }
    }

    /// A click on a "top this week" row: an artist opens, a track plays on a second click.
    fn top_week_click(&mut self, i: usize) {
        use singularity_proto::StatsPeriod;
        let tracks = self.top_week_tracks;
        let Some(s) = self.stats.get(&StatsPeriod::Week) else { return };
        let Some(row) = (if tracks { s.top_tracks.get(i) } else { s.top_artists.get(i) }).cloned() else { return };
        if !tracks {
            match row.uri {
                Some(uri) => self.open(&uri, &row.name, "", "artist"),
                None => self.say("Finding its link (it was logged before links were kept); try again in a moment"),
            }
            return;
        }
        if self.double_click(Clicked::TopWeek(i)) {
            self.send(Command::Play { uri: Some(row.track_uri) });
        }
    }

    fn stats_set_period(&mut self, p: singularity_proto::StatsPeriod) {
        self.stats_period = p;
        if let Some(v) = self.page.stats_mut() {
            *v = crate::stats::StatsView { period: p, ..Default::default() };
        }
        self.send(Command::GetStats { period: p });
    }

    /// The selected row of the Stats page: its section and the row itself.
    fn stats_entry(&self, i: usize) -> Option<(crate::stats::Section, singularity_proto::StatsRow)> {
        let s = self.stats.get(&self.page.stats()?.period)?;
        let (sec, k) = *crate::stats::entries(s).get(i)?;
        Some((sec, sec.rows(s)[k].clone()))
    }

    /// Enter or a click on a Stats row: a track plays, an artist or album opens.
    fn stats_act(&mut self, i: usize) {
        use crate::stats::Section;
        let Some((sec, row)) = self.stats_entry(i) else { return };
        match (sec, row.uri) {
            (Section::Tracks, _) => self.send(Command::Play { uri: Some(row.track_uri) }),
            (Section::Artists, Some(uri)) => self.open(&uri, &row.name, "", "artist"),
            (Section::Albums, Some(uri)) => self.open(&uri, &row.name, &row.subtitle, "album"),
            // logged before links were kept: the Daemon is looking them up
            (_, None) => {
                self.say("Finding its link (it was logged before links were kept); try again in a moment");
                self.refresh_stats();
            }
        }
    }

    fn stats_key(&mut self, k: KeyEvent) -> bool {
        use singularity_proto::StatsPeriod;
        let Some(v) = self.page.stats().cloned() else { return false };
        let n = self.stats.get(&v.period).map(|s| crate::stats::entries(s).len()).unwrap_or(0);
        let at = StatsPeriod::ALL.iter().position(|p| *p == v.period).unwrap_or(0);
        let step = |d: i64| (v.sel as i64 + d).clamp(0, n.saturating_sub(1) as i64) as usize;
        let sel = match k.code {
            // ←/→ walk the tabs (and stop at the ends rather than seeking)
            KeyCode::Left | KeyCode::Right => {
                let to = if k.code == KeyCode::Left { at.checked_sub(1) } else { Some(at + 1).filter(|i| *i < StatsPeriod::ALL.len()) };
                if let Some(to) = to {
                    self.stats_set_period(StatsPeriod::ALL[to]);
                }
                return true;
            }
            KeyCode::Up => step(-1),
            KeyCode::Down => step(1),
            KeyCode::PageUp => step(-(v.visible.max(1) as i64)),
            KeyCode::PageDown => step(v.visible.max(1) as i64),
            KeyCode::Home => 0,
            KeyCode::End => n.saturating_sub(1),
            KeyCode::Enter => {
                self.stats_act(v.sel);
                return true;
            }
            KeyCode::Menu | KeyCode::F(10) => {
                self.stats_menu(v.sel, None);
                return true;
            }
            _ => return false,
        };
        if let Some(v) = self.page.stats_mut() {
            v.sel = sel;
        }
        true
    }

    /// The usual track menu, for a track row.
    fn stats_menu(&mut self, i: usize, at: Option<(u16, u16)>) {
        if let Some((crate::stats::Section::Tracks, row)) = self.stats_entry(i) {
            let at = at.or_else(|| self.hit_rect(&Hit::StatsRow(i)).map(|r| (r.x + 4, r.y + 1)));
            self.open_track_menu(Target::Track { uri: row.track_uri, name: row.name }, at);
        }
    }

    /// Keys for the focused Home; returns false for keys it doesn't use.
    fn home_key(&mut self, k: KeyEvent) -> bool {
        // the search bar holds the selection: Enter or typing opens Search (with what was typed), ↓ leaves it
        if matches!(self.page, Page::Home) && self.home_view.on_bar {
            let ctrl = k.modifiers.contains(KeyModifiers::CONTROL) || k.modifiers.contains(KeyModifiers::ALT);
            match k.code {
                KeyCode::Enter => {
                    self.run(Action::Search);
                    return true;
                }
                KeyCode::Char(c) if !ctrl => {
                    self.navigate(PageName::Search);
                    self.search.type_text(c.encode_utf8(&mut [0; 4]));
                    return true;
                }
                KeyCode::Up => return true,
                _ => {}
            }
        }
        if self.active_feed().is_none_or(|h| h.shelves.is_empty()) {
            return false;
        }
        let v = self.feed_view();
        match k.code {
            KeyCode::Left => v.move_sel(-1, 0),
            KeyCode::Right => v.move_sel(1, 0),
            KeyCode::Up => v.move_sel(0, -1),
            KeyCode::Down => v.move_sel(0, 1),
            KeyCode::PageUp => v.move_sel(0, -(v.visible.max(1) as i32)),
            KeyCode::PageDown => v.move_sel(0, v.visible.max(1) as i32),
            KeyCode::Enter => match v.sel {
                Some(c) => self.open_card(c),
                None => v.move_sel(0, 0),
            },
            KeyCode::Menu | KeyCode::F(10) => {
                if let Some(c) = v.sel {
                    self.open_menu(c, None);
                }
            }
            _ => return false,
        }
        true
    }

    // ── library & track lists ──────────────────────────────────────

    /// A page from the Daemon.
    pub fn track_page(&mut self, p: singularity_proto::TrackPage) {
        if p.uri == crate::tracks::LIKED {
            self.seed_liked(&p.tracks);
        }
        self.open.add_page(&p);
        self.failed_pages.remove(&p.uri);
        self.fetched.insert(p.uri.clone(), Instant::now());
        self.details_arrived(&p.uri);
        self.forget_old();
    }

    /// Has `uri` been kept longer than the Daemon keeps it fresh?
    fn stale(&self, uri: &str) -> bool {
        self.fetched.get(uri).is_some_and(|at| at.elapsed() >= KEPT_FOR)
    }

    /// Keep the newest [`KEPT`] lists and artist pages (never the one on screen).
    fn forget_old(&mut self) {
        if self.fetched.len() <= KEPT {
            return;
        }
        let shown = [self.list_view().map(|v| v.uri.as_str()), self.page.artist().map(|a| a.uri.as_str())];
        let mut by_age: Vec<(Instant, String)> = self.fetched.iter().filter(|(u, _)| !shown.contains(&Some(u.as_str()))).map(|(u, at)| (*at, u.clone())).collect();
        by_age.sort();
        for (_, uri) in by_age.into_iter().take(self.fetched.len() - KEPT) {
            self.fetched.remove(&uri);
            self.open.forget(&uri);
            self.artist_pages.remove(&uri);
        }
    }

    /// Every list and artist page goes, and the history that leads to them; one on screen gives way to Home.
    pub(crate) fn forget_pages(&mut self) {
        self.open = Default::default();
        self.artist_pages.clear();
        self.failed_pages.clear();
        self.fetched.clear();
        self.back.clear();
        self.forward.clear();
        if matches!(self.page, Page::List { .. } | Page::Artist(_)) {
            self.show(PageName::Home);
        }
    }

    /// Open sidebar row `row` (0 = Home, then the library).
    pub(crate) fn open_side(&mut self, row: usize) {
        self.sidebar.sel = row;
        if row == 0 {
            return self.run(Action::GoHome);
        }
        let Some(it) = self.library.as_ref().and_then(|l| l.items.get(row - crate::sidebar::FIXED)).cloned() else { return };
        match it.kind.as_str() {
            "folder" => self.say("Folders are listed with their playlists indented below"),
            // demo mode's "Make a folder called Demo" row opens nothing
            "hint" => {}
            _ => self.open(&it.uri, &it.name, &it.subtitle, &it.kind),
        }
    }

    /// Open something in the main Pane: an album, playlist or Liked Songs shows its track list, an artist its page.
    pub fn open(&mut self, uri: &str, name: &str, subtitle: &str, kind: &str) {
        // Home's "Liked Songs" shortcut comes as the user's collection URI
        let uri = if kind == "liked" || uri.ends_with(":collection") || uri.contains(":collection:") { crate::tracks::LIKED } else { uri };
        let kind = if kind.is_empty() { uri.split(':').nth(1).unwrap_or("") } else { kind };
        let page = match kind {
            _ if uri == crate::tracks::LIKED => PageName::List { uri: uri.into(), title: "Liked Songs".into(), subtitle: subtitle.into() },
            "playlist" | "album" => PageName::List { uri: uri.into(), title: name.into(), subtitle: subtitle.into() },
            "artist" => PageName::Artist { uri: uri.into(), name: name.into() },
            "show" => PageName::List { uri: uri.into(), title: name.into(), subtitle: subtitle.into() },
            // an episode opens its show, at that episode (the Daemon says which show)
            "episode" => {
                self.pending_episode = Some(uri.to_string());
                return self.send(Command::FindShow { uri: uri.into() });
            }
            // a card or link the Client has no page for: say so rather than leave the click unanswered
            _ => return self.say("Can't open that here"),
        };
        self.navigate(page);
    }

    /// A link: its kind is in its URI.
    pub fn open_link(&mut self, l: &singularity_proto::Link) {
        self.open(&l.uri, &l.name, "", "");
    }

    /// The show of an episode we asked about: open it there.
    pub fn episode_show(&mut self, episode: String, show: singularity_proto::Link) {
        if self.pending_episode.as_deref() != Some(episode.as_str()) {
            return;
        }
        self.pending_episode = None;
        self.navigate(PageName::List { uri: show.uri, title: show.name, subtitle: String::new() });
        if let Some(v) = self.list_view_mut() {
            v.reveal_uri = Some(episode);
        }
    }

    /// Search, while its page is open.
    pub fn searching(&self) -> Option<&crate::search::Search> {
        matches!(self.page, Page::Search).then_some(&self.search)
    }

    pub fn searching_mut(&mut self) -> Option<&mut crate::search::Search> {
        matches!(self.page, Page::Search).then_some(&mut self.search)
    }

    /// The view of the list shown, if a list is.
    pub fn list_view(&self) -> Option<&TrackView> {
        self.open.view(self.page.list()?)
    }

    pub fn list_view_mut(&mut self) -> Option<&mut TrackView> {
        let uri = self.page.list()?;
        self.open.view_mut(uri)
    }

    /// Is `uri`'s list the one shown?
    pub fn shows_list(&self, uri: &str) -> bool {
        self.page.list() == Some(uri)
    }

    /// Let `uri`'s list go and, if it's on screen, ask for it again from the top.
    pub(crate) fn refetch(&mut self, uri: &str) {
        self.open.drop_list(uri);
        self.failed_pages.remove(uri);
        if self.shows_list(uri) {
            self.send(Command::GetTracks { uri: uri.into() });
        }
    }

    /// The page shown, by name.
    pub fn current_page(&self) -> PageName {
        self.page.name()
    }

    /// Go to `p`, remembering where we were.
    pub fn navigate(&mut self, p: PageName) {
        let here = self.current_page();
        if here != p {
            self.back.push(here);
            self.forward.clear();
            self.pending_episode = None;
        }
        self.show(p);
    }

    fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.forward.push(self.current_page());
            self.pending_episode = None;
            self.show(p);
        }
    }

    fn go_forward(&mut self) {
        if let Some(p) = self.forward.pop() {
            self.back.push(self.current_page());
            self.pending_episode = None;
            self.show(p);
        }
    }

    /// Put `p` in the main Pane (no history change); the page left goes with its view (a list's stays as it was:
    /// sort, filter, scroll). Search left keeps its words as a recent search if their results showed (Q210 B).
    fn show(&mut self, p: PageName) {
        if matches!(self.page, Page::Search) && p != PageName::Search {
            self.search.keep_shown();
        }
        self.page = Page::Home;
        self.focus_on(Widget::Home);
        self.page = match p {
            PageName::Home => Page::Home,
            PageName::Search => Page::Search,
            PageName::Stats => {
                self.send(Command::GetStats { period: self.stats_period });
                Page::Stats(crate::stats::StatsView { period: self.stats_period, ..Default::default() })
            }
            PageName::Settings => {
                self.read_config_text();
                Page::Settings(Default::default())
            }
            PageName::List { uri, title, subtitle } => {
                // named as its view names it (a list left keeps the title it had)
                let v = self.open.open(&uri, || {
                    let mut v = TrackView::new(&uri, &title);
                    v.subtitle = subtitle;
                    v
                });
                let (title, subtitle) = (v.title.clone(), v.subtitle.clone());
                self.recheck_saved(&uri);
                if self.open.list(&uri).is_none_or(|l| !l.complete()) || self.stale(&uri) {
                    self.open.drop_list(&uri);
                    self.failed_pages.remove(&uri);
                    // fetched again from the top: a show asks for its older episodes again too
                    if let Some(v) = self.open.view_mut(&uri) {
                        v.more_for = None;
                    }
                    self.send(Command::GetTracks { uri: uri.clone() });
                }
                Page::List { uri, title, subtitle }
            }
            PageName::Artist { uri, name } => {
                self.recheck_saved(&uri);
                let mut a = crate::artist::ArtistView::new(&uri, &name);
                // a stale page shows until the fresh one arrives
                if let Some(p) = self.artist_pages.get(&uri) {
                    a.set_page(p.clone());
                }
                if !self.artist_pages.contains_key(&uri) || self.stale(&uri) {
                    self.failed_pages.remove(&uri);
                    self.send(Command::GetArtist { uri });
                }
                Page::Artist(Box::new(a))
            }
        };
    }

    /// An artist page from the Daemon.
    pub fn artist_page(&mut self, p: singularity_proto::ArtistPage) {
        if let Some(a) = self.page.artist_mut().filter(|a| a.uri == p.uri) {
            a.set_page(p.clone());
        }
        self.fetched.insert(p.uri.clone(), Instant::now());
        self.artist_pages.insert(p.uri.clone(), p);
        self.forget_old();
    }

    /// The Shelves on screen (Home's, the artist page's, the search results') and their view state.
    fn active_feed(&self) -> Option<&singularity_proto::HomeFeed> {
        match &self.page {
            Page::Search => Some(&self.search.feed),
            Page::Artist(a) => Some(&a.feed),
            Page::Home | Page::List { .. } | Page::Stats(_) | Page::Settings(_) => self.home.as_ref(),
        }
    }

    pub fn feed_view(&mut self) -> &mut HomeView {
        match &mut self.page {
            Page::Search => &mut self.search.shelves,
            Page::Artist(a) => &mut a.shelves,
            Page::Home | Page::List { .. } | Page::Stats(_) | Page::Settings(_) => &mut self.home_view,
        }
    }

    /// Keys on the search page: typing goes to the query; arrows move through songs, then the Shelves.
    fn search_key(&mut self, k: KeyEvent) -> bool {
        let Some(s) = self.searching_mut() else { return false };
        let songs = s.songs();
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL) || k.modifiers.contains(KeyModifiers::ALT);
        match k.code {
            KeyCode::Char(c) if !ctrl => s.type_text(c.encode_utf8(&mut [0; 4])),
            // empty: Backspace and Esc mean back
            KeyCode::Backspace => return s.erase(),
            KeyCode::Esc if !s.query().is_empty() => {
                s.clear();
            }
            KeyCode::Tab => {
                let c = s.chip + 1;
                s.set_chip(c);
            }
            KeyCode::BackTab => {
                let c = s.chip + crate::search::CHIPS.len() - 1;
                s.set_chip(c);
            }
            KeyCode::Down if s.query().trim().is_empty() => s.recent_sel = (s.recent_sel + 1).min(s.recent().len().saturating_sub(1)),
            KeyCode::Up if s.query().trim().is_empty() => s.recent_sel = s.recent_sel.saturating_sub(1),
            // a failed search asks again; an empty query runs the highlighted recent search
            KeyCode::Enter if s.failed().is_some() || s.query().trim().is_empty() => s.submit(),
            KeyCode::Down if s.track_sel.is_none_or(|i| i + 1 < songs) && songs > 0 && s.shelves.sel.is_none() => s.track_sel = Some(s.track_sel.map_or(0, |i| i + 1)),
            KeyCode::Down if s.track_sel.is_some() => {
                // past the last song: into the Shelves
                s.track_sel = None;
                s.shelves.move_sel(0, 0);
            }
            KeyCode::Up if s.track_sel.is_some_and(|i| i > 0) => s.track_sel = s.track_sel.map(|i| i - 1),
            // a short Pane shows the songs or the Shelves: ↑ from the Shelves' top row brings the songs back
            KeyCode::Up if s.short && songs > 0 && s.shelves.on_top_row() => {
                s.shelves.sel = None;
                s.track_sel = Some(songs - 1);
            }
            KeyCode::Enter if s.track_sel.is_some() => {
                let i = s.track_sel.unwrap_or(0);
                self.play_search_track(i);
            }
            // nothing highlighted and no answer for these words yet: they go out now, without waiting for a pause
            KeyCode::Enter if s.shelves.sel.is_none() && !s.answered() => s.submit(),
            // with a song highlighted the keys stay in the songs, the only highlight (#82, owner Q136): PgUp PgDn page
            // through them (by the songs shown), Home End go to the first and last; ↑ on the first song, ← and → do
            // nothing
            KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End if s.track_sel.is_some() => {
                let (i, page, last) = (s.track_sel.unwrap_or(0), s.song_rows.max(1), songs.saturating_sub(1));
                s.track_sel = Some(match k.code {
                    KeyCode::PageUp => i.saturating_sub(page),
                    KeyCode::PageDown => (i + page).min(last),
                    KeyCode::Home => 0,
                    _ => last,
                });
            }
            KeyCode::Up | KeyCode::Left | KeyCode::Right if s.track_sel.is_some() => {}
            _ => {
                // the Shelves take arrows and Enter like Home's
                return self.home_key(k);
            }
        }
        true
    }

    /// The Jam row: start a Jam on this device, or (asking again within 10 s) end the one this account runs.
    fn jam_row(&mut self) {
        match &self.jam {
            None => {
                if self.send_ok(Command::StartJam) {
                    self.say("Starting a Jam…");
                }
            }
            Some(j) if !j.owner => self.say("This Jam is someone else's: leave it from the phone that joined"),
            Some(_) => {
                if self.confirm_end_jam.take().is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
                    if self.send_ok(Command::EndJam) {
                        self.say("Ending the Jam (the music keeps playing)");
                    }
                } else {
                    self.confirm_end_jam = Some(Instant::now());
                    self.say("Press Enter again to end the Jam for everyone");
                }
            }
        }
    }

    /// `Event::Devices`: the picker's highlight stays on its device, or on the Jam's row; if the device is gone, on the
    /// one that took its place, never on the Jam's row. On the playing device (where it is when the picker opens) it goes
    /// to the one that plays now: the list it opened with may be old.
    pub(crate) fn devices_event(&mut self, mut devices: Vec<singularity_proto::Device>) {
        crate::patchbay::in_order(&mut devices);
        self.patchbay.keep_volume(&mut devices);
        let was = std::mem::replace(&mut self.devices, devices);
        self.patchbay.devices(&was, &self.devices);
        let Some(Popup::Devices { sel, jam }) = self.popup.as_mut() else { return };
        *jam = if was.is_empty() { *jam } else { *sel >= was.len() };
        let playing = self.devices.iter().position(|d| d.active).filter(|_| was.get(*sel).is_some_and(|d| d.active));
        *sel = if *jam { self.devices.len() } else { playing.unwrap_or_else(|| crate::patchbay::follow(&was, &self.devices, *sel)) };
    }

    fn devices_key(&mut self, k: KeyEvent) {
        let n = self.devices.len();
        self.patchbay.stay();
        let Some(Popup::Devices { sel, jam }) = self.popup.as_mut() else { return };
        match k.code {
            KeyCode::Up => *sel = sel.saturating_sub(1),
            // the row after the devices is the Jam's
            KeyCode::Down => *sel = (*sel + 1).min(n),
            KeyCode::Char('j') => self.jam_row(),
            // (no devices yet, and not here for the Jam: nothing is highlighted)
            KeyCode::Enter if n == 0 && !*jam => {}
            KeyCode::Enter => {
                let i = *sel;
                self.transfer_to(i);
            }
            KeyCode::Esc | KeyCode::Char('d') | KeyCode::Char('q') => self.close_if_open(Modal::Devices),
            _ => {}
        }
    }

    /// Move playback to device `i` of the list (and close the picker, a moment later where it shows the plug move,
    /// Q313; at once if it's chosen again); the row after the devices is the Jam's.
    pub(crate) fn transfer_to(&mut self, i: usize) {
        if i == self.devices.len() {
            return self.jam_row();
        }
        let linger = self.is_open(Modal::Devices) && self.patchbay.pictured();
        let Some(d) = self.devices.get(i).cloned() else { return self.close_if_open(Modal::Devices) };
        if d.active || self.patchbay.is_asked(&d.id) {
            self.close_if_open(Modal::Devices);
            if d.active {
                self.say(format!("Already playing on {}", d.name));
            }
            return;
        }
        let asked = self.send_ok(Command::Transfer { device_id: d.id.clone() });
        if linger && asked {
            self.patchbay.linger();
        } else {
            self.close_if_open(Modal::Devices);
        }
        if asked {
            self.patchbay.asked(&d.id);
            self.say(format!("Moving playback to {}", d.name));
        }
    }

    /// The device that's playing, when it isn't Singularity's own.
    pub fn remote_device(&self) -> Option<&singularity_proto::Device> {
        self.devices.iter().find(|d| d.active && !d.is_engine)
    }

    /// Whether (x, y) is on a song row of Search's results (its artist links and ♥ are on it).
    fn on_search_row(&self, x: u16, y: u16) -> bool {
        matches!(self.page, Page::Search) && self.hits.iter().any(|(r, h)| matches!(h, Hit::SearchTrack(_)) && r.y == y && x >= r.x && x < r.right())
    }

    fn play_search_track(&mut self, i: usize) {
        let Some(s) = self.searching_mut() else { return };
        let Some(uri) = s.rows().get(i).map(|t| t.uri.clone()) else { return };
        s.remember();
        self.send(Command::Play { uri: Some(uri) });
    }

    fn play_artist(&mut self) {
        if let Some(a) = self.page.artist() {
            let uri = a.uri.clone();
            self.send(Command::Play { uri: Some(uri) });
        }
    }

    /// Popular track `i`: the artist's context from that track.
    fn play_top(&mut self, i: usize) {
        let Some(a) = self.page.artist() else { return };
        let Some(t) = a.page.as_ref().and_then(|p| p.top_tracks.get(i)) else { return };
        let cmd = Command::PlayFrom { context_uri: a.uri.clone(), index: i as u32, track_uri: Some(t.uri.clone()) };
        self.send(cmd);
    }

    /// Highlight Card `c` in the Shelves shown; on Search the song highlight goes, so only one is ever live (#82).
    fn pick_card(&mut self, c: CardRef) {
        self.feed_view().sel = Some(c);
        if matches!(self.page, Page::Search) {
            self.search.track_sel = None;
        }
    }

    /// Open a Home Card (clicking never plays it: the list opens, with ▶ Play there).
    fn open_card(&mut self, c: CardRef) {
        self.pick_card(c);
        // opening a result is what makes a search worth remembering
        if let Some(s) = self.searching_mut() {
            s.remember();
        }
        if let Some(k) = self.card(c).cloned() {
            // a track has no page: it plays
            if k.kind == "track" {
                return self.send(Command::Play { uri: Some(k.uri) });
            }
            self.open(&k.uri, &k.name, &k.subtitle, &k.kind);
        }
    }

    /// ▶ Play on the open list: the whole context from its first track.
    fn play_view(&mut self) {
        let Some(uri) = self.list_view().map(|v| v.uri.clone()) else { return };
        if self.book_refused(&uri) {
            return;
        }
        let Some(v) = self.list_view() else { return };
        let cmd = if v.uri == crate::tracks::LIKED {
            Command::PlayFrom { context_uri: v.uri.clone(), index: 0, track_uri: None }
        } else {
            Command::Play { uri: Some(v.uri.clone()) }
        };
        self.send(cmd);
    }

    fn sort(&mut self, col: Col) {
        match self.list_view_mut() {
            Some(v) => v.cycle_sort(col),
            None => self.say("Open a playlist, album or Liked Songs to sort it"),
        }
    }

    /// A book on librespot, which Spotify won't give chapter keys (D57): says what plays them instead.
    fn book_refused(&mut self, uri: &str) -> bool {
        let book = self.open.list(uri).and_then(|l| l.header.as_ref()).is_some_and(|h| h.book);
        if book && self.engine_kind == singularity_proto::EngineKind::Librespot {
            self.say(singularity_proto::AUDIOBOOKS_NEED);
            return true;
        }
        false
    }

    /// Play the row at view position `vi`: the context starts at that track's place in the original list.
    fn play_row(&mut self, vi: usize) {
        let (Some(v), Some((ri, row))) = (self.list_view(), self.open.row_at(self.page.list().unwrap_or_default(), vi)) else { return };
        if !row.playable {
            return self.say("This track isn't available");
        }
        let uri = v.uri.clone();
        let cmd = Command::PlayFrom { context_uri: uri.clone(), index: ri as u32, track_uri: Some(row.uri.clone()) };
        if self.book_refused(&uri) {
            return;
        }
        self.send(cmd);
    }

    pub(crate) fn queue_key(&mut self, k: KeyEvent) -> bool {
        let n = self.playback.queue.len();
        if n == 0 {
            return false;
        }
        match k.code {
            KeyCode::Up => self.queue_view.move_sel(-1, n),
            KeyCode::Down => self.queue_view.move_sel(1, n),
            KeyCode::Delete | KeyCode::Backspace => {
                let Some(q) = self.playback.queue.get(self.queue_view.sel).cloned() else { return true };
                if q.source == "queue" {
                    let uid = (!q.uid.is_empty()).then_some(q.uid);
                    self.send(Command::RemoveFromQueue { uri: q.item.uri, uid });
                } else {
                    self.say("Only tracks you queued can be removed");
                }
            }
            KeyCode::Enter if crate::departures::on(self) => self.play_queued(self.queue_view.sel),
            KeyCode::Menu | KeyCode::F(10) | KeyCode::Enter => {
                let i = self.queue_view.sel;
                self.open_queue_menu(i, None);
            }
            _ => return false,
        }
        true
    }

    fn tracks_key(&mut self, k: KeyEvent) -> bool {
        let len = self.open.order(self.page.list().unwrap_or_default()).len();
        let removable = self.rows_removable();
        let Some(v) = self.list_view_mut() else { return false };
        let page = v.visible.max(1) as i64;
        match k.code {
            // Alt+↑↓: the selected row moves one place in your own playlist (#55)
            KeyCode::Up | KeyCode::Down if k.modifiers.contains(KeyModifiers::ALT) => {
                let (sel, d) = (v.sel, if k.code == KeyCode::Up { -1 } else { 1 });
                self.nudge_row(sel, d);
            }
            KeyCode::Up => v.move_sel(-1, len),
            KeyCode::Down => v.move_sel(1, len),
            KeyCode::PageUp => v.move_sel(-page, len),
            KeyCode::PageDown => v.move_sel(page, len),
            KeyCode::Home => v.move_sel(-(len as i64), len),
            KeyCode::End => v.move_sel(len as i64, len),
            KeyCode::Enter => {
                let sel = v.sel;
                self.play_row(sel);
            }
            KeyCode::Menu | KeyCode::F(10) => {
                let sel = v.sel;
                self.open_row_menu(sel, None);
            }
            KeyCode::Delete if removable => {
                let sel = v.sel;
                self.remove_row(sel);
            }
            // Esc clears the filter, then goes back to Home (it never quits from inside a list)
            KeyCode::Esc if !v.filter.is_empty() => {
                let uri = v.uri.clone();
                self.open.set_filter(&uri, String::new());
            }
            KeyCode::Esc => self.run(Action::Back),
            _ => return false,
        }
        true
    }

    fn filter_key(&mut self, k: KeyEvent) {
        let len = self.open.order(self.page.list().unwrap_or_default()).len();
        let Some(v) = self.list_view_mut() else { return };
        let filter = match k.code {
            KeyCode::Esc => {
                v.filtering = false;
                String::new()
            }
            KeyCode::Enter => return v.filtering = false,
            KeyCode::Backspace => {
                let mut f = v.filter.clone();
                f.pop();
                f
            }
            KeyCode::Up => return v.move_sel(-1, len),
            KeyCode::Down => return v.move_sel(1, len),
            KeyCode::Char(c) if crate::keymap::types(k) => format!("{}{c}", v.filter),
            _ => return,
        };
        self.open.set_filter(self.page.list().unwrap_or_default(), filter);
    }

    pub(crate) fn side_key(&mut self, k: KeyEvent) -> bool {
        let n = crate::sidebar::len(self);
        match k.code {
            KeyCode::Up => self.sidebar.move_sel(-1, n),
            KeyCode::Down => self.sidebar.move_sel(1, n),
            KeyCode::Enter | KeyCode::Right => {
                let row = self.sidebar.sel;
                self.open_side(row);
                if row > 0 && self.list_view().is_some() {
                    self.focus_on(Widget::Home);
                }
            }
            KeyCode::Menu | KeyCode::F(10) => {
                let row = self.sidebar.sel;
                self.open_side_menu(row, None);
            }
            _ => return false,
        }
        true
    }

    fn card(&self, c: CardRef) -> Option<&singularity_proto::Card> {
        self.active_feed()?.shelves.get(c.shelf)?.cards.get(c.card)
    }

    /// Where a menu's Card is in the Shelves on screen now.
    fn target_card(&self, t: &Target) -> Option<CardRef> {
        match t {
            Target::Card(id) => id.find(self.active_feed()?),
            _ => None,
        }
    }

    fn play_card(&mut self, c: CardRef) {
        self.pick_card(c);
        if let Some(uri) = self.card(c).map(|k| k.uri.clone()) {
            self.send(Command::Play { uri: Some(uri) });
        }
    }

    /// Right-click (or the Menu key) on a Card. `at` is the pointer; None opens it under the selected Card.
    pub fn open_menu(&mut self, c: CardRef, at: Option<(u16, u16)>) {
        let Some(card) = self.card(c) else { return };
        let (kind, uri) = (card.kind.clone(), card.uri.clone());
        let mut items = vec![("Play".to_string(), MenuAct::Play)];
        if matches!(kind.as_str(), "track" | "episode") {
            items.push(("Play next".into(), MenuAct::PlayNext));
            items.push(("Add to queue".into(), MenuAct::Queue));
        }
        if kind == "track" {
            items.push(("Add to playlist…".into(), MenuAct::AddToPlaylist));
        }
        if matches!(kind.as_str(), "album" | "artist" | "playlist" | "show") {
            items.push((format!("Go to {kind}"), MenuAct::GoTo));
        }
        if kind == "episode" {
            items.push(("Go to show".into(), MenuAct::GoTo));
        }
        items.extend(self.save_entry(&uri));
        items.extend(self.demo_entry(&kind, &uri));
        items.push(("Copy link".into(), MenuAct::CopyLink));
        let at = at.or_else(|| self.hit_rect(&Hit::Card(c)).map(|r| (r.x + 2, r.y + 1))).unwrap_or((0, 0));
        let Some(id) = self.active_feed().and_then(|f| CardId::of(f, c)) else { return };
        self.pick_card(c);
        self.open_popup(Popup::Menu(Menu { at, target: Target::Card(id), items, selected: 0 }));
    }

    /// Right-click on a track-list row.
    pub fn open_row_menu(&mut self, vi: usize, at: Option<(u16, u16)>) {
        let Some(id) = self.open.id_at(self.page.list().unwrap_or_default(), vi) else { return };
        if let Some(v) = self.list_view_mut() {
            v.sel = vi;
        }
        let mut items = vec![("Play from here".to_string(), MenuAct::PlayHere), ("Play next".into(), MenuAct::PlayNext), ("Add to queue".into(), MenuAct::Queue)];
        items.push(("Add to playlist…".into(), MenuAct::AddToPlaylist));
        if self.rows_removable() {
            items.push(("Remove from this playlist".into(), MenuAct::RemoveFromPlaylist));
        }
        if let Some((uri, ..)) = self.target_track(&Target::Row(id.clone())) {
            items.extend(self.save_entry(&uri));
        }
        items.push(("Copy link".into(), MenuAct::CopyLink));
        let at = at.or_else(|| self.hit_rect(&Hit::Track(vi)).map(|r| (r.x + 4, r.y + 1))).unwrap_or((0, 0));
        self.open_popup(Popup::Menu(Menu { at, target: Target::Row(id), items, selected: 0 }));
    }

    /// Right-click on a queue entry.
    /// A dragged song let go: shown in its new place at once, then moved on Spotify (if Spotify refuses, the Daemon
    /// sends the real queue back).
    pub(crate) fn drop_queued(&mut self, d: crate::queue::QueueDrag) {
        // the queue can have changed during the drag, so find the song again by its uid/URI and never subtract a
        // stale index from another (a track change, or a phone editing the queue, shifts both)
        let Some(from) = d.index_in(&self.playback.queue) else { return };
        let Some((start, len)) = crate::queue::section(self, from) else { return };
        let d = crate::queue::QueueDrag { from, ..d };
        if d.to == d.from && !d.into_queue {
            return;
        }
        let e = &self.playback.queue[from];
        let (uri, uid) = (e.item.uri.clone(), (!e.uid.is_empty()).then(|| e.uid.clone()));
        // where it lands: the place among the queued songs (into your queue), else among its own section; `to` is
        // Spotify's section-relative place, `at` the index in the queue as it is after the song is taken out
        let (to, at) = if d.into_queue {
            let at = d.to.min(crate::queue::queued(self));
            (at, at)
        } else {
            let at = d.to.clamp(start, start + len - 1);
            (at.saturating_sub(start), at)
        };
        if !self.send_ok(Command::MoveInQueue { uri, uid, to, into_queue: d.into_queue }) {
            return;
        }
        self.playback.queue = crate::queue::preview(&self.playback.queue, Some(crate::queue::QueueDrag { to: at, ..d }));
        self.queue_view.place(at.min(self.playback.queue.len().saturating_sub(1)));
    }

    pub fn open_queue_menu(&mut self, i: usize, at: Option<(u16, u16)>) {
        let Some(q) = self.playback.queue.get(i).cloned() else { return };
        self.queue_view.place(i);
        let queued = q.source == "queue";
        let mut items = vec![];
        if queued {
            items.push(("Remove from queue".to_string(), MenuAct::Dequeue));
        } else {
            items.push(("Play next".to_string(), MenuAct::PlayNext));
        }
        if self.playback.queue.iter().any(|q| q.source == "queue") {
            items.push(("Clear queue".into(), MenuAct::ClearQueue));
        }
        items.push(("Add to playlist…".into(), MenuAct::AddToPlaylist));
        items.extend(self.save_entry(&q.item.uri));
        items.push(("Copy link".into(), MenuAct::CopyLink));
        // (under the song: a big queue's songs are two rows tall)
        let at = at.or_else(|| self.hit_rect(&Hit::QueueRow(i)).map(|r| (r.x + 4, r.bottom()))).unwrap_or((0, 0));
        let target = Target::Queued { uri: q.item.uri.clone(), uid: q.uid.clone(), name: q.item.name.clone(), queued };
        self.open_popup(Popup::Menu(Menu { at, target, items, selected: 0 }));
    }

    /// Right-click on any other track (`target`: search results, an artist's popular tracks).
    fn open_track_menu(&mut self, target: Target, at: Option<(u16, u16)>) {
        let Some((uri, ..)) = self.target_track(&target) else { return };
        let mut items = vec![("Play next".to_string(), MenuAct::PlayNext), ("Add to queue".into(), MenuAct::Queue), ("Add to playlist…".into(), MenuAct::AddToPlaylist)];
        if uri.starts_with("spotify:episode:") {
            items.push(("Go to show".into(), MenuAct::GoTo));
        }
        items.extend(self.save_entry(&uri));
        items.push(("Copy link".into(), MenuAct::CopyLink));
        self.open_popup(Popup::Menu(Menu { at: at.unwrap_or((0, 0)), target, items, selected: 0 }));
    }

    /// A ♥ / Save / Follow button. Removing a playlist takes a second click (it may be your own).
    fn save_clicked(&mut self, l: singularity_proto::Link) {
        let playlist = l.uri.starts_with("spotify:playlist:") && self.is_saved(&l.uri) == Some(true);
        let confirmed = self.confirm_remove.take().is_some_and(|(u, t)| u == l.uri && t.elapsed() < Duration::from_secs(3));
        if playlist && !confirmed {
            self.confirm_remove = Some((l.uri, Instant::now()));
            return self.say("Click again to remove this playlist from Your Library");
        }
        self.toggle_saved(&l.uri, &l.name);
    }

    pub(crate) fn hit_rect(&self, h: &Hit) -> Option<Rect> {
        self.hits.iter().find(|(_, x)| x == h).map(|(r, _)| *r).or_else(|| self.plan().rect_of(h))
    }

    /// URI and name of a menu's target.
    pub(crate) fn target_track(&self, t: &Target) -> Option<(String, String, String)> {
        match t {
            Target::Card(_) => self.target_card(t).and_then(|c| self.card(c)).map(|k| (k.uri.clone(), k.name.clone(), k.kind.clone())),
            Target::Row(id) => self.open.find(self.page.list()?, id).map(|(_, row)| (row.uri.clone(), row.name.clone(), "track".into())),
            Target::Queued { uri, name, .. } | Target::Track { uri, name } | Target::Found { uri, name } => Some((uri.clone(), name.clone(), "track".into())),
            Target::Library { uri, name } => Some((uri.clone(), name.clone(), uri.split(':').nth(1).unwrap_or("").into())),
            Target::Pane(_) => None,
        }
    }

    pub(crate) fn menu_run(&mut self, i: usize) {
        let Some(m) = self.take_menu() else { return };
        let Some((_, act)) = m.items.get(i).cloned() else { return };
        if let Target::Pane(id) = m.target {
            return self.pane_menu_run(id, act);
        }
        // a search result (a song, or a Card of its Shelves) used from its menu: the search is worth remembering
        if matches!(m.target, Target::Found { .. }) || (matches!(m.target, Target::Card(_)) && matches!(self.page, Page::Search)) {
            self.search.remember();
        }
        let Some((uri, name, kind)) = self.target_track(&m.target) else {
            // (another Client took it out, or the list was fetched again without it)
            match m.target {
                Target::Row(_) => self.say("That song isn't in the list any more"),
                Target::Card(_) => self.say("That isn't here any more"),
                _ => {}
            }
            return;
        };
        // where a row shows now
        let shown_at = |app: &App| match &m.target {
            Target::Row(id) => app.open.find(app.page.list()?, id).map(|(vi, _)| vi),
            _ => None,
        };
        let name = if name.is_empty() { "it".to_string() } else { name };
        match act {
            MenuAct::Play => match self.target_card(&m.target) {
                Some(c) => self.play_card(c),
                _ => self.send(Command::Play { uri: Some(uri) }),
            },
            MenuAct::PlayHere => {
                if let Some(vi) = shown_at(self) {
                    self.play_row(vi);
                }
            }
            MenuAct::PlayNext => {
                if self.send_ok(Command::PlayNext { uri }) {
                    self.say(format!("{name} plays next"));
                }
            }
            MenuAct::Queue => {
                if self.send_ok(Command::AddToQueue { uri }) {
                    self.say(format!("Queued {name}"));
                }
            }
            MenuAct::Dequeue => {
                let uid = match &m.target {
                    Target::Queued { uid, .. } if !uid.is_empty() => Some(uid.clone()),
                    _ => None,
                };
                self.send(Command::RemoveFromQueue { uri, uid });
            }
            MenuAct::ClearQueue => self.run(Action::ClearQueue),
            MenuAct::GoTo => match self.target_card(&m.target) {
                Some(c) => self.open_card(c),
                // an episode row: its show, at that episode
                _ if uri.starts_with("spotify:episode:") => self.open(&uri, &name, "", "episode"),
                _ => self.say(format!("{} pages arrive with #11", capitalise(&kind))),
            },
            MenuAct::CopyLink => {
                self.clipboard = Some(web_link(&uri));
                self.say("Link copied");
            }
            MenuAct::Save => self.toggle_saved(&uri, &name),
            MenuAct::AddToPlaylist => self.ask_add(vec![uri], &name),
            MenuAct::RemoveFromPlaylist => {
                if let Some(vi) = shown_at(self) {
                    self.remove_row(vi);
                }
            }
            MenuAct::NewPlaylist => self.ask_new_playlist(),
            MenuAct::EditPlaylist => self.edit_details(&uri),
            MenuAct::ChangeCover => self.ask_cover(&uri),
            MenuAct::RemoveCover => self.remove_cover(&uri),
            MenuAct::DeletePlaylist => self.delete_playlist(&uri),
            MenuAct::AddToDemo => self.add_to_demo(&uri, &name),
            MenuAct::ReplaceWidget | MenuAct::Split(_) | MenuAct::Arrange | MenuAct::ClosePane => {}
        }
    }

    fn menu_key(&mut self, k: KeyEvent) {
        let Some(m) = self.menu_mut() else { return };
        match k.code {
            KeyCode::Esc => self.close_if_open(Modal::Menu),
            KeyCode::Up => m.selected = m.selected.saturating_sub(1),
            KeyCode::Down => m.selected = (m.selected + 1).min(m.items.len().saturating_sub(1)),
            // on the Split row, ← → light the side Enter splits
            KeyCode::Left | KeyCode::Right => {
                let right = k.code == KeyCode::Right;
                if let Some((_, MenuAct::Split(side))) = m.items.get_mut(m.selected) {
                    *side = crate::arrange::next_side(*side, right);
                }
            }
            KeyCode::Enter => {
                let i = m.selected;
                self.menu_run(i);
            }
            _ => {}
        }
    }

    /// Keys while the setup wizard is open.
    fn wizard_key(&mut self, k: KeyEvent) {
        use crate::setup::Step;
        let step = crate::setup::step(self);
        match k.code {
            KeyCode::Esc => {
                self.setup.dismissed = true;
                self.setup.forced = false;
                self.setup.rekey = false;
            }
            KeyCode::Char(c) if step == Step::Key && crate::keymap::types(k) => self.setup.key.push(c),
            KeyCode::Backspace if step == Step::Key => {
                self.setup.key.pop();
            }
            KeyCode::Enter if step == Step::Key => {
                let key = std::mem::take(&mut self.setup.key);
                if !key.trim().is_empty() {
                    self.setup.rekey = false;
                    self.send(Command::SetSoloistKey { key: key.trim().to_string() });
                }
            }
            KeyCode::Char('k') | KeyCode::Char('K') if step == Step::Engine => self.setup.rekey = true,
            KeyCode::Enter if step == Step::Login && !matches!(self.catalogue, Some(CatalogueStatus::LoginPending { .. })) => self.run(Action::Login),
            // the Spotify app isn't on Connect: Enter restarts it
            KeyCode::Enter if step == Step::Connect => self.run(Action::RestartEngine),
            KeyCode::Char(' ') if step == Step::Audio => self.run(Action::TogglePlay),
            KeyCode::Enter if matches!(step, Step::Audio | Step::Done) => {
                self.setup.forced = false;
                self.setup.dismissed = true;
            }
            _ => {}
        }
    }

    /// Pasted text (bracketed paste): into the wizard's key field, the palette or the filter.
    pub fn paste(&mut self, s: &str) {
        if self.wake() {
            return;
        }
        let s = s.trim();
        // into what's on top (D83)
        let top = self.modal();
        if top == Some(Modal::Wizard) && crate::setup::step(self) == crate::setup::Step::Key {
            self.setup.key.push_str(s);
        } else if top == Some(Modal::Cover) {
            self.cover_paste(s);
        } else if top == Some(Modal::Details) {
            self.details_paste(s);
        } else if let Some(a) = self.adding_mut() {
            a.filter.extend(s.chars().filter(|c| !c.is_control()).take(100));
            a.sel = 0;
        } else if let Some(n) = self.naming_mut() {
            n.text.extend(s.chars().filter(|c| !c.is_control()).take(100usize.saturating_sub(n.text.chars().count())));
        } else if let Some(p) = self.palette_mut() {
            p.query.push_str(s);
            p.selected = 0;
        } else if let Some(p) = self.widget_picker_mut() {
            p.query.extend(s.chars().filter(|c| !c.is_control()).take(40usize.saturating_sub(p.query.chars().count())));
            p.sel = 0;
        } else if self.popup.is_none() && let Some(v) = self.list_view().filter(|v| v.filtering) {
            let (uri, f) = (v.uri.clone(), format!("{}{s}", v.filter));
            self.open.set_filter(&uri, f);
        }
    }

    fn palette_key(&mut self, k: KeyEvent) {
        let n = self.palette_items().len();
        let Some(p) = self.palette_mut() else { return };
        match k.code {
            KeyCode::Esc => self.close_if_open(Modal::Palette),
            KeyCode::Up => p.selected = p.selected.saturating_sub(1),
            KeyCode::Down => p.selected = (p.selected + 1).min(n.saturating_sub(1)),
            KeyCode::Backspace => {
                p.query.pop();
                p.selected = 0;
            }
            KeyCode::Char(c) if crate::keymap::types(k) => {
                p.query.push(c);
                p.selected = 0;
            }
            KeyCode::Enter => {
                let sel = p.selected;
                self.palette_run(sel);
            }
            _ => {}
        }
    }

    // ── seek & volume ─────────────────────────────────────────────────

    pub fn duration_ms(&self) -> u64 {
        self.playback.item.as_ref().map(|i| i.duration_ms).unwrap_or(0)
    }

    /// Where the lyrics and karaoke are in the song: the seek bar's place less `lyrics.delay_ms` (D67), so the words
    /// can wait for an output that plays later than the player says.
    pub fn lyrics_position(&self, now_ms: u64) -> u64 {
        (self.display_position(now_ms) as i64 - self.config.lyrics.delay()).max(0) as u64
    }

    /// Where the seek bar stands: the drag target, a pending nudge, or the interpolated playback position.
    pub fn display_position(&self, now_ms: u64) -> u64 {
        match self.gesture.scrub() {
            Some(s) if s.bar == Bar::Seek => s.value,
            _ => self.nudge.seek.unwrap_or_else(|| self.playback.position_at(now_ms)),
        }
    }

    pub fn display_volume(&self) -> u8 {
        match self.gesture.scrub() {
            Some(s) if s.bar == Bar::Volume => s.value as u8,
            _ => self.nudge.volume.unwrap_or(self.playback.volume),
        }
    }

    fn nudge_seek(&mut self, delta_ms: i64) {
        let dur = self.duration_ms();
        if dur == 0 {
            return;
        }
        let base = self.display_position(singularity_proto::now_ms()) as i64;
        self.nudge.seek = Some((base + delta_ms).clamp(0, dur as i64) as u64);
        self.nudge.due = Some(Instant::now() + NUDGE_SETTLE);
    }

    fn nudge_volume(&mut self, delta: i64) {
        self.nudge.volume = Some((self.display_volume() as i64 + delta).clamp(0, 100) as u8);
        self.nudge.due = Some(Instant::now() + NUDGE_SETTLE);
    }

    /// Frames a second: 30, or `visuals.unfocused_fps` while the terminal isn't focused (D60, D62); while anything
    /// moves (a held Widget's chip, a divider being dragged) `visuals.motion_fps`, focused or not. Unfocused, with
    /// nothing playing and no input for `pace::AWAY_AFTER`: `pace::AWAY_FPS` (#235).
    /// The karaoke ball, moving on the pixel tier and focused: up to 60 (it glides along the line as it is sung; more
    /// buys nothing a singer sees, and every frame is a whole redraw).
    pub fn frame_rate(&self, focused: bool) -> u64 {
        if self.moving_now() {
            return self.motion_fps();
        }
        if focused && self.lyrics.karaoke().smooth() {
            return self.motion_fps().min(60);
        }
        if focused {
            return 30;
        }
        let fps = self.config.visuals.unfocused_fps.clamp(1, 30) as u64;
        if self.out_of_sight || self.left_alone() { fps.min(crate::pace::AWAY_FPS) } else { fps }
    }

    /// Nothing plays and nobody has touched the Client for `pace::AWAY_AFTER`: in an unfocused terminal it is likely
    /// out of view (#235).
    fn left_alone(&self) -> bool {
        self.playback.status != singularity_proto::PlayStatus::Playing && self.last_input.elapsed() >= crate::pace::AWAY_AFTER
    }

    /// The frame rate for motion (`visuals.motion_fps`, 30–240).
    pub fn motion_fps(&self) -> u64 {
        self.config.visuals.motion_fps.clamp(30, 240) as u64
    }

    /// Whether something on screen is moving with the pointer or on its way somewhere (a Widget picked up with Enter
    /// moves with the keys only).
    pub fn moving_now(&self) -> bool {
        crate::arrange::Arrange::moving_now(&self.gesture) || matches!(self.gesture, Some(Gesture::Device(_)))
    }

    /// Called every frame: sends nudges once they've settled.
    pub fn tick(&mut self) {
        self.open_audio_ask_when_free();
        self.poll_config();
        self.poll_themes(false);
        let idle = &self.config.idle;
        let (still, after) = (self.last_input.elapsed().as_secs_f32(), idle.minutes * 60.0);
        let due = self.idle_preview || (idle.enabled && idle.minutes > 0.0 && (after..after + IDLE_OUT_SECS).contains(&still));
        match (due, self.idle_since) {
            (true, None) => self.idle_since = Some(Instant::now()),
            (false, Some(_)) => self.idle_since = None,
            _ => {}
        }
        self.end_play_hold();
        let dt = self.last_tick.elapsed().as_secs_f32().min(0.1);
        self.last_tick = Instant::now();
        self.hole.advance(dt, self.meters.frame.as_ref());
        self.preview_tick();
        // the focus moved, whichever way (Tab, a click, a menu, an undo): show where it went
        if self.focus_seen.is_some_and(|f| f != self.focus) {
            self.light_focus();
        }
        self.focus_seen = Some(self.focus);
        // search while typing, once typing pauses
        if let Some(q) = self.searching_mut().and_then(|s| s.due()) {
            self.send(Command::Search { query: q });
        }
        // lyrics follow the track, if a lyrics or karaoke Pane is on screen; a karaoke Pane wants word timing too, so
        // one that comes on screen asks again (D67)
        if let Some(uri) = self.playback.item.as_ref().map(|i| i.uri.clone()).filter(|u| !u.is_empty())
            && matches!(self.link, Link::Connected { .. })
        {
            // (a tree walk each frame, no layout maths)
            let (lyrics, karaoke) = (self.shows(Widget::Lyrics), self.shows(Widget::Karaoke));
            if let Some(words) = self.lyrics.ask(&uri, lyrics, karaoke) {
                self.send(Command::GetLyrics { uri, words });
            }
        }
        // the ♥ in the player bar follows the track
        if let Some(uri) = self.playback.item.as_ref().map(|i| i.uri.clone()).filter(|u| crate::saved::savable(u))
            && self.saved.checked_now.as_deref() != Some(uri.as_str())
            && matches!(self.link, Link::Connected { .. })
        {
            self.saved.checked_now = Some(uri.clone());
            self.recheck_saved(&uri);
        }
        // the health check refreshes itself while it's open
        if self.is_open(Modal::Health) && self.health_asked.is_none_or(|t| t.elapsed() > Duration::from_secs(3)) {
            self.health_asked = Some(Instant::now());
            if matches!(self.link, Link::Connected { .. }) {
                self.send(Command::GetHealth);
            }
        }
        if !self.told_backend
            && let Some(b) = self.hole.backend()
        {
            self.told_backend = true;
            self.say(format!("Visuals: {b}"));
        }
        if self.nudge.due.is_some_and(|d| Instant::now() >= d) {
            self.flush_nudge();
        }
        self.patchbay_tick();
        self.demo_tick();
    }

    fn flush_nudge(&mut self) {
        let n = std::mem::take(&mut self.nudge);
        if let Some(ms) = n.seek {
            self.seek_to(ms);
        }
        if let Some(v) = n.volume {
            self.set_volume(v);
        }
    }

    /// Sends the seek and moves the local position anchor, so the bar doesn't snap back while the Daemon answers.
    pub(crate) fn seek_to(&mut self, ms: u64) {
        self.send(Command::Seek { position_ms: ms });
        self.playback.position_ms = ms;
        self.playback.timestamp_ms = singularity_proto::now_ms();
    }

    pub(crate) fn set_volume(&mut self, percent: u8) {
        if percent != self.playback.volume {
            self.send(Command::SetVolume { percent });
            self.playback.volume = percent;
            self.volume_hold = Some((percent, Instant::now()));
        }
    }

    /// The Daemon's playback, keeping a volume just set here until the player says so too (or 2.5 s pass: then the
    /// player's word stands, so a refused change shows as refused).
    /// Space: the bar flips at once, not when the player's answer arrives (up to a second later, which read as "Space
    /// did nothing" and invited a second press that undid the first).
    ///
    /// What is sent is what the press means on screen: Pause when the bar shows playing, Play when it shows paused,
    /// never a blind toggle that the Daemon would work out from its own view. Pressed while that view and the bar
    /// disagreed (fast presses as the app starts), a toggle paused what the bar showed paused, and the bar, holding
    /// the press, then showed the opposite of the music for good (the owner, 2026-11-05). Only with nothing known yet
    /// (no state, no track) does the Daemon decide.
    fn toggle_play(&mut self) {
        use singularity_proto::PlayStatus::*;
        let p = &self.playback;
        let to = match p.status {
            Playing | Buffering => Paused,
            Paused if p.item.is_some() => Playing,
            _ => return self.send(Command::TogglePlay),
        };
        self.send(if to == Playing { Command::Play { uri: None } } else { Command::Pause });
        let p = &mut self.playback;
        let now = singularity_proto::now_ms();
        p.position_ms = p.position_at(now);
        p.timestamp_ms = now;
        p.speed = if to == Playing { 1.0 } else { 0.0 };
        p.status = to;
        self.play_hold = Some((to, Instant::now()));
    }

    pub fn playback_event(&mut self, mut p: singularity_proto::PlaybackState) {
        if let Some((s, at)) = self.play_hold {
            let same_track = p.item.as_ref().map(|i| &i.uri) == self.playback.item.as_ref().map(|i| &i.uri);
            if Self::agrees(p.status, s) || at.elapsed() > PLAY_HOLD || !same_track {
                self.play_hold = None;
                self.held_answer = None;
            } else {
                // an answer from before the press: keep what was pressed for now, and this answer for when the hold
                // ends (if nothing newer comes, it is the player's last word)
                self.held_answer = Some(p.clone());
                (p.status, p.position_ms, p.timestamp_ms, p.speed) = (s, self.playback.position_ms, self.playback.timestamp_ms, self.playback.speed);
            }
        }
        if let Some((v, at)) = self.volume_hold {
            if p.volume == v || at.elapsed() > Duration::from_millis(2500) {
                self.volume_hold = None;
            } else {
                p.volume = v;
            }
        }
        // a seek still settling, or the seek bar still held, was meant for the song before
        if p.item.as_ref().map(|i| &i.uri) != self.playback.item.as_ref().map(|i| &i.uri) {
            self.nudge.seek = None;
            self.gesture.take_if(|g| matches!(g, Gesture::Scrub(s) if s.bar == Bar::Seek));
        }
        // the queue's highlight stays on its song, not its slot (a skip shifts every slot by one), shown or not (an
        // unfocused queue doesn't scroll to it: `queue::draw`), once the user has placed it
        self.queue_view.queue_changed(&self.playback.queue, &p.queue);
        self.playback = p;
    }

    /// A reported status that is what was pressed: buffering after Play is playing on its way.
    fn agrees(reported: singularity_proto::PlayStatus, pressed: singularity_proto::PlayStatus) -> bool {
        use singularity_proto::PlayStatus::*;
        reported == pressed || (reported, pressed) == (Buffering, Playing)
    }

    /// Tests: the hold on a pressed play/pause as if it had run out.
    #[cfg(test)]
    pub(crate) fn age_play_hold(&mut self) {
        self.play_hold = self.play_hold.map(|(s, at)| (s, at - PLAY_HOLD - Duration::from_millis(1)));
    }

    /// The hold on a pressed play/pause has run out: the player's last word stands, even if it came during the hold
    /// and nothing has come since (called every frame).
    fn end_play_hold(&mut self) {
        if self.play_hold.is_some_and(|(_, at)| at.elapsed() > PLAY_HOLD) {
            self.play_hold = None;
            if let Some(p) = self.held_answer.take() {
                self.playback_event(p);
            }
        }
    }

    // ── mouse ─────────────────────────────────────────────────────────

    /// A mouse event in cell units, as a terminal without pixel reports sends it (tests).
    #[cfg(test)]
    pub fn mouse(&mut self, m: MouseEvent) {
        let (m, fx, precise) = crate::term::MouseUnits::Cells.to_cells(m);
        self.pointer(m, fx, precise);
    }

    /// A mouse event; `fx` is the pointer's fractional column, `precise` whether it has real sub-cell resolution.
    pub fn pointer(&mut self, m: MouseEvent, fx: f64, precise: bool) {
        // the border under the pointer, from every event that says where it is (a release off the border, a wake, a
        // popup opening: none of them may leave a stale resize pointer behind; the owner, 2026-11-05)
        self.grip_hover = match (self.modal(), self.hit_at(m.column, m.row)) {
            (None | Some(Modal::Arrange), Some(Hit::Divider(i))) => Some(i),
            _ => None,
        };
        // a release we never heard ends what it held, before anything else sees the event (even one that only wakes)
        self.release_unheard(m.kind);
        // any mouse event wakes the idle UI, and does nothing else
        if self.wake() {
            return;
        }
        let coarse = m.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL | KeyModifiers::ALT);
        // the one gate: while a popup is open the mouse belongs to it, and nothing behind it ever sees an event
        // (decided from state, not from last frame's hit rectangles, which a burst or a key in the same batch outdates)
        // (Arrange mode leaves the player bar as it is, Q39: a press or the wheel on it, and a scrub begun there, are
        // the bar's own, as outside it)
        let bar = self.player_rect();
        let on_bar = self.gesture.scrub().is_some() || m.column >= bar.x && m.column < bar.right() && m.row >= bar.y && m.row < bar.bottom();
        if let Some(modal) = self.modal().filter(|&md| !(md == Modal::Arrange && on_bar && !crate::arrange::Arrange::holding(&self.gesture))) {
            return self.modal_pointer(modal, m, fx, precise);
        }
        // a song held in the queue popup, which has closed (another popup took its place, a key closed it): the drag
        // aimed at a list that's gone, so it ends without moving anything
        if self.gesture.queue().is_some() && !self.layout.has(Widget::Queue) {
            self.gesture = None;
        }
        // a Pane held by its title: the pointer is the Pane's until it lets go
        if self.gesture.carry().is_some() {
            return self.arrange_route(m, coarse);
        }
        // the Settings page owns the wheel wherever the pointer is: drifting off it must not scroll a Pane behind
        if self.page.settings().is_some() && matches!(m.kind, MouseEventKind::ScrollUp | MouseEventKind::ScrollDown | MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight) {
            // (as over the main Pane: it takes the focus, so the highlight shows)
            if matches!(m.kind, MouseEventKind::ScrollUp | MouseEventKind::ScrollDown) {
                self.pane_wheel(Widget::Home, m.column, m.row, if m.kind == MouseEventKind::ScrollUp { -1 } else { 1 }, coarse);
            }
            return;
        }
        match m.kind {
            MouseEventKind::Down(MouseButton::Right) => {
                self.close_if_open(Modal::Menu);
                let at = Some((m.column, m.row));
                match self.hit_at(m.column, m.row) {
                    Some(Hit::Card(c)) => {
                        self.focus_on(Widget::Home);
                        self.open_menu(c, at);
                    }
                    Some(Hit::Side(row)) => {
                        self.focus_on(Widget::Library);
                        self.open_side_menu(row, at);
                    }
                    Some(Hit::Track(vi)) => {
                        self.focus_on(Widget::Home);
                        self.open_row_menu(vi, at);
                    }
                    Some(Hit::QueueRow(i)) => {
                        self.focus_on(Widget::Queue);
                        self.open_queue_menu(i, at);
                    }
                    Some(Hit::StatsRow(i)) => {
                        self.focus_on(Widget::Home);
                        if let Some(v) = self.page.stats_mut() {
                            v.sel = i;
                        }
                        self.stats_menu(i, at);
                    }
                    Some(Hit::TopWeek(i)) if self.top_week_tracks => {
                        if let Some(t) = self.stats.get(&singularity_proto::StatsPeriod::Week).and_then(|s| s.top_tracks.get(i)).cloned() {
                            self.open_track_menu(Target::Track { uri: t.track_uri, name: t.name }, at);
                        }
                    }
                    Some(Hit::SearchTrack(i)) => {
                        let t = self.searching().and_then(|s| s.rows().get(i).cloned());
                        if let Some(t) = t {
                            self.open_track_menu(Target::Found { uri: t.uri, name: t.name }, at);
                        }
                    }
                    Some(Hit::TopTrack(i)) => {
                        let t = self.page.artist().and_then(|a| a.page.as_ref()?.top_tracks.get(i).cloned());
                        if let Some(t) = t {
                            self.open_track_menu(Target::Track { uri: t.uri, name: t.name }, at);
                        }
                    }
                    // a Pane's title bar: replace, split, close, move
                    Some(Hit::Title(s) | Hit::TitleName(s) | Hit::Swap(s, _)) => self.open_pane_menu(s, at),
                    // a border between Panes is no Pane's
                    Some(Hit::Divider(_)) => {}
                    // a Pane's body without a menu of its own: the Pane's (D87)
                    _ => {
                        if let Some(p) = self.pane_at(m.column, m.row) {
                            self.open_pane_menu(p, at);
                        }
                    }
                }
            }
            MouseEventKind::Down(MouseButton::Left) => {
                match self.hit_at(m.column, m.row) {
                    Some(Hit::Side(row)) => {
                        self.focus_on(Widget::Library);
                        self.open_side(row);
                    }
                    Some(Hit::Track(vi)) => {
                        self.focus_on(Widget::Home);
                        // a second click on the same row soon after plays it
                        // (by identity: a page arriving between the clicks doesn't make it another song, D81)
                        let id = self.open.id_at(self.page.list().unwrap_or_default(), vi);
                        let double = match id.clone() {
                            Some(id) => self.double_click(Clicked::Row(id, vi)),
                            None => {
                                self.last_click = None;
                                false
                            }
                        };
                        if let Some(v) = self.list_view_mut() {
                            v.sel = vi;
                        }
                        if double {
                            self.play_row(vi);
                        } else if let Some(id) = id.filter(|_| self.rows_removable()) {
                            // a drag from here reorders your own playlist
                            self.gesture = Some(Gesture::Row(crate::gesture::RowPress { id, drag: None }));
                        }
                    }
                    Some(Hit::SortCol(c)) => self.sort(c),
                    Some(Hit::Setting(i)) => {
                        self.focus_on(Widget::Home);
                        if let Some(v) = self.page.settings_mut() {
                            v.sel = i;
                            v.typing = None;
                            v.on_tabs = false;
                        }
                        self.settings_activate(i);
                    }
                    Some(Hit::SettingsTab(t)) => {
                        self.focus_on(Widget::Home);
                        self.settings_tab(t);
                    }
                    Some(Hit::KeyRow(i)) => {
                        self.focus_on(Widget::Home);
                        if let Some(v) = self.page.settings_mut() {
                            v.key_sel = i;
                            v.on_tabs = false;
                        }
                    }
                    Some(Hit::SettingStep(i, d)) => {
                        self.focus_on(Widget::Home);
                        if let Some(v) = self.page.settings_mut() {
                            v.sel = i;
                            v.typing = None;
                            v.on_tabs = false;
                        }
                        self.settings_step(i, d);
                    }
                    Some(Hit::StatsPeriod(p)) => {
                        self.focus_on(Widget::Home);
                        self.stats_set_period(p);
                    }
                    Some(Hit::TopWeek(i)) => self.top_week_click(i),
                    Some(Hit::TopWeekToggle) => self.top_week_tracks = !self.top_week_tracks,
                    Some(Hit::StatsRow(i)) => {
                        self.focus_on(Widget::Home);
                        if let Some(v) = self.page.stats_mut() {
                            v.sel = i;
                        }
                        // an artist or album opens at once (like a link); a track plays on a second click
                        let track = matches!(self.stats_entry(i), Some((crate::stats::Section::Tracks, _)));
                        if !track {
                            self.last_click = None;
                            self.stats_act(i);
                        } else if self.double_click(Clicked::StatsRow(i)) {
                            self.stats_act(i);
                        }
                    }
                    Some(Hit::QueueRow(i)) => {
                        self.focus_on(Widget::Queue);
                        self.queue_view.place(i);
                        if crate::departures::on(self) && self.double_click(Clicked::QueueRow(i)) {
                            return self.play_queued(i);
                        }
                        // a queued or context song can be dragged (a context song also up into your queue)
                        self.gesture = crate::queue::QueueDrag::start(self, i).map(Gesture::Queue);
                    }
                    Some(Hit::NearRow(i)) => {
                        self.focus_on(Widget::Nearby);
                        self.nearby_pick(i);
                        if self.double_click(Clicked::Near(i)) {
                            self.nearby_open(i);
                        }
                    }
                    Some(Hit::Star(i)) => {
                        self.focus_on(Widget::StarChart);
                        self.starchart.sel = Some(i);
                        if self.double_click(Clicked::Star(i)) {
                            self.star_open(i);
                        }
                    }
                    Some(Hit::StarPeriod(by)) => {
                        self.focus_on(Widget::StarChart);
                        self.star_period(by);
                    }
                    // the one in front plays, one behind it comes to the front
                    Some(Hit::Crate(i)) => {
                        self.focus_on(Widget::Crate);
                        if i == self.crate_at() { self.crate_play() } else { self.crate_front(i) }
                    }
                    Some(Hit::Preset(i)) => {
                        self.focus_on(Widget::Presets);
                        if std::mem::take(&mut self.presets.storing) { self.preset_store(i) } else { self.preset_press(i) }
                    }
                    // a song of the record: a click highlights it, a second one plays it
                    Some(h @ (Hit::RecordRow(_) | Hit::Disc)) => {
                        self.focus_on(Widget::NowPlaying);
                        let i = if let Hit::RecordRow(i) = h { Some(i) } else { self.record_ring(m.column, m.row) };
                        if let Some(i) = i {
                            self.record.sel = Some(i);
                            if self.double_click(Clicked::Record(i)) {
                                self.record_play(i);
                            }
                        }
                    }
                    // click a lyric line: jump there (where the music is when the delayed line shows)
                    Some(Hit::Lyric(ms)) => self.seek_to((ms as i64 + self.config.lyrics.delay()).max(0) as u64),
                    Some(Hit::Well) => {
                        self.focus_on(if self.layout.has(Widget::Hole) { Widget::Hole } else { Widget::Well });
                        self.run(Action::NextLook);
                    }
                    Some(Hit::Sand) => {
                        self.focus_on(Widget::Sand);
                        self.sand_next();
                    }
                    Some(Hit::Osc) => {
                        self.focus_on(Widget::Scope);
                        self.osc_next_look();
                    }
                    Some(Hit::Card(c)) => {
                        self.focus_on(Widget::Home);
                        self.open_card(c);
                    }
                    Some(Hit::PlayView) => self.play_view(),
                    Some(Hit::SearchBar) => self.run(Action::Search),
                    Some(Hit::ShelfScroll(row, d)) => self.feed_view().scroll_shelf(row, d),
                    Some(Hit::Link(l)) => {
                        // an artist of a search result's song: the search is worth remembering
                        if self.on_search_row(m.column, m.row) {
                            self.search.remember();
                        }
                        self.open_link(&l);
                    }
                    // the patch bay's (the popup's are `modal_pointer`'s)
                    Some(h @ (Hit::DeviceRow(_) | Hit::DeviceVolume(..))) => {
                        self.focus_on(Widget::PatchBay);
                        self.device_press(h, m, fx, precise);
                    }
                    Some(Hit::Chip(i)) => {
                        if let Some(s) = self.searching_mut() {
                            s.set_chip(i);
                        }
                    }
                    Some(Hit::Recent(i)) => {
                        if let Some(s) = self.searching_mut() {
                            s.pick(i);
                        }
                    }
                    Some(Hit::SearchTrack(i)) => {
                        let double = self.double_click(Clicked::SearchTrack(i));
                        if let Some(s) = self.searching_mut() {
                            s.track_sel = Some(i);
                        }
                        if double {
                            self.play_search_track(i);
                        }
                    }
                    Some(Hit::PlayArtist) => self.play_artist(),
                    Some(Hit::Save(l)) => {
                        // a search result's ♥: the search is worth remembering
                        if self.on_search_row(m.column, m.row) {
                            self.search.remember();
                        }
                        self.save_clicked(l);
                    }
                    Some(Hit::TopTrack(i)) => {
                        let double = self.double_click(Clicked::TopTrack(i));
                        if let Some(a) = self.page.artist_mut() {
                            a.top_sel = i;
                        }
                        if double {
                            self.play_top(i);
                        }
                    }
                    Some(Hit::MenuItem(_) | Hit::MenuSplit(_) | Hit::PickerItem(_) | Hit::PickerUndo | Hit::DeleteAnswer(_) | Hit::AudioAskAnswer(_) | Hit::AddPick(_)) => {}
                    Some(Hit::Swap(p, d)) => {
                        self.swap_widget(p, d);
                    }
                    Some(Hit::History(d)) if d < 0 => self.go_back(),
                    Some(Hit::History(_)) => self.go_forward(),
                    Some(Hit::Focus(p)) => {
                        self.focus = Some(p);
                        self.light_focus();
                    }
                    Some(Hit::Title(_) | Hit::TitleName(_) | Hit::Close(_)) => self.arrange_route(m, coarse),
                    Some(Hit::PickWidget(_)) => {}
                    Some(Hit::Divider(_)) => self.arrange_route(m, coarse),
                    // (only drawn in Arrange mode, which takes its own clicks)
                    Some(Hit::SplitPane(_) | Hit::TrayItem(_) | Hit::TrayRemove(_) | Hit::ClearTray | Hit::TrayAdd | Hit::TrayScroll(_) | Hit::ArrangeDone) => {}
                    Some(Hit::Action(a)) => self.run(a),
                    Some(Hit::PaletteItem(i)) => {
                        self.palette_run(i);
                    }
                    Some(Hit::Bar(bar, r)) => {
                        let max = match bar {
                            Bar::Seek => self.duration_ms(),
                            Bar::Volume => 100,
                        };
                        if max > 0 {
                            self.nudge = Nudge::default();
                            self.gesture = Some(Gesture::Scrub(Scrub::press(bar, r, max, fx, precise)));
                        }
                    }
                    // blank space outside every Pane: none is focused any more, as on a desktop (#239)
                    None => {
                        self.focus = None;
                        self.dim_focus();
                    }
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => match self.gesture.as_mut() {
                Some(Gesture::Scrub(s)) => {
                    s.drag(fx, coarse);
                    // volume is heard while dragging (deduped per percent); the seek waits for the release
                    if s.bar == Bar::Volume {
                        let v = s.value as u8;
                        self.set_volume(v);
                    }
                }
                Some(Gesture::Queue(d)) => {
                    let d = d.clone();
                    self.gesture = Some(Gesture::Queue(crate::queue::target(self, d, m.row)));
                }
                Some(Gesture::Row(_)) => self.drag_row_to(m.row),
                Some(Gesture::Device(_)) => self.device_drag(m, fx, coarse),
                Some(Gesture::Divider(_)) => self.arrange_route(m, coarse),
                Some(Gesture::Carry(_)) | None => {}
            },
            MouseEventKind::Up(_) => match self.gesture.take() {
                g @ Some(Gesture::Device(_)) => {
                    self.gesture = g;
                    self.device_release(m);
                }
                g @ Some(Gesture::Divider(_)) => {
                    self.gesture = g;
                    self.arrange_route(m, coarse);
                }
                Some(Gesture::Queue(d)) => self.drop_queued(d),
                Some(Gesture::Row(r)) => self.drop_row(r),
                Some(Gesture::Scrub(s)) => match s.bar {
                    Bar::Seek => self.seek_to(s.value),
                    Bar::Volume => self.set_volume(s.value as u8),
                },
                g @ (Some(Gesture::Carry(_)) | None) => self.gesture = g,
            },
            MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight => {
                let d = if m.kind == MouseEventKind::ScrollLeft { -1 } else { 1 };
                if let Some(row) = self.home_row_at(m.column, m.row) {
                    self.feed_view().scroll_shelf(row, d);
                }
            }
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let rows = if m.kind == MouseEventKind::ScrollUp { -1 } else { 1 };
                // the player bar's seek and volume
                match self.hit_at(m.column, m.row) {
                    Some(Hit::Bar(Bar::Seek, _)) => return self.nudge_seek(-rows as i64 * if coarse { 5000 } else { 1000 }),
                    Some(Hit::Bar(Bar::Volume, _)) => return self.nudge_volume(-rows as i64 * if coarse { 5 } else { 1 }),
                    _ => {}
                }
                // a Pane, whatever's under the pointer in it: its Widget says what the wheel does there (`wheel.rs`)
                if let Some(w) = self.pane_at(m.column, m.row).and_then(|p| self.layout.widget_in(p)) {
                    self.pane_wheel(w, m.column, m.row, rows, coarse);
                }
            }
            MouseEventKind::Moved => self.hover(m.column, m.row),
            _ => {}
        }
    }

    /// The pointer over a list's row in the focused Pane highlights it (D86: the row to pick is the one under the
    /// pointer; a click picks it). It moves the highlight and nothing else: the queue's highlight isn't placed (it
    /// keeps following as it did), the Settings tabs and a number being typed keep the keys, and a highlight in
    /// search's Shelves stays there. Over an artist's popular tracks it gives them Enter (D93).
    fn hover(&mut self, x: u16, y: u16) {
        let Some(hit) = self.hit_at(x, y) else { return };
        let home = self.is_focused(Widget::Home);
        match hit {
            Hit::Side(row) if self.is_focused(Widget::Library) => self.sidebar.sel = row,
            Hit::QueueRow(i) if self.is_focused(Widget::Queue) => self.queue_view.sel = i,
            Hit::NearRow(i) if self.is_focused(Widget::Nearby) => self.nearby_pick(i),
            Hit::Star(i) if self.is_focused(Widget::StarChart) => self.starchart.sel = Some(i),
            Hit::Preset(i) if self.is_focused(Widget::Presets) => self.presets.sel = i,
            Hit::RecordRow(i) if self.is_focused(Widget::NowPlaying) => self.record.sel = Some(i),
            Hit::DeviceRow(i) | Hit::DeviceVolume(i, _) if self.is_focused(Widget::PatchBay) => self.patchbay.sel = i,
            Hit::Track(vi) if home => {
                if let Some(v) = self.list_view_mut() {
                    v.sel = vi;
                }
            }
            Hit::StatsRow(i) if home => {
                if let Some(v) = self.page.stats_mut() {
                    v.sel = i;
                }
            }
            Hit::TopTrack(i) if home => {
                if let Some(a) = self.page.artist_mut() {
                    a.top_sel = i;
                    a.top_lit = true;
                }
            }
            Hit::SearchTrack(i) if home => {
                if let Some(s) = self.searching_mut().filter(|s| s.shelves.sel.is_none()) {
                    s.track_sel = Some(i);
                }
            }
            Hit::Recent(i) if home => {
                if let Some(s) = self.searching_mut() {
                    s.recent_sel = i;
                }
            }
            // (not while a number is being typed for a setting)
            Hit::Setting(i) if home => {
                if let Some(v) = self.page.settings_mut().filter(|v| v.typing.is_none() && !v.on_tabs) {
                    v.sel = i;
                }
            }
            Hit::KeyRow(i) if home => {
                if let Some(v) = self.page.settings_mut().filter(|v| !v.on_tabs) {
                    v.key_sel = i;
                }
            }
            _ => {}
        }
    }
}

/// Declares `Modal` and `Modal::ALL` from one list, so a test can open every popup there is.
macro_rules! modals {
    ($($(#[$doc:meta])* $v:ident,)*) => {
        /// What can be on top of the Panes, owning the mouse (and the keyboard): a [`Popup`], the setup wizard, the
        /// login code or Arrange mode. [`App::layers`] gives the one order they stack in (D83).
        ///
        /// Adding a popup? Make it a variant here and in [`Popup`]; the compiler then asks for its arms in
        /// `Popup::modal`, `App::modal_scroll` (what the wheel does in it), the key and click handling and `ui`'s
        /// `layer_rect`/`draw_layer`, and the popup tests in `ui.rs` open it with every wheel there is and over the
        /// wizard. Lists move their highlight with `scroll::moved` (keys and the wheel alike, Q279), tall text scrolls
        /// with a `scroll::TextScroll`.
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub(crate) enum Modal {
            $($(#[$doc])* $v,)*
        }

        impl Modal {
            #[cfg(test)]
            pub(crate) const ALL: &[Modal] = &[$(Modal::$v),*];
        }
    };
}

modals! {
    Palette,
    Picker,
    /// Delete design's yes/no (#80)
    DeleteDesign,
    Naming,
    /// the Widget picker: what a Pane shows (Replace widget…)
    WidgetPicker,
    /// the library as a popup, where no Pane shows it (D87)
    Library,
    /// the queue as a popup, where no Pane shows it (D87)
    Queue,
    Details,
    Adding,
    Cover,
    Wizard,
    Devices,
    Health,
    Menu,
    Help,
    /// Arrange mode (D87): the Panes take title drags, dividers and their split and close buttons; the player bar
    /// stays as it is, the Tray sits under it, the legend and Done where the hints were (Q39)
    Arrange,
    /// the pairing popup: not a keyboard modal, but it covers the screen and so takes the wheel
    Login,
    /// macOS: the audio Widgets need "System Audio Recording Only" (Q197)
    AudioPermission,
}

/// The popup open, holding what it shows (D83). One at a time: opening one replaces the one open. The setup wizard,
/// the login code and Arrange mode aren't popups you open; they follow from state ([`App::layers`]).
pub(crate) enum Popup {
    Palette(Palette),
    Picker(crate::looks::Picker),
    DeleteDesign(crate::looks::DeleteAsk),
    Naming(Naming),
    WidgetPicker(crate::panemenu::WidgetPicker),
    /// the library without a Pane (D87): its list, its selection (`App::sidebar`) and its keys
    Library,
    /// the queue without a Pane (D87): its list, its selection (`App::queue_view`) and its keys; `h` is the height it
    /// was last drawn at, which it keeps while a song is held (a queue changing mid-drag doesn't move the box)
    Queue { h: u16 },
    Details(crate::playlists::Details),
    Adding(crate::playlists::Adding),
    Cover(crate::cover::CoverForm),
    /// the highlighted row (the one after the devices is the Jam's); `jam`: the picker was opened for the Jam, for as
    /// long as there are no devices to have a row after
    Devices { sel: usize, jam: bool },
    Health { scroll: crate::scroll::TextScroll },
    Menu(Menu),
    Help { scroll: crate::scroll::TextScroll },
    /// the player the audio Widgets can't hear (Q197)
    AudioPermission { player: String },
}

impl Popup {
    pub(crate) fn modal(&self) -> Modal {
        match self {
            Popup::Palette(_) => Modal::Palette,
            Popup::Picker(_) => Modal::Picker,
            Popup::DeleteDesign(_) => Modal::DeleteDesign,
            Popup::Naming(_) => Modal::Naming,
            Popup::WidgetPicker(_) => Modal::WidgetPicker,
            Popup::Library => Modal::Library,
            Popup::Queue { .. } => Modal::Queue,
            Popup::Details(_) => Modal::Details,
            Popup::Adding(_) => Modal::Adding,
            Popup::Cover(_) => Modal::Cover,
            Popup::Devices { .. } => Modal::Devices,
            Popup::Health { .. } => Modal::Health,
            Popup::Menu(_) => Modal::Menu,
            Popup::Help { .. } => Modal::Help,
            Popup::AudioPermission { .. } => Modal::AudioPermission,
        }
    }
}

/// `App::palette()`, `palette_mut()` and `take_palette()` and the like: the open popup's data, if it's that one.
macro_rules! popup_data {
    ($($get:ident, $get_mut:ident, $take:ident: $v:ident($t:ty);)*) => {
        impl App {
            $(
                pub(crate) fn $get(&self) -> Option<&$t> {
                    match &self.popup {
                        Some(Popup::$v(x)) => Some(x),
                        _ => None,
                    }
                }
                pub(crate) fn $get_mut(&mut self) -> Option<&mut $t> {
                    match &mut self.popup {
                        Some(Popup::$v(x)) => Some(x),
                        _ => None,
                    }
                }
                /// Close it, if it's the one open, and hand back what it held (not every popup needs this).
                #[allow(dead_code)]
                pub(crate) fn $take(&mut self) -> Option<$t> {
                    match self.popup.take() {
                        Some(Popup::$v(x)) => Some(x),
                        other => {
                            self.popup = other;
                            None
                        }
                    }
                }
            )*
        }
    };
}

popup_data! {
    palette, palette_mut, take_palette: Palette(Palette);
    picker, picker_mut, take_picker: Picker(crate::looks::Picker);
    naming, naming_mut, take_naming: Naming(Naming);
    widget_picker, widget_picker_mut, take_widget_picker: WidgetPicker(crate::panemenu::WidgetPicker);
    details, details_mut, take_details: Details(crate::playlists::Details);
    adding, adding_mut, take_adding: Adding(crate::playlists::Adding);
    cover_form, cover_form_mut, take_cover_form: Cover(crate::cover::CoverForm);
    menu, menu_mut, take_menu: Menu(Menu);
}

impl App {
    /// Delete design's yes/no, while it's open (nothing in it changes in place: no `_mut`).
    pub(crate) fn delete_ask(&self) -> Option<&crate::looks::DeleteAsk> {
        match &self.popup {
            Some(Popup::DeleteDesign(d)) => Some(d),
            _ => None,
        }
    }

    /// Close Delete design's yes/no, if it's the one open, and hand back what it held.
    pub(crate) fn take_delete_ask(&mut self) -> Option<crate::looks::DeleteAsk> {
        match self.popup.take() {
            Some(Popup::DeleteDesign(d)) => Some(d),
            other => {
                self.popup = other;
                None
            }
        }
    }

    /// Open `p`, replacing the popup open (popups don't nest).
    pub(crate) fn open_popup(&mut self, p: Popup) {
        // a Widget held meanwhile is let go (its chip would be drawn over the popup, #40 review), a divider held is
        // let go where it is (Q103)
        self.gesture_interrupted();
        self.popup = Some(p);
    }

    /// Close popup `m`, if it's the one open (an action it ran may have opened another: that one stays).
    pub(crate) fn close_if_open(&mut self, m: Modal) {
        if self.is_open(m) {
            self.popup = None;
        }
    }

    /// Whether popup `m` is the one open.
    pub(crate) fn is_open(&self, m: Modal) -> bool {
        self.popup.as_ref().is_some_and(|p| p.modal() == m)
    }

    /// The devices picker's highlighted row, while it's open.
    pub(crate) fn devices_sel(&self) -> Option<usize> {
        match self.popup {
            Some(Popup::Devices { sel, .. }) => Some(sel),
            _ => None,
        }
    }

    /// The device row the picker's list keeps in view: the highlighted one, or on the Jam's row (after the devices)
    /// the last device.
    pub(crate) fn devices_row(&self) -> Option<usize> {
        self.devices_sel().map(|sel| sel.min(self.devices.len().saturating_sub(1)))
    }

    /// The help's or the health check's scroll, while it's open.
    pub(crate) fn text_scroll(&self, m: Modal) -> Option<&crate::scroll::TextScroll> {
        match (&self.popup, m) {
            (Some(Popup::Help { scroll }), Modal::Help) | (Some(Popup::Health { scroll }), Modal::Health) => Some(scroll),
            _ => None,
        }
    }

    /// What's over the Panes, the top first: the popup you opened, then the setup wizard, then the login code, then
    /// Arrange mode (D83, D87). This is the one order: keys, the pointer, the wheel and drawing all follow it.
    pub(crate) fn layers(&self) -> Vec<Modal> {
        let wizard = crate::setup::wanted(self);
        // the wizard shows the code itself
        let login = !wizard && matches!(self.catalogue, Some(CatalogueStatus::LoginPending { .. })) && !self.login_hidden;
        let mut layers: Vec<Modal> = self.popup.as_ref().map(Popup::modal).into_iter().collect();
        let on = [(wizard, Modal::Wizard), (login, Modal::Login), (self.arrange.is_on() && !self.mini, Modal::Arrange)];
        layers.extend(on.into_iter().filter_map(|(on, m)| on.then_some(m)));
        layers
    }

    /// The thing on top, if any ([`App::layers`]). Whatever the UI draws over the Panes is in there: this is what
    /// keeps mouse events from reaching what's behind it.
    pub(crate) fn modal(&self) -> Option<Modal> {
        self.layers().first().copied()
    }

    /// The wheel in `modal`, `rows` rows down (negative: up), wherever the pointer is. Every popup decides here: no
    /// catch-all arm, so a new one can't be added without saying what scrolling does in it.
    pub(crate) fn modal_scroll(&mut self, modal: Modal, rows: i32) {
        use crate::scroll::moved;
        // a list's highlight moves a row a step and the list follows it, keeping it on show, as over a Pane (Q279)
        match modal {
            Modal::Palette => {
                let n = self.palette_items().len();
                if let Some(p) = self.palette_mut() {
                    p.selected = moved(p.selected, rows, n);
                }
            }
            // each step previews: only when the selection really moves
            Modal::Picker => {
                if let Some(p) = self.picker() {
                    let to = moved(p.sel, rows, p.items.len());
                    if to != p.sel {
                        self.picker_select(to);
                    }
                }
            }
            Modal::WidgetPicker => {
                let n = self.widget_choices().len();
                if let Some(p) = self.widget_picker_mut() {
                    p.sel = moved(p.sel, rows, n);
                }
            }
            // their Panes' own lists, as over their Panes
            Modal::Library => {
                let n = crate::sidebar::len(self);
                self.sidebar.move_sel(rows as i64, n);
            }
            Modal::Queue => {
                let n = self.playback.queue.len();
                self.queue_view.move_sel(rows as i64, n);
            }
            Modal::Adding => self.adding_move(rows),
            // the row after the devices is the Jam's
            Modal::Devices => {
                let n = self.devices.len() + 1;
                if let Some(Popup::Devices { sel, .. }) = self.popup.as_mut() {
                    *sel = moved(*sel, rows, n);
                }
            }
            Modal::Menu => {
                if let Some(m) = self.menu_mut() {
                    m.selected = moved(m.selected, rows, m.items.len());
                }
            }
            Modal::Help | Modal::Health => {
                if let Some(s) = self.text_scroll(modal) {
                    s.by(rows);
                }
            }
            Modal::Wizard => self.wizard_scroll.by(rows),
            // the Tray, when it holds more than fits: one Widget a notch
            Modal::Arrange => self.tray_scroll(rows),
            // a long description: back up through it (it shows its end, where you type)
            Modal::Details => {
                if let Some(d) = self.details() {
                    d.scroll.by(-rows);
                }
            }
            // one line to type in, a short notice, a yes/no: nothing to scroll
            Modal::Naming | Modal::Cover | Modal::Login | Modal::DeleteDesign | Modal::AudioPermission => {}
        }
    }

    /// A mouse event while `modal` is open. The wheel scrolls the popup wherever the pointer is (so a burst, a
    /// pointer past the popup's edge or a stale rectangle can't hand it to the Pane behind), clicks work inside it
    /// (outside, they close the popups that can be closed by a click), and drags, right clicks and sideways wheels
    /// do nothing, but in the library and queue popups, which are their Panes' lists: a right click on a row opens its
    /// menu, and the queue's songs are dragged into a new order.
    fn modal_pointer(&mut self, modal: Modal, m: MouseEvent, fx: f64, precise: bool) {
        let coarse = m.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL | KeyModifiers::ALT);
        // Arrange mode is the Panes' own layer: its gestures are the arranging ones (`arrange.rs`)
        if modal == Modal::Arrange {
            return self.arrange_route(m, coarse);
        }
        let up = m.kind == MouseEventKind::ScrollUp;
        let inside = self.overlays.iter().any(|r| m.column >= r.x && m.column < r.right() && m.row >= r.y && m.row < r.bottom());
        match m.kind {
            MouseEventKind::Down(MouseButton::Right) => match (modal, self.hit_at(m.column, m.row)) {
                (Modal::Library, Some(Hit::Side(row))) => self.open_side_menu(row, Some((m.column, m.row))),
                (Modal::Queue, Some(Hit::QueueRow(i))) => self.open_queue_menu(i, Some((m.column, m.row))),
                _ => {}
            },
            MouseEventKind::Drag(MouseButton::Left) if modal == Modal::Devices => self.device_drag(m, fx, coarse),
            MouseEventKind::Up(_) if modal == Modal::Devices && matches!(self.gesture, Some(Gesture::Device(_))) => self.device_release(m),
            MouseEventKind::Drag(MouseButton::Left) if modal == Modal::Queue => {
                if let Some(d) = self.gesture.queue().cloned() {
                    self.gesture = Some(Gesture::Queue(crate::queue::target(self, d, m.row)));
                }
            }
            MouseEventKind::Up(_) if modal == Modal::Queue && self.gesture.queue().is_some() => {
                if let Some(Gesture::Queue(d)) = self.gesture.take() {
                    self.drop_queued(d);
                }
            }
            // one row a notch (a burst is one notch by now), ten with a modifier
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => self.modal_scroll(modal, if up { -1 } else { 1 } * if coarse { 10 } else { 1 }),
            MouseEventKind::Down(MouseButton::Left) => {
                let hit = self.hit_at(m.column, m.row);
                match modal {
                    Modal::Adding => match hit {
                        Some(Hit::AddPick(i)) => self.add_pick(i),
                        _ => self.close_if_open(Modal::Adding),
                    },
                    Modal::Picker => match hit {
                        Some(Hit::PickerItem(i)) => {
                            self.picker_select(i);
                            self.picker_keep();
                        }
                        Some(Hit::PickerUndo) => self.picker_undo(),
                        _ => self.picker_cancel(),
                    },
                    // an answer; outside the box is a no; inside, elsewhere, nothing
                    Modal::DeleteDesign => match hit {
                        Some(Hit::DeleteAnswer(yes)) => self.delete_answer(yes),
                        _ if !inside => self.delete_answer(false),
                        _ => {}
                    },
                    // the button, or "not now"; outside the box is a "not now" too
                    Modal::AudioPermission => match hit {
                        Some(Hit::AudioAskAnswer(open)) => self.audio_ask_answer(open),
                        _ if !inside => self.audio_ask_answer(false),
                        _ => {}
                    },
                    // a click elsewhere only closes the menu
                    Modal::Menu => match hit {
                        Some(Hit::MenuSplit(side)) => self.menu_split(side),
                        Some(Hit::MenuItem(i)) => self.menu_run(i),
                        _ => self.close_if_open(Modal::Menu),
                    },
                    Modal::Devices => match hit {
                        Some(h @ (Hit::DeviceRow(_) | Hit::DeviceVolume(..))) => self.device_press(h, m, fx, precise),
                        _ => self.close_if_open(Modal::Devices),
                    },
                    Modal::Palette => match hit {
                        Some(Hit::PaletteItem(i)) => {
                            self.palette_run(i);
                        }
                        // outside the popup closes it; inside, between items, nothing
                        _ if !self.overlays.iter().any(|r| m.column >= r.x && m.column < r.right() && m.row >= r.y && m.row < r.bottom()) => self.close_if_open(Modal::Palette),
                        _ => {}
                    },
                    Modal::Help => self.close_if_open(Modal::Help),
                    // outside the popup closes it; inside, on the typed line or the line, nothing
                    Modal::WidgetPicker => match hit {
                        Some(Hit::PickWidget(i)) => self.widget_picked(i),
                        _ if !self.overlays.iter().any(|r| m.column >= r.x && m.column < r.right() && m.row >= r.y && m.row < r.bottom()) => self.widget_picker_cancel(),
                        _ => {}
                    },
                    // a row opens into Home's Pane; outside closes it; inside, on the hint, nothing
                    Modal::Library => match hit {
                        Some(Hit::Side(row)) => self.library_popup_open(row),
                        _ if !inside => self.close_if_open(Modal::Library),
                        _ => {}
                    },
                    // a song is highlighted and can be dragged (as in its Pane)
                    Modal::Queue => match hit {
                        Some(Hit::QueueRow(i)) => {
                            self.queue_view.place(i);
                            self.gesture = crate::queue::QueueDrag::start(self, i).map(Gesture::Queue);
                        }
                        _ if !inside => self.close_queue_popup(),
                        _ => {}
                    },
                    // forms and the wizard are typed into; a click on or around them does nothing
                    Modal::Naming | Modal::Details | Modal::Cover | Modal::Wizard | Modal::Health | Modal::Login | Modal::Arrange => {}
                }
            }
            // a press that started before the popup opened ends without doing anything
            MouseEventKind::Up(_) => self.gesture_dropped(),
            _ => {}
        }
    }
}

impl App {
    /// The Home row under the pointer: a Card's row, or a Shelf title's ‹ › buttons.
    pub(crate) fn home_row_at(&self, x: u16, y: u16) -> Option<usize> {
        match self.hit_at(x, y)? {
            Hit::Card(c) => {
                let rows = match &self.page {
                    Page::Search => &self.search.shelves.rows,
                    Page::Artist(a) => &a.shelves.rows,
                    Page::Home | Page::List { .. } | Page::Stats(_) | Page::Settings(_) => &self.home_view.rows,
                };
                rows.iter().position(|r| r.cards.contains(&c))
            }
            Hit::ShelfScroll(row, _) => Some(row),
            _ => None,
        }
    }
}

/// `spotify:album:abc` → `https://open.spotify.com/album/abc`
pub fn web_link(uri: &str) -> String {
    let parts: Vec<&str> = uri.split(':').collect();
    match parts.as_slice() {
        ["spotify", rest @ ..] if rest.len() >= 2 => format!("https://open.spotify.com/{}", rest.join("/")),
        _ => uri.to_string(),
    }
}

/// How far a key scrolls a popup's text: ↑↓ a row, PgUp/PgDn ten; 0 for the rest.
fn text_rows(code: KeyCode) -> i32 {
    match code {
        KeyCode::Up => -1,
        KeyCode::Down => 1,
        KeyCode::PageUp => -10,
        KeyCode::PageDown => 10,
        _ => 0,
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

pub(crate) fn fuzzy(hay: &str, q: &str) -> bool {
    let mut it = hay.chars();
    q.chars().filter(|c| !c.is_whitespace()).all(|c| it.any(|h| h == c))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(app: &mut App, code: KeyCode, mods: KeyModifiers) {
        app.key(KeyEvent::new(code, mods));
    }

    fn with_files() -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut app = App::new(None);
        app.load_config_from(dir.path().join("config.toml"), dir.path().join("keys.toml"));
        (app, dir)
    }

    /// Saves land within a second; tests don't wait for it.
    fn saved(app: &mut App) {
        if let Some(f) = app.config_files.as_mut() {
            f.polled = Instant::now() - Duration::from_secs(2);
        }
        app.tick();
    }

    #[test]
    fn first_run_writes_both_files_with_their_comments() {
        let (app, dir) = with_files();
        let c = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        let k = std::fs::read_to_string(dir.path().join("keys.toml")).unwrap();
        assert!(c.contains("# which graphics chip") && k.contains("preset = \"standard\""));
        assert_eq!(app.keymap.preset, "standard");
    }

    #[test]
    fn keys_toml_applies_live_and_reports_conflicts() {
        let (mut app, dir) = with_files();
        let (tx, _rx) = mpsc::channel(8);
        (app.commands, app.link) = (Some(tx), Link::Connected { version: "t".into() });
        app.playback.item = Some(singularity_proto::Item { uri: "spotify:track:a".into(), name: "A".into(), ..Default::default() });
        let keys = dir.path().join("keys.toml");
        let text = std::fs::read_to_string(&keys).unwrap().replace("# like = \"f\"", "like = \"f\"\nshuffle = \"f\"");
        std::fs::write(&keys, text).unwrap();
        saved(&mut app);
        assert!(app.toast.as_ref().is_some_and(|(t, _)| t.contains("f is bound to both like and shuffle")), "{:?}", app.toast);
        press(&mut app, KeyCode::Char('f'), KeyModifiers::NONE);
        assert_eq!(app.is_saved("spotify:track:a"), Some(true), "f likes now");
        press(&mut app, KeyCode::Char('l'), KeyModifiers::NONE);
        assert_eq!(app.is_saved("spotify:track:a"), Some(true), "l no longer does");
    }

    #[test]
    fn the_vim_preset_moves_lists_but_not_while_typing() {
        let (mut app, dir) = with_files();
        std::fs::write(dir.path().join("keys.toml"), "schema = 1\npreset = \"vim\"\n").unwrap();
        saved(&mut app);
        assert_eq!(app.keymap.preset, "vim");
        app.open.put_view(TrackView::new("spotify:collection", "Liked Songs"));
        app.page = Page::List { uri: "spotify:collection".into(), title: "Liked Songs".into(), subtitle: String::new() };
        let rows = (0..5).map(|i| singularity_proto::TrackRow { uri: format!("spotify:track:{i}"), name: format!("Song {i}"), playable: true, ..Default::default() }).collect();
        app.track_page(singularity_proto::TrackPage { uri: "spotify:collection".into(), offset: 0, total: 5, tracks: rows, header: None });
        press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        assert_eq!(app.list_view().unwrap().sel, 2);
        press(&mut app, KeyCode::Char('G'), KeyModifiers::SHIFT);
        assert_eq!(app.list_view().unwrap().sel, 4);
        // in the filter, j is a letter
        press(&mut app, KeyCode::Char('/'), KeyModifiers::NONE);
        press(&mut app, KeyCode::Char('j'), KeyModifiers::NONE);
        assert_eq!(app.list_view().unwrap().filter, "j");
    }

    #[test]
    fn the_notifications_toggle_edits_config_toml_and_keeps_its_comments() {
        let (mut app, dir) = with_files();
        let path = dir.path().join("config.toml");
        let before = std::fs::read_to_string(&path).unwrap();
        app.run(Action::ToggleNotifications);
        assert!(app.config.notifications.track_change);
        let after = std::fs::read_to_string(&path).unwrap();
        assert_eq!(after, before.replace("track_change = false", "track_change = true"));
        // the GPU setting, edited by hand, applies on the next frame
        std::fs::write(&path, after.replace("gpu = \"low-power\"", "gpu = \"high-performance\"")).unwrap();
        saved(&mut app);
        assert!(app.hole.high_performance);
    }

    /// The UI's last input was long enough ago for the takeover, and a frame has passed.
    fn idled(app: &mut App) {
        app.last_input = Instant::now() - Duration::from_secs_f32(app.config.idle.minutes * 60.0 + 1.0);
        app.tick();
    }

    /// B6 (2026-11-20 bug hunt): a list the Client had completely was never asked for again, so a Client left open
    /// for days showed last week's Discover Weekly; and every list and artist page opened stayed in memory.
    #[test]
    fn a_list_older_than_the_daemons_cache_is_fetched_again_and_old_ones_are_let_go() {
        let (tx, mut rx) = mpsc::channel(64);
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "t".into() };
        let uri = "spotify:playlist:weekly";
        let page = |uri: &str| singularity_proto::TrackPage { uri: uri.into(), offset: 0, total: 1, tracks: vec![singularity_proto::TrackRow { uri: "spotify:track:a".into(), name: "a".into(), ..Default::default() }], header: None };
        app.track_page(page(uri));
        let list = || PageName::List { uri: uri.into(), title: "Weekly".into(), subtitle: String::new() };
        let asked = |rx: &mut mpsc::Receiver<Command>| std::iter::from_fn(|| rx.try_recv().ok()).any(|c| matches!(c, Command::GetTracks { .. }));
        app.navigate(list());
        assert!(!asked(&mut rx), "fresh: shown from what the Client has");
        app.navigate(PageName::Home);
        *app.fetched.get_mut(uri).unwrap() -= KEPT_FOR;
        app.navigate(list());
        assert!(asked(&mut rx), "ten minutes on: asked for again");
        app.track_page(page(uri));

        for i in 0..KEPT + 10 {
            app.track_page(page(&format!("spotify:playlist:{i}")));
        }
        assert!(app.open.len() <= KEPT && app.fetched.len() <= KEPT, "{} lists kept", app.open.len());
        assert!(app.open.has(uri), "never the one on screen");
    }

    #[test]
    fn the_key_that_wakes_the_idle_ui_is_not_acted_on() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "t".into() };
        app.config.idle.enabled = true;
        idled(&mut app);
        assert!(app.idle_secs().is_some(), "idle after idle.minutes");
        press(&mut app, KeyCode::Char('n'), KeyModifiers::NONE);
        assert!(app.idle_secs().is_none() && rx.try_recv().is_err(), "the first n only wakes");
        press(&mut app, KeyCode::Char('n'), KeyModifiers::NONE);
        assert!(matches!(rx.try_recv(), Ok(Command::Next)), "the second n skips");
        // a click wakes it the same way, and does nothing else
        idled(&mut app);
        app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: 3, row: 3, modifiers: KeyModifiers::NONE });
        assert!(app.idle_secs().is_none() && rx.try_recv().is_err());
    }

    #[test]
    fn input_keeps_the_ui_awake_and_the_preview_shows_it_at_once() {
        let mut app = App::new(None);
        app.tick();
        assert!(app.idle_secs().is_none());
        app.run(Action::IdlePreview);
        app.tick();
        assert!(app.idle_secs().is_some(), "the palette's preview doesn't wait");
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        app.tick();
        assert!(app.idle_secs().is_none(), "and a key ends it");
    }

    #[test]
    fn the_takeover_is_off_unless_asked_for_and_goes_home_by_itself() {
        let mut app = App::new(None);
        idled(&mut app);
        assert!(app.idle_secs().is_none(), "off by default");
        app.config.idle.enabled = true;
        idled(&mut app);
        assert!(app.idle_secs().is_some());
        app.last_input -= Duration::from_secs_f32(IDLE_OUT_SECS);
        app.tick();
        assert!(app.idle_secs().is_none(), "back in its Pane, and it stays there until the next input");
    }

    #[test]
    fn shift_i_turns_the_takeover_on_and_off_in_config_toml() {
        let (mut app, dir) = with_files();
        press(&mut app, KeyCode::Char('I'), KeyModifiers::SHIFT);
        assert!(app.config.idle.enabled);
        idled(&mut app);
        assert!(app.idle_secs().is_some());
        press(&mut app, KeyCode::Esc, KeyModifiers::NONE);
        press(&mut app, KeyCode::Char('I'), KeyModifiers::SHIFT);
        assert!(!app.config.idle.enabled);
        let text = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
        assert!(text.contains("enabled = false") && text.contains("# "), "kept its comments:\n{text}");
        idled(&mut app);
        assert!(app.idle_secs().is_none());
        // a restarted App reads it back
        let mut again = App::new(None);
        again.load_config_from(dir.path().join("config.toml"), dir.path().join("keys.toml"));
        idled(&mut again);
        assert!(!again.config.idle.enabled && again.idle_secs().is_none());
    }

    /// Audit Q2 / C11: `send` dropped the command when the queue was full and said the Daemon was gone, which is
    /// untrue and sends the user to restart a Daemon that is running fine.
    #[test]
    fn a_busy_command_queue_is_not_reported_as_a_missing_daemon() {
        let (tx, _rx) = mpsc::channel(1);
        tx.try_send(Command::GetState).expect("the queue took one command");
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "t".into() };
        app.send(Command::Next);
        let said = app.toast.as_ref().map(|(t, _)| t.clone()).unwrap_or_default();
        assert!(!said.contains("Not connected"), "a full queue isn't a missing Daemon, but the toast was {said:?}");
        assert!(said.contains("busy"), "a full queue says it's busy: {said:?}");
    }

    #[test]
    fn a_closed_command_queue_is_a_missing_daemon() {
        let (tx, rx) = mpsc::channel(1);
        drop(rx);
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "t".into() };
        app.send(Command::Next);
        let said = app.toast.as_ref().map(|(t, _)| t.clone()).unwrap_or_default();
        assert!(said.contains("Not connected"), "a closed queue is a missing Daemon: {said:?}");
    }

    #[test]
    fn a_card_the_client_cannot_open_says_so() {
        let mut app = App::new(None);
        app.open("spotify:genre:metal", "Metal", "", "genre");
        let said = app.toast.as_ref().map(|(t, _)| t.clone()).unwrap_or_default();
        assert!(said.contains("Can't open"), "an unknown kind is answered, not swallowed: {said:?}");
        app.open("spotify:album:a1", "An Album", "", "album");
        assert!(matches!(app.current_page(), PageName::List { .. }), "a known kind still opens");
    }

    /// Q87 (D88): an episode being looked up is not a page. Going to another page before its show is found (a new
    /// page, back, forward) cancels it; it used to pull you to the show anyway.
    #[test]
    fn going_to_another_page_cancels_an_episode_being_looked_up() {
        let show = || singularity_proto::Link { name: "A Show".into(), uri: "spotify:show:s".into() };
        type Way = (&'static str, fn(&mut App));
        let ways: [Way; 3] = [
            ("a new page", |app| app.run(Action::Stats)),
            ("back", |app| app.run(Action::Back)),
            ("forward", |app| app.run(Action::Forward)),
        ];
        for (way, go) in ways {
            let mut app = App::new(None);
            app.open("spotify:album:a1", "An Album", "", "album");
            app.run(Action::Settings);
            app.run(Action::Back);
            // on the album, with Home behind and Settings ahead
            app.open("spotify:episode:e1", "Episode 1", "", "episode");
            go(&mut app);
            let there = app.current_page();
            app.episode_show("spotify:episode:e1".into(), show());
            assert_eq!(app.current_page(), there, "{way}: the show doesn't pull you away");
            assert!(app.pending_episode.is_none(), "{way}: cancelled");
        }
        // left alone, the show opens at the episode
        let mut app = App::new(None);
        app.open("spotify:episode:e1", "Episode 1", "", "episode");
        app.episode_show("spotify:episode:e1".into(), show());
        assert!(matches!(app.current_page(), PageName::List { uri, .. } if uri == "spotify:show:s"));
    }

    #[test]
    fn deleting_listening_data_takes_a_second_go() {
        let (tx, mut rx) = mpsc::channel(8);
        let mut app = App::new(Some(tx));
        app.link = Link::Connected { version: "t".into() };
        app.run(Action::DeleteListening);
        assert!(rx.try_recv().is_err() && app.toast.as_ref().is_some_and(|(t, _)| t.contains("Again within 10 s")));
        // it names everything it removes (#175, Q203)
        let hint = app.toast.as_ref().map(|(t, _)| t.clone()).unwrap_or_default();
        for part in ["the log", "every backup", "the library copy", "the demo stats"] {
            assert!(hint.contains(part), "{part}: {hint}");
        }
        let area = ratatui::layout::Rect::new(0, 0, 90, 30);
        assert_eq!(crate::ui::toast_rect(area, &hint).width as usize, hint.chars().count() + 4, "cut at 90 columns");
        app.run(Action::DeleteListening);
        assert!(matches!(rx.try_recv(), Ok(Command::DeleteLocalData)));
        app.run(Action::ExportListening);
        assert!(matches!(rx.try_recv(), Ok(Command::ExportLocalData)));
    }

    /// The Panes drawn highlighted.
    fn lit_panes(app: &App) -> Vec<Option<Widget>> {
        app.plan().panes.iter().filter(|p| p.focused).map(|p| p.pane.widget).collect()
    }

    /// The focused Pane's highlight has run out.
    fn wait_out(app: &mut App) {
        app.focus_lit = Some(Instant::now() - FOCUS_SHOWN);
        assert!(lit_panes(app).is_empty(), "the highlight goes by itself");
    }

    /// #236: no Pane stays highlighted while just listening; choosing or using one shows it again, and the focus (what
    /// keys act on) never moves by itself.
    #[test]
    fn the_focused_panes_highlight_goes_by_itself() {
        let mut app = App::new(None);
        app.window_resized(200, 60);
        app.tick();
        assert!(lit_panes(&app).is_empty(), "nothing is highlighted at the start");
        assert_eq!(app.focused(), Some(Widget::Home));
        // Tab: the Pane it moves to
        app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.tick();
        let there = app.focused();
        assert_eq!(lit_panes(&app), [there]);
        wait_out(&mut app);
        assert_eq!(app.focused(), there, "the focus stays");
        // a focus moved some other way (a menu, an undo) shows at the next frame
        app.focus_on(Widget::Home);
        app.tick();
        assert_eq!(lit_panes(&app), [Some(Widget::Home)]);
        wait_out(&mut app);
        // a key the focused Pane uses (Settings' page moves its highlight)
        app.run(Action::Settings);
        app.focus_lit = None;
        app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        assert_eq!(lit_panes(&app), [Some(Widget::Home)]);
        // the terminal lost the focus: at once
        app.dim_focus();
        assert!(lit_panes(&app).is_empty());
        // a click on the Pane that already has the focus
        let r = app.plan().panes.iter().find(|p| p.pane.widget == Some(Widget::Home)).unwrap().rect;
        let (x, y) = (r.x + r.width / 2, r.y + r.height - 1);
        let hit = app.hit_at(x, y);
        if let Some(Hit::Focus(_)) = hit {
            app.pointer(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64, false);
            assert_eq!(lit_panes(&app), [Some(Widget::Home)]);
        }
        // playing and pausing isn't about a Pane (on Home; Settings' page uses Space)
        app.run(Action::Back);
        wait_out(&mut app);
        app.key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
        assert!(lit_panes(&app).is_empty());
        // Arrange mode's keys act on the focused Pane: always shown
        app.run(Action::Arrange);
        app.focus_lit = None;
        assert_eq!(lit_panes(&app).len(), 1);
    }

    /// #239: a click on blank space outside the Panes (between the song's length and the volume, the top bar) leaves
    /// none focused; Tab or a click on a Pane focuses one again. What is drawn there still takes its clicks.
    #[test]
    fn a_click_on_blank_space_outside_the_panes_unfocuses() {
        let mut app = App::new(None);
        app.playback.item = Some(singularity_proto::Item { uri: "spotify:track:a".into(), name: "A".into(), duration_ms: 211_000, ..Default::default() });
        app.window_resized(200, 60);
        let mut t = ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 60)).unwrap();
        t.draw(|f| crate::ui::frame(f, &mut app)).unwrap();
        let row = |y: u16| (0..200).map(|x| t.backend().buffer()[(x, y)].symbol().to_string()).collect::<String>();
        let (y, line) = (0..60).rev().map(|y| (y, row(y))).find(|(_, l)| l.contains("3:31")).expect("the song's length is drawn");
        let col = |s: &str| line[..line.find(s).unwrap()].chars().count() as u16;
        let gap = (col("3:31") + 4 + col("vol")) / 2;
        let layout = app.layout.clone();
        app.tick();
        for (x, y) in [(gap, y), (100, 0)] {
            app.focus_on(Widget::Lyrics);
            app.tick();
            assert_eq!(lit_panes(&app), [Some(Widget::Lyrics)]);
            assert_eq!(app.hit_at(x, y), None, "({x}, {y}) is blank");
            app.pointer(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE }, x as f64, false);
            app.tick();
            assert!(app.focus.is_none() && lit_panes(&app).is_empty(), "({x}, {y})");
        }
        assert_eq!(app.layout, layout);
        app.key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
        app.tick();
        assert!(app.focus.is_some() && lit_panes(&app).len() == 1, "Tab focuses one again");
    }

    /// #235: left alone in an unfocused terminal with nothing playing, the Client draws two frames a second. The focus,
    /// input or music brings the rate back; the rate with music stays (D62).
    #[test]
    fn a_client_left_alone_slows_down() {
        let mut app = App::new(None);
        app.playback.status = singularity_proto::PlayStatus::Paused;
        assert_eq!(app.frame_rate(false), 30, "just left");
        app.last_input = Instant::now() - crate::pace::AWAY_AFTER;
        assert_eq!((app.frame_rate(false), app.frame_rate(true)), (crate::pace::AWAY_FPS, 30));
        app.playback.status = singularity_proto::PlayStatus::Playing;
        assert_eq!(app.frame_rate(false), 30, "music plays");
        app.playback.status = singularity_proto::PlayStatus::Paused;
        app.pointer(MouseEvent { kind: MouseEventKind::Moved, column: 1, row: 1, modifiers: KeyModifiers::NONE }, 1.0, false);
        assert_eq!(app.frame_rate(false), 30, "the pointer came over it");
        // a window that can't be seen slows down at once, music or not; the focus brings the full rate back
        app.out_of_sight = true;
        app.playback.status = singularity_proto::PlayStatus::Playing;
        assert_eq!((app.frame_rate(false), app.frame_rate(true)), (crate::pace::AWAY_FPS, 30));
    }
}
