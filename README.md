# Singularity

A Spotify TUI client for Linux and macOS that keeps nearly everything the desktop app does, plays lossless audio
and puts the visuals first. Keyboard and mouse driven, with built-in themes and audio-reactive visuals (yes, including
a black hole), modular and customisable.

![Singularity in the Rosé theme: the black hole, an oscilloscope, the title marquee, a spectrum and the cover's glow over the Home feed, the library and synced lyrics](docs/media/rose.png)

| Ember | An album | Queue and lyrics |
|---|---|---|
| ![The Ember theme: the marquee, an oscilloscope and the black hole over Home, lyrics and the library](docs/media/ember.png) | ![An album open beside the queue, synced lyrics and the library, with a starfield, digital rain and Now playing above](docs/media/album.png) | ![Home with Made For You and your top mixes, the queue and synced lyrics](docs/media/queue.png) |

The Jam picker: the invite link, its QR code and a guest (from the test harness, made-up account).

![The device picker with a Jam running: its invite link, QR code and a guest](docs/media/jam.png)

**Status:** `v1.0.0`, the first stable release, on **Linux** and **macOS**. Spec in `docs/SPEC.md`.

Linux and macOS have the same features (the rule is D49); `docs/PLATFORMS.md` lists every feature's exact status on
each, and the few real differences. **Linux on ARM** (aarch64, e.g. a Raspberry Pi 5 or an ARM laptop) builds the
same way and runs Soloist's arm64 build; it has run once on ARM hardware (Asahi Linux), see `docs/PLATFORMS.md`.

## Not affiliated with Spotify

Singularity is an independent project. It is **not affiliated with, endorsed by or connected to Spotify**. It needs
a **Spotify Premium** account: its login for Home, the library and search accepts only Premium, as do librespot (an Intel
Mac's default player) and hosting a Jam. (Soloist itself lets Free accounts listen once it's set up; only the account
that makes its key needs Premium.) It talks to Spotify through **private, undocumented APIs**, the ones Spotify's own
apps use. That is against Spotify's Terms of Use, and Spotify may change those APIs, and break Singularity, at any
time. Spotify could also restrict or close an account that uses them. **Use it with your own account, at your own
risk.** Singularity never sees your password (you log in on spotify.com) and plays only what your account may play.

## Build and run

Two programs: `singularityd`, the Daemon (it plays the music and keeps playing when you close the terminal), and
`singularity`, the Client (the TUI; open as many as you like). The Client starts the Daemon by itself.

### Linux

Needs: Rust 1.89 or newer (stable, via rustup), a C toolchain, `pkg-config`, the OpenSSL and ALSA development files, PipeWire (or
PulseAudio) with `pactl`/`parec`, and a Secret Service keyring (`secret-tool`: GNOME Keyring, KWallet, KeePassXC).
Arch: `pacman -S rustup base-devel pkgconf openssl alsa-lib libpulse libsecret`; Debian/Ubuntu:
`apt install build-essential pkg-config libssl-dev libasound2-dev pulseaudio-utils libsecret-tools`.

```sh
cargo install --locked --path crates/daemon
cargo install --locked --path crates/client
singularity                         # ~/.cargo/bin on your PATH
```

The same on x86_64 and on ARM (aarch64): the Daemon downloads the Soloist build for your CPU.

(For a quick try without installing: `cargo build --release && ./target/release/singularity`.)

First run: the setup wizard asks for a **Soloist API key** (free, from https://developer.spotify.com/dashboard/soloist
with your Premium account; it goes to the keyring), downloads Soloist from Spotify, and asks you to pick
"Singularity" once in your phone's Spotify device picker (same network). Then "Log in to Spotify" (approve a code in
the browser) for Home, the library and search, and an audio check. Lossless: on the phone, device picker →
Singularity → Change quality settings → Lossless (once).

On a PC shared with other people: Soloist takes its key only on its command line, so other local users can see it
with `ps`. Mounting `/proc` with `hidepid=invisible` hides other users' processes (the health check warns about it too).

