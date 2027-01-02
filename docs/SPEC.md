# Singularity v1: spec

> Synthesised from the grilling rounds (1–4) and the Phase 1 spikes, 2026-10-17 (Matt Pocock's `to-spec` step).
> Vocabulary follows [`GLOSSARY.md`](../GLOSSARY.md); hard decisions are ADRs in [`adr/`](adr/); decision history is in
> [`DESIGN-TREE.md`](DESIGN-TREE.md). Tickets: GitHub issues labelled `ready-for-agent`, linked from the spec issue.

## Problem Statement

I live in the terminal and want Spotify there too, but every terminal client fails me:

- spotify-tui is unmaintained;
- spotify_player is awkward, has no Home page, and **doesn't work on my machine**: since Spotify's 2026 Development
  Mode quota, every Web API call it makes comes back 429;
- none of them plays lossless audio, none feels like the real app (Home, Made For You, radio, settings), and they expect
  me to memorise a wall of keybindings while being clumsy with a mouse;
- they look plain. I want the "hacker terminal" aesthetic (a live black hole in a corner of the screen) as a built-in,
  customisable part of the app, with btop-grade theming.

## Solution

**Singularity**: a terminal Spotify client for Linux (then macOS) that feels like the desktop app, plays lossless
audio, and looks spectacular.

- **The real Spotify experience:** Home feed with all its Shelves, Made For You, radio, search, library, album and artist
  pages, queue, devices, lyrics. It comes from Spotify's private APIs (the only source of Home), with no developer app and no quota.
- **Official lossless playback:** audio plays through Spotify Soloist, Spotify's own headless engine (FLAC, verified),
  which Singularity downloads, pairs, supervises and silently keeps updated.
- **Music never depends on the window:** a background Daemon owns playback; terminal Clients come and go.
- **Mouse and keyboard as equals:** everything is clickable, scrollable and draggable. A command palette and on-screen
  hints mean nothing has to be memorised.
- **Built-in, audio-reactive Visuals that never get in the way:** a GPU-rendered black hole in its own gravity-well
  Pane, spectrum, loudness history and lyrics. If you switch it on, the hole breaks out when the app
  is idle and swallows the UI for a while, or until you touch a key.
- **btop-style theming:** seven designs (Golden Hour, Singularity, Cockpit, Atlas, Karaoke, Terminal, Classic+), all OLED black,
  palette variants, theme files you can share.

## User Stories

### Getting started
1. As a new user, I want a guided first-run setup (Soloist key → keyring, Spotify login, pairing from my phone, audio check), so that I get sound without reading a README.
2. As a user, I want setup to say up front what's required (Premium, a Soloist key, a phone on the same network once), so that I'm never surprised.
3. As a user, I want to stay logged in and paired across restarts, so that launching is instant.
4. As a user, I want the playback engine to update itself before its 90-day expiry, between tracks, so that I never notice the limit.
5. As a user, I want an in-app health check (Engine, Catalogue session, network, audio device, stream quality), so that I can fix problems without logs.
6. As a user, I want Singularity to tell me when my device isn't set to Lossless and how to fix it, so that I actually get the quality I pay for.

### Home & discovery
7. As a listener, I want a Home page with the same Shelves as the Spotify app (shortcuts, Made For You, Recently played, Your top mixes, New releases, Jump back in, Recommended stations, "For fans of…"), so that I can start music in one click.
8. As a listener, I want cover art on Shelf cards at full resolution, so that I recognise things at a glance.
9. As a listener, I want to keep scrolling into the endless feed below the main Shelves, so that I can discover more.
10. As a listener, I want radio from any track, artist, album or playlist, so that similar music keeps going.
11. As a listener, I want autoplay when my queue runs out, with autoplay items marked as such, so that the music never stops unexpectedly.

### Search
12. As a user, I want instant search across tracks, artists, albums, playlists and podcasts, so that I find anything fast.
13. As a user, I want to filter results by type, so that I can narrow down quickly.
14. As a user, I want my recent searches remembered, so that I can repeat them.

### Library
15. As a user, I want Liked Songs, my playlists (with folders), saved albums and followed artists in a sidebar, so that navigation feels familiar.
16. As a user, I want to like/unlike the current track in one click or key, so that saving music is effortless.
17. As a user, I want to sort and filter long track lists (title, artist, album, date added, duration), so that I find tracks inside them.
18. As a user, I want to follow/unfollow artists and playlists, so that my library stays current.
19. As a user, I want to create, rename, delete and reorder playlists and their tracks (v1.x), so that I curate without another app.

### Entity pages
20. As a listener, I want artist pages (popular tracks, discography, appears on, related), so that I can explore an artist.
21. As a listener, I want album pages (tracks, release date, label, total length), so that I can listen to whole records.
22. As a listener, I want to start a playlist or album from any track in it, so that I can jump in where I like.

### Playback & queue
23. As a listener, I want play/pause, next/previous, seek, shuffle, repeat and volume always visible and clickable, so that basic control needs no shortcuts.
24. As a listener, I want to drag the seek bar and volume, so that it behaves like a GUI player.
25. As a listener, I want to see and manage the queue (add, play next, remove, clear), so that I control what comes up.
26. As an audiophile, I want lossless FLAC streaming, so that I hear full quality.
27. As an audiophile, I want to see the live codec and bitrate (a LOSSLESS badge and a stream-stats panel), so that I know what I'm getting.
28. As a listener, I want media keys, KDE's media widget and `playerctl` to control Singularity (MPRIS), so that it integrates with my desktop.
29. As a listener, I want optional desktop notifications on track change, so that I know what's playing when the terminal is hidden.
30. As a listener, I want music to keep playing when I close every terminal, so that the window is not the player.

### Devices
31. As a listener, I want to see all my Spotify Connect devices and transfer playback between them, so that music moves between rooms. They show as a patch bay: a cable from the song to the device playing it, as a Widget and in the devices popup (D101).
32. As a listener, I want to control my phone's or speaker's playback from Singularity, so that it doubles as a remote.

### Lyrics
33. As a listener, I want time-synced lyrics that highlight the current line, so that I can follow along.
34. As a listener, I want to click a lyric line to seek there, so that I can jump to a part of the song.
35. As a listener, I want lyrics to fall back to LRCLIB when Spotify has none, so that more songs have lyrics.
35a. As a singer, I want a Karaoke Widget (D67) that shows the line being sung big, fills each word as it's sung and bounces a ball onto each word as it starts (when the lyrics have word times; a line without them lights whole at its time, and the Widget says so; in a quick song (rap) a word before a pause fills as long as it is sung and the ball waits there; a line whose word times bunched up quicker than anyone sings lights whole too), with a count-in after instrumentals, so that I can sing along at any Pane size. With a Karaoke Widget on screen, a line-timed LRCLIB match leads to one search for a word-timed version of the same length; `lyrics.delay_ms` shifts the lyrics and karaoke against the music for an output that lags.

### Visuals
36. As a user, I want the black hole in its own gravity-well Pane, its gravity bending the borders around it but never my content, so that it looks incredible without costing usability.
37. As a user, I want to change the hole's Disk look (Pixel ember, Inferno, Gargantua, M87*, Quasar, Blazar, Face-on ember) by clicking it or pressing `v`, so that I can make it mine.
38. As a user, I want, if I switched it on (D95), the hole to break out of its Pane after 3 idle minutes and swallow the UI for two, ending the moment I touch anything, so that the app doubles as a screensaver.
39. As a user, I want to switch the idle takeover on and off (off by default) or change its delay (Shift+I, palette, config), so that it never annoys me.
40. As a user, I want a cava-style spectrum, loudness history, VU meters and a waveform seek bar that react to what's playing, so that the UI feels alive.
41. As a user, I want Visuals to be calm (no strobing, smoothed motion) and theme-coloured, so that they're easy on the eyes and on-brand.
42. As a user, I want Visuals to cost little CPU (GPU-rendered) and to pause when the window is hidden, so that leaving Singularity open all day is free.
43. As a user, I want everything to work in a terminal without the kitty graphics protocol too, just less sharply, so that I'm never locked out.

### Navigation & accessibility
44. As a mouse user, I want everything that looks clickable to be clickable (sidebar, rows, buttons, tabs, cards), so that I never need the keyboard.
45. As a mouse user, I want right-click context menus on tracks, albums, artists and playlists, so that actions are discoverable.
46. As a mouse user, I want scrolling everywhere and drag-to-resize Panes, so that it behaves like a desktop app.
47. As a keyboard user, I want a command palette (Ctrl+K or `:`) that fuzzy-finds every action and place, so that I don't memorise bindings.
48. As a keyboard user, I want a hint bar with the few keys that matter in the focused Pane, plus a which-key popup, so that I learn shortcuts gradually.
49. As a keyboard user, I want standard keys by default and a one-line vim preset, so that it matches my muscle memory either way.
50. As a user, I want back/forward history (Alt+←/→, mouse back button), so that browsing feels like a browser.
51. As a user, I want to remap any key in `keys.toml` with conflicts reported, so that customisation is safe.

### Designs, themes & layouts
52. As a user, I want seven built-in designs (Golden Hour for a new user, Singularity, Cockpit, Atlas, Karaoke, Terminal, Classic+), each a Layout preset (and a simpler one for a small window) plus its Themes, so that I can switch identity in one action.
53. As a user, I want palette variants within a design (e.g. Cockpit: btop, ice, amber, violet, mono) that recolour everything together, so that recolouring is one switch.
54. As a user, I want a live theme picker and themes as simple TOML files I can share, so that the community can make more.
55. As a user, I want to swap the Widget in a Slot, drag Pane borders, and save the result as my own layout, so that I can design my screen.
56. As a user, I want a free-tiling layout edit mode (v1.x), so that I can split and rearrange Panes like a window manager.
57. As a user, I want a transparent-background option, so that my terminal's background shows through.

### Settings, config & data
58. As a user, I want settings in readable files (`~/.config/singularity/`) that hot-reload, so that I can version my dotfiles.
59. As a user, I want the Settings screen (v1.x) and the files to always agree, so that there's one source of truth.
60. As a user, I want app updates to migrate my config automatically, keeping my comments and formatting, so that updates never break my setup.
61. As a user, I want a private local listening log (never uploaded, owner-only permissions, exportable, deletable), so that stats widgets can show my "live Wrapped".
62. As a user, I want nightly local backups of my playlists and liked songs, so that my library survives anything.
63. As a user, I want my Soloist key and Spotify tokens in the system keyring, so that no secret sits in a plain file.
88. As the owner recording videos, I want a demo mode (`--demo`, D90) that hides everything personal on my own account
    (library outside the Demo set, names, devices, the Jam link, paths, real stats, recent searches), so that a
    recording shows nothing private.

### Robustness
64. As a user, I want the UI to stay responsive while data loads (skeletons, never freezes), so that it feels fast.
65. As a user, I want playback to keep working when the Catalogue breaks (Spotify changed something), with a clear message instead of a crash, so that private-API breakage never stops the music.
66. As a user, I want Singularity never to hammer Spotify (caching, backoff, no polling), so that I don't hit the limits that broke spotify_player.
67. As a user, I want it to degrade to a mini-player in a tiny terminal split, so that it works anywhere.

## Implementation Decisions

### Shape
- **Two processes** (ADR-0003): `singularityd`, the Daemon (systemd user unit; LaunchAgent on macOS), and `singularity`,
  the Client (any number). Rust, tokio, ratatui (D4).
- **Daemon↔Client protocol** (D27): a local Unix socket in the runtime dir, length-prefixed versioned messages. Clients send
  *commands* and *queries*. The Daemon pushes *events*: state snapshots and diffs, and spectrum frames at up to 60 Hz. A version
  handshake makes an updated Daemon restart without breaking running Clients; Clients reconnect automatically.

### Deep modules (each one interface, swappable implementation)
- **Engine** (ADR-0001): play a context (optionally at an offset), pause/resume, seek, volume, shuffle, repeat, add to
  queue; emits playback, queue, device and position events (position is an anchor plus speed, interpolated by the Client).
  - *SoloistEngine* (Linux, Apple Silicon macOS 13+: Q188): downloads Soloist from Spotify's CDN, starts it with the keyring-held key, connects to its
    local WebSocket, parses the build lifetime and auto-updates between tracks, reads codec/bitrate from its verbose log.
    The update restart waits out the first minute from the SoloistEngine's start, and 10 s after a play, play/pause
    toggle, skip or seek of ours that its own track change hasn't confirmed; it picks up playing or paused as the user
    last asked, if that's under 10 s old and Soloist hasn't reported a status since (#205).
  - *AppEngine* (macOS, D25, D51): the hidden official Spotify app, controlled over Connect through ConnectRemote; its
    playback, queue and stream quality come from the Connect cluster. `[engine] kind` picks the Engine (default per OS).
  - *LibrespotEngine* (both OSes, D52; the default where Soloist has no build, an Intel Mac: Q190): librespot's Connect receiver and player inside the Daemon, driven over Connect
    like the app; audio to the system output through cpal, and to the AudioTap in-process. The light choice: at most
    320 kbps, never lossless. One that couldn't start is tried again every 10 s or at the next command; a login
    Spotify refused isn't (#182, Q217), until a new login (the code login) starts it again. It follows the Catalogue's
    login: with none found it doesn't read the keyring on its own, and starts when the Catalogue logs in (#185); a
    logout stops it until the next login (#147), and so does the Catalogue showing logged out on its own: the start-up
    tries ending without a login, or a code login ending without one when nothing was logged in (Q278, D92). Out of
    reach of Spotify, or with a saved login a reconnect can't read, it plays on; a code login that fails while logged
    in keeps the login it had. It reads the saved login only at the Daemon's start, or when restarted (Ctrl+K, the
    Daemon's own restarts) while the Catalogue has a login, even one Spotify can't be reached with or refused;
    otherwise it waits for one. One started again after a crash waits until the Catalogue is logged in.
  - Commands Soloist lacks (play-at-offset, queue removal, device quality) go through *ConnectRemote*.
- **Catalogue** (ADR-0002): Home, search, library, entity pages, lyrics, library writes.
  - *PrivateCatalogue*: device-code login with Spotify's desktop client id, a librespot session (spotatui's maintained
    fork), Pathfinder persisted queries and spclient endpoints.
  - *QueryRegistry*: discovers persisted-query hashes from the web player's public JS bundles and refreshes
    automatically on HTTP 412, so rotating hashes never need a release.
  - *OfficialCatalogue*: Web API fallback for library/search when the private source is broken.
  - Rules: metadata only, no crawling, cache with TTLs, back off on 429/5xx, never retry in a loop.
  - Start (#81): the last Home and library are kept in the user's cache dir (`home-and-library.json`, owner-only,
    naming its account, removed on logout or when the listening data is deleted) and shown to Clients as soon as the
    saved login names that account, before
    Spotify answers; another account's copy is deleted unseen. Home and the library are then fetched side by side,
    the library's pages and folders together, at most 4 requests out between them; a 429 or 5xx is asked once more
    after a pause. Each step's time is logged (`timing:` lines in `daemon.log`).
  - Session (Q171): when Spotify drops the connection (it does with a quiet one), the Catalogue logs in again as soon
    as it sees that (it looks every 5 s while idle) while a Client is connected; with none, at the next request. It
    uses the last session's login, so a keyring that doesn't answer then isn't a logout, and logs it on its own
    `reconnect:` line. In the background, a failed try waits 5 s, then twice as long each time up to 5 min (a login
    that works starts over), and a session that ends within a minute of its login waits the same way until one lasts;
    a request may log in again ahead of that wait only as the first try after the session ended, or once the last
    try is 5 s old, and at most once per command; otherwise it fails at once. Logged out, it isn't tried. A login
    Spotify refuses ends these tries too (#175, Q199): its error stays. A session that is replaced, ended, logged out
    or failed to log in is shut down with its dealer, and Connect's remote on it stops, so it lets go of its sockets
    (#203: they used to pile up over days of network trouble until no file descriptor was left).
  - Start-up login (#168, Q184): one that can't reach Spotify (the network isn't up yet after boot) is tried again in
    the background, with or without a Client, after about 2 s, then twice as long each time up to 1 min between tries
    (a jitter takes up to a quarter off a wait), with the login read at start (the keyring isn't asked again). After
    about 10 min of failures it stops and the login error stays. A Client connecting or asking to play (play,
    play/pause, play from a list) while the Catalogue isn't ready tries at once, during those 10 min (#175, Q198) and
    once more after them, never in a loop (asks within 5 s of a try make none). A try that works fetches Home and the
    library. A login Spotify refuses ("login failed": bad or revoked credentials) isn't tried again: its error shows
    at once. A connection the computer itself blocks (a firewall or a VPN's kill switch at boot) counts as not
    reaching Spotify, and is tried again.
  - A play pressed while the Catalogue logs in (at start, one of those tries, or one it set off) waits for that login,
    up to 10 s, then plays (#175, Q202): a play from a list always, play and play/pause with an Engine driven over
    Connect (librespot, the Spotify app; a librespot that couldn't start itself is started when the login is in). It
    plays as soon as the Daemon has the login; a failed login, a logout or a code login ends the wait, and the play
    goes on and fails as before. Once the start-up tries are over, the Daemon doesn't hold the play; a reconnect under
    way is still waited for by Connect.
  - Keyring not ready at start (#175, Q200): a Daemon that was logged in last time (an owner-only mark beside the
    login cache, naming the account, written at each login and removed on logout) and finds no saved login isn't
    logged out: the account's last Home and library show, and the login is looked for again with the start-up tries'
    waits; only if they end without finding it is it shown as logged out, and nothing on disk is forgotten (the mark,
    the Home and library copy and the saved login stay for the next start; only a real logout removes them). With no
    mark it's logged out at once, as before. After that, each Client connecting looks in the keyring once more (#182,
    Q215), with no new run of tries: found, it logs in as usual (Home and the library are fetched); not found, it stays
    shown as logged out. A login found that can't reach Spotify is then tried once more for a Client connecting or
    asking to play, as after the start-up tries.
- **ConnectRemote** (D12): device list, transfer, remote control of any device, per-device quality (D17, to verify).
- **AudioTap** (D16): captures only the Engine's stream (PipeWire on Linux; a Core Audio process tap on Soloist or the
  Spotify app on macOS; librespot's samples in-process), runs FFT,
  onset detection and **automatic gain** (the tap is post-volume), and publishes spectrum frames.
- **LocalStore** (D20): SQLite listening log and nightly JSON library backups under the XDG data dir, owner-only permissions,
  export/delete commands, no telemetry.
- **Config** (D21): TOML files with a schema version and automatic migrations, edited with comment/format preservation,
  hot-reloaded; the Settings screen writes the same files.
- **Secrets** (D24): system keyring (Secret Service / Keychain), with an owner-only file fallback that warns.

### Client
- **Store**: a single unidirectional state store (Daemon events + input → actions → state), the UI renders from it.
- **Layout engine** (D18): a split tree. Built-in designs are preset trees with swappable Slots and draggable dividers;
  user layouts are saved trees; a free-tiling edit mode builds on the same tree in v1.x.
- **Input**: hit-testing for every interactive element (click, drag, scroll, right-click), a command palette, which-key
  popups, a hint bar, a standard keymap with a vim preset, and back/forward history.
- **Theme**: tokens (bg, panel, fg, dim, accent, accent2, border, selection, ramp, per-box borders) per design and palette
  variant; every Widget and Visual takes colours only from tokens. All backgrounds are pure black, and dim text keeps a
  contrast of at least 4.5:1 on them.
- **House style** (D99): the margins, headings, list rows, times and empty Panes every Widget shares are in `house.rs`;
  the play button and the progress line of the player bar and the mini-player in `transport.rs`.
- **Render tiers** (D5): *pixel* via the kitty graphics protocol (kitty, Ghostty, WezTerm) is the primary target. Frames go
  through shared memory on kitty (`t=s`, swept if never consumed), otherwise direct. The *cell* tier (half-blocks, braille,
  truecolor) is the fallback. Synchronized output (mode 2026) every frame.
- **Visual engine** (ADR-0004): wgpu compute shaders off-screen with a CPU fallback. The black hole is the ghostty-blackhole
  model (credited, MIT); the Pixel ember look renders at reduced resolution with ordered dithering. Visuals render at most
  30 fps, pause when hidden, and cap resolution. With the terminal's window out of sight, or left alone with nothing
  playing, the whole Client draws 2 frames a second (D94, D97).
- **Gravity well & idle**: the hole lives in its own Pane; neighbouring border lines are re-drawn as braille displaced
  sideways toward it, with a moat around the well. Idle mode (off by default; after 3 min, for 2 min) moves *that* hole out of its
  Pane, lensing the whole body; any input wakes the UI and is swallowed.
- Code from the prototype (`prototypes/design-directions`, in the git history) seeds the Visual engine, theme tokens, cell/pixel tiers and
  the hit-testing approach, rewritten to production standards rather than copied wholesale.

### Platforms
- Linux first (KDE/Wayland, kitty/Ghostty, PipeWire). macOS second (desktop app or librespot as Engine, Core Audio tap,
  Keychain, LaunchAgent). Never Windows.
- Parity (D49): the same features on both; OS-specific code only behind the platform seams (Engine, AudioTap, Secrets,
  OS media integration, autostart, process lookup). `docs/PLATFORMS.md` tracks every seam and every unavoidable gap.
  Same paths on both (D50).

## Testing Decisions

- **Good tests check external behaviour**, not internals: messages in, messages out; events in, state and screen out.
- **Seam 1, the Daemon protocol (primary):** tests start a Daemon on a temporary socket with a *FakeEngine* and a
  *FakeCatalogue*, drive it purely through the protocol, and assert on the events it emits. This covers playback flow, Catalogue
  degradation, auto-update scheduling and protocol versioning.
- **Seam 2, Client store and screen:** feed recorded Daemon events into the Client store and render into ratatui's test
  backend at several sizes and designs; assert on state and buffer snapshots, as the prototype's `--snapshot` mode does.
- **Adapter contract tests** against recorded fixtures from the spikes: the Soloist WebSocket transcript, Pathfinder `home` answers
  (structure only, no personal data), web player bundles for QueryRegistry, PipeWire stream listings.
- **Live tests** (real Soloist, real Spotify account) exist but are opt-in (`#[ignore]`), like spotatui's.
- **Visuals:** deterministic for a given time and audio frame; GPU and CPU outputs compared within tolerance; frame-time and CPU
  budgets checked in a benchmark rather than unit tests.

## Out of Scope

- Windows, permanently.
- Offline downloads (DRM) and lossless through librespot (impossible).
- Anything that would redistribute Soloist (it's downloaded on the user's machine only).
- v1.x, not v1: playlist editing, stats widgets, the Settings screen, more Visuals, the free-tiling edit mode, podcasts and
  audiobooks, the macOS Engine.
- Video podcasts and Canvas loops (maybe later as a Visual).

## Further Notes

- Spike results (in the git history): `spikes/soloist-control/FINDINGS.md` (lossless FLAC confirmed once the Connect device quality is Lossless)
  and `spikes/catalogue-home/FINDINGS.md` (real Home feed, 31 Shelves in ~1.5 s).
- Research: `research/2026-10-platform-constraints.md`, `-private-api-risk.md`, `-macos.md`, `-free-tiling.md`.
- Open: D17 (can Singularity set the device quality itself?) is answered inside the ConnectRemote ticket.

---

# Singularity v1.x: spec

> From the v1.x grilling rounds (2026-10-18, DESIGN-TREE D29–D41). Facts: `research/2026-10-playlists-and-podcasts.md`.
> Tickets are written per batch, just before it's built (Spotify's private details go stale), under spec issue #34. Order (D29): stats → unbuilt v1 items + polish → playlist editing → Settings screen → album-adaptive theme +
> Visuals → podcasts and audiobooks → free tiling (parked, D59) → macOS (pulled forward to after #61: D48) → the
> codebase audit (batch 9, last of all).

## User stories

### Stats (batch 1, D31, D39)
68. As a listener, I want a Stats page (a live "Wrapped"): top artists, tracks and albums for this week, month, year and all time, ranked by minutes with play counts alongside, so that I see what I really listen to.
69. As a listener, I want minutes listened, my streak, "played N times" and a listening-by-hour clock on that page, so that my habits are visible.
70. As a listener, I want every row on the Stats page clickable (play the track, open the artist or album), so that stats lead back to music.
71. As a user, I want small "today" (minutes, tracks, streak) and "top this week" Widgets for the side Slots, so that stats can sit next to the music.

### Unbuilt v1 items and polish (batch 2, D30, D34)
72. ~~As a listener, I want the seek bar to be the track's waveform, built up from the captured audio (spec story 40).~~ Dropped (D46): the seek bar stays a line, in the Theme's colours (D99); the audio Widgets show loudness.
73. As a user, I want Singularity to shrink to a mini-player in a tiny split instead of "terminal too small" (story 67).
74. As a mouse user, I want my mouse's back/forward buttons to go back and forward (story 50).
75. As a user, I want a ♥ on every track row that shows and toggles whether it's liked.

### Playlist editing (batch 3, D32, D40)
76. As a user, I want to create, rename, re-describe and delete (asked twice) my own playlists.
77. As a user, I want "Add to playlist…" on any track, with a searchable picker of my playlists.
78. As a user, I want to remove tracks from my playlists and drag them into a new order.
79. As a user, I want to give a playlist my own cover: a file path or an image dropped onto the terminal, previewed, cropped square and shrunk to Spotify's 256 KB JPEG limit before upload.

### Settings (batch 4, D33)
80. As a user, I want a Settings page built from `config.toml` (its comments as descriptions, clickable values, written back keeping the file's comments), and a read-only keymap tab.

### Looks (batch 5, D30, D36)
81. ~~As a user, I want an album-adaptive Theme: its colours come from the playing cover (on #33's tinting).~~ Dropped (D47): the owner likes the theming as it is.
82. As a user, I want to try demo Visuals in my own layout (warp starfield, up-next river, big now-playing marquee, album-art glow) and keep the ones I like.

### Podcasts and audiobooks (batch 6, D35, D41)
83. As a listener, I want show pages with episodes, play and resume, played marks, saved shows in the sidebar, and podcasts in search; video podcasts play as audio.
84. As a listener, I want audiobooks the same way (book pages, chapters, resume, library, search), if Soloist plays chapters (checked first).

### Layout (batch 7, D37) and macOS (batch 8, D38)
85. As a user, I want to tile my Panes freely: drag a Pane by its title to swap it, split another with it or give it a
    screen edge (the layout reflows live; Esc cancels), close and split Panes (`×`, right-click a title, Ctrl+K), and do
    the same from the keyboard (Move mode, `m`; since #43 Arrange mode's keys, below). No drop may leave a Pane under its minimum; Home, the library, the
    queue and lyrics can move but never close. **Built (D66, 2026-10-31):** reopened from the parked state (D59). An edit
    never overwrites a built-in Design: the first one asks for a name (Enter saves a Design of your own, Esc keeps one
    unnamed "<Design> (edited)"); a Design of your own saves itself as you edit. **Delete design (#80, owner Q72/Q75,
    2026-11-24; Q151, Q161, 2026-11-28)**, the way back to a built-in Design: Ctrl+K → Delete design… or Delete/Backspace
    in Pick a design deletes the Design on screen. On "<Design> (edited)" it asks yes/no first (`y`/Enter deletes,
    `n`/Esc keeps) and goes back to that built-in Design (the Theme on screen kept; Ctrl+Z brings the copy back); a
    Design of your own is deleted at once and the Design picked before it comes up as it was, its Theme too; deletes
    in a row go further back. One whose file has gone since (say an "(edited)" copy named into a Design of your own)
    gives its built-in Design; none at all, the default "Singularity" with its own Theme (v1 live check, #209) (Undo,
    below).
    Built-in Designs have no Delete (the palette leaves it out). keys.toml's older `reset_layout` still binds, as
    `delete_design`. **Undo (owner Q151, 2026-11-28):** a Design of your own is deleted at once, no yes/no: in Pick a design the picker says
    `Deleted "<name>" · u Undo` (Q159) and `u` or a click brings it back as it was (layout, Tray, name, place in the list) until
    the picker closes; from Ctrl+K the bar says `Deleted "<name>" · ^Z to undo` (the undo key from keys.toml), and
    Ctrl+Z brings it back whenever the screen shows what the delete left (the same Design, layout and Theme,
    in Arrange mode too); an edit made since is undone first, then the Design comes back, and its redo steps go. The
    Design picker opening makes it final. Its file goes at once and it is kept in memory only: quitting or a crash
    makes the delete final; a failed restore (a file of that name there again, a disk error) keeps it to try again. The picker's hint names the key "Del" (on a Mac "⌫", Q132, Q160). **Polished (owner round, 2026-11-01):** a held Pane is
    lifted and floats live under the pointer (its own Widget, at most ~45% of the screen each way, with a shadow)
    while the others ease into place around a dashed "drop here" slot; on release it lands there (Esc: everything
    goes back). A drop that would only change sizes is no drop (it looked like one Pane "just extended 15%"); the
    screen's edges are the outermost columns and past the top or bottom of the Panes. Shift+arrows in Move mode
    always moved the Pane that way or said in the bar why not (Move mode is gone since #43). Layout undo / redo: Ctrl+Z,
    Ctrl+Y (or Ctrl+Shift+Z), the bar's "undo" after an edit, and Ctrl+K → "Undo layout" / "Redo layout"; 50 steps per
    session, the Design files follow, and undoing the first edit of a built-in Design returns to it (its unnamed
    "(edited)" file goes again; a Design you named stays in the picker). **Smoother (owner round, 2026-11-01):**
    while anything moves the Client draws at `visuals.motion_fps` (30–240, default 120; frames on a steady grid,
    input handled at once); Panes move on springs, so a new target mid-flight bends the path instead of jumping; a
    zone becomes the preview only after the pointer rests on it (~120 ms, sooner when it creeps), so a fast sweep
    leaves the layout be, and a release drops where the pointer is; a split is offered only where both halves stay
    comfortable (≥ 24 columns or ≥ 8 rows each): small Panes are swap targets, and ⇧arrows say so in the bar.
    **Rethought (D87, ADR 0005, #40):** a drag only moves contents: dropped on another Pane the two Widgets swap (an
    empty Pane is filled); when a drag starts Arrange mode the Panes make room for the Tray once, as it starts
    (Q39, #69), and after that, while it is held, nothing moves but a highlight on the Pane under the pointer (at once,
    "swap with …" / "put here") and a chip with the Widget's name by the pointer. The edge and screen-edge zones, the
    live reflow, the dwell, the floating Pane and its springs, and Move mode's ⇧arrows are gone; every drop is
    allowed. All edits go through Arrangement (the floor plan, which Widget is in which Pane, and the Tray).
    **Arrange mode and the Tray (D87, #41):** a title drag (for that drag only, D98: it ends with the release, asking no
    name, unless the Widget went into the Tray), Ctrl+K → Arrange, the Pane menu's Arrange (it replaced
    Move pane) or Esc in a split's picker start Arrange mode; Done or Esc end it once Home has a Pane ("Home still needs
    a Pane"). The Tray sits under the player bar, which stays usable (Q39, #69: the Panes' area is the Tray's height
    shorter while arranging, the floor plan's proportions and the saved Design unchanged), each Pane gets split and close buttons, a one-line
    legend sits at the bottom. A Widget dropped on the Tray waits there (its Pane stays empty); from the Tray onto a
    Pane it takes that Pane (its Widget goes into the Tray); `×` closes into the Tray; `×` on a Tray Widget and Clear
    Tray remove Widgets (never Home). The Tray is saved per Design and covered by undo. **Naming (Q33, replaces the
    first-edit prompt above):** an edit never asks: a built-in Design's edit is kept at once as "<Design> (edited)"
    (the bar says "Kept as …" outside Arrange mode); Done asks for a name only if something changed while arranging;
    Save design as… names one any time. **The keyboard in Arrange mode (D87, #43, replaces Move mode):** `m` enters
    Arrange mode; arrows move the focus between Panes, Enter picks up the focused Widget (the same lit Pane and chip
    as the mouse), arrows aim, Enter drops (swap, or fill an empty Pane), Esc puts it back; `t` to the Tray, `s` then
    an arrow splits that way, `x` closes, `+` (or `=`) / `-` move the focused Pane's border left or right of it and
    `]` / `[` the one above or below it, `w` opens "+ Widget"'s picker (Q71), Esc with nothing picked up is Done;
    `m` does what Esc does (Q70: it puts a pick-up back, else it is Done).
    The Tray by keyboard (owner, Q50): ↓ from a bottom Pane onto the Tray, ← → along it, `x` (or Delete,
    Backspace) removes the focused Widget as its `×` does (never Home; the focus goes to the next one, else the one
    before, else back to the Panes; the owner's re-test), Enter picks a Widget up,
    ↑ aims into the Panes, Enter drops; a Pane's Widget aimed down at the Tray is set aside there (its chip shows in
    the Tray's row, where it will go). While arranging the arrows, `s`, `w` and the size keys are Arrange mode's
    (Q48); `move_pane` stays a name for `arrange` (Q51).
    **New design… (D87, #42):** Ctrl+K → New design… starts Arrange mode from one empty Pane filling the screen, with
    Home in the Tray; "+ Widget" on the Tray opens the Widget picker and puts the pick in the Tray (by keyboard: the
    Tray's last focus stop, after its Widgets, there even when the Tray is empty; Enter opens the picker). Done (once Home has a
    Pane) asks for a name and saves a Design of your own with the current Theme; nothing is written before that. Esc
    before anything is placed goes back to the Design on screen, untouched; once something is placed, Ctrl+D on Done's
    name prompt ("Enter save · Esc keep building · Ctrl+D discard it") or Ctrl+K → Discard new design (offered only
    while one is built, owner Q78) throws the build away and goes back to it the same way, the Theme it had included,
    and the bar says "New design discarded" (owner, after #42). A New design is saved only on Done (owner
    Q61, 2026-11-24): quitting mid-build loses it, so spec #34's story 73 (empty Panes and the Tray saved, to come back
    halfway) holds for a Design that has a name, not for an unnamed build. While it is built, Pick a design, Save
    design as… and Delete design… are left out of the palette.
86. As a Mac user, I want the same daily driver on macOS (D25), when the owner has the Mac ready. Started 2026-10-19 (D48),
    tickets #63–#70, parity rule D49; the light librespot Engine on both OSes (D52, #70).

### Codebase audit (batch 9, the last; owner 2026-10-19)
87. As the owner, I want the whole codebase analysed for bugs, vulnerabilities and wasted resources once the features are
    in, so that Singularity is correct, safe, and uses as little CPU, memory, disk, network and battery as it needs (#71).

## Implementation notes

- **Stats**: aggregates in the Daemon's LocalStore (SQLite over `plays`), sent on request; the log gains album and
  artist URIs (schema `user_version` 2) so rows link; older plays link through their track. Calendar periods in local
  time, weeks from Monday; ranked by minutes.
- **Playlist editing**: Pathfinder `addToPlaylist` / `removeFromPlaylist` / `moveItemsInPlaylist` /
  `editablePlaylists`; spclient `POST /playlist`, `/playlist/{id}/changes`, `/user/{username}/rootlist/changes`;
  covers through `image-upload.spotify.com/v4/playlist` + `register-image`. Optimistic, rolled back on refusal (as
  Saved). Each path gets one quiet live check on the owner's account when built.
- **Visual demos** are ordinary Widgets marked "demo" in their Slot group's ◂ ▸ cycle; liked ones get tickets,
  the rest are deleted.
- Out for good: downloads (DRM), video in the terminal.

## Batch 9: codebase audit (#71)

The last batch, after every feature batch: no new features, a hard look at what exists. Run on both OSes (D49), on
release builds, with every Engine the OS has. Output: `docs/research/<date>-audit.md` (what was checked, how, what was
found), a ranked GitHub issue per real finding (crash / data loss / security / resources / polish), and the crash and
security fixes made in the batch itself. Numbers that matter become benchmarks in the repo, so they can't silently
regress.

### Bugs
- **Long-running tasks**: every `unwrap`/`expect`/index outside tests in the Daemon (a panic in a task silently stops
  that feature; a panic on the main task stops the music); lock poisoning (`std::sync::Mutex` in async code); tasks that
  end without anyone noticing (Engine, Catalogue, tap, MPRIS, backups) and whether the Hub reports or restarts them.
- **State machines**: Engine status transitions per Engine (Soloist, the app, librespot), reconnects (network changes,
  sleep/wake, the Daemon replaced mid-command), the Connect cluster vs local state racing, queue edits on stale uids,
  the wizard's steps for every status combination (property tests over `setup::step`).
- **Protocol**: frames at and past `MAX_FRAME`, truncated frames, unknown fields and variants both ways, a Client that
  stops reading (the Daemon must drop it, not buffer forever), many Clients, protocol version skew.
- **Data**: SQLite migrations from every past `user_version`, the listening log across DST changes and midnight, backup
  rotation, config migrations from every schema with comments kept, concurrent writes from the Settings page and an editor.
- **Time**: position interpolation (seek precision, pause/resume, speed 0), clock jumps, `now_ms` before the epoch.

### Vulnerabilities
- **Secrets**: never on a command line, in a log or in a crash message (Soloist key, Spotify credentials, tokens);
  Keychain / Secret Service usage; the owner-only fallback file's mode and directory; what `daemon.log` contains (it is
  0644 today and names the account) and its permissions.
- **Local attack surface**: the socket directory's mode and ownership on both OSes (macOS uses `$TMPDIR`), whether the
  Daemon checks the peer's uid, what an unprivileged local process could make it do (commands, file paths in
  `SetPlaylistCover`, `config.toml` paths).
- **Subprocesses**: every `Command::new` (`security`, `secret-tool`, `pactl`, `parec`, `pgrep`, `pkill`, `open`,
  `xdg-open`, `scutil`, `defaults`, Soloist): arguments never built from untrusted strings, absolute paths where it
  matters, `pkill` patterns that can only match what we mean.
- **Network input**: parsers of Spotify's private API answers, LRCLIB, Soloist's WebSocket and log, the web player
  bundles (QueryRegistry) treated as hostile: no panics, bounded sizes, no unbounded recursion.
- **Downloads**: Soloist builds from the CDN (integrity, where they're unpacked, permissions); cover images (size and
  decode limits).
- **`unsafe`** (15 blocks today: shared memory for kitty, libproc, signals, `proc_name`): each one justified, minimal,
  and under Miri or a sanitizer where it can run.
- **Dependencies**: `cargo audit` (advisories), `cargo deny` (licenses, duplicates, sources), unused crates; pinned
  `=0.8.6` librespot crates and how they're kept up to date.
- **Terminal output**: escape sequences in track, playlist or artist names can't reach the terminal unfiltered.

### Resources
- **Budgets per process, idle and playing**, measured on both OSes for each Engine (Daemon, Client, Soloist/the app):
  CPU %, RSS, wakeups per second, threads, open fds. Today's reference: the Daemon with librespot idles at ~26 MB, the
  Spotify app uses ~600 MB and 5–25 % CPU while playing.
- **Polling**: every timer and sleep loop (31 today), e.g. the Daemon re-reads `config.toml` every second, librespot
  waiting for a login looks every 10 s; each replaced by an event where the OS has one (file watching, notifications),
  or justified.
- **Idle cost**: nothing runs while nothing plays and no Client is attached: the tap, Visuals, spectrum frames and
  the Client's redraws stop; an open-but-silent audio stream (cpal) is measured and closed if it costs.
- **Memory growth**: caches with no bound (the Catalogue's tracks, described, lyrics, artists and searches maps; covers in
  the Client; images in the terminal) get limits or expiry; a 24 h soak per OS shows a flat RSS.
- **Hot paths**: allocations per frame in the tap, the renderer and the Visuals; frames encoded or sent when nobody
  shows them; JSON sizes on the socket (the full playback state on every change).
- **Disk and network**: what's written and how often (logs bounded and rotated, SQLite, backups, the query registry),
  requests per hour to Spotify while idle and while browsing, nothing fetched twice that could be cached.
- **Battery** (the M2 Air): energy impact in Activity Monitor with the Client open and hidden, idle and playing.
- **Binary size and build**: release profile (LTO, codegen units, strip), feature flags pulling in what isn't used.

### Method
- Read every module against the list above; tools for the rest: `clippy` (pedantic, triaged), `cargo audit`,
  `cargo deny`, `cargo udeps`, Miri, `cargo fuzz` on `read_msg` / config / private-API parsers, sanitizers on Linux,
  `perf`/`heaptrack` on Linux, Instruments (Time Profiler, Allocations, Energy) on macOS.
- Each finding gets a failing test first where one can be written; the soak runs a real session (play, browse, idle,
  network change, sleep/wake) with a script measuring every 5 minutes.
