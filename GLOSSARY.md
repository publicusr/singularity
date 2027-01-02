# Singularity

A terminal Spotify client, built for the owner first, with desktop-app parity, lossless playback
through Spotify Soloist, and built-in audio-reactive visuals.

## Language

### Backends

**Engine**:
The thing that actually decodes and plays audio: Spotify Soloist (SoloistEngine: on Linux and Apple Silicon Macs,
Q188), librespot inside the Daemon (LibrespotEngine, D52), or the official Spotify app, started hidden (AppEngine,
D51), each on either OS. Whichever runs is "this computer" in the device list; `[engine] kind` picks it (`auto`:
Soloist where Spotify ships it, librespot elsewhere, such as an Intel Mac: Q190).
_Avoid_: player backend, daemon, streamer

**AppEngine**:
The Engine that is the official Spotify desktop app, started hidden and driven over Connect; what it plays is read
from the Connect cluster. The lossless choice on an Intel Mac.
_Avoid_: DesktopAppEngine (its old name), Spotify engine

**LibrespotEngine**:
The Engine that is librespot (a Connect receiver and player) running inside the Daemon, on Linux and macOS alike: the
light choice and the default where Soloist has no build (an Intel Mac), at most 320 kbps, never lossless. Driven over Connect like the AppEngine; its samples feed the AudioTap
directly (the tap's *Feed*).
_Avoid_: built-in player (fine in UI text, not as a term), spotifyd

**Soloist VM** (retired, Q189):
Soloist's Linux build run on macOS inside a small Linux VM the Daemon managed (D55), until Spotify's Mac build
replaced it (Q188). Only history refers to it.
_Avoid_: using it for the native Mac Soloist

**Process tap**:
The macOS AudioTap source for an Engine that is another process, the Spotify app (#67) or Soloist (Q191): Core
Audio's per-process capture, which needs the "System Audio Recording Only" permission for the terminal Singularity
runs in.
_Avoid_: screen recording, loopback

**Feed**:
The AudioTap's in-process input: an Engine that plays from the Daemon (librespot) or the process tap
hands it samples, only while a Client shows audio Widgets.

**Platform seam**:
One of the few places where Linux and macOS have their own code; each picks its OS adapter in one place, so callers
carry no `cfg` (one exception: the AudioTap's macOS source is `cfg`-gated in `tap.rs`, `lib.rs` and `assembly.rs`).
They are: the Engine, where Soloist runs (the Soloist runner), Engine `auto` and Soloist CPUs, dying
with the Daemon, the AudioTap, Secrets, OS media integration (with notifications), autostart, the Host (process
lookup and stop, the computer's name, opening a link), detecting and starting the Spotify app (`spotify_app`), the
programs the Daemon runs, the audio output's name, and the socket's folder (App folders). Everything else is shared
(D49); `docs/PLATFORMS.md` has one row each.
_Avoid_: port, backend

**Soloist runner**:
Where Soloist runs and how it is kept alive: a local process that dies with the Daemon (on macOS, one left behind by
a killed Daemon is stopped at the next start). It starts Soloist, says its version and WebSocket address, keeps its build current, announces it for pairing, and
stops it with the Daemon. The Soloist session (one run's state machine) talks to Soloist through it (D89).
_Avoid_: VM host, launcher

**OS media integration**:
What the desktop shows and sends about playback: the now-playing entry, media keys driving the Daemon, and a
notification on each new track. One module (`os_media`, D89) decides whether it runs (`SINGULARITY_NOWPLAYING=off`
turns it off on both OSes) and which track changes are news; each OS supplies an adapter: MPRIS on D-Bus on Linux,
Now Playing and remote commands on macOS (with notifications through `osascript`).
_Avoid_: MPRIS or Now Playing for the whole (each is one OS's adapter; *Now playing* is what plays)

**Host**:
What the Daemon and the Client know about this computer, asked in one place: its OS and CPU, its name, whether a
process runs, what it uses and how to stop it, how to open a link, which CPUs Soloist has builds for, the memory page
size, what it calls its keyring. Engine assembly decides from it; tests pass a made-up Host (D77, widened by D89).
_Avoid_: platform, system info

**App folders**:
Where Singularity keeps its files: config, data, state, cache, downloads and the socket's folder, by the XDG rule on
both OSes (D50). One place decides them; with `HOME` unset (and not all four `XDG_*_HOME` set) the app stops and
says so (D89).
_Avoid_: dirs, paths (in prose)

**Shown Design**:
The Design on screen: a built-in one or one of yours, its saved file, its "(edited)" copy, what undo brings back and
what Delete design leaves. Editing a built-in Design keeps the edit as "<Design> (edited)"; the built-in never changes
(D87 Q33, D89).
_Avoid_: current layout, active design

**Screen plan**:
Where everything is on screen this frame, worked out before drawing: the rows, each Pane's rectangle and its title
(text, buttons and their boxes), the dividers and the Panes too small for their Widget. Drawing paints it; clicks, the
wheel and Arrange mode look things up in it (D89).
_Avoid_: hit map, layout (that's the Arrangement)

**Widget catalogue**:
Every Widget's fixed facts in one place: its title, smallest size, swap group, whether the Widget picker offers it,
whether it is Required, whether it is the black hole, whether it draws its own frame, whether it moves with the music
(needs its spectrum), and how it is drawn (D89).
_Avoid_: registry

**Gesture**:
The one press or drag in progress, if any: seeking, a volume drag, a queued song or list row being dragged, a divider,
a Widget carried in Arrange mode. One at a time; a release the Client never heard ends it (D89).
_Avoid_: drag state

**Engine assembly**:
The Daemon's choice, at start, of which Engine runs, the device name it shows on Connect, where the AudioTap's audio
comes from and the Catalogue, made in one step from the config, the command line and the computer. A bad config value
resets only that key, and says so.
_Avoid_: engine setup, bootstrap

**Build**:
One Soloist release from Spotify's CDN. Builds expire after about 90 days; the Daemon stages a newer one and restarts
the Engine into it at a quiet moment (paused, idle, or a track change), so the user never sees the expiry.
_Avoid_: version (that's what `--version` prints), release, binary

**Catalogue**:
Everything browsable about Spotify: Home, search, library, entity pages, playlists, lyrics. Comes
from a catalogue source that is separate from the Engine.
_Avoid_: metadata API, backend, Spotify API

**Catalogue source**:
One implementation the Catalogue can come from: *private* (Spotify's internal APIs) or *official*
(the public Web API, fallback only).
_Avoid_: provider, adapter

**Daemon**:
`singularityd`, the background user service that owns playback, the Catalogue session, the audio tap
and local data. Music keeps playing without any Client.
_Avoid_: server, backend, service

**Client**:
`singularity`, a terminal window that connects to the Daemon and draws the interface. Several can run at once.
_Avoid_: frontend, TUI (as a noun for the process)

**Demo mode**:
A Client started with `--demo` (or `SINGULARITY_DEMO=1`) for recording videos on the owner's own account: it shows a
DEMO chip and hides or replaces anything personal (account and friends' names, device names, the Jam link, paths,
the library outside the Demo set, Home beyond the Demo set, the song playing until it's from the Demo set or played
from that Client, real stats, recent searches) while music, Widgets and Designs work as usual. Only that Client changes; the Daemon and other Clients don't (D90).
_Avoid_: privacy mode, streamer mode, incognito

**Demo set**:
What the library shows in Demo mode: the playlists in a Spotify folder called "Demo", plus the albums, artists,
podcasts and audiobooks (and Liked Songs, if turned on) listed in `demo.toml` in the config folder (D90). Home in Demo
mode is built from it alone: its playlists, the albums and artists their songs are on, Liked Songs (Q155, Q157).
_Avoid_: demo library, allow-list (that's only the `demo.toml` half)

**Now playing**:
What is playing and on which device (this computer's Engine, or another device Singularity follows over Connect),
the same for every Client. The Now playing Widget shows it.
_Avoid_: current track, player state

**ConnectRemote**:
Spotify Connect commands sent through the Catalogue session, for what the Engine can't do itself (start a context at
track N, later device transfer and quality). Registers as a hidden device that never shows in device pickers.
_Avoid_: remote API, Connect client

**Remote change**:
Playback moved by something other than this Daemon: a phone (or another Spotify app) on Connect playing, skipping or
queueing on this computer's device, a Jam guest's play, Spotify itself. The Daemon follows it and never puts its own
remembered state back (D63).
_Avoid_: external event, override

**Quiet moment**:
When the SoloistEngine may restart Soloist into a staged build: at once while paused or idle, and otherwise only
between tracks when the Daemon's own command (Play, Next, Previous, TogglePlay) caused the change — a remote change is
not an invitation to restart (D63). Never in the first 60 s from the SoloistEngine's start, nor within 10 s of a play,
play/pause toggle, skip or seek of ours that its own track change hasn't confirmed (#205); the build then waits for
the next one.
_Avoid_: safe restart, idle window

**Handover**:
What one Soloist run leaves for the next when the Daemon restarts it (into a new Build, or for a stuck stream): where
playback was (playing or paused as the user last asked, if that's under 10 s old and Soloist hasn't reported any
status since: a reported status ends it, D63), so it carries on there, and when the last stuck-stream restart was.
Connect handing the same track back paused after the restart is our old state: the resume goes ahead only to play it
again. Another track, the track playing, or any change after that first report cancels it (#205).
_Avoid_: restart state, carry-over

**Jam**:
Spotify's shared listening session ("social session" internally): one device hosts, guests add to and skip in the
host's queue. Server-side, through `social-connect`; a host needs Premium, and any listed Connect player can host.
Singularity starts one hosted on its own device (the device picker's Jam row), shows the invite link, its QR and the
guests, and ends it; the Jam is read from `social-connect`, never from the Connect cluster. Joining someone else's
moves a guest onto the host's device, so Singularity doesn't join (D64; `docs/research/2026-10-jam.md`).
_Avoid_: party mode, group session

### Interface

**Keymap**:
Which keys do which actions: a preset ("standard", or "vim" which adds h/j/k/l movement) plus the user's own
bindings from `keys.toml`.
_Avoid_: shortcuts file, bindings (for the whole map)

**Shelf**:
One titled horizontal row on the Home page ("Made For You", "Recently played").
_Avoid_: section, row, carousel

**Card**:
One item on a Shelf (album, playlist, artist, show): its cover, name and subtitle. Clicking it opens it (a track Card
plays); ▶ Play is on the page it opens.
_Avoid_: tile, item, thumbnail

**Spotlight**:
A Shelf that holds a single Card ("New release from …"), drawn as that Card's cover with its name, artists and type
beside it, so no empty Card slots trail it (D69).
_Avoid_: hero, banner, featured card

**Search bar**:
The filled line on top of Home that reads "Search" (D70). Clicking it, Ctrl+L, or ↑ from Home's top row then Enter or
typing opens Search, whose query sits in the same bar in the same place. The library has no Search row (D71).
_Avoid_: search box, search field, omnibox

**Recent search**:
A query run before, kept on this computer only and listed newest first under the Search bar while it's empty.
Picking one runs it again at once (D74). A search is kept once one of its results is used (played, opened, its artist
link, its menu, its ♥), or when Esc clears it or Search is left while its results show: one entry per search, never
one per typing pause (Q210).
_Avoid_: history, search history

**Track list**:
The tracks of Liked Songs, a playlist or an album, shown in the main Pane. Sorting and filtering change only what
you see; playing a row always starts the list at that track.
_Avoid_: playlist view, table

**Saved**:
Whether something is in the user's library: a liked track (in Liked Songs), a saved album or playlist, a followed
artist. One toggle covers all four ("like", "save", "follow" are its wordings per kind); it shows at once and settles on
Spotify's answer, rolling back if Spotify refuses.
_Avoid_: favourite, bookmarked, starred

**Play**:
One entry in the listening log: a track heard for at least 30 s (or half of it, if shorter), logged when the track
changes or playback stops, with where it played (this computer or the Connect device Singularity followed).
_Avoid_: scrobble, stream, listen

**Listening log**:
The private, local record of Plays (SQLite in the LocalStore). Never uploaded; exportable and deletable from the palette.
_Avoid_: history (Spotify's own "recently played" is something else), stats

**Library backup**:
The nightly JSON copy of Liked Songs and every playlist the account owns (followed playlists by name and link only),
kept in the LocalStore: the last 14 days plus the first of each month for a year. A list that doesn't come back whole
keeps its last whole copy (the same account's) with the newest short one beside it, or is saved marked incomplete;
Settings then shows one line about it while that account is logged in, until a backup comes out whole.
_Avoid_: export (that's the one-file copy the owner asks for), snapshot

**LocalStore**:
The Daemon's private data under `$XDG_DATA_HOME/singularity/`: the listening log and the library backups. Owner-only
files, no network.
_Avoid_: database, cache (caches can be thrown away; this can't)

**Page**:
What the main Pane shows, one at a time: Home, a Track list (a playlist, album, Liked Songs, a Show or Book page), an
artist page, Search, the Stats page or the Settings page. Back and forward step through the pages you opened (D88).
_Avoid_: view, screen, tab

**Stats page**:
A page in the main Pane that sums up the listening log for a calendar period (this week, month, year, all time): top
artists, tracks and albums by minutes, minutes and plays, streaks, a 24-hour clock. A live "Wrapped".
_Avoid_: dashboard, analytics, Wrapped (Spotify's yearly thing)

**Show page**:
A podcast show's episodes as a list in the main Pane, newest first, with each episode's progress as Spotify keeps it
(played, minutes left, new). Long shows load their older episodes as you scroll.
_Avoid_: podcast page, channel

**Book page**:
An audiobook's page: a Show page whose rows are chapters (Spotify keeps a book as a show and its chapters as
episodes), with "Audiobook · authors · Spotify's access line · narrated by … · length" above them. The access line is
Spotify's own wording ("Listen free until Oct 31", "Access with Audiobooks+"). librespot can't play chapters (D57).
_Avoid_: audiobook show, book show

**Settings page**:
A page in the main Pane built from `config.toml`: every setting with its value and the comment above it in the file
as its description. A change is written into the file (its comments kept) and applies at once; an edit in the file
shows on the page. The file is the one source of truth; the page is a view of it.
_Avoid_: preferences, options, settings screen (the spec's old word)

**Smallest size**:
The smallest Pane (columns × rows, frame included) a Widget is still usable in; the black hole's is its shape rule. In a smaller Pane the Widget gives way to one dim, centred line, `needs 30 × 10` (down the Pane, a character a row, where it is too thin for it across; the shortest `30×10` where neither fits); a Pane too small even for that shows only its frame, the Widget's name in its title.
_Avoid_: minimum size (that's the Pane's own, which the floor plan keeps), min dimensions

**House style**:
What every Widget shares so one screen reads as one app: the margins in a Pane, a section's heading, a list row's columns,
how times and cut names are written, the empty Pane's sentence (D99).
_Avoid_: look (an oscilloscope's or a Visual's), theme (that's the colours), style guide

**Line of places**:
Home and Liked Songs on one line over a large library's columns: where you go, not covers among covers.
_Avoid_: header, tabs, shortcuts (those are Home's)

**Mini-player**:
What Singularity becomes in a terminal too small for any layout (under 50×14): title, controls and progress only.
_Avoid_: compact mode, tiny mode


**Widget**:
Any self-contained thing that can occupy a Pane: a visual, lyrics, album art, queue, stats.
_Avoid_: module, applet, panel

**Karaoke Widget**:
A Widget that shows the line being sung big, fills its words with the accent as they are sung and bounces a ball from
word to word, landing on each as it starts (a word followed by a pause fills as long as it is sung, and the ball waits at
its end); a line without *word timing* lights whole at its time, the ball resting. Dots count a line in after an
instrumental. It scales from one row to
*big text* on the pixel tier (the marquee's pixel font on the cell tier).
_Avoid_: sing-along view, karaoke mode

**Big text**:
Text drawn as an image on the pixel tier in the terminal's own font (found on the system; Noto Sans, bundled with the
Client, for characters it lacks or when none is found), bigger than a terminal draws its cells. A big lyrics Pane draws
its lines in it a step larger than the cells (up to 1.5×, growing with the Pane, the same look otherwise); a big Karaoke
Pane fills itself with the line on stage, one size per song and Pane. A song with characters no font has, a popup over
the Pane, or the cell tier keeps terminal text.
_Avoid_: pixel font (the marquee's 3×5 blocks), big font

**Word timing**:
When each word of a lyrics line is sung: the lyrics come with it (LRCLIB's word-synced Lyricsfile, enhanced LRC) or
not, and the Karaoke Widget says which ("no word timing"). LRCLIB times word starts; in a quick song (its *pace*, the
median time a syllable between word starts, under 200 ms: rap) a word's sung length is its syllables at a generous
multiple of the pace, the rest until the next word a pause (a script whose syllables can't be counted, such as Thai or
CJK, never pauses so); a slower song's words fill to the next. A line whose word times bunched up quicker than anyone
sings (half its words under 40 ms a syllable apart) counts as without word timing. Without word timing a line is lit
whole when its first word would be sung; when it is sung out is still estimated (its syllables at one pace fitted over
all the song's lines), for staging the next line.
_Avoid_: syllable sync (Spotify's unused `SYLLABLE_SYNCED`), word sync

**Lyrics delay**:
`lyrics.delay_ms` in the config: how much later the lyrics and Karaoke Widgets follow the music than the player's
position (for an output that lags, such as Bluetooth headphones, or lyrics stamped early throughout); clicking a line
seeks to where the music is when it shows.
_Avoid_: lyrics offset (LRC's `[offset:]` runs the other way), latency

**Lyricsfile**:
LRCLIB's lyrics format (YAML): lines with start and end times and, when word-synced, their words timed too.
_Avoid_: elrc

**Song lyrics**:
The playing song's lyrics as the Client holds them: what was asked for (with or without word timing), what came back,
and what the lyrics and Karaoke Widgets show of them. A new answer starts both afresh.
_Avoid_: lyrics state, lyrics cache

**Visual**:
A Widget whose purpose is decoration that reacts to the audio (black hole, spectrum, starfield).
_Avoid_: visualizer, effect, animation

**Slot**:
A Pane whose Widget the user can swap, limited to the Visuals the current design allows for it.
_Avoid_: hero, container

**Gravity well**:
The Pane that holds the black hole in the Singularity design. Its frame sags toward the hole; content elsewhere never moves. The black hole's picture, here or in any Pane, is at most 4:3: in a wider Pane it is letterboxed, centred, and the Pane keeps its outline (the hole never reshapes the columns).
_Avoid_: hole pane, black hole widget

**Idle mode**:
After a stretch without input (3 min by default), the black hole on screen breaks out of its Pane and drifts over the
whole interface, bending its text. Any input ends it and is swallowed. Can be switched off.
_Avoid_: screensaver mode, drifting hole, floating mode

**Palette variant**:
One of a design's alternative colour sets; switching it recolours every element of that design together.
_Avoid_: colour mode, sub-theme

**Disk look**:
A named preset for the black hole's accretion disk: temperature, tilt, thickness, streaks (Pixel ember, Inferno,
Gargantua, M87*, Quasar, Blazar, Face-on ember).
_Avoid_: black hole theme, skin

**Osc look**:
One of the ways the oscilloscope Widget (`osc`) draws the music's own samples: trace (one steady line), sweep (a strip
recorder of the last seconds), ridge (mountain lines), ring (the wave as a circle) or phosphor (a glowing beam).
_Avoid_: scope mode, osc theme

**Departures**:
The queue drawn as a departure board: the time each song starts, and when the queue ends. A look of the `queue` Widget
(`[queue] look`), so the list and the board are never on screen at once.
_Avoid_: timetable, schedule

**Record**:
The album playing drawn as the matter round a black hole: the cover ground into grains, a ring a song, each falling in
as it plays. A look of the `nowplaying` Widget (`[nowplaying] look`).
_Avoid_: vinyl, turntable, disc (the drawn picture only)

**Preset**:
One of nine numbered places that hold a playlist, album, artist or show, in the `presets` Widget. Not a *Layout
preset*, which arranges Panes.
_Avoid_: favourite, station, slot

**Crate**:
The `crate` Widget: your saved albums to flip through, one cover at a time.
_Avoid_: stack, carousel

**Nearby**:
The `nearby` Widget: the artists close to the one playing, the ones new to you bright. *New* means in neither your
listening log nor your library.
_Avoid_: similar, related, recommendations

**Star chart**:
The `starchart` Widget: the artists you heard most in a period as stars, each with its songs on a line (its
*figure*).
_Avoid_: constellation map, galaxy

**Sand**:
The `sand` Widget, on trial: grains lying in one of four even figures, loosened by the music's loudness.
_Avoid_: particles, cymatics

**Contour map**:
The `contour` Widget: the song as a topographic map whose hills rise with the parts of its spectrum, flat when paused.
_Avoid_: terrain, topo

**Patch bay**:
The devices as sockets, with a cable from the song to the one playing it: a Widget (`patchbay`) and the picture in the
devices popup. The end of the cable is the *plug*; it hangs loose while playback is on its way to another device.
_Avoid_: router, switchboard

**Pane**:
A rectangular region of the screen that holds one Widget or view, or nothing while you rearrange (an empty Pane).
_Avoid_: window, panel, split

**Tray**:
Where Widgets wait while you rearrange: a strip at the screen's edge, shown only in Arrange mode. A Widget dropped
on it (or closed with `×`) leaves its Pane empty; dragged from it onto a Pane, it takes that Pane (swapping whatever
was there into the Tray). Each Design keeps its Tray until you clear it; clearing removes what's in it (D87).
_Avoid_: shelf (that's Home's row of Cards), limbo, dock, clipboard

**Layout preset**:
A named arrangement of Panes and the Widgets in them; each Design has one.
_Avoid_: profile, workspace, scene

**Design**:
A Layout preset shipped together with the Themes made for it: Golden Hour (what a new user starts with), Singularity
(what a config.toml that names none gets), Cockpit, Atlas, Karaoke, Terminal, Classic+. Event Horizon is Singularity's second
Theme now; files that name it as a Design still open, in its colours (D102). Picking a Design sets the layout, its own Theme and its Disk look; its Palette variants are a `t` away.
A layout you saved ("Save design as…") is a Design of your own: it remembers the Theme it was saved with.
_Avoid_: skin, mode, look (that's the Disk look)

**Compact layout**:
A built-in Design's simpler layout for a small window (narrower than 96 columns or under 28 rows): fewer Panes, so each has
room. It follows the window by itself; a Design you changed or saved keeps its own Panes at every size (D102).
_Avoid_: mobile layout, small mode

**Delete design**:
Deleting the Design on screen (Ctrl+K, or Delete in the Design picker): a Design of your own goes at once, to the
Design picked before it (its built-in Design if that file has gone too; none, the default Singularity), and can be undone (Ctrl+Z, or the picker's Undo while it is open; Q151); "<Design> (edited)" is
asked about first (yes/no) and gives way to its built-in Design. Built-in Designs have none. It replaced "Reset
design" (#80, Q72/Q75).
_Avoid_: reset design, remove layout

**Free tiling**:
Rearranging a Design by hand, in two separate kinds of edit: the *contents* (drag a Pane's title onto another Pane to
swap their Widgets, or onto the Tray) and the *floor plan* (drag the line between two Panes, split a Pane, close one).
A drag never changes the floor plan; nothing else moves while you drag (D87, replacing D66's live reflow).
_Avoid_: edit mode, window manager

**Required Widget**:
A Widget every Design must give a Pane: only Home, the main Pane where every page opens. The library and the queue
may go; without a Pane they open as popups from the palette (D87). Built-in Designs still have all four of D43.
_Avoid_: core Widget, core four

**Arrange mode**:
The state in which Free tiling happens: the Tray shows, empty Panes say so, each Pane gets split and close buttons, and
Done (once every required Widget has a Pane) or Esc ends it. Dragging a title turns it on for that drag
only, unless the Widget is dropped in the Tray (D98). "New design…" starts it from
one empty Pane filling the screen, with the required Widgets waiting in the Tray (D87).
_Avoid_: edit mode, layout mode, builder

**Widget picker**:
The list that chooses a Pane's Widget: Replace widget… (from the Pane's menu on a right-click, a click on the Widget's
name or a key) or a split's new empty Pane. Type to filter, scroll like any list; Widgets not on screen first, those on
screen dimmed below a line (picking one swaps the two Panes' Widgets). Each Widget appears once on screen (D87).
Its *preview* is the highlighted Widget at work beside the list; without music it moves to the *silent test clip*.
_Avoid_: widget list, chooser

**Drop zone**:
Where a dragged Widget would land: another Pane (it swaps with what's there, or fills it if empty) or the Tray (D87;
D66's edge and screen-edge zones are gone).
_Avoid_: target, dock

**Move mode**:
The old keyboard way to tile (D66); gone, folded into Arrange mode's keys (D87, #43): `m` enters Arrange mode.
_Avoid_: edit mode, layout mode

**Design direction**:
One complete visual identity under evaluation (layout, palette, and Visual choices together).
It is a prototyping term; the shipped app has Designs.
_Avoid_: mockup, skin

**Theme**:
A set of named colours that styles the whole UI and the colour ramps of Visuals: built in (each Design's Palette
variants, and the shared ones every Design can wear: Ember, Sunset, Honey, Paper…) or a TOML file in `themes/`, which may start from a built-in one.
_Avoid_: colorscheme, skin, palette

**Render tier**:
How a Widget draws: *cell* (text characters, works anywhere) or *pixel* (kitty graphics protocol
in modern terminals). Pixel is the primary target; cell is the fallback.
_Avoid_: backend, mode