Start at login (optional): `cp packaging/systemd/singularityd.service ~/.config/systemd/user/ && systemctl --user
enable --now singularityd`.

### macOS

Needs macOS 14.2 or later (27 tested, on Apple Silicon), Apple's Command Line Tools (`xcode-select --install`), and Rust:
`brew install rustup && rustup default stable` (Homebrew's rustup is keg-only: put
`/opt/homebrew/opt/rustup/bin` and `~/.cargo/bin` on your PATH, e.g. in `~/.zshrc`).

```sh
cargo install --locked --path crates/daemon
cargo install --locked --path crates/client
singularity
```

First run: "Log in to Spotify" (approve a code in the browser). That's all for the default player, librespot: it
plays as your account from inside the Daemon. For lossless, see "Choosing the player" below.

Start at login (optional): `packaging/launchd/install.sh` (a LaunchAgent; `--uninstall` removes it).

### Choosing the player

`[engine] kind` in `~/.config/singularity/config.toml` (or Ctrl+K → Settings → `engine.kind`); restart Singularity
(quit with `q`, start again) after changing it.

| `kind` | Linux | macOS | Lossless | Cost while playing |
|--------|-------|-------|----------|--------------------|
| `auto` (default) | = `soloist` | = `soloist` on Apple Silicon, `librespot` on an Intel Mac | yes (Intel Mac: no) | |
| `soloist` | Spotify's Soloist, headless | the same: Spotify's Mac build (Apple Silicon, macOS 13 or later) | yes | |
| `librespot` | built into the Daemon | built into the Daemon | no (320 kbps at most) | ~28 MB, ~1 % CPU |
| `spotify-app` | the official app, hidden, driven over Connect | the same | yes (the app's own setting) | ~600 MB, 5–25 % CPU |

All of them show up in Spotify's device pickers and are driven the same way; the audio Widgets work with every one
(with the app on macOS, after granting a permission: see below).

### macOS quirks (what's different from Linux, and why)

- **Soloist on a Mac needs Apple Silicon** (macOS 13 or later): Spotify ships no Intel build, so on an Intel Mac the
  default is librespot (at most 320 kbps), and lossless means `kind = "spotify-app"`. On Apple Silicon Singularity
  downloads Spotify's Mac build of Soloist and runs it as on Linux: the wizard asks for a Soloist API key (or
  `security add-generic-password -U -s singularity -a soloist -w`), and you pair it **once from your phone on the same
  Wi-Fi**: pick "Singularity on <your Mac> (lossless)" in the device picker, and set it to Lossless there.
  - With a VPN on (Mullvad and similar), allow local network sharing, or the phone can't reach the Mac to pair.
  - If you used the Soloist VM of earlier versions, its folder `~/.local/share/singularity/vm/` (~1.5–2 GB) is no
    longer used: delete it.
- **The audio Widgets need a permission with Soloist or the app**: they hear the player through a Core Audio process
  tap, and macOS must let your terminal record other apps' audio: System Settings → Privacy & Security → Screen &
  System Audio Recording → **System Audio Recording Only** → add your terminal app. Without it the Widgets stay flat,
  and a popup says so once and opens that page of System Settings for you (Enter); the Widgets start moving by
  themselves once it's allowed.
- **`kind = "spotify-app"`** needs Spotify.app installed and logged in to the same account; Singularity starts it
  hidden and leaves it running.
- **Audiobooks don't play with librespot** (an Intel Mac's default). Spotify won't give librespot the keys to
  audiobook chapters, so books play with Soloist or `"spotify-app"`; with librespot their pages, library rows and
  search still work, and pressing play says so (the same on Linux).
