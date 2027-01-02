# Platforms: Linux and macOS

Owner rule (D49): one codebase, the same features on both, nothing exclusive to either if possible. OS-specific code
lives only behind the platform seams below; everything else (Client, Catalogue, ConnectRemote, LocalStore, Config,
protocol, Visuals) is shared. Windows is out of scope (D10).

Status: ✅ works (verified as noted) · 🔶 built, not yet verified there · 🔨 ticket open · ❌ missing, with the ticket ·
➖ not needed there. **On macOS, ✅ marks only what was seen on a real Mac**, named with its date: the macOS
session's runs (2026-11-28 to 2026-12-10, #85) and the owner's v1.0 live checks (2026-12-10). A row is 🔶 wherever
its code moved or changed since it was last seen on a Mac, with what was verified then in brackets; CI's `macos` job
(on the Mac's self-hosted runner, nothing live) doesn't count as a Mac run. Where only part of a row was seen, the
cell carries both marks. What is still to try is in "Not yet run on macOS" below.
Last full audit of this page against the code: **2026-11-25** (D89 wave 1, #99: every `cfg(target_os)`,
`cfg!(target_os)` and `cfg_attr(target_os)` site, every `host::MACOS` branch and the CPU checks; each belongs to one
seam below). Issue numbers written `singularity-archive#N` are the old repo's; a bare `#N` is this repo's.
For users, the README's "Build and run" and "macOS quirks" sections say the same in short.

## The Engines (what plays the music)

**Linux on ARM (D73):** aarch64 Linux is the same build as x86_64 Linux: no `target_arch` code; the CPU is a Host
fact (Rust's `std::env::consts::ARCH`). The Daemon downloads Soloist's arm64 build (Spotify publishes it next to the
x86_64 one, `host::soloist_build`, `update::cdn_for`), and on a Linux CPU with no Soloist build `auto` means
librespot. **CI builds and tests it** on every push and PR of the public repo (GitHub's `ubuntu-24.04-arm` runner), a
release carries an `aarch64-unknown-linux-gnu` archive, and on a Mac `tools/check-linux.sh` type-checks it next to
x86_64. Run once on hardware (2026-11-23, the Mac on Asahi Linux): `tools/check.sh` green, the Visuals on Asahi's
Vulkan, librespot played and fed the audio Widgets, MPRIS paused it; Soloist on ARM was not tried. Status: 🔶
**parked** (Q83, 2026-11-25: no ARM hardware now that the Mac runs macOS again; it stays a one-session job for when
there is). The feature rows below are for x86_64 Linux.

`[engine] kind` in `config.toml` (Settings page too), read when the Daemon starts. `auto` = Soloist where Spotify ships
it (Linux on x86_64 and arm64, Apple Silicon Macs: Q190), librespot elsewhere (an Intel Mac; there, lossless means
`spotify-app`).

| Engine | Linux | macOS | Lossless | Cost (measured on the Mac, an M2) |
|--------|-------|-------|----------|-----------------------------------|
| Soloist (ADR-0001) | ✅ default; cache capped by `engine.cache_gb` (D61, 5 GB) | ✅ default on Apple Silicon (macOS 13+, Q188, Q190): Spotify's `osx_arm64` build as a local process, like Linux; built and tested by `tools/check.sh` on the Mac; **live on the Mac (2026-11-28, #85)**: key set up, the build downloaded, paired from the phone, played on the Mac's speakers, lossless once the Mac's device was set to Lossless on the phone (a new Connect device starts on Normal); a new build staged and taken over at a quiet moment (2026-12-08, the Daemon's log); **live 2026-12-10 (the owner's v1.0 checks)**: native Soloist with no VM, a play pressed right after start played, and playback moved to the Mac ("Singularity on … (lossless)") and back from it in Devices, the Mac's speakers playing (Q283); ➖ an Intel Mac (no build) | ✅ | (Linux: not measured yet, singularity-archive#71) |
| Spotify app over Connect (D51, singularity-archive#65) | 🔶 built (`spotify --minimized`), never run | 🔶 (✅ live-checked by 2026-10-20; network-change fixes awaiting the owner's re-check) | ✅ the app's own setting | app ~600 MB, 5–25 % CPU playing |
| librespot in the Daemon (D52, singularity-archive#70) | 🔶 built, type-checked; needs `alsa-lib` to build; never run | 🔶 default on an Intel Mac; on Connect live (read-only check); playback awaits the owner | ❌ 320 kbps at most, never | Daemon ~26 MB, ~0–1 % CPU idle; playing ~1 % CPU, 28 MB |
| Soloist in the Soloist VM (D55, singularity-archive#72) | ➖ | ➖ removed (Q189): replaced by Spotify's Mac build | — | (was ~300 MB, ~1.3 GB disk) |

Lossless without the Spotify app on macOS: not possible with librespot (Spotify keeps lossless to its own players and
asked librespot not to pursue it). Until Spotify shipped a Mac build of Soloist (2026-10-23,
`docs/research/2026-11-reverify.md`) that meant Soloist's Linux build in a small Linux VM (D53 spike, D55); the Mac
build replaced it in #85 (Q188, Q189).

## Features, one by one

| Feature (spec story) | Linux | macOS | Gap and ticket |
|----------------------|-------|-------|----------------|
| Setup wizard per Engine (1, 2) | ✅ Soloist; 🔶 app, librespot | 🔶 (✅ by 2026-10-20: app (pty + live), librespot (pty)); ✅ native Soloist (Q188), live 2026-11-28: key, download, pairing (the same steps as Linux) | — |
| Stay logged in (3); secrets in the OS store (63) | ✅ Secret Service | 🔶 Keychain (✅ by 2026-10-20: singularity-archive#64, live round trip; live 2026-12-10: logging in passed, staying logged in across a restart not checked separately) | — |
| Engine updates itself (4) | ✅ Soloist | ✅ native Soloist (Q188), live 2026-12-08: a new `osx_arm64` build staged and taken over at a quiet moment (the same updater); ➖ the app updates itself; librespot ships with Singularity | — |
| Health check (5) | ✅ names missing programs (singularity-archive#77): only those the Daemon runs (#98) | 🔶 (✅ by 2026-10-20: the audio-output row names the system output (cpal), missing programs named); since #98 it names only `open`, with the app (`tar` went with the Soloist VM, Q189) | — |
| Lossless notice and fix (6, 26, 27) | ✅ | ✅ native Soloist (Q188), live 2026-11-28: Lossless set on the phone, Soloist played the lossless files (its log, as on Linux); 🔶 the app (✅ by 2026-10-20: quality level from Connect, not the exact bitrate); librespot says "320 kbps, its best" | Stream Pane's exact bitrate: Soloist only (⚠️ the app doesn't report it) |
| Home, search, library, pages, lyrics, devices, queue, playlists, podcasts, stats, Settings (7–25, 31–35, 68–80, 83) | ✅ | ✅ devices, live 2026-12-10: playback moved to the Mac and back from it (Q283); 🔶 the rest: shared code, much of it new or rebuilt since (✅ by 2026-10-20: pty scenarios passed on macOS) | — |
| Audiobooks (84, singularity-archive#62): book pages, chapters, resume, library, search | ✅ Soloist (live: a chapter played, its resume point recorded); 🔶 app (Spotify's own player: expected to play, not tried); ⚠️ librespot: Spotify refuses it chapter keys, so playing one says "Audiobooks need Soloist or the Spotify app" (D57); pages, library and search work | 🔶 native Soloist (Q188): built, not yet run live (the VM's Soloist played one, 2026-10-20); 🔶 app as on Linux; ⚠️ librespot (an Intel Mac's default) as on Linux | inherent (D57): DRM, not ours to get around |
| Download speed and stalls (singularity-archive#45) | ✅ Soloist | 🔶 native Soloist (Q188): built, not yet run live (its log, as on Linux); ⚠️ neither the app nor librespot reports it | inherent; noted in the Stream Pane |
| Media keys, OS now-playing (28) | ✅ MPRIS | ✅ native Soloist: the Daemon's own Now Playing entry + remote commands (play/pause/next/previous/seek), live 2026-11-28 and again 2026-12-10: the entry and the media keys (Soloist has no entry of its own, Q192); 🔶 librespot: the same entry, awaits the owner's media keys; the app: its own entry | singularity-archive#68 (cover art in Now Playing still to do) |
| Track notifications (29) | ✅ D-Bus, with the cover | 🔶 `osascript` notifications, no cover (a process without an app bundle can't post its own) | singularity-archive#68 |
| Music survives closing the terminal (30) | ✅ | 🔶 (✅ by 2026-10-20: own process group) | — |
| Daemon starts at login (optional: a Client starts it anyway) | ✅ systemd user unit | 🔶 LaunchAgent (✅ by 2026-10-20: `packaging/launchd/install.sh` under a scratch label: start, exit-75 restart, uninstall) | — |
| **Audio Widgets react to the music (40): spectrum, loudness, VU, rain, scope, the hole's pulse** | ✅ Soloist (PipeWire); 🔶 app (its PipeWire stream); 🔶 librespot (in-process) | ✅ **native Soloist, live 2026-12-10**: the Widgets moved, also after closing the lid and waking the Mac, and `pmset -g assertions` showed no `singularity-tap` while paused (#187); 🔶 the audio-permission popup and the app's tap not tried live; 🔶 **librespot: in-process, no permission needed**. **Soloist (Q191) and the app: Core Audio process tap, needs the terminal allowed under "System Audio Recording Only"** (silence otherwise: a popup says so once, after 15 s in a row of the Engine playing with nothing ever heard, and opens System Settings at that list, Q197; the tap is made again every 10 s while silent, so the permission takes without a restart). The tap is open only while the Engine plays out (Core Audio's own "running output"), and closed 5 s after it stops, so the Mac can sleep (#187); it's made again when the Engine restarts or opens another audio process, when its IO stops for 2 s or its format changes (sleep and wake, another output), or when it hears only silence for 10 s while the Engine plays (Q243; then 30 s and 60 s for silence in a row once it has heard sound, a very quiet Engine; never while the volume is 0). When it's made, closed and made again is decided in `tap/life.rs`, tested on both OSes. Checked headless on the Mac: the `singularity-tap-<pid>` sleep assertion comes with the tap and goes when it's closed | singularity-archive#67 (live checks pending) |
| The oscilloscope's samples (D96): the Daemon's `Scope` frames, five looks | 🔶 shared code behind the AudioTap (`tap/scope.rs`): every source goes through it; seen with the fake groove, not yet with real music | 🔶 the same code, no OS part (the process tap's 44.1 kHz stereo goes in); not run on the Mac yet | the owner's look at it on both |
| The contour map (D100) and the patch bay (D101), also in the devices popup | 🔶 seen with the fake groove and fake devices, not yet with real music and devices | 🔶 shared code, no OS part; not run on the Mac yet | the owner's look at both |
| Departures (D103), the record (D104), presets (D105), the crate (D106), nearby (D107), the Widget picker's previews (D108), the star chart (D109), sand (D110, a trial) | 🔶 seen with the fake Engine and Catalogue, not yet with real music | 🔶 shared code, no OS part; not run on the Mac yet | the owner's look at them |
| Visuals on the GPU, paused when hidden (36–42) | ✅ Vulkan | 🔶 Metal (✅ by 2026-10-20: "Apple M2") | `tap_cpu` budget on the M2: singularity-archive#71 |
| Pixel tier: kitty graphics, shared memory (43) | ✅ kitty, Ghostty | ✅ Ghostty, live 2026-12-10: big text drawn; 🔶 kitty: same code (POSIX `shm_open`), not tried on macOS | kitty on a Mac |
| `top` Widget (Terminal design) | ✅ `/proc` | 🔶 libproc, behind the Host since #96 (✅ by 2026-10-20: it listed processes, the Spotify app and its helpers too) | — |
| Opening the Spotify login page in the browser | ✅ `xdg-open` | 🔶 `open`, behind the Host since #96 (✅ by 2026-10-20) | — |
| Stale-Daemon check (singularity-archive#25) | ✅ `/proc/<pid>/exe` | 🔶 `proc_name`, behind the Host since #96 (✅ by 2026-10-20: singularity-archive#63) | — |
| Engine stops with the Daemon | ✅ Soloist (`PR_SET_PDEATHSIG`) | ✅ Soloist stops when the Daemon quits (`kill_on_drop`); after a SIGKILL it runs on until the next Daemon start stops it (no `PR_SET_PDEATHSIG` on macOS); checked headless on the Mac (2026-12-10, a stand-in `soloist` in scratch dirs): handed to launchd by a `kill -9`, stopped by the next Daemon, which starts its own, and stopped with a Daemon that quits; live 2026-12-10 with native Soloist: the owner's orphan-stop check passed; ➖ the app keeps running (the user's app too); librespot is inside the Daemon | — |
| "Restart the player" | ✅ Soloist; 🔶 app, librespot | 🔶 app (✅ by 2026-10-20); 🔶 librespot, Soloist | — |
| Local data, backups, config, paths (58–62, D50) | ✅ | 🔶 same XDG-style paths, decided in one place since D89 (App folders, #97) (✅ by 2026-10-20) | — |
| Mini-player, mouse, palette, layouts, themes (44–57, 67) | ✅ | ✅ live 2026-12-10: trackpad scrolling, and Arrange mode's `+ +` on a left Pane grows it while the right column stays (Q282); 🔶 the rest rebuilt since (free tiling, Arrange mode, the wheel) (✅ by 2026-10-20) | — |
| Demo mode (D90): the filter where events enter the Client, the redactor, the demo Listening log | ✅ pty `demo` and `PTY_DEMO=1 wheel-all`: no fake secret drawn | 🔶 shared code (the computer's name from the Host); not run on the Mac yet | — |
| Jam: start on this device, invite link + QR, guests, end (D64) | ✅ Soloist (live: start and end, 2026-10-30; a guest joining not yet tried); 🔶 librespot, app (same Connect code, not tried) | 🔶 same code (Connect, no OS part); not tried | a guest's join and the dealer updates: a second phone |

## The seams (where OS-specific code lives)

Every OS-specific line of code belongs to one row below (audited 2026-11-25). Each seam picks its OS adapter in one
place, and callers outside these files carry no `cfg`, with **one exception, the AudioTap**: its macOS-only source
`TapSource::Process` is `cfg`-gated in `tap.rs` and in two callers, `lib.rs` (`tap_again`) and `assembly.rs`
(`Tap::Process`).

| Seam | Linux | macOS | macOS status |
|------|-------|-------|--------------|
| Engine (ADR-0001, D51, D52; chosen by the Engine assembly, `assembly.rs`, D77) | Soloist over its WebSocket; or the app / librespot | the same (Soloist on Apple Silicon, Q188) | see the Engines table |
| Where Soloist runs: the Soloist runner (`soloist/runner.rs`, D89) | a local process (`Local`, `soloist/runner.rs`) | the same `Local` (the Soloist VM's runner is removed, Q189) | ✅ native Soloist live on the Mac (2026-11-28, and the owner's checks 2026-12-10); tested by `tools/check.sh` there |
| Engine `auto` and Soloist CPUs (`EngineKind::resolved_on`, `host::soloist_build`, `update::cdn_for`; D73, Q190) | `auto` = Soloist on x86_64 and aarch64 (the build for this CPU), librespot on any other CPU | `auto` = Soloist on Apple Silicon (`osx_arm64`), librespot on an Intel Mac | 🔶 tested on Linux for both OSes (the OS and CPU are values) and by `tools/check.sh` on the Mac; not yet run live |
| Dying with the Daemon | Soloist is started with `PR_SET_PDEATHSIG` (`soloist/runner.rs`): the kernel stops it when the Daemon dies, even by SIGKILL | no such call: Soloist is stopped when the Daemon quits (`kill_on_drop`); one left by a SIGKILLed Daemon (its parent is then launchd) is stopped at the next start (`check_free`, the Host's `parent_of`; macOS only, Linux's never outlives it) | ✅ the SIGKILL case live 2026-12-10 with native Soloist (the owner's orphan-stop check) |
| AudioTap (D16; `tap.rs`; the one seam whose `cfg` reaches its callers, see above) | `parec` on the Engine's PipeWire stream (Soloist's, or the app's), which ends with the stream instead of moving to the microphone, and is started again when it goes dead or deaf (#198; `tools/tap-relink.sh`); librespot in-process | librespot in-process; Core Audio process tap on Soloist's process or Spotify.app's (`process_tap.rs`; when it's open, `tap/life.rs`, shared; `Tap::Process`, 48 → 44.1 kHz; dev tool `examples/tap_probe.rs`) | ✅ the tap on Soloist's process, live 2026-12-10: through lid sleep and wake, closed while paused; 🔶 Spotify.app's tap and the permission popup not tried live (singularity-archive#67) |
| Secrets (D24; `secrets.rs`) | `secret-tool` | `/usr/bin/security` | 🔶 (✅ by 2026-10-20: singularity-archive#64; logging in passed live 2026-12-10) |
| OS media integration (`os_media.rs`, D89: one module picks the adapter, owns the main-thread handover and the shared policy; `SINGULARITY_NOWPLAYING=off` turns it off on both, `SINGULARITY_DBUS=off` still works, an address in it counts only on Linux, Q99) | MPRIS on D-Bus (`os_media/mpris.rs`; its tests, `tests/mpris.rs` and the `mpris_*` ones in `src/lib.rs`, run on Linux only). No session bus (no address, or no socket at it): said once in the log and looked for again every 60 s, without a health row (#147); a bus that refuses goes to the supervisor's backoff | Now Playing + remote commands (`os_media/now_playing.rs`, MediaPlayer framework, the macOS-only `objc2-*` dependencies in `daemon/Cargo.toml`; the main thread runs the run loop, tokio another thread) | ✅ the module (#95) on the Mac, live 2026-12-10 with native Soloist: the Now Playing entry and the media keys; 🔶 librespot's entry, cover art (singularity-archive#68) |
| Notifications (part of OS media integration) | D-Bus, with the cover | `osascript`, without the cover | 🔶 singularity-archive#68 |
| Autostart, the restart hint (`RESTART`, `lib.rs`), and whether the Daemon runs under it (`run_by_service`, told to Clients in the welcome, #145) | systemd user unit; `systemctl --user restart singularityd`; the Daemon's cgroup is `singularityd.service` | LaunchAgent; `launchctl kickstart -k …`; `XPC_SERVICE_NAME` is the LaunchAgent's label (the Client starts the Daemon without the terminal's) | 🔶 (✅ by 2026-10-20: singularity-archive#69); `run_by_service` not yet run on a Mac |
| Process lookup and stop, CPU and memory use, the uid, the keyring's name: the Host (`config/src/host.rs`, adapters `host/linux.rs` and `host/macos.rs`, D89) | `/proc` (memory in the kernel's page size: 4 K, or 16 K/64 K on ARM kernels); `has_quit` tells a process that quit but isn't reaped yet (a zombie, state `Z`/`X` in `stat`; the Spotify app check skips those, #143) | libproc (`proc_listallpids`, `proc_name`; memory in bytes); `has_quit` is always false: the Spotify app is started through `open` and reaped by launchd | 🔶 #96: the macOS adapter is CI-built, not yet run |
| The computer's name (the Host; how the Spotify app's device is told apart on Connect) | `/etc/hostname`, else `hostname` from `/usr/bin`, `/bin` or `/usr/local/bin` | `scutil --get ComputerName` (`/usr/sbin`) | 🔶 #96, not yet run |
| Opening a URL (the Host) | `xdg-open` from `/usr/bin`, `/bin` or `/usr/local/bin` | `open` from the same | 🔶 #96, not yet run (✅ by 2026-10-20, before the move) |
| The Spotify app: detecting the installed app and starting it (`spotify_app`: `app_engine/linux.rs`, `app_engine/macos.rs`; whether it runs: the Host) | a `spotify` binary in `/usr/bin`, `/bin`, `/usr/local/bin` or `/snap/bin`, started as `spotify --minimized` | `Spotify.app` in `/Applications` or `~/Applications`, its version from its `Info.plist` (`defaults`), started with `open -gj -a Spotify` | 🔶 #96, not yet run (✅ by 2026-10-20, before the move). The health view's **Tools** row names the program that starts the app (`spotify`, `open`) only with `kind = "spotify-app"` |
| Programs the Daemon runs (`programs.rs`; singularity-archive#77, audit S3). Processes are found and stopped through the Host, not `pgrep`/`pkill`; Soloist's builds are unpacked in-process, not by `tar` (#98, Q102) | fixed locations (`/usr/bin`, `/bin`, `/usr/local/bin`; Spotify also `/snap/bin`), never `PATH`; the health check asks for `secret-tool` (while the keyring is on), `pactl`, `parec` | `/usr/bin`, `/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, in that order; the health check asks for nothing (`tar` went with the Soloist VM), only `open` with the app | 🔶 #98, not yet run on the Mac |
| Audio output name (health, `health.rs`) | `pactl` (the Engine's stream → its sink) | cpal's default output device | 🔶 (✅ by 2026-10-20) |
| Open files (`fds.rs`, #203): the Daemon's soft `RLIMIT_NOFILE` raised at start to the hard limit, at most 8192 (logged at debug); fds counted from `/dev/fd` for the health view's **Open files** row; a failure from running out logged at warn as "too many open files" | default soft limit 1024; `/dev/fd` is `/proc/self/fd` | default soft limit 256, hard often unlimited (8192 stays below `OPEN_MAX`); at the limit even `getaddrinfo` fails, with "nodename nor servname provided", so the warning also looks at the count | ✅ live 2026-12-10: the Mac's Daemon stayed flat at about 30 open files over ~1.5 h (#203) |
| The Client starting the Daemon | `singularityd` next to the Client (never `PATH`). When a Daemon that the systemd unit ran goes away (replaced, crashed), every Client waits for it to exit and then 5 s for the unit to start the next one before starting one itself (`SERVICE_GRACE`, #145); one the unit didn't run is started again at once | the same, for the LaunchAgent | 🔶 (✅ by 2026-10-20); the wait for launchd not yet run on a Mac |
| The last Home and library (#81, `daemon/src/last_seen.rs`): `home-and-library.json` in the App folders cache dir, owner-only, naming its account, removed on logout or when the listening data is deleted | `$XDG_CACHE_HOME/singularity/`, else `~/.cache/singularity/` | the same | 🔶 Linux: tests and a pty run with the fake Catalogue, not yet timed on the real account; not yet run on a Mac |
| Whether the terminal's window can be seen (`client/src/sight.rs`, #235, D97) | KWin over D-Bus (KDE only; any other desktop: always in sight): minimised or on another desktop. The window is found by its title and the terminal's process; one covered by another window counts as in sight | the window server's list (`CGWindowListCopyWindowInfo`, no permission needed): minimised, hidden, on another Space, or fully behind one opaque window of another app. With several windows of the terminal, one in sight is enough | 🔶 type-checked on Linux, its rules tested there; not yet run on a Mac |
| The delete key's name in hints (`keymap::DELETE_KEY`, owner Q132, Q160) | "Del" | "⌫" (the Mac's delete key sends Backspace) | 🔶 not yet seen on a Mac |
| Socket dir (App folders, `config/src/app_folders.rs`, D89) | `$XDG_RUNTIME_DIR/singularity/` | `$TMPDIR/singularity-<uid>/singularity/` (per-user `$TMPDIR`; the uid part reads "user", #3) | ✅ live 2026-12-10: the Daemon made its socket and the Client reached it (every live check ran through it; the uid part reads "user", #3); 🔶 #97's "existing files found in the same folders" not checked separately |

## Not yet run on macOS

The macOS session's checklist (#85). A Mac ran Singularity again from 2026-11-28 (the macOS session) and for the
owner's v1.0 live checks (2026-12-10); the rows above say what was seen. CI's `macos` job builds it and runs its tests
on the owner's pushes once the Mac's runner is registered (Q281: after v1.0). Each item is something to try there:
tick it, or open an issue for what fails.

**The Mac download:** the published v0.1.0 (2026-11-02) predates `b2c8d15`, so its Daemon can't make its socket on a
Mac. Use v1.0.0 or later.

**Start**

- [ ] `tools/check.sh` green on the Mac (and `tools/check-linux.sh`: both green at `09a1e6a`, 2026-12-10), then the
  pty scenarios (`tools/pty/`); `stty size` at full and half screen (the D87 sizes, about 180×54 and 90×50).
- [x] The Daemon starts and makes its socket under `$TMPDIR` (live 2026-12-10); the folder's part reads "user" (#3).
- [ ] The existing config, listening log and backups are found in the same folders as before (App folders, #97).
  With `HOME` unset, the Client and the Daemon stop and say so; with all four `XDG_*_HOME` set they run (Q93, Q104).

**Engines** (the Engine assembly, D77, and the Soloist session, D76)

- [ ] Soloist, the default on Apple Silicon (Q188, Q190): the wizard's key step, the `osx_arm64` download, pairing
  from the phone, FLAC playing, the audio Widgets moving through the process tap and its permission (Q191), the
  stream Pane's speed; a Build update at a quiet moment, and a play pressed right after the SoloistEngine starts with a
  build staged keeps playing (#205); the volume kept across a restart.
- [ ] Quit the Daemon while Soloist plays: Soloist is gone. Then `kill -9` the Daemon: Soloist runs on, and the next
  Daemon start stops it and starts its own.
- [x] Soloist after the Mac sleeps: it played, and the audio Widgets moved, after closing the lid and waking (live
  2026-12-10; #1 was the VM's and went with it).
- [ ] librespot (`kind = "librespot"`, an Intel Mac's default): play, pause, next, seek, volume, "Restart the player";
  after the Mac sleeps and after a network change.
- [ ] The device name in the phone's picker is the one Singularity shows; a bad `engine.kind` resets only that key and
  says so (D77).
- [ ] `kind = "spotify-app"`: Spotify.app is found (the new `spotify_app` module), its version shows, it starts
  hidden, its Connect device is found by the computer's name (`scutil`, the Host); the health view's Tools row.
- [ ] The process tap on the app and on Soloist, and its "System Audio Recording Only" permission on the new macOS
  (singularity-archive#67).

**OS media integration** (#95)

- [ ] The Now Playing entry in Control Centre with Soloist and with librespot: title, artist, position; the media keys
  (play/pause, next, previous) and dragging the position (singularity-archive#68).
- [ ] `SINGULARITY_NOWPLAYING=off` turns it off (Q92); `SINGULARITY_DBUS=off` too, and a `SINGULARITY_DBUS` address
  doesn't turn it on (Q99).
- [ ] Track notifications through `osascript`, switched on and off from Settings while the Daemon runs.

**The Host** (#96) **and the health check** (#98)

- [ ] The `top` Widget lists processes with CPU and memory (libproc), the Spotify app and its helpers too; the stream
  Widget's CPU and memory figures for the Engine look right (libproc's numbers, now read through the Host).
- [ ] The stale-Daemon check: reinstall while a Daemon runs; the next Client stops the old Daemon (and only it) and
  starts the new one (singularity-archive#25).
- [ ] "Log in to Spotify" opens the browser (`open`).
- [ ] The health check says "Keychain", names no program (`open` only with the app), and its audio
  output row names the Mac's output; a secret round trip in the Keychain (singularity-archive#64).
- [ ] The LaunchAgent (`packaging/launchd/install.sh`) and the restart hint it prints (`launchctl kickstart`).

**Shared code built since 2026-10-21** (no macOS code of its own, never run on a Mac)

- [ ] Jam (D64): start one, the invite link and QR, end it; a guest joining from a second phone.
- [ ] While browsing Home or a playlist, change the track, pause and skip from the phone: Singularity follows each
  change at once, the song you left doesn't come back, and the page you're on doesn't jump (D63, D79, D80, D82).
- [ ] Home without empty slots, a one-Card Shelf as a Spotlight, search on Home, the library on its own, Search keeps
  its query (D68–D72, D74).
- [ ] Lyrics and the Karaoke Widget and Design (D67, D75), big text in the terminal's own font (Ghostty's config where
  macOS keeps it, `termfont.rs`; without fontconfig the font is found by fontdb's scan of the font folders, #194), and
  the same with Homebrew fontconfig installed (then `fc-match` finds it).
- [ ] Free tiling and Arrange mode (D66, D84, D87): mouse, touchpad and keyboard at the Mac's sizes; the Tray, the
  Widget picker, New design…, Delete design (#80) and its undo, the picker's hint saying "⌫ delete" (Q132, Q160); every Widget
  at the Mac's Pane sizes (#6).
- [ ] The wheel and the touchpad in Ghostty: one notch moves one step (2026-10-23), a touchpad a row a report (D86,
  #32), every list and every popup scrolls under the pointer (popups own the wheel since 2026-11-01; pty `wheel-all`
  shows them all); the wheel moves a list's highlight and the list follows it (D93, Q279: in Panes and popups), the
  pointer highlights a row, a click picks it (D86).
- [ ] The resize pointer appears on a Pane border and goes back to the normal pointer off it, in Ghostty too
  (2026-11-05).
- [ ] Open a song's or a Card's menu and wait while Home or the list refreshes, then pick Play or Add to playlist: it
  acts on the row you opened it on (D81, D85). Open popups one after another (palette, devices, help): the top one
  takes the keys and Esc closes only it (D83). Open a podcast episode and leave its page before it loads: you stay on the page you went to (D88).
- [ ] Smooth Visuals (D62: 30 fps when unfocused) on Metal; the pixel tier in a real Ghostty and kitty; the playing
  Client's CPU on the M2 (#2); the soak and resource numbers (#5).

When it's done: update every row above and the README's "macOS quirks" (#85 step 4).

## Shared, and the same on both

Paths (D50): `~/.config/singularity`, `~/.local/share/singularity`, `~/.local/state/singularity`,
`~/.cache/singularity`, with the `XDG_*` variables respected, named in one place (App folders,
`config/src/app_folders.rs`, D89). The Daemon's log (`daemon.log` in the state dir, opened by a Client or by launchd's
`StandardErrorPath`) is moved along by the Daemon itself at its start and past 5 MB, keeping three (Q170,
`daemon/src/daemon_log.rs`); under systemd it's the journal. With `HOME` unset (and those `XDG_*` unset) the Client and Daemon stop and say so. Terminals: kitty, Ghostty and WezTerm for the pixel tier
on both; the cell tier everywhere else. Visuals: wgpu on Vulkan (Linux) or Metal (macOS), CPU fallback on both.
