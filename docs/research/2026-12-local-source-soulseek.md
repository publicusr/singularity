# A local Source with Soulseek grabbing (researched 2026-12-10)

Question: what would it take to add a **local** Source that feels as complete as Spotify? That means a library of
the user's own files; grabbing missing songs through Soulseek so that "find a song and play it" takes little effort;
and Singularity's own Home rows, Connect-like devices and Jam. This is research for the roadmap, with no code.
Everything here is a recommendation; the product decisions go to the owner in a grilling round.

**Method.** I read the Singularity code (the `proto` crate, the Daemon's Engine, Catalogue, AudioTap, store and
routing) and the docs. I read a sibling project's (Reverie) docs for its pattern only. Everything else comes from
primary sources: crates.io and docs.rs, project repositories and their docs, official API docs, RFCs and the
Soulseek rules. All were read on 2026-12-10, and a version's date is its release date. Re-check anything here before
building on it after about March 2027 (CLAUDE.md's three-month rule). Points marked **[unverified]** come from search
snippets because the source page refused the fetch.

## Summary

- **The core is less Spotify-bound than it looks, but it has a single Catalogue and one Engine.**
  - The protocol is already generic: URIs are plain `String`s and Home, Library, TrackPage, Search and Lyrics are
    neutral shapes.
  - The Spotify coupling sits in four places:
    - the Catalogue task, which is a librespot session with no trait in front of it;
    - the queue and play-from-a-list, which go through Spotify Connect (`ConnectRemote`);
    - about 60 places that parse `spotify:` URIs;
    - Engine assembly, which picks exactly one Engine.
  - A local Source needs a **Source seam** that routes each command by URI scheme to the Catalogue that owns it. It
    also needs the Daemon's own queue for Engines that aren't Connect devices.
- **Local playback: build our own small Engine, not rodio.**
  - The stack: lofty for tags, symphonia 0.6 for decoding (plus libopus for Opus) and cpal for output, with gapless,
    ReplayGain and resampling done in one decode thread.
  - That thread writes into one ring buffer and hands the same samples to the AudioTap's existing in-process `Feed`,
    so the audio Widgets work unchanged.
  - The index is SQLite with FTS5 (rusqlite is already a dependency). The notify crate gives hints that a folder
    changed, and an mtime/size rescan does the real work.
- **Soulseek: drive slskd over its REST API.**
  - slskd is a maintained, full-featured headless client with Linux and macOS builds.
  - Its search results carry everything quality picking needs: format, bitrate, bit depth, length, free slot, queue
    length and upload speed.
  - Sharing, upload slots, the leecher group and blacklists are slskd configuration, not code we would write.
  - Nicotine+ has no API, only in-process Python plugins against undocumented internals. The Rust protocol crates are
    young and don't serve shares by default.
- **Good standing on Soulseek decides the design.**
  - The official rules allow non-Windows clients only if they "implement the full range of features". They ban
    "automated clients (robot/bot)".
  - Uploaders' clients throttle or message people who share nothing; slskd's `leechers` group is the common mechanism.
  - So Singularity should:
    - grab **only what the user asked for**, with no auto-grabbing of recommendations;
    - make sharing the library folder part of setup;
    - keep upload slots open;
    - space searches out;
    - spread downloads across users;
    - show a health hint when shares are low.
- **Home without Spotify is possible in three layers:**
  - local history alone: Recently played, On repeat, Rediscover, Recently added, Forgotten favourites, time-of-day
    and genre mixes;
  - ListenBrainz (optional): Weekly Jams, Weekly Exploration and recommendations, filtered to what's in the library;
  - Last.fm (optional): similar artists and tracks.
  - Most of it needs MusicBrainz IDs in the tags, so tagging (AcoustID and MusicBrainz) is a backbone ticket.
- **Devices and Jam: mDNS discovery, a pairing step, and a two-phase handoff carrying the queue and position.**
  - The target finds each track by content hash, MBID or tags, or streams it from the source Daemon.
  - Jam starts as a host-only session (like Spotify's): a small web page behind a link or QR adds to the host's
    queue.
  - Synced multi-room playback (Snapcast-style) is a separate, later piece.
- **Legal note (neutral):** whether sharing or downloading copyrighted music is legal depends on the country. The
  Soulseek rules themselves say to share and download only what you may. Singularity should ship no sources or
  defaults that point at specific content, and should leave those choices to the user (see §3.4).

### Recommended architecture

```
 Client ──proto──▶ Daemon
                    ├─ Source router (by URI scheme: spotify:… → Spotify Catalogue, local:… → Local Catalogue)
                    │     ├─ Spotify Catalogue (today's task, unchanged)
                    │     └─ Local Catalogue: Library index (SQLite + FTS5), scanner + watcher, covers,
                    │        lyrics (embedded / .lrc / LRCLIB), Home rows from the play log (+ ListenBrainz/Last.fm)
                    ├─ Daemon queue (for Engines that aren't Connect devices; Spotify Engines keep Connect's)
                    ├─ Engines: Soloist / librespot / app (Spotify)  +  LocalEngine (symphonia → cpal, Feed tap)
                    ├─ Grabber: slskd client (REST), quality picker, download queue → Inbox → tagger → library
                    └─ Peers: mDNS announce/browse, pairing, handoff, Jam host (HTTP page for guests)
 slskd (separate process, headless, localhost API key) ◀── Grabber
```

Playing a Spotify track uses the Spotify Engine, and playing a local track uses the LocalEngine. The Daemon pauses
one Engine before the other starts. Whatever is playing is still the one *Now playing*.

### Proposed tickets (ordered)

| # | Ticket | Scope | Depends on |
|---|--------|-------|------------|
| L0 | **Grilling round + glossary** | Owner decisions: the name for the new concept (it collides with today's *Catalogue source*, see §6.3); a `local:` URI scheme; whether Spotify and local mix in one queue (recommendation: no, for v1); the slskd-only backend; grabbing only on request; whether to share by default; the ListenBrainz and Last.fm opt-ins. Then a DESIGN-TREE row, glossary terms and an ADR (a second Engine family plus a Source seam is hard to reverse). | — |
| L1 | **Source seam (refactor, no visible change)** | A `SourceKind` decided from a URI's scheme in one place, with the ~60 `spotify:` parsers moved behind it (`library.rs`, `catalogue.rs`, `app.rs`, `demo.rs`, `playlists.rs`, `mpris.rs`, …). The Daemon routes `catalogue_cmd` to a Catalogue chosen per URI. Home, Library and Search merge the answers of several Catalogues. The fake Catalogue becomes the second implementation in tests. | L0 |
| L2 | **Daemon queue for non-Connect Engines** | Today queue edits and play-at-index go through `ConnectRemote`. A queue owned by the Daemon (context, index, user queue, shuffle, repeat) is used when the Engine isn't a Connect device. It fills `PlaybackState.queue` the same way, so the Client doesn't change. | L1 |
| L3 | **Library index + scanner** | Configured music folders; lofty tag reading (artist, album artist, album, disc/track, year, genre, duration, MBIDs, ReplayGain); covers in the order embedded front, then `cover.*`, `folder.*`, `front.*`; an SQLite schema with FTS5; a quick scan by mtime/size plus a full scan; a notify 9 watcher as a hint; missing files kept and matched again when moved. Health view: the scan's status and the inotify limit. | L0 |
| L4 | **Local Catalogue** | Library (artists, albums, playlists as `.m3u8`), album and artist pages, search (FTS5 plus fuzzy ranking), track pages, covers served to the Client as the Spotify covers are, and lyrics (embedded `LYRICS`/`USLT`, then a sidecar `.lrc`, then the existing LRCLIB path). | L1, L3 |
| L5 | **LocalEngine** | symphonia 0.6 decoding (FLAC, MP3, AAC, ALAC, Vorbis; Opus through `symphonia-adapter-libopus` behind a feature); output through cpal on its own thread; gapless (trim fields, the next track decoded ahead into the same stream); ReplayGain (tags first, track or album mode, a limiter); resampling to the stream's rate; the `Feed` tap for the Widgets; MPRIS and Now Playing as today; `StreamInfo` (codec, bit depth, sample rate). Health: the output device. | L2 |
| L6 | **Tagging and identification** | AcoustID (`rusty-chromaprint`, the app key, and the per-user key required from 2027-01-01) plus MusicBrainz lookups (1 req/s, a proper User-Agent) and Cover Art Archive covers. A beets-style distance check: write the tags only when the match is sure, and ask when it isn't. Used by the Grabber's inbox and offered as "Fix tags" in the library. | L3 |
| L7 | **Grabber v1 (slskd)** | Setup: find or launch slskd (the user's own install, or a pinned download like Soloist's), headless, API key in the keyring, bound to localhost. "Get it" on a search miss or a missing track: a search, then the quality picker (§2.4), then a batch enqueue, then progress in a Downloads view, then the Inbox, then L6, then the library, then optionally play. Retries go to the next candidate; a user who failed is ranked down. | L3, L6 |
| L8 | **Good standing** | Setup requires a shared folder (the library, read-only) and slots of at least 2; a leecher group that mirrors the norm; a global search limiter (no faster than 34 searches per 220 s); per-user caps; a health hint when shares or slots are low or uploads are being refused; the neutral legal note in setup. Settings show what slskd shares. | L7 |
| L9 | **Home rows from local data** | From the existing play log (`store.rs`, now with local URIs): Recently played, On repeat, Rediscover, Recently added, Forgotten favourites, Because you played X (co-listening within a session), and genre or decade mixes. | L4 |
| L10 | **ListenBrainz / Last.fm (opt-in)** | Scrobbling (LB `submit-listens`, Last.fm `track.scrobble`; half the track or 4 minutes). LB "Created for you" playlists, CF recommendations and similar artists, all **intersected with the library**. A "Not in your library" row whose items carry a Get-it button, so grabbing still happens only on request. The Last.fm terms (non-commercial) are shown. | L9, L6 |
| L11 | **Peers: discovery + pairing** | `mdns-sd` announcing `_singularity._tcp` (TXT: `txtvers`, key fingerprint, name, capabilities); a long-term key per Daemon; pairing by a 6-digit code or QR shown on both screens; trusted peers stored; manual `host:port` as a fallback (VPNs block multicast); the device picker lists paired Daemons next to Spotify devices. | L5 |
| L12 | **Handoff** | Prepare → Ready → Commit → Started, carrying the queue, index, position, playing state, shuffle and repeat. The target resolves each track by content hash, then MBID, then tags with duration ±2 s, and otherwise streams it from the source Daemon over the authenticated channel. The source pauses only after Started. | L11, L2 |
| L13 | **Local Jam (host model)** | The host Daemon serves a small page (link + QR, a random token, LAN-only by default) where guests search the host's library and add to the queue (`added_by`). Settings for add-only guests, kicking a guest and ending the Jam. The guest list is shown in the device picker as Spotify's Jam is. A paired Daemon can join as a guest through the same API. | L2, L4 (L11 optional) |
| L14 | *(later)* **Synced multi-room** | Either SyncPlay-style scheduled commands across peers (NTP-style clock offset, speed or skip correction) or writing into an existing Snapcast server's pipe. Not needed for Jam. | L12 |

Smallest useful slice: **L0 → L1 → L2 → L3 → L4 → L5**, which gives a local library that plays with Widgets, lyrics
and search. Grabbing (L6 to L8) is the next slice, then Home (L9, L10), then peers (L11 to L13).

---

## 1. Local library tech in Rust

### 1.1 Tags and covers
- **lofty 0.26.0** (2026-12-05, MIT/Apache-2.0)
  ([crates.io](https://crates.io/api/v1/crates/lofty), [formats](https://github.com/Serial-ATA/lofty-rs/blob/main/lofty/SUPPORTED_FORMATS.md)).
  - It reads and writes AAC, AIFF, APE, DSF/DFF, FLAC, MP3 (ID3v1/v2, APE), MP4, MPC, Opus, Vorbis, Speex, WAV and
    WavPack.
  - `ItemKey` covers ReplayGain track and album gain and peak, every MusicBrainz ID, album artist and disc numbers
    ([ItemKey](https://docs.rs/lofty/latest/lofty/tag/enum.ItemKey.html)). Embedded pictures carry a `PictureType`
    (`CoverFront`).
  - termusic uses it. The alternatives are single-format: `id3` 1.17.6 (MP3) and `metaflac` 0.2.8 (FLAC, last release
    2025-01).
- **Folder covers:**
  - Navidrome's default `CoverArtPriority` is `cover.*, folder.*, front.*, embedded, external`
    ([options](https://www.navidrome.org/docs/usage/configuration/options/), page 2026-11-30).
  - MPD's `albumart` looks for `cover.{png,jpg,jxl,webp}` beside the song, and its `readpicture` returns the embedded
    picture ([protocol](https://mpd.readthedocs.io/en/latest/protocol.html)).
  - beets fetchart matches the names `cover front art album folder` and then falls back to any image in the folder
    ([fetchart](https://beets.readthedocs.io/en/stable/plugins/fetchart.html)).
  - Recommendation: embedded `CoverFront` first, then `cover.*`, `folder.*` and `front.*`, then Cover Art Archive
    when the album has a release MBID (§4.3).

### 1.2 Decoding
- **symphonia 0.6.1** (2026-08-13; 0.6.0 2026-05-15, MPL-2.0, MSRV 1.85). 0.6 is a breaking rewrite: new buffers,
  timestamps, metadata and probe API ([releases](https://github.com/pdeljanov/Symphonia/releases)).
  - Per its README: FLAC, MP3, Vorbis and PCM are "excellent, gapless"; ALAC is gapless; AAC-LC has no gapless; the
    MP4, MKV and CAF containers are not gapless ([README](https://github.com/pdeljanov/Symphonia)).
  - **Opus and WavPack are not in 0.6.1's codec table** ([docs.rs](https://docs.rs/crate/symphonia/0.6.1)).
  - For Opus, use `symphonia-adapter-libopus` 0.3.0 (2026-05-16, which links the C libopus;
    [crates.io](https://crates.io/api/v1/crates/symphonia-adapter-libopus)). rodio 0.22 and termusic use it.
- **Gapless and seeking:** a `Packet` carries `trim_start`/`trim_end`, the encoder delay and padding to drop
  ([Packet](https://docs.rs/symphonia-core/0.6.1/symphonia_core/packet/struct.Packet.html)). `SeekMode::Accurate`
  is sample-accurate. `FormatOptions::seek_index_fill_period_ms` can be lowered for interactive seeking
  ([FormatOptions](https://docs.rs/symphonia-core/latest/symphonia_core/formats/struct.FormatOptions.html)). For
  Opus, drop `pre-skip` at 48 kHz ([RFC 7845](https://www.rfc-editor.org/rfc/rfc7845.html)).
- **Not settled:** exactly how gapless behaves for MP3 and Opus in 0.6 (its migration guide returned 404). Gapless
  AAC/ALAC in MP4 would need our own `iTunSMPB` parsing. This is an inference from the README table, so a spike in
  L5 should measure it.

### 1.3 Output
- **cpal 0.18.2** (2026-08-16, Apache-2.0) ([crates.io](https://crates.io/api/v1/crates/cpal), [README](https://github.com/RustAudio/cpal)).
  - Linux uses ALSA by default, with optional `pipewire`, `pulseaudio` and `jack` features; macOS uses CoreAudio.
  - The README warns that ALSA's `default` device may be held exclusively while PipeWire runs (`DeviceBusy`). Prefer
    the native PipeWire feature and set a fixed buffer size, because ALSA's default can be very deep. A stream whose
    rate doesn't match PipeWire's clock rate gets resampled by PipeWire.
  - The Daemon already depends on **cpal 0.16** through librespot-playback 0.8.6 (`crates/daemon/Cargo.toml`). Two
    cpal versions in one binary would need checking, or the LocalEngine stays on 0.16 until librespot moves.
- **rodio 0.23.0** (2026-10-11).
  - 0.22 renamed `Sink` to `Player` and `OutputStream` to `MixerDeviceSink`
    ([CHANGELOG](https://github.com/RustAudio/rodio/blob/master/CHANGELOG.md)).
  - Gapless through its Symphonia decoder is on by default, according to the maintainer
    ([issue #219](https://github.com/RustAudio/rodio/issues/219), closed 2025-08-24).
  - It hides track boundaries and the PCM, though, and we need both for the Feed, ReplayGain and the stream Pane.
- **How others do it:**
  - librespot decodes in its own player and pushes PCM into a `Sink { start, stop, write }` trait
    ([audio_backend](https://raw.githubusercontent.com/librespot-org/librespot/dev/playback/src/audio_backend/mod.rs)).
  - psst runs its own engine on cpal with a ring buffer
    ([Cargo.toml](https://raw.githubusercontent.com/jpochyla/psst/master/psst-core/Cargo.toml)).
  - termusic went back from a rodio fork to upstream rodio in 0.10.0 (2025-03-08).
  - **Recommendation:** our own engine on cpal, as librespot and psst do: one decode thread and one ring buffer, with
    the next track decoded ahead.
- **Bit-perfect** playback (reopening the stream at each track's rate, no software volume) breaks gapless across rate
  changes. Leave it as an optional mode for later.

### 1.4 ReplayGain
- ReplayGain 2.0: BS.1770 loudness, a −18 LUFS reference, `REPLAYGAIN_{TRACK,ALBUM}_{GAIN,PEAK}` tags. Track mode
  suits shuffle and album mode suits album play
  ([spec](https://wiki.hydrogenaudio.org/index.php?title=ReplayGain_2.0_specification), edited 2026-01-23).
- Opus uses `R128_TRACK_GAIN`/`R128_ALBUM_GAIN` (Q7.8 dB, relative to R128) on top of the header's output gain, and
  should not carry REPLAYGAIN tags ([RFC 7845](https://www.rfc-editor.org/rfc/rfc7845.html)).
- For files without tags, `ebur128` 0.1.11 (2026-10-26, MIT) passes EBU Tech 3341/3342 and does true peak
  ([repo](https://github.com/sdroege/ebur128)). Run it as a background scan.
- librespot's normaliser has an `auto` mode (album gain when playing an album) and a limiter. Worth copying
  ([CHANGELOG](https://github.com/librespot-org/librespot/blob/dev/CHANGELOG.md)).

### 1.5 File watching
- notify 9.0.0 and notify-debouncer-full 0.8.0 (both 2026-11-21). Backends: inotify on Linux, FSEvents on macOS, and
  a PollWatcher ([docs](https://docs.rs/notify/latest/notify/)).
- Their docs list the limits:
  - large trees hit `fs.inotify.max_user_watches`;
  - the Linux backend is "not fully reliable" on large directories;
  - network mounts give no events, so use the PollWatcher there;
  - FSEvents roots are capped at RLIMIT_NOFILE/12;
  - atomic saves need the parent directory watched.
- **So the watcher is only a hint.** A quick rescan by mtime and size runs at start-up and on a timer.
- Navidrome does the same:
  - `Scanner.WatcherWait` 5 s; a quick scan by mtime vs `--full`
    ([scan](https://www.navidrome.org/docs/usage/admin/cli/scan/)).
  - Missing files are kept and matched again when moved: tags first, then a persistent ID, then the path
    ([missing files](https://www.navidrome.org/docs/usage/library/missing-files/)).

### 1.6 Index and search
- **rusqlite** (0.44.0 on 2026-12-10; the Daemon is on 0.41 with `bundled`). The bundled build compiles SQLite with
  FTS5 ([build.rs](https://raw.githubusercontent.com/rusqlite/rusqlite/master/libsqlite3-sys/build.rs)).
  Navidrome and beets also keep their library in SQLite ([beets](https://beets.readthedocs.io/en/stable/dev/library.html)).
  MPD keeps it in memory and saves a gzip file ([plugins](https://mpd.readthedocs.io/en/latest/plugins.html)).
- The alternatives don't fit:
  - redb 5.0.1 is a key-value store, so we would build every index ourselves.
  - sled's last stable release was 2021.
  - tantivy 0.27 is a full search engine, overkill below about a million tracks.
- Ranking for type-ahead: FTS5 finds the candidates and nucleo 0.5 (MPL-2.0) ranks them fuzzily, as the Client's
  pickers do today.
- The library index belongs in its own database file next to the listening log (`store.rs`), and the play log keeps
  plain URIs, so `local:` rows need no schema change.

### 1.7 What feeds the audio Widgets
- The AudioTap (`crates/daemon/src/tap.rs`) has three sources: PipeWire `parec` on Soloist or the app, the macOS
  process tap, and the in-process **`Feed`**, which librespot fills with interleaved stereo f32 at 44.1 kHz while
  `Feed::wanted()` is true.
- The LocalEngine pushes into the same `Feed` right where it writes the ring buffer. It resamples to 44.1 kHz for the
  tap with the existing `tap::Resampler`, and only while a Client shows audio Widgets.
- That works the same on both OSes, needs no permission on macOS and no PipeWire lookup on Linux. It is the
  **librespot path, already listed as a platform-neutral seam in `docs/PLATFORMS.md`.**

### 1.8 Prior art worth reading
- **termusic** (Rust, a server and TUI split over protobuf, symphonia/mpv/GStreamer backends, gapless, SQLite
  library; [repo](https://github.com/tramhao/termusic)). Its architecture is the closest to ours.
- **musikcube** (C++, its own engine and output plugins, a SQLite library, a WebSocket remote API;
  [repo](https://github.com/clangen/musikcube)).
- **Navidrome** (cover order, scans, missing-file handling, smart playlists; see the links above).

## 2. Soulseek integration

### 2.1 Nicotine+
- 3.3.11 (2026-09-16) ([releases](https://api.github.com/repos/nicotine-plus/nicotine-plus/releases)). It **can run
  headless** with `-n/--headless`, and has `--isolated` for containers (3.3.8)
  ([`__init__.py`](https://github.com/nicotine-plus/nicotine-plus/blob/master/pynicotine/__init__.py)).
- **It has no HTTP or RPC API.** The plugin system is in-process Python (`BasePlugin`, GPL-3.0+)
  ([pluginsystem.py](https://github.com/nicotine-plus/nicotine-plus/blob/master/pynicotine/pluginsystem.py)).
  - Hooks can change or cancel outgoing searches and chat; others are notifications only (upload/download
    started/finished).
  - `self.core` exposes internals such as `core.search.do_search`, which are not a stable API.
- Driving it from Rust would mean writing a bridge plugin (Python, GPL) that opens a socket. It is possible, but
  fragile across versions.
- Its config has `uploadslots` (default 3), a ban list, an IP block list and geo-blocking
  ([config.py](https://github.com/nicotine-plus/nicotine-plus/blob/master/pynicotine/config.py)).

### 2.2 slskd (recommended backend)
- 0.26.2 (2026-10-23), AGPL-3.0. Since 0.25.0 (2026-04-19) the LICENSE has **"Additional Terms"**, which need reading
  before we depend on it ([releases](https://github.com/slskd/slskd/releases), [0.25.0](https://github.com/slskd/slskd/releases/tag/0.25.0)).
- Binaries for Linux x64/arm64 and macOS arm64/x64, plus Docker.
- `headless: true` turns off the web UI, leaving the API on 5030 ([config](https://github.com/slskd/slskd/blob/master/docs/config.md)).
- Auth is an API key in `X-API-Key`, optionally bound to a CIDR. Extra keys are ReadOnly by default.
- **Search:**
  - `POST /api/v0/searches` with `searchText`, `searchTimeout` (15 s), `responseLimit`, `filterResponses`,
    `minimumPeerUploadSpeed` and `maximumPeerQueueLength`. It can answer 429.
  - Then `GET /api/v0/searches/{id}/responses`
    ([SearchesController](https://github.com/slskd/slskd/blob/master/src/slskd/Search/API/Controllers/SearchesController.cs)).
  - Each response has `username`, `hasFreeUploadSlot`, `queueLength`, `uploadSpeed` and `files[]`. Each file has
    `filename`, `size`, `extension`, `bitRate`, `bitDepth`, `sampleRate`, `length` and `isVariableBitRate`; the audio
    fields may be null ([Soulseek.NET File.cs](https://github.com/jpdillingham/Soulseek.NET/blob/master/src/File.cs)).
- **Downloads:**
  - `POST /api/v0/transfers/downloads/batches` (username, files, destination).
  - `GET …/downloads/{user}/{id}` and `…/{id}/position` (place in the remote queue); `DELETE` cancels
    ([TransfersController](https://github.com/slskd/slskd/blob/master/src/slskd/Transfers/API/Controllers/TransfersController.cs)).
- **Events:** webhooks (`DownloadFileComplete`, …) or scripts, each event with an `id` for dropping duplicates. The
  docs warn that script data comes from the network and must be sanitised. Polling is simpler for us; a webhook
  would need the Daemon to listen on a port.
- **Shares and limits:**
  - `shares.directories` (`!` excludes, `[Alias]` renames) and `shares.filters`;
  - `transfers.upload.slots` (needs a restart) and `speed_limit` (applies at runtime);
  - groups: `leechers` with `thresholds.files/directories`, `default`, the built-in `privileged`, user-defined
    groups with priority, strategy, slots and speed, and `blacklisted` by name, regex or CIDR.

### 2.3 Protocol libraries
- **Soulseek.NET** (GPL-3.0) underlies slskd. It notes that every client needs its own login version, and that
  results must filter the server's excluded search phrases ([repo](https://github.com/jpdillingham/Soulseek.NET)).
- **Rust crates:**
  - `soulseek-client` 0.4.0 / `soulseek-proto` 0.4.1 (MIT/Apache, 2026-11-29). Tokio-based, but it doesn't answer
    searches, browsing or uploads by default ([repo](https://github.com/reseek-rs/soulseek-client)).
  - `soulseek-rs-lib` 21.0.0, which its author calls "a learning exercise" ([repo](https://github.com/michel/soulseek-rs)).
- **Python:** aioslsk (GPL-3.0) ([repo](https://github.com/JurgenR/aioslsk)).
- **The protocol document:** Nicotine+'s reverse-engineered SLSKPROTOCOL.md
  ([doc](https://github.com/nicotine-plus/nicotine-plus/blob/master/doc/SLSKPROTOCOL.md)).
  - Clients report their shared file and folder counts to the server.
  - Wishlist searches run every 12 minutes, or 2 for privileged users.
  - "Do not extend the protocol without the approval of Soulseek's administrators."
- **Verdict:** a native client would make Singularity the owner of a full Soulseek client (uploads, browsing,
  distributed search, rules politics). Not worth it while slskd exists.

### 2.4 Prior art for grabbing, and how to pick a result
- **soularr** (Lidarr + slskd, GPL-3.0, last commit 2026-10-22) ([repo](https://github.com/mrusse/soularr)).
  - It works through Lidarr's "missing" list.
  - `allowed_filetypes` in order of preference ("flac 24/192", "flac 16/44.1", "flac", "mp3 320", "mp3").
  - `minimum_filename_match_ratio` 0.8; matching the album's track count; `maximum_peer_queue` and
    `minimum_peer_upload_speed`.
  - `stalled_timeout` 3600 s; ignores failed users for 168 h.
- **sldl / slsk-batchdl** (AGPL-3.0) ([repo](https://github.com/fiso64/slsk-batchdl)).
  - It splits conditions into **required** (format, bitrate, length tolerance, strict title, banned users) and
    **preferred** (they only rank).
  - Albums are scored by the share of the folder that meets the conditions.
  - A user is ranked down after 1 failure and ignored after 2.
  - It limits searches to 34 per 220 s, because "the server bans for 30 minutes" after too many. This is a
    third-party figure; I found no official number.
- **Tubifarry** (a Lidarr plugin, MIT) uses slskd as both indexer and download client
  ([repo](https://github.com/TypNull/Tubifarry)). Lidarr itself has no native slskd support that I could confirm.
- **beets autotagger:** distance runs 0 to 1, and below 0.04 is "strong" (auto-accept). It weights album and track IDs
  5, artist, album and title 3, and track count and length 2, with penalties for missing or unmatched tracks
  ([config](https://beets.readthedocs.io/en/stable/reference/config.html)).
- **Recommended picker for one song** (an album works the same per folder):
  1. **Required:** an audio extension; length within ±3 s of the target (from MusicBrainz or the search row's
     duration); title and artist tokens in the path with a match ratio of at least 0.8; not a blacklisted or
     recently failed user.
  2. **Rank:** the format preference (configurable, FLAC 16/44.1 first by default; 24-bit only if asked, since it is
     4 to 6× larger), then a free upload slot, then a short queue, then upload speed, then a folder that looks like an
     album (track numbers, more than one file).
  3. Enqueue the best candidate. If it has no progress after N minutes, or it fails, take the next candidate **from a
     different user**, and rank the failed user down for a week.
  4. The download lands in an **Inbox**. AcoustID and MusicBrainz identify it with a beets-style distance:
     - a sure match is tagged, filed into the library and optionally played;
     - an unsure one waits in the Inbox for the user.
  5. **Match confidence:** 1 − distance, shown in the Downloads view; a sure match needs the AcoustID score and the
     duration to agree.

## 3. Soulseek norms and staying in good standing

### 3.1 What the network says
- **The rules** ([slsknet.org rules](https://www.slsknet.org/news/node/681), undated):
  - Non-Windows clients are tolerated if they "implement the full range of features".
  - "Spammers, automated clients (robot/bot), … or scripts otherwise failing to implement" that range are not allowed.
  - At most 5 clients per IP.
  - "Soulseek does not endorse nor condone the sharing of copyrighted materials", and users should only share and
    download what they may.
- **The FAQ** has no rule that you must share. It answers why there is no auto-ban (many people have reasons not to
  share), so policing is left to uploaders ([FAQ](https://www.slsknet.org/news/faq-page), undated).
- **In practice, uploaders' clients do the policing:**
  - slskd's `leechers` group: the documented example is 1 slot, 100 KiB/s and a capped queue for anyone sharing
    fewer than a threshold of files or folders.
  - Nicotine+'s bundled "Leech detector" only messages them
    ([plugin](https://github.com/nicotine-plus/nicotine-plus/blob/master/pynicotine/plugins/leech_detector/__init__.py)).
  - Ban lists, IP blocks, "prefer buddies" and geo-blocking.
  - A client that shares nothing gets slower service and refusals, not a network ban.

### 3.2 What this means for the design
- **Only grab on request.** Every grab traces back to a user action: "Get it" on a search miss, a missing track, or
  a "Not in your library" row. No auto-grabbing of recommendations, no crawling, no background "complete the
  discography".
  - This is what the bot rule points to, and it is also what keeps uploaders' queues fair.
  - A user-set **wishlist** is the one standing search, and Soulseek clients have it natively. slskd's own wishlist,
    or ours at the protocol's 12-minute cadence, would fit.
- **slskd is the full client.** It shares, uploads, takes part in distributed search and has its own registered
  client version. Singularity is a front end to it, not a bot on the network.

### 3.3 Mechanisms to build (L8)
- **Sharing:**
  - Setup asks which folders to share and suggests the library folder, read-only.
  - It refuses to start grabbing with zero shares and says why (an owner decision: refuse, or only warn).
  - Downloads land outside the shared tree until they are tagged, so half-finished files aren't shared.
- **Upload slots and limits:** a default of 2 to 3 slots (Nicotine+'s default is 3) and an optional upload speed
  cap. A leecher group mirroring the norm, with our own thresholds shown in Settings.
- **Health hint**, in the health view and the Downloads view:
  - "Sharing N files in M folders": warn below a threshold, e.g. fewer than 100 files or a shared folder that is
    missing;
  - "Upload slots: 0" is an error;
  - "Uploads refused/cancelled recently" and "slskd not reachable".
  - Optionally, the share of the user's recent downloads that came from users who throttled them.
- **Spreading requests:**
  - at most 1 to 2 active downloads per remote user;
  - a cap on files queued with one user;
  - the next candidate comes from a different user;
  - failed users are ranked down;
  - a global search limiter (no faster than 34 per 220 s, a third-party figure);
  - no repeated identical searches within a few minutes (cache the results).
- **Let uploads finish:** quitting the Client never stops slskd. The Daemon owns slskd's lifetime, or the user runs
  it as a service.

### 3.4 Legal note (for the setup screen and the docs)
> Sharing and downloading music that is protected by copyright may be illegal where you live, and the rules differ
> from country to country. Singularity doesn't choose what you share or download: you do. Soulseek's own rules ask
> users to share and download only files they may.

Following a sibling project's research (§7), Singularity should:
- bundle no source lists;
- name no artists or albums in examples;
- show no screenshots of grabbing well-known commercial albums;
- keep the grabber a neutral tool for files the user chose.

## 4. Home recommendations without Spotify

### 4.1 ListenBrainz
- **Auth:** `Authorization: Token <user token>`, about 1 req/s, rate-limit headers, 429 when over
  ([API](https://listenbrainz.readthedocs.io/en/latest/users/api/index.html)).
- **Scrobbling:** `POST /1/submit-listens` (`playing_now`, `single`, `import`) after half the track or 4 minutes.
  Send `recording_mbid` when the tags have it ([core](https://listenbrainz.readthedocs.io/en/latest/users/api/core.html), [JSON](https://listenbrainz.readthedocs.io/en/latest/users/json.html)).
- **Stats:** `/1/stats/user/{u}/artists|recordings|listening-activity|daily-activity|…` with ranges from `week` to
  `all_time` ([statistics](https://listenbrainz.readthedocs.io/en/latest/users/api/statistics.html)).
- **Recommendations:** `/1/cf/recommendation/user/{u}/recording` (experimental; 204 until it has been generated).
  `/1/user/{u}/playlists/createdfor` gives Weekly Jams, Weekly Exploration and Daily Jams as JSPF, made by Troi;
  their names shift between versions ([recommendation](https://listenbrainz.readthedocs.io/en/latest/users/api/recommendation.html), [playlist](https://listenbrainz.readthedocs.io/en/latest/users/api/playlist.html), [Troi patches](https://troi.readthedocs.io/en/latest/patches.html)).
- **LB Radio** (`/1/explore/lb-radio?prompt=…`) takes `artist:(…)` and `tag:(…)` prompts
  ([LB Radio](https://troi.readthedocs.io/en/latest/lb_radio.html)).
- **Labs API:** `similar-artists` and `similar-recordings` ([labs](https://labs.api.listenbrainz.org/)).
- **Everything works on MBIDs.** Listens without them are mapped later on the server by exact name match, and a miss
  stays `no_match` ([mapping](https://listenbrainz.readthedocs.io/en/latest/developers/mapping.html)). So tags with
  MBIDs (L6) are what make this useful.

### 4.2 Last.fm
- `artist.getSimilar` and `track.getSimilar` (a `match` score of 0 to 1, with an `mbid` when known), and
  `user.getTopTracks` by period. `track.updateNowPlaying` and `track.scrobble` are signed POSTs, up to 50 a batch
  ([API](https://www.last.fm/api)) **[unverified: the site refused the fetch]**.
- **Scrobble rule:** the track is longer than 30 s, and half of it or 4 minutes has played
  ([scrobbling](https://www.last.fm/api/scrobbling)).
- **Desktop auth:** `auth.getToken`, then the user approves in the browser, then `auth.getSession` gives a session key
  that doesn't expire ([desktop auth](https://www.last.fm/api/desktopauth)) **[unverified]**.
- **Terms:** non-commercial only; cache as the headers say. There is no published rate limit, only that heavy
  callers "may be suspended" ([terms](https://www.last.fm/api/tos)) **[unverified]**.

### 4.3 MusicBrainz, Cover Art Archive, AcoustID
- **MusicBrainz:** about 1 req/s per IP, and a real User-Agent (`App/version ( contact )`) is required. Anonymous
  agents are throttled together, and requests over the limit get 503
  ([rate limiting](https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting)).
- **Cover Art Archive:** `/release/{mbid}/front-250|500|1200` (a 307 redirect to archive.org; 404 when there is
  none) ([API](https://musicbrainz.org/doc/Cover_Art_Archive/API)).
- **AcoustID:** `/v2/lookup` with an app key, duration and fingerprint, at about 3 req/s ([web
  service](https://acoustid.org/webservice)).
  - **From 2027-01-01 lookups also need each user's own key**; without one they get error 21. So L6 needs a settings
    field for it.
  - Free for non-commercial and open-source use.
  - Fingerprints come from `rusty-chromaprint` 0.3.0, a pure-Rust Chromaprint
    ([repo](https://github.com/darksv/rusty-chromaprint)).

### 4.4 Local history, and which rows each layer can build
- **How others do it:**
  - Navidrome: smart playlists as rules over play count, last played, loved, rating and date added
    ([smart playlists](https://www.navidrome.org/docs/usage/features/smart-playlists/)).
  - Jellyfin's Instant Mix: random tracks within the seed's genres
    ([MusicManager.cs](https://github.com/jellyfin/jellyfin/blob/master/Emby.Server.Implementations/Library/MusicManager.cs)).
  - Plex's Mixes for You: clusters of recent rotation plus sonically similar albums
    ([sonic analysis](https://support.plex.tv/articles/sonic-analysis-music/)).
  - AudioMuse-AI: shows that audio-embedding similarity can run fully offline
    ([repo](https://github.com/NeptuneHub/AudioMuse-AI)).

| Shelf | Local only | + ListenBrainz | + Last.fm |
|---|---|---|---|
| Recently played, Recently added, Jump back in | ✅ | | |
| On repeat (top 30 days), Your top artists | ✅ (`store.rs` already has stats) | ✅ any range | ✅ |
| Rediscover / Forgotten favourites (liked or often played, silent 90+ days) | ✅ | | |
| Time-of-day mix, genre or decade mixes | ✅ (tags + hour histogram) | | |
| Because you played X | ✅ co-listening in sessions + artist/genre overlap | ✅ similar recordings (Labs) | ✅ `track.getSimilar` |
| Similar artists you have | | ✅ Labs `similar-artists` ∩ library | ✅ `artist.getSimilar` ∩ library |
| Weekly Jams / Weekly Exploration / Daily Jams | | ✅ ∩ library | |
| Not in your library yet (Get it) | | ✅ CF recs, fresh releases | ✅ similar tracks |

The "Not in your library" row is the only bridge from recommendations to grabbing, and it only offers a button
(§3.2).

## 5. Devices and Jam without Spotify

### 5.1 Prior art
- **Snapcast 0.35.0** (2026-03-10) ([repo](https://github.com/badaix/snapcast), [control API](https://github.com/badaix/snapcast/blob/develop/doc/json_rpc_api/control.md)).
  - The server encodes PCM (FLAC by default), timestamps the chunks and streams them over TCP 1704.
  - Clients sync their clocks and play each chunk on time, correcting drift a sample at a time to under 0.2 ms.
  - JSON-RPC control on 1705/1780.
- **MPD** ([protocol](https://mpd.readthedocs.io/en/latest/protocol.html), [user](https://mpd.readthedocs.io/en/latest/user.html)).
  - A line-based text protocol with `idle` change events, switchable outputs and partitions (`moveoutput`).
  - Satellites share the music folder and use a `proxy` database. The `httpd` output streams to other hosts, and
    Zeroconf announces the server.
- **Music Assistant.** Sync groups only join players of the same type; "universal" groups mix types but aren't in
  sync ([groups](https://www.music-assistant.io/faq/groups/)). `transfer_queue` moves a queue between players
  ([action](https://www.home-assistant.io/actions/music_assistant.transfer_queue/)).
- **Roon.** Core, Control and Output are separate roles. The Core owns each Zone's queue, and "Transfer Zone" moves
  the queue to another zone. In RAAT the device owns the clock ([architecture](https://help.roonlabs.com/portal/en/kb/articles/architecture), [zone](https://help.roonlabs.com/portal/en/kb/articles/zone), [RAAT](https://help.roonlabs.com/portal/en/kb/articles/raat)).
  This is the closest model to ours: the Daemon is the Core and the Output, and Clients are Controls.
- **Jellyfin SyncPlay.**
  - Time sync is NTP-style: the best of the last 8 samples, every 1 s at first and then every 60 s
    ([TimeSync.js](https://github.com/jellyfin/jellyfin-web/blob/master/src/plugins/syncPlay/core/timeSync/TimeSync.js)).
  - The server sends commands as `{Command, When, PositionTicks}`, and a seek waits until every client is ready.
  - Drift is corrected by changing speed from 60 ms to 3 s of drift, or by skipping from 400 ms
    ([PlaybackCore.js](https://github.com/jellyfin/jellyfin-web/blob/master/src/plugins/syncPlay/core/PlaybackCore.js)).
- **Spotify.** Connect is a cloud cluster (the active device, players, state) updated over the dealer
  ([librespot spclient](https://docs.rs/librespot-core/latest/src/librespot_core/spclient.rs.html)). A Jam is one
  host device with a shared queue that shows who added what. The host can make guests add-only and remove them
  ([support](https://support.spotify.com/us/article/jam/)); see also `docs/research/2026-10-jam.md`.
- **mDNS/DNS-SD** ([RFC 6763](https://www.rfc-editor.org/rfc/rfc6763)).
  - Service names are `_name._tcp`, at most 15 characters. TXT records are `key=value` with `txtvers=1` first,
    ideally 200 bytes or less, and unknown keys are ignored.
  - `mdns-sd` 0.22.1 (2026-12-02) is pure Rust ([repo](https://github.com/keepsimple1/mdns-sd)).
  - Bonjour on macOS speaks the same protocol. Test coexistence with mDNSResponder on port 5353.
  - VPNs: Mullvad blocks LAN multicast unless local network sharing is on
    ([Mullvad](https://mullvad.net/blog/2023/8/9/response-to-tunnelcrack-vulnerability-disclosure)), and
    WireGuard/Tailscale don't carry multicast. A manual `host:port` is the fallback. The Soloist pairing already ran
    into this (README, macOS quirks).

### 5.2 Sketch: two Daemons finding each other
1. Each Daemon has a long-term key pair, kept in the keyring through the Secrets seam. When the user enables it, the
   Daemon announces `_singularity._tcp`:
   - `txtvers=1`, `id=<key fingerprint>`, `name=<device name>`, `proto=<protocol version>`;
   - capabilities: `play`, `jam`, `stream`.
2. The device picker lists the Daemons it finds. An unpaired one is greyed out and offers "Pair".
3. **Pairing**, like Bluetooth's numeric comparison:
   - both Clients show the same 6-digit code, derived from both keys;
   - the user confirms on both sides;
   - each Daemon stores the other's key.
   A QR with the key and address works for a machine without a screen nearby.
4. After pairing, every connection is mutually authenticated: Noise XX or TLS with pinned keys. The Daemon↔Daemon
   protocol is a sibling of the Client protocol (`proto`), versioned the same way.
5. Fallbacks: a manual address, or a tailnet address.

### 5.3 Sketch: handoff with position
- The **state** is the Daemon queue (L2): context, entries, index, `position_ms` with `timestamp_ms` (the existing
  `PlaybackState` anchor), playing or paused, shuffle, repeat, and volume if wanted.
- Each entry is a **TrackRef**:
  - `local:` URI;
  - content hash (BLAKE3 of the audio bytes, computed at scan time);
  - recording MBID, if any;
  - artist, title, album and duration.
- **Steps:**
  1. `Prepare(state)`: the target resolves each TrackRef by hash, then MBID, then tags with duration ±2 s. If none
     match, it opens a stream from the source Daemon (HTTP range requests over the authenticated channel). It preloads
     the current track and answers `Ready`.
  2. `Commit(position at t)`: the target corrects for clock offset (a ping exchange at pairing time and on commit),
     starts playing and answers `Started`.
  3. The source pauses only then, so playback never stops for long. The device picker's "active device" moves.
- **The other direction** ("play here what that one plays") is the same exchange started from the target's side.
- **Spotify content:** handing off Spotify playback stays Spotify Connect's job. Our handoff covers only `local:`
  queues. A mixed queue is the open question in L0.

### 5.4 Sketch: group listening (Jam)
- **Host model, built first (L13):**
  - One Daemon plays and owns the queue.
  - It serves a small HTTP page on the LAN, and the picker's Jam row shows its link and QR, as for Spotify's Jam
    today. The link holds a random token; the page searches the host's library, shows the queue and adds to it
    (entries tagged `added_by`).
  - The host can set add-only, kick a guest and end the Jam.
  - Guests need no app and no account, and no files leave the host.
  - A paired Daemon can join as a guest through the same API.
  - LAN-only by default. Exposing it beyond the LAN is the user's own choice (a tailnet), never a relay we run.
- **Synced model, later (L14).** Every listener's Daemon plays in sync:
  - SyncPlay-style: the host sends scheduled `{cmd, at_host_time, position}`, and each Daemon resolves or streams
    the file. Tens of ms is fine across rooms.
  - Snapcast-style: the host decodes once and streams timestamped FLAC, and outputs play it at host time plus a fixed
    latency, needed for speakers in the same room. Or the LocalEngine writes into an existing Snapcast pipe instead.

## 6. The prerequisite: how Spotify-bound the core is (read from the code)

### 6.1 What is already generic
- **`crates/proto/src/lib.rs`:**
  - every id is a `String` URI: `Item.uri`, `Card.uri`, `TrackRow.uri`, `context_uri`, `artist_uris`, `album_uri`;
  - `HomeFeed`/`Shelf`/`Card`, `Library`/`LibraryItem`, `TrackPage`/`ListHeader`, `SearchResults`, `ArtistPage`,
    `Lyrics`, `Device`, `Jam`, `StreamInfo` and `PlaybackState` (an anchored position, a queue of `QueueEntry` with a
    `uid`) carry nothing Spotify-specific in their shape;
  - `Command` is generic too (`Play{uri}`, `PlayFrom{context_uri,index}`, `AddToQueue`, `Search`, `GetTracks`, …).
  - A local Source can answer the whole protocol without new message types, except for grabbing (a Downloads event)
    and peers.
- **The Engine interface** (`crates/daemon/src/engine.rs`) is a channel pair: `spawn() -> (Sender<Command>,
  Receiver<EngineEvent>)`, plus `kind()` and `respawn()`. A LocalEngine fits it as is.
- **The AudioTap's `Feed`** (`tap.rs`) is engine-agnostic (§1.7).
- **The listening log** (`store.rs`, `plays.track_uri TEXT`) stores any URI.
- **Lyrics** (`lyrics.rs`) already fall back to LRCLIB by artist, title, album and duration.

### 6.2 What is Spotify-specific
- **There is no Catalogue trait.** The Catalogue is one task (`catalogue::spawn`) over a librespot session, driven by
  `CatCmd` and answering with `CatEvent` (`catalogue.rs`, 2 650 lines). The only other implementation is the fake
  one (`catalogue/fake.rs`, feature `fake`).
  - `CatCmd`/`CatEvent` themselves are close to a Source interface: Home, Library, Tracks, Artist, Search, Lyrics,
    playlist edits, Saved.
  - They are mixed with Spotify-only commands: Login/Logout, Devices, Transfer, Start/EndJam, Remote, Engine (the
    AppEngine's Connect), Query, Reconnect, LoginWanted, LookForLogin.
- **Routing.** The Daemon's `catalogue_cmd` (`lib.rs`) sends every browsing command to the *one* Catalogue
  (`hub.catalogue`). With no Catalogue, `PlayFrom` and `PlayNext` fall back to the Engine.
- **Queue and play-from-a-list go through Spotify Connect.** `PlayFrom`, `PlayNext`, `RemoveFromQueue`, `MoveInQueue`
  and `ClearQueue` become `CatCmd::Queue`/`PlayFrom`, carried out by `ConnectRemote` against Spotify's cluster
  (`connect.rs`), because Soloist ignores offsets (`2026-10-library-and-connect.md`). The queue the Clients see is
  read back from Connect. **A local Engine has no such cloud queue, so the Daemon must own one (L2).**
- **About 60 non-test places parse `spotify:` URIs** to decide a kind, outside the fake Catalogue:
  - Daemon: `library.rs` (`uri.split(':').nth(1)`, show/episode checks), `catalogue.rs` (show, artist, track,
    episode branches), `playlists.rs`, `playing.rs`, `connect.rs` (queue filter), `os_media/mpris.rs` (object path,
    open.spotify.com links);
  - Client: `app.rs` (kind from the URI, episode handling), `demo.rs`, `playlists.rs` (only `spotify:track|episode`
    may be added), `tracks.rs`, `saved.rs`.
  - A single URI helper (scheme, kind, id) replaces them (L1).
- **Engine assembly** (`assembly.rs`) picks exactly one Engine and the Catalogue together, and `Identity`/`EngineKind`
  describe Spotify players (`via_connect`, `lossless`, Connect device name).
  - With a local Source the Daemon runs two Engines: a Spotify one and the LocalEngine. "Now playing" follows
    whichever played last, and the other is paused.
  - The *Remote change* and *Handover* rules (D63) apply only to the Spotify Engine.
- **Status and setup:** `CatalogueStatus` (`LoggedOut`, `LoginPending`, `Ready{username, country, premium}`) is a
  Spotify login. A local Catalogue is always Ready, and the health view gets a line per Source.
- **Liked/Saved** (`SetSaved`, `CheckSaved`) is Spotify's library. A local "like" is a flag in the library DB, which
  Home's Forgotten favourites (§4.4) then uses.

### 6.3 What the abstraction must cover
1. **URI scheme → Source**, decided in one place: a `local:track:<id>`, `local:album:<id>`, `local:artist:<id>`,
   `local:playlist:<id>` form keeps the `scheme:kind:id` shape the code already splits on.
2. **A browsing interface per Source:** Home rows, library items, track pages (paged), artist and album pages,
   search, lyrics, covers (a URL or a local file the Client can show), playlist edits, saved flags. In practice,
   `CatCmd`/`CatEvent` split into a shared part and a Spotify-only part.
3. **Merging:** Home, Library and Search combine the Sources' answers. For example, local Shelves come first when
   offline, a "Local" library section, and search results in sections per Source.
4. **Playback routing:** which Engine plays a URI; the Daemon queue for non-Connect Engines; pausing the other Engine
   on a switch; the play log recording either.
5. **Status/health per Source** (a Spotify login, the local scan, slskd's state).
6. **Capabilities per Source**, so the Client hides what doesn't apply: no Jam via Spotify for local tracks, no
   "Get it" for Spotify, Saved where supported.
7. **Demo mode** (D90): what counts as the Demo set for local items. Local paths and file names are personal, so the
   demo must hide them.
8. **Naming:** the glossary already has *Catalogue source* (the private and official Spotify APIs) and *TapSource*
   in the code. The new concept needs a name that doesn't collide: e.g. call it **Source** and rename the old term to
   *Catalogue API*, or pick another word. Decided in L0.

## 7. How a sibling project (Reverie) finds and grabs media: the pattern

This summarises the sibling project's published spec and docs, read only. It copies no data from it.

- **Sources are plugins the user adds; nothing is bundled.**
  - Playback goes through a `StreamSource` trait. Sources come from a generic community-addon protocol: the user
    pastes an addon URL, imports their existing setup, or opens an add-link behind a confirm sheet that says the
    source isn't reviewed or endorsed.
  - The app never names, links to or pictures a pirate source. One click is offered only for clearly legal services
    and the user's own servers. This came from a legal research note on how courts treat tools that bundle or promote
    infringing sources versus neutral tools.
- **Grabbing goes to the user's own tools.**
  - Search goes through the user's Jackett (Torznab).
  - Downloads go through the user's qBittorrent Web API or a built-in torrent engine, with a capped cache that is
    cleared automatically.
  - A Downloads view shows them, and **local files are preferred on Play**.
- **A "what is sent where" table** (its network doc) lists every host the app talks to, when, and what is sent,
  split into always / after you turn something on. Worth copying for slskd, ListenBrainz, Last.fm, MusicBrainz and
  AcoustID.
- **Matching with a confidence:**
  - Imports and franchise links get a confidence from strong signals.
  - Sure matches are applied automatically and logged with undo; unsure ones are only suggested.
  - The same idea fits the grab Inbox (§2.4): auto-file sure matches, ask about the rest.
- **The lessons for Singularity:**
  - Keep the grabber a neutral front end to a tool the user runs (slskd).
  - Prefer local files on Play.
  - Show downloads in their own view.
  - Publish the network table.
  - Tie every automatic action to a confidence and an undo.