- **Media keys and Control Centre**: with Soloist or librespot, Singularity has its own Now Playing entry (play,
  pause, next, previous, drag the position); with the app, the app's own entry. There's no MPRIS (that's D-Bus,
  Linux's).
- **Track notifications** (`[notifications] track_change`) appear through `osascript`, so macOS shows them as Script
  Editor's, without the cover.
- **Secrets** go to the login Keychain through `/usr/bin/security` (so rebuilt binaries read them without a prompt).
- The Daemon's socket is under `$TMPDIR` (no `$XDG_RUNTIME_DIR` on macOS); config and data use the same
  `~/.config/singularity` and `~/.local/share/singularity` paths as Linux.
- The stream Pane's download speed and stall count come from Soloist's log; the other players don't report
  them.

## Using it

- Ctrl+K → "Health check" shows what's working (player, login, network, audio output, stream quality).
- **Browsing**: Ctrl+K → "Log in to Spotify" (approve the code at spotify.com/pair). Home, the library sidebar and
  track lists appear once logged in.
- **Jam**: `d` opens the device picker (a patch bay: a cable from the song to the device playing it); its last row starts a Jam on this device (`j` there too). Friends scan the QR
  or open the link to add songs and skip; Enter on the row twice ends it, and the music keeps playing. Hosting needs
  Premium.
- Keys worth knowing: Space play/pause, Shift+←/→ seek, Ctrl+K palette, Ctrl+L search, `d` devices, `v` swaps the focused Pane's Widget (on the black hole: its Disk look; on the oscilloscope: its next look), `w` picks any Widget for it,
  Alt+←/→ back/forward, `l` like, `?` help. Everything is clickable too. `q` (or Esc) quits the Client; the music
  keeps playing.
- The focused Pane (the one keys act on) is highlighted when you choose or use it; the highlight goes by itself after a
  few seconds, so nothing stays lit while you listen. Tab, a click or a key it uses shows it again. A click on blank space outside the Panes unfocuses it.
- **Bigger or smaller**: Singularity is as big as your terminal's text (Ctrl and + or − in most). To keep one size
  across displays, give each its scale in your desktop's display settings, and the terminal follows when the window
  moves: a 4K TV at 150 % holds the same columns and rows as a 1440p monitor at 100 %.
- **Settings**: Ctrl+K → "Settings", or `~/.config/singularity/config.toml` and `keys.toml` (written with comments on
  first start; saves apply at once). `preset = "vim"` in keys.toml adds h/j/k/l movement.
- **Designs**: Ctrl+K → "Pick a design" (Golden Hour, which a new install starts with; Singularity; Cockpit; Atlas; Karaoke: the line being sung big, a ball bouncing word to word; Terminal; Classic+) and "Pick a theme", both with a live
  preview; `t` cycles a design's palettes (Event Horizon is Singularity's second). In a small window (under 96×28) a design shows fewer Panes. Your own themes go in `~/.config/singularity/themes/` (see `_example.toml`).
  If the lyrics or karaoke light up early or late all through a song (Bluetooth headphones lag), Settings →
  `lyrics.delay_ms` shifts them (positive: later).
