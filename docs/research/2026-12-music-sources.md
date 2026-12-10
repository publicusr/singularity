# Music sources beyond Spotify: what a third-party desktop app may legitimately do (researched 2026-12-10)

Question from the owner: a future Singularity that is source-agnostic (any music subscription, or local files). For
each service, can a third-party desktop app on Linux and macOS, **legitimately and within the service's terms**:

1. read the user's library, playlists, search and metadata (with cover art);
2. play full tracks, at what quality, with which player, SDK or DRM;
3. get lyrics, recommendations or a "home"-style feed;
4. do remote control or multi-device handover (like Spotify Connect), or group listening (like Jam)?

Plus: auth (OAuth, developer tokens, fees, app review), rate limits, and the open-source clients that exist and how
they get playback (official or reverse-engineered, with any legal or ToS history).

**All sources were checked on 2026-12-10** unless a different date is given. Platform rules change often; re-check
anything here older than ~3 months before building on it (the rule `2026-11-reverify.md` follows). Claims marked
**(unverified)** come from secondary sources or could not be confirmed on the owner's page. No request was made to any
private API; the only non-page request was downloading TIDAL's public OpenAPI file.

Words used below: *official* means a documented, first-party API or SDK used within its terms. *Reverse-engineered*
means a private API (the service's own app traffic) or scraped credentials, which every commercial service here
forbids. That is the same position Singularity is in with Spotify today (`2026-10-private-api-risk.md`), so it is
not ruled out for the owner, but it is not "legitimate" in the sense of this question.

## TL;DR

| Service | (1) Library, playlists, search, art | (2) Full playback, officially | Quality (official path) | (3) Lyrics / recs / home | (4) Remote / group | Auth and access | Verdict |
|---|---|---|---|---|---|---|---|
| **Subsonic / OpenSubsonic** (Navidrome, Gonic, Airsonic) | yes, full | yes, it's your server | original file (FLAC, hi-res) or server transcode | lyrics (synced, OpenSubsonic), similar songs, top songs, random; no "home" | jukebox mode (server plays), saved play queue for handover; no group listening | user + token/salt, or API key (OpenSubsonic); no fees, no review | **feasible** |
| **Jellyfin** | yes, full | yes | original or transcode (FLAC/ALAC/Opus in HLS) | local lyrics (10.9+), Instant Mix | Sessions API remote control; SyncPlay groups (music support **unverified**) | user login or API key; no fees | **feasible** |
| **Plex** | yes, full | yes | original or transcode | lyrics and sonic features partly Plex Pass **(unverified)** | Companion / Plexamp remote control | plex.tv account token (PIN/JWT flow); remote video needs Plex Pass since 2025-04-29, **music exempt** | **feasible with caveats** (closed-source server, plex.tv account dependency) |
| **TIDAL** | yes: official JSON:API with user collection, playlists, search, cover art | **no**: third-party tier gets 30 s previews; full tracks "require a higher access tier" | n/a (manifest formats AAC, FLAC, FLAC hi-res, Atmos exist for internal tiers) | daily/discovery/new-release mixes, artist radio: yes; lyrics and home pages: internal only | play queue and playback state: internal only; TIDAL Connect: hardware partners | OAuth 2.1 PKCE, free dashboard; no path to production/review yet | **feasible with caveats** for library/metadata; full playback **not legitimately possible today** (promised "with production mode", no date) |
| **Apple Music** | yes: Apple Music API (catalog, library, playlists, recently played, recommendations) | yes, via **MusicKit on the Web** in a browser engine with Widevine (EME) | **AAC 256** only; MusicKit JS has no lossless (Apple, 2021, still the only statement) | recommendations yes; **lyrics not available** to developers | none (no AirPlay/SharePlay API off Apple platforms) | developer token (signed JWT, needs Apple Developer Program, about 99 USD/yr) + user token from MusicKit | **feasible with caveats** (needs an embedded Chromium with Widevine; lossy only) |
| **Qobuz** | only with a Qobuz-issued app ID | only with a Qobuz-issued app ID; app ID must not be shared | up to 24/192 FLAC (what partner apps get) | no documented lyrics; editorial only | Qobuz Connect: partner SDK, certification | per-developer app ID + secret on request; 2011 terms; ID may not be shared or embedded publicly | **feasible with caveats** only with a Qobuz agreement; open-source route **not legitimately possible** (QBZ shut down at Qobuz's request, 2026-09) |
| **Deezer** | **no new apps**: creating API access closed to individuals (Deezer staff, 2025-10-19) | no: terms allow playback **only through the Deezer Widget** | n/a | n/a | n/a | OAuth apps, closed; terms updated 2026-10-27 | **not legitimately possible** |
| **YouTube Music** | no official API (YouTube Data API doesn't cover YT Music libraries) | no: developer policies forbid separating audio, background players, own players | n/a | n/a | n/a | n/a | **not legitimately possible** |
| **Amazon Music** | Web API: **closed beta**, approved partners only, metadata/playlists | no: Device (playback) API deprecated, no onboarding | n/a | n/a | n/a | Login with Amazon + security profile enabled by Amazon | **not legitimately possible** (for an independent project) |
| **SoundCloud** | yes: OAuth 2.1 PKCE, likes, playlists, followings, search | yes, for public (non-Go+) tracks | AAC (HLS) transcodes, ~160 kbps **(unverified figure)** | none (no lyrics, no documented recs endpoint) | none | app registration, case-by-case review; **1,500 stream requests / 24 h** per app | **feasible with caveats**; terms forbid mixing SoundCloud with other services in one playback experience |
| **Bandcamp** | no fan API (only label Sales/Merch/Account APIs) | no streaming API; purchases download as FLAC/ALAC/WAV etc. | lossless downloads | n/a | n/a | n/a | **not legitimately possible** as a streaming source; purchases are **local files** |
| **Pandora** | partner-only GraphQL API, by invitation | no public playback | n/a | n/a | n/a | partner registration | **not legitimately possible** |
| **Napster** | music streaming wound down (early 2026); API is now an AI-agent product **(unverified)** | no | n/a | n/a | n/a | n/a | **not possible** (service gone) |
| *Spotify (today, for comparison)* | Web API: Dev Mode limited to 5 users, Premium owner (2026-02); extended quota only for orgs with 250k MAU | Soloist (official headless player, free key); Web Playback SDK | lossless via Soloist | private API only for lyrics/home | Connect, Jam | see `2026-10-platform-constraints.md` | (current Engine) |

**The one-line answer:** the self-hosted servers (OpenSubsonic first, then Jellyfin, then Plex) are the only sources
that are fully and plainly legitimate end to end. Among the subscriptions, **Apple Music** is the only one with an
official full-track path a desktop app can use today (lossy, through a Widevine browser engine), **TIDAL** gives
library and metadata officially but only previews until it opens "production mode", **SoundCloud** works for public
tracks within tight limits, and **Qobuz** needs a deal with Qobuz. Deezer, YouTube Music, Amazon Music, Pandora,
Bandcamp-as-streaming and Napster are closed.

---

## Self-hosted servers

These are the user's own servers, so the "terms" are the server's licence and the user's own rights to the files.
Everything below is official API.

### Subsonic / OpenSubsonic (Navidrome, Gonic, Airsonic-Advanced, and others)

- **What it is.** The Subsonic REST API (`/rest/*.view`), extended by **OpenSubsonic**, a community spec many servers
  and clients now implement. Endpoint list: [opensubsonic.github.io/docs/endpoints](https://opensubsonic.github.io/docs/endpoints/);
  extensions: [opensubsonic.github.io/docs/extensions](https://opensubsonic.github.io/docs/extensions/).
- **(1) Library.** `getArtists`, `getAlbum`, `getSong`, `getAlbumList2`, `getGenres`, `search3`, playlists (`getPlaylists`,
  `createPlaylist`, `updatePlaylist`, …), stars/ratings, `getCoverArt`. Everything a library view needs.
- **(2) Playback.** `stream` (original file or server transcode, with a bitrate/format request), `download`, `hls`;
  OpenSubsonic adds **Transcoding** (`getTranscodeDecision`, `getTranscodeStream`: client tells the server what it can
  play) and **Transcode Offset** (seek into a transcode). Quality is whatever the files are: FLAC up to hi-res, played
  by our own decoder. No DRM.
- **(3) Lyrics / recs.** `getLyrics` (classic, plain) and OpenSubsonic **Song Lyrics** (`getLyricsBySongId`: synced,
  multiple languages). Recommendations: `getSimilarSongs`/`getSimilarSongs2`, `getTopSongs`, `getRandomSongs`,
  album lists (newest, frequent, recent); OpenSubsonic **Sonic similarity** (`getSonicSimilarTracks`, `findSonicPath`)
  where the server has a plugin. No personalised "home" feed: a Home view would be built from album lists.
- **(4) Remote / group.** `jukeboxControl` makes the **server** play through its own sound card; Navidrome implements
  it with mpv (and can feed Snapcast for multi-room), and a client acts as the remote
  ([Navidrome jukebox docs](https://www.navidrome.org/docs/usage/features/jukebox/), page modified 2026-07-29).
  `savePlayQueue`/`getPlayQueue` (and OpenSubsonic's index-based variants) store the queue and position on the
  server, which is how Subsonic clients do "continue on another device". `getNowPlaying` shows what others play.
  `reportPlayback` (OpenSubsonic Playback Report) reports progress. There is **no group-listening** feature in the
  spec.
- **Auth.** Username + salted token (`t`/`s`), or OpenSubsonic **API Key Authentication** (key only). No fees, no
  review, no rate limits beyond the server's own.
- **Open-source clients.** Many (e.g. Feishin, Supersonic; terminal clients exist too, names not re-checked).
  All use the official API.
- **Note.** Navidrome also exposes an **experimental Jellyfin API** (tested with Finamp, Jellify, Feishin), with
  lyrics, Instant Mix and playlists ([Navidrome docs](https://www.navidrome.org/docs/usage/features/jellyfin/)).
  Supporting OpenSubsonic covers Navidrome, Gonic, Airsonic-Advanced and others in one Source.
- **Verdict: feasible.** The best first network Source.

### Jellyfin

- **(1) Library.** Full REST API (OpenAPI), music libraries, playlists, favourites, images.
- **(2) Playback.** Direct file streaming or transcoding; 10.9 added **Opus, FLAC and ALAC in the HLS engine** and audio
  normalisation ([10.9.0 release notes](https://jellyfin.org/posts/jellyfin-release-10.9.0/), 2024-05-11). No DRM.
- **(3) Lyrics / recs.** 10.9 added "scanning and displaying local lyric files" (embedded or external); online lyric
  providers were planned for 10.10 (same release notes). Instant Mix (song/album/artist radio). No personalised
  "home" beyond recently added / frequently played.
- **(4) Remote / group.** Sessions API: list sessions, `POST /Sessions/{id}/Playing` (play on another client),
  playstate commands, general commands (per the 10.11 SDK docs, **(unverified)** against api.jellyfin.org). **SyncPlay**
  synchronises playback across users in a group (`/SyncPlay/New`, join, play, pause, seek, set playlist). Whether
  SyncPlay works for **music** in the official clients is **unverified**; a Finamp issue discusses using it for music.
- **Auth.** Username/password → access token, Quick Connect, or admin API keys. No fees.
- **Verdict: feasible.** Second, after OpenSubsonic; it also gives the closest thing to Connect and Jam among the
  self-hosted servers (Sessions + SyncPlay).

### Plex

- **(1) Library.** Plex published **official PMS API docs** (OpenAPI) in September 2025 at
  [developer.plex.tv/pms](https://developer.plex.tv/pms/) (announced in the Plex forum "Public API docs for PMS are here").
  Requests carry `X-Plex-Token` and `X-Plex-Client-Identifier`; Plex added a PIN-based JWT flow with shorter-lived
  tokens (forum thread "JWT Authentication", **(unverified)** detail).
- **(2) Playback.** Original file or transcode from the user's server. Since **2025-04-29**, remote playback of **video**
  needs Plex Pass or a Remote Watch Pass; Plex says the restriction **does not apply to music** streamed to Plexamp
  ([Plex support: requirements for remote playback](https://support.plex.tv/articles/requirements-for-remote-playback-of-personal-media/)).
  Whether a third-party music client is treated like Plexamp here is **unverified**.
- **(3) Lyrics / recs.** Plexamp's premium features (sonic analysis, Guest DJ, Mix Builder) need Plex Pass; lyrics are
  generally reported as a Plex Pass feature **(unverified: the Plex Pass overview page refused automated fetches)**.
- **(4) Remote / group.** Plex's companion protocol lets one client drive another; Plexamp headless can be a target
  **(unverified for third parties)**.
- **Caveats.** Closed-source server, every login goes through plex.tv, and the free/Plex Pass line moves.
- **Verdict: feasible with caveats.** Third among servers.

---

## Subscription services

### TIDAL

- **Sources.** TIDAL API OpenAPI file, version `2026.12.10.1`
  ([tidal-music.github.io/tidal-api-reference](https://tidal-music.github.io/tidal-api-reference/), file
  `tidal-api-oas.json`); SDK docs ([github.com/tidal-music/tidal-sdk](https://github.com/tidal-music/tidal-sdk),
  Apache-2.0, Web/Android/iOS, no desktop SDK); developer discussions #8, #40, #179 on
  [github.com/orgs/tidal-music/discussions](https://github.com/orgs/tidal-music/discussions).
- **Access tiers.** Every endpoint in the spec carries a `required-access-tier`: `THIRD_PARTY` (what any registered
  app gets) or `INTERNAL` (TIDAL's own apps).
- **(1) Library: yes (THIRD_PARTY).** `searchResults`, `tracks`, `albums`, `artists`, `playlists` and their items,
  `userCollectionTracks/Albums/Artists/Playlists/Folders` (read and write), cover art relationships. Scopes:
  `collection.read/write`, `playlists.read/write`, `search.read`, `user.read`.
- **(2) Playback: previews only.** `trackManifests/{id}` is THIRD_PARTY with the `playback` scope, and its schema has
  `trackPresentation: FULL | PREVIEW` with `previewReason` including **`FULL_REQUIRES_HIGHER_ACCESS_TIER`**. The SDK
  docs say the Player module is "the only allowed way for third-party applications to incorporate playback", and an
  unmodified Player plays **previews** (quoted in discussion #179, 2025-09-06). Manifest formats in the schema:
  `HEAACV1, AACLC, FLAC, FLAC_HIRES, EAC3_JOC`, with `drmData`, so full hi-res FLAC exists for internal tiers.
  TIDAL staff: full-length playback will open "at the same time as we open up for production mode requests", once
  API and SDK leave beta, hoped for "end of the year" (2024-08-28 in #40; the same promise is quoted again in #8 on
  2026-11-03). Developers in #179 report no answer to review requests from 2025-06 to 2026-10.
- **(3) Lyrics / recs.** `lyrics` and `tracks/{id}/relationships/lyrics`: **INTERNAL**. `userDailyMixes`,
  `userDiscoveryMixes`, `userNewReleaseMixes`, artist `radio`, `similarAlbums`/`similarArtists`: **THIRD_PARTY**
  (scope `recommendations.read`). `dynamicPages` (the home page) and `userRecommendationBlocks`: INTERNAL.
- **(4) Remote / group.** `playQueues` and `userPlaybackStates`: INTERNAL. TIDAL Connect is licensed to hardware makers;
  no public SDK.
- **Auth / limits.** OAuth 2.1: authorization code + PKCE (user) or client credentials (catalogue); free app
  registration on the dashboard. No published numeric rate limit; #179 reports limits low enough to block beta
  testers (2025-06-22). **No production/review path exists yet.**
- **Open source.** `tidalapi` (python-tidal: "Unofficial Python API", LGPL-3.0) and apps on it such as High Tide use
  TIDAL's **private** API with its own apps' client IDs (reverse-engineered); `tidal-hifi` wraps TIDAL's web player
  in Electron; downloaders (tidal-dl and successors) exist. No court case found; TIDAL has not publicly acted against
  the players **(unverified)**.
- **Verdict: feasible with caveats** for a library/metadata Source today; **full playback not legitimately possible**
  until TIDAL opens production mode. Worth building the metadata side against the official API so playback can be
  switched on when TIDAL allows it.

### Apple Music

- **Sources.** [developer.apple.com/musickit](https://developer.apple.com/musickit/); Apple Developer Forums threads
  [683021](https://developer.apple.com/forums/thread/683021) (lossless) and
  [698127](https://developer.apple.com/forums/thread/698127) (lyrics);
  [compare memberships](https://developer.apple.com/support/compare-memberships/).
- **(1) Library: yes.** Apple Music API: search (songs, albums, artists, playlists, stations, charts), the user's
  library, favourites, create/modify playlists, recently played, artwork. Apple says the API is "available for Apple
  platforms, Android, and the web".
- **(2) Playback: yes, through MusicKit on the Web.** Off Apple's own platforms, the only official full-track player is
  **MusicKit JS** ("users can stream songs, music videos, and radio … on your website"), which needs a browser engine
  with **Widevine** (EME). For a desktop app that means an embedded Chromium with a Widevine CDM, e.g. castlabs'
  Electron for Content Security, which is what the open-source clients use (Sidra's README: castlabs Electron on
  Linux, castlabs EVS VMP signing on macOS/Windows). On macOS, the Swift **MusicKit** framework can play natively
  (`ApplicationMusicPlayer`), but that is a macOS-only Engine. **Quality:** an Apple engineer wrote that MusicKit JS
  does "not currently support" Lossless or Hi-Res Lossless (2021-06; no later Apple statement), so **AAC 256 kbps**.
  Widevine has **no aarch64 Linux CDM**, so no Linux-ARM support (AUR reports, **(unverified)**).
- **(3) Lyrics / recs.** Recommendations and recently played: yes ("Surface personalized recommendations"). **Lyrics:
  not available** ("lyrics are not available via MusicKit", Apple Frameworks Engineer in 698127). The
  `syllable-lyrics` endpoint some projects call is the web app's private `amp-api`, using a token lifted from
  music.apple.com; Apple developers flagged that as misuse (thread 702228).
- **(4) Remote / group.** No API for AirPlay targets, SharePlay or handover outside Apple platforms.
- **Auth / fees.** Developer token: a JWT signed with a MusicKit private key from Certificates, Identifiers & Profiles,
  which needs **Apple Developer Program** membership (historically **99 USD/year**; Apple's comparison page confirms
  the membership requirement but not the price). User token: from MusicKit's authorisation (an Apple ID sign-in in
  the web view). The developer token **cannot be shipped in an open-source repo** as-is: each user would generate
  their own (they need a paid membership) or the project runs a small token-signing service.
- **Open source.** Cider (Electron + MusicKit JS; Cider 2 is paid), Sidra (Electron wrapping music.apple.com, BlueOak-1.0.0).
  Both rely on Apple's web player rather than a private audio path; Sidra uses the web page's own session, not its
  own developer token.
- **Verdict: feasible with caveats.** Legitimate, but needs an embedded Widevine browser engine as an Engine (heavy,
  like the AppEngine), a paid developer membership for the token, lossy audio, and no lyrics.

### Qobuz

- **Sources.** [Qobuz API Terms of Use](https://static.qobuz.com/apps/api/QobuzAPI-TermsofUse.pdf) ("Effective as from
  1st September 2011", still the linked version); QBZ's README ([github.com/vicrodh/qbz](https://github.com/vicrodh/qbz));
  Qobuz Connect press release ([community.qobuz.com](https://community.qobuz.com/press-en/qobuz-connect-celebrates-over-100-partners), 2025-12).
- **Access.** "You are not allowed to access the API without such application ID and application secret", which
  Qobuz grants, and which "shall not in any circumstance be shared … to a third party". The app must display "This
  application uses the Qobuz API but is not certified by Qobuz." No public documentation; access by contacting Qobuz
  (third-party listings name api@qobuz.com, **(unverified)**). The terms forbid charging for access, indexing the
  service and ignoring geoblocking.
- **(1)/(2) Library and playback.** With an app ID, partner apps (Roon, Audirvana and similar) get library, search and
  FLAC streams up to 24-bit/192 kHz. **Without one, there is no legitimate route.** Open-source clients scrape the app
  ID and secret from Qobuz's web player bundle, which breaks the "not shared" clause.
- **(3) Lyrics / recs.** No documented lyrics; editorial/"discover" content only **(unverified)**.
- **(4) Remote.** **Qobuz Connect** launched 2025 for hardware partners (100+ by 2025-12) through certified SDKs
  (e.g. StreamUnlimited's StreamSDK, which "handles the Qobuz self-test process for our partners"). No public SDK.
- **Legal / ToS history.** In 2019 Qobuz revoked an app ID used by open-source clients and took down public API docs
  because of ripping (**(unverified)**, community reports). In **2026-09** the developer of **QBZ** (a native
  Linux/macOS Qobuz client) shut down the repository and "every distribution channel" after complying with Qobuz's
  requests. qobuz-player (formerly a fork of hifi.rs, Rust TUI) has moved to "Qobine"; it and a standalone Qobuz
  Connect CLI (`qconnect`, built on QBZ crates) still exist and use scraped credentials **(unverified)**.
- **Verdict: feasible with caveats** only with an app ID granted by Qobuz for this app (ask before building);
  **not legitimately possible** via the open-source scraping route, and Qobuz is now actively asking such clients to
  stop.

### Deezer

- **Sources.** [Deezer API Terms](https://developers.deezer.com/termsofuse) (last updated **2026-10-27**); Deezer
  community thread "API Auth impossible" ([en.deezercommunity.com](https://en.deezercommunity.com/features-feedback-44/api-auth-impossible-80857));
  [Deezer developer FAQ](https://support.deezer.com/hc/en-gb/articles/360011538897-Deezer-FAQs-For-Developers).
- **Access closed.** Deezer's community manager, 2025-10-19: Deezer chose to "disable the possibility of creating new
  accesses enabling the use of our API by private individuals", while "working on new ways of ensuring that our
  services are used properly". Users still report it closed in 2026-03.
- **Playback.** The terms: streaming "is only authorised through the Deezer Widget, to the exclusion of any other use
  or access", for private, non-commercial use; no reverse engineering, no circumventing DRM, no local copies, no
  building an on-demand streaming service.
- **Open-source / legal history.** Deezer had GitHub remove Deezloader and forks (2017), pushed Deezloader Reborn and
  Remix to stop (2018–2019), and in 2021 sent notices against deemix, freezer and others for publishing its
  encryption keys; GitHub removed the listed repos ([TorrentFreak, 2021-02-12](https://torrentfreak.com/deezer-targets-pirate-apps-maliciously-retrieving-publishing-encryption-keys-210212/)).
- **Verdict: not legitimately possible.**

### YouTube Music

- **Sources.** [YouTube API Services Developer Policies](https://developers.google.com/youtube/terms/developer-policies);
  [ytmusicapi](https://github.com/sigma67/ytmusicapi).
- **No YouTube Music API.** The YouTube Data API doesn't expose YouTube Music libraries, and the policies forbid, among
  others: "separate, isolate, or modify the audio or video components" (III.I.7), "play content … from a background
  player" (III.I.9), "modify, build upon, or block any portion or functionality of a YouTube player" (III.I.6), and
  caching or storing content (III.E.1).
- **Open source.** `ytmusicapi`: "Unofficial API for YouTube Music" that "emulates YouTube Music web client requests"
  with the user's cookies (browse, library, playlists, uploads; no playback). Playback in third-party players comes
  from yt-dlp-style stream extraction, which the policies forbid.
- **Verdict: not legitimately possible.**

### Amazon Music

- **Sources.** [Amazon Music Web API overview](https://developer.amazon.com/docs/music/API_web_overview.html),
  [program overview](https://developer.amazon.com/docs/music/get_started_program-overview.html).
- The Web API is in **closed beta**, "limited to already approved developers"; it covers metadata, playlists and deep
  links. The older **Device API** for playback is "being deprecated and we are no longer onboarding or certifying"
  apps. Auth is Login with Amazon plus a security profile that Amazon Music must enable. No playback route for a
  third-party desktop app.
- **Verdict: not legitimately possible** for an independent project.

### SoundCloud

- **Sources.** [API Terms of Use](https://developers.soundcloud.com/docs/api/terms-of-use) (effective **2024-03-30**);
  [API guide](https://developers.soundcloud.com/docs/api/guide); [rate limits](https://developers.soundcloud.com/docs/api/rate-limits).
- **(1) Library: yes.** OAuth 2.1 with PKCE (tokens ~1 h, single-use refresh tokens), `/me`, likes, followings,
  playlists (CRUD), search, artwork. Client-credentials tokens limited to 50 per 12 h per app.
- **(2) Playback: yes, for public tracks.** `GET /tracks/:id/stream(s)` returns transcodings "such as AAC" (HLS);
  the commonly reported top format is AAC ~160 kbps **(unverified figure)**. **Go+ only content may not be accessed**;
  apps aimed at Go+ subscribers need a separate written agreement. No file-save, no offline, session caching only.
- **Rate limits.** Stream endpoints: **1,500 requests per 24 h** per app (up to 10× for approved production access).
  That is shared by all users of one client ID, so an open-source app would have users register their own app.
- **(3)/(4).** No lyrics, no documented recommendations/feed endpoint, no remote control.
- **Terms that bite for Singularity.** Forbidden: "any playback experience which aggregates and streams User Content
  with content from other services (e.g. SoundCloud with YouTube)" unless explicitly licensed. A mixed queue
  (SoundCloud + Spotify) in one player is exactly that; SoundCloud would have to stay a **separate** listening mode.
  Attribution (uploader and SoundCloud credited, link back) is required. New API keys are reviewed case by case
  ([API sign-up changes](https://developers.soundcloud.com/blog/api-sign-up-changes)).
- **Verdict: feasible with caveats.**

### Bandcamp

- **Sources.** [bandcamp.com/developer](https://bandcamp.com/developer); Bandcamp help:
  [download formats](https://get.bandcamp.help/en/articles/15263234-in-which-formats-can-i-download-my-purchases).
- APIs exist only for labels and merch partners (Account, Sales Report, Merch Orders), by request. **No fan collection
  or streaming API.** Purchases download as MP3 V0/320, FLAC, AAC, Ogg Vorbis, ALAC, WAV, AIFF.
- **Verdict: not legitimately possible** as a streaming Source. A user's purchases are **local files**, which the
  local-files Source already covers (a "Bandcamp purchases folder" is just a folder).

### Others found

- **Pandora.** Partner-only developer program (GraphQL, by invitation; developer terms dated 2019-11-01,
  [developer.pandora.com](https://developer.pandora.com/terms-and-conditions)); moderators repeat there is no public
  API. pianobar (console client, release 2024-12-21) and pydora use the private API. **Not legitimately possible.**
- **Napster.** Consumer streaming wound down in early 2026 as the company pivoted to AI; the old v2.2 music API appears
  dead (**(unverified)**: news reports and API directories, no official retirement notice found). **Not possible.**
- **Spotify** is the existing Source; its facts are in `2026-10-platform-constraints.md` and `2026-11-reverify.md`.

---

## Cross-source notes for the design

- **Lyrics** are the weakest area: only OpenSubsonic, Jellyfin and (probably) Plex give them officially. LRCLIB (already
  used, `2026-11-reverify.md`) is the natural fallback for every Source, matched by artist/title/duration.
- **Remote / group listening** like Connect and Jam is officially available only from Jellyfin (Sessions, SyncPlay)
  and, in a simpler form, Subsonic (jukebox, saved play queue). For the subscriptions, Singularity's own Daemon would
  have to be the "device", and group listening across users is not offered by any API here.
- **Engines.** Each Source brings its own playback: self-hosted servers and SoundCloud give plain HTTP(S) streams our
  own decoder can play (one shared "HTTP stream" Engine); Apple Music needs a Widevine browser-engine Engine (as heavy
  as the AppEngine); TIDAL would need its Player SDK (web/mobile only today), i.e. also a browser engine.
- **Mixing sources in one queue** is fine for local files and own servers, but SoundCloud's terms forbid it, and the
  DRM-bound services can't hand audio to a common player anyway. The Catalogue/Engine split should allow a queue
  item to name its Source and Engine.
- **Credentials.** Apple's developer token and any Qobuz app ID can't ship in a public repo; SoundCloud and TIDAL
  client IDs can, but SoundCloud's per-app daily cap argues for user-registered apps.

## Recommended order for Sources after local files

1. **OpenSubsonic** (Navidrome, Gonic, Airsonic-Advanced…): official, open, simple HTTP streams in original quality,
   synced lyrics, similar/top songs, jukebox and play-queue handover. One Source covers many servers. Shares the local
   files Source's "we decode the audio" Engine.
2. **Jellyfin**: same shape, plus Sessions remote control and SyncPlay (check music support first). Navidrome's
   experimental Jellyfin API means a Jellyfin Source also reaches Navidrome.
3. **Plex**: official API since 2025-09 and music remote streaming without Plex Pass, but a closed server and
   plex.tv account dependency; do after Jellyfin.
4. **TIDAL (metadata/library only)**: official library, search, mixes and radio work now; build it so full playback
   can be enabled if TIDAL opens production mode (re-check discussions #8/#40 each quarter). Until then it can only
   play 30 s previews, so it is useful mainly for library sync or as a Catalogue next to another Engine.
5. **Apple Music**: the only subscription with an official full-track path on Linux and macOS today, at the cost of an
   embedded Widevine browser engine, a paid Apple Developer membership for the token, AAC only and no lyrics. Big
   build; a good candidate once the Engine seam has proven itself with the AppEngine.
6. **SoundCloud**: legitimate for public tracks but capped (1,500 streams/day per app), no lyrics or feed, and must be a
   separate listening mode, not mixed into other queues.
7. **Qobuz**: only if Qobuz grants an app ID for Singularity; ask first (its terms require it, and it has just had an
   open-source client taken down).

Not recommended: Deezer, YouTube Music, Amazon Music, Pandora, Napster (no legitimate route); Bandcamp only as local
files.