- **Layouts**: drag the border between two Panes to resize them (it lights up under the pointer, and kitty or
  Ghostty show a resize pointer); `v` (or a Pane's ◂ ▸) swaps its Widget; Ctrl+K → "Save design as…" keeps it, and it
  comes back, colours included, in Ctrl+K → Pick a design.
- **Tiling**: drag a Pane by its title bar onto another Pane and the two Widgets swap places (onto an empty Pane, it
  fills it). While you drag nothing moves: the Pane under the pointer lights up at once and says what letting go does
  ("swap with queue"), and a small chip with the Widget's name follows the pointer. Letting go on its own Pane, off
  the Panes or Esc cancels. Every drop is allowed, whatever the sizes; Panes keep their outlines, and only dragging a
  border, a split or a close changes those. While the chip moves the Client draws at `visuals.motion_fps` (Settings;
  30–240, default 120: set it to your monitor's refresh rate). Your terminal caps it too: Ghostty follows the
  monitor; in kitty lower `repaint_delay` (and keep `sync_to_monitor`); otherwise see your terminal's repaint
  settings. One drag is one change: let go and it's done. For more, **Arrange mode** (`m`, Ctrl+K → Arrange, or Arrange in
  a Pane's menu; dragging a title shows it while you drag, and a Widget dropped on the Tray keeps it on): the
  **Tray** shows under the player bar (which keeps working, so the music goes on; the Panes give up the Tray's rows
  until Done), each Pane gets ` ⊞ ` (split) and `×` (close), and the bottom line
  shows the keys and **Done** (or Esc). Drop a Widget on the Tray to set it aside (its Pane stays, empty); drag it from
  the Tray onto a Pane to put it there (that Pane's Widget waits in the Tray instead). Closing a Pane sends its Widget
  to the Tray too. `×` on a Widget in the Tray, or Clear Tray, removes them (Home stays); **+ Widget** on the Tray
  opens the Widget picker and puts the pick in the Tray. Done waits until Home has a
  Pane. Each Design keeps its Tray, across restarts; the Tray only shows in Arrange mode. `×` in a
  title closes a Pane. Right-click a Pane's title (or its body, where that has no menu of its own) for its menu:
  Replace widget… opens the Widget picker (type to filter; Widgets not on screen first, those on screen dimmed below a
  line, and picking one swaps the two Panes' Widgets; one too big for the Pane says what it needs), then
  `Split  ←  →  ↑  ↓` (click an arrow; the word Split goes the lit way, the Pane's longer side at first, and ← → move
  it), Close pane, Arrange. A split makes a new empty Pane on that side and opens the picker on it: pick what it
  shows, or Esc to leave it empty (it says so) and arrange; a split and its pick are one undo step. A click on the Widget's
  name in a title, `w` on the focused Pane, or Ctrl+K → Replace widget… open the picker too (Home's Pane keeps Home: there it asks which
  Widget to replace first). Typing a Widget's name in Ctrl+K finds it as well.
  Ctrl+K also has Split left / right / up / down, Close pane, Delete design… and Arrange. In Arrange mode the keyboard
  does the same: arrows move between Panes, Enter picks up the focused Widget (the same lit Pane and chip as a drag),
  arrows aim and Enter drops it there (Esc or `m` puts it back); `t` sends the focused Widget to the Tray, `s` then an
  arrow splits its Pane that way, `x` closes it, `+` (or `=`) and `-` move its border left or right of it, `]` and `[`
  the one above or below it, `w` opens the **+ Widget** picker, and Esc or `m` is Done. ↓ from a bottom Pane goes
  onto the Tray: ← → move along it, `x` (or Delete, Backspace) removes the Widget there (as its `×`; Home stays),
  Enter picks a Widget up, ↑ aims back into the Panes and Enter puts it there (a
  Widget picked up from a Pane and aimed down at the Tray waits there, shown in the Tray's row where it will go);
  after its last Widget (or alone, when it's empty) comes **+ Widget**, where Enter opens the picker. In keys.toml, `move_pane` is another name for
  `arrange`. Ctrl+Z undoes a layout change and
  Ctrl+Y (or Ctrl+Shift+Z) redoes it; the bar offers "undo" for a few seconds after each one. Home can move but never close (the built-in
  Designs also have the library, the queue and lyrics; your own may let them go: Ctrl+K → Your Library / Queue then
  opens them as a popup, and focuses their Pane where they have one), and no border drag, split or close can leave a Pane too small. An edit never interrupts you and never
  changes a built-in Design: it is kept at once as "Singularity (edited)" (outside Arrange mode the bar says so), and
  Done asks what to call it if you changed something while arranging (Esc keeps it unnamed). Ctrl+K → Save design as…
  names one any time, and a Design of your own saves itself. Ctrl+K → **Delete design…** (or Delete, or Backspace, on
  one of yours in Pick a design) deletes the Design on screen: a Design of your own goes at once and the Design you
  picked before it comes up (its built-in Design if its file has gone too; none, the default Singularity); Ctrl+Z brings it back whenever the
  screen shows what the delete left (an edit made
  since is undone first), until the Design picker opens or the app quits (from the picker: `u` or a click on its
  "Undo" line, until the picker closes). "Singularity (edited)" is asked about first (yes/no) and goes
  back to the built-in Singularity; the built-in Designs have nothing to delete. In keys.toml, `reset_layout` is
  another name for `delete_design`. Ctrl+K →
  **New design…** starts from a blank slate: Arrange mode with one empty Pane filling the screen and Home in the Tray;
  split it, fill it from the Tray, and Done asks for a name and saves it with the current Theme (Esc before anything is
  placed, Ctrl+D on the name prompt or Ctrl+K → Discard new design goes back to the Design you had, untouched; Esc on
  the prompt keeps building).
- **Out of sight**: minimised or on another desktop (KDE Plasma, macOS), or fully covered (macOS), Singularity draws only
  2 frames a second, also while music plays, and is back at full speed when you return.
- **Idle** (off unless you switch it on with Shift+I): after 3 minutes without input the black hole drifts over the
  screen for two minutes; any key wakes it (and does nothing else). `[idle]` in config.toml changes the delay.
- **Listening log** (private, local): every track you hear for 30 s is logged in `~/.local/share/singularity/`, and
  Liked Songs and your own playlists are backed up there nightly (when a list doesn't come back whole, Settings says so
  in one line, and the next night's backup tries it again). Cockpit's listening Pane and the Stats page show it;
  Ctrl+K → "Export listening data" / "Delete listening data" (the log, every backup, the demo log and the copy of Home
  and the library kept for the next start). Nothing is uploaded.
- After a rebuild, the next Client notices the running Daemon is older than the installed `singularityd` and replaces
  it by itself ("Updating singularityd…"; the music pauses for a moment). If systemd or launchd ran the
  old one, every Client gives them 5 s to start the new one, so the Daemon stays under the service.
- **Demo mode**, for recording videos on your own account: `singularity --demo` (or `SINGULARITY_DEMO=1`, `true` or
  `yes`; any other value, or a mistyped switch, stops with an error, and `singularity --help` or `-h` lists the switches). A DEMO chip
  shows in the top bar, and this Client hides or replaces everything personal: the library shows only the playlists in
  a Spotify folder called "Demo" (plus albums, artists, podcasts and audiobooks listed in `demo.toml` in the config
  folder, `library = ["spotify:album:…"]`, `liked = true` for Liked Songs; "Add to demo" in a menu writes there), Home
  shows only that Demo set (its playlists, then the albums and artists their songs are on, then Liked Songs if on;
  nothing from your recommendations or history), the player stays empty until a song from the Demo set (or one you
  play or queue in this Client) is on, so the song left playing from before doesn't show, names become "you", "a friend" and "Guest 1", devices "Singularity", "Phone", "Speaker
  2", the Jam's link is hidden (its QR leads nowhere), paths and the computer's name are replaced, the Added column is
  blank, stats come from a separate demo log that counts only the songs this Client showed (plays still count in the real one), and recent searches are kept apart.
  Music, Widgets and Designs work as usual, and other Clients don't change. It can't be switched on or off while
  running. Recording checklist: hide the terminal's own title bar (it can show user@host), turn off desktop and track
  notifications (Ctrl+K → "Track notifications on / off"), hide the media widget (Linux) / Now Playing (Mac), don't log
  in on camera, keep phones off screen. Edits are real:
  liking, saving, creating or deleting in demo mode changes your account.
- After a restart of the Daemon, Home and your library show at once as they were last time (kept, owner-only, in
  `~/.cache/singularity/home-and-library.json`, only for the account they belong to, and removed when you log out or
  delete the listening data)
  while the fresh ones load behind.
  `grep timing: ~/.local/state/singularity/daemon.log*` shows how long each start step took (login, account type,
  keyring, Home, each library page), `grep search:` where each search's time went, and `grep -E 'reconnect|catalogue login'` each time
  Spotify dropped the connection and the Daemon logged in again (at once while a Client is open, not at your next
  search), or tried again after a login at start-up couldn't reach Spotify. The log of this
  Daemon is `daemon.log`; the two before it are kept as `daemon.log.1` and `daemon.log.2`, and one past 5 MB is moved
  aside the same way. A Daemon run by systemd logs to the journal instead (`journalctl --user -u singularityd`).
- Terminals: kitty, Ghostty and WezTerm get the pixel tier (covers, the GPU black hole); every other terminal the cell
  tier.

### For development

- `singularityd --fake-engine` runs a pretend player for UI work; `--no-catalogue` skips Spotify browsing;
  `--fake-catalogue crates/client/tests/fixtures/home.json` serves a recorded (anonymised) Home feed (a build with
  `cargo build -p singularityd --features fake`). `SINGULARITY_FAKE_DELAY_MS=<ms>` makes the fake Catalogue's Home and
  library that late, like Spotify's after a fresh start; `SINGULARITY_HOME_CACHE=on` keeps the last ones on disk for a
  fake Catalogue too (`off`: not even for Spotify's). Both are for tests (`tools/pty/README.md`).
- `SINGULARITY_NO_SHM=1` makes the Client send kitty its pictures inline instead of through shared memory (which it
  uses in kitty on the same computer), to check the path an SSH session takes. `SINGULARITY_STAND_IN=1` belongs to one
  test (`conn::tests::only_a_singularityd_is_stopped`): the stand-in Daemon it starts waits for a signal.
- `tools/check.sh` runs what CI runs (tests, clippy, `cargo deny`); on a Mac, `tools/check-linux.sh` type-checks the Linux build, x86_64 and aarch64 (zig, cargo-zigbuild,
  openssl@3: see the script). The pty harness in `tools/pty/` screenshots the real binaries (its README).
- `git config core.hooksPath tools/hooks` turns on the pre-commit hook, which runs clippy (`SKIP_CLIPPY_HOOK=1` skips it).
- `CLAUDE.md` has the working agreements.

## Docs

| Doc | What's in it |
|-----|--------------|
| [docs/SPEC.md](docs/SPEC.md) | The spec: v1 (stories 1–67), v1.x (68–87), implementation and testing decisions, the final audit |
| [docs/DESIGN-TREE.md](docs/DESIGN-TREE.md) | Every open decision, its dependencies, and the grilling round log |
| [docs/ROADMAP.md](docs/ROADMAP.md) | Phased plan, spikes first |
| [docs/research/2026-10-platform-constraints.md](docs/research/2026-10-platform-constraints.md) | What Spotify does and doesn't allow in 2026, with sources |
| [docs/ideas/visuals-and-widgets.md](docs/ideas/visuals-and-widgets.md) | Brainstorm of visuals, widgets and layout modes |
| [docs/ideas/layout.md](docs/ideas/layout.md) | Free tiling: the idea bank it started from (built, D66) |
| [GLOSSARY.md](GLOSSARY.md) | The project's vocabulary (Engine, Catalogue, Shelf, Widget, Pane, …) |
| [docs/adr/](docs/adr/) | Hard-to-reverse decisions: Soloist Engine, private-API Catalogue, Daemon + Client, GPU visuals |
| [docs/research/2026-10-private-api-risk.md](docs/research/2026-10-private-api-risk.md) | How risky the private API is for a one-person client |
| [docs/PLATFORMS.md](docs/PLATFORMS.md) | Linux/macOS parity: every feature and platform seam, and its exact status |
| [docs/research/2026-10-macos.md](docs/research/2026-10-macos.md) | How macOS support came about (the Engine options, the audio tap) |
| [docs/research/2026-10-soloist-vm-spike.md](docs/research/2026-10-soloist-vm-spike.md) | Soloist in a Linux VM on macOS, before Spotify's Mac build (the VM is gone since Q189): measurements, pairing, the firewall |
| [docs/research/2026-10-free-tiling.md](docs/research/2026-10-free-tiling.md) | What fully free tiling would take |

The early spikes (`spikes/`) and design prototypes (`prototypes/`) are in the git history, before the first public
release.

## Process

Planning follows Matt Pocock's [skills](https://github.com/mattpocock/skills):
`grill-with-docs` (interview in rounds over a design tree, write glossary + ADRs as we go), then
`to-spec`, then tickets, then implementation. Install them with
`claude plugin install mattpocock-skills@claude-plugins-official`; `docs/agents/` says how they're set up here.

## Licence

MIT: see [LICENSE](LICENSE).
