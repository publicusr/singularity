//! LocalStore (#23, D20): the private listening log (SQLite) and the nightly library backups (JSON), under
//! `$XDG_DATA_HOME/singularity/`. Owner-only files, never uploaded: nothing here touches the network (backups are
//! fetched by `backup.rs` and only written here). Export writes one JSON file to the Downloads folder; delete removes
//! the log and every backup.

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use singularity_proto::{Item, LISTENING_DAYS, ListeningSummary, PlayStatus, PlaybackState, Stats, StatsPeriod, StatsRow};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

const DB: &str = "listening.db";
/// Demo mode's own log (D90), beside the real one: what a demo Client's stats show.
const DEMO_DB: &str = "listening-demo.db";
const BACKUPS: &str = "backups";
/// Nightly backups kept as they are; older ones survive only as the first of their month, for a year.
const KEEP_DAYS: i64 = 14;
const KEEP_MONTHS: i64 = 12;

/// One logged play.
#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    pub started_ms: u64,
    pub item: Item,
    pub context_uri: Option<String>,
    pub played_ms: u64,
    /// where it played: this computer's Engine, or the Connect device Singularity followed
    pub device: String,
}

pub struct Store {
    dir: PathBuf,
    /// the file's name in `dir`
    name: &'static str,
    db: Connection,
    /// the demo Listening log (D90): deleting it leaves the library backups alone
    demo: bool,
    /// its file was removed ([`Store::remove`]): `db` is an empty one in memory until the next play opens a fresh file
    removed: bool,
    /// what came back short in the newest backup (#144) and whose backup it is, for the summary; learnt off the start
    /// path (`note_backup`: by the backup task, and as each backup is written)
    backup_short: Option<(String, singularity_proto::BackupShort)>,
    /// the account logged in now (`set_account`): the summary speaks of its backups only, and of none while logged out
    account: Option<String>,
}

impl Store {
    /// Open (or create) the store in `dir` (normally `$XDG_DATA_HOME/singularity`).
    pub fn open(dir: &Path) -> anyhow::Result<Store> {
        Store::open_named(dir, DB, false)
    }

    /// The demo Listening log in `dir` (D90): `listening-demo.db`, the same schema.
    pub fn open_demo(dir: &Path) -> anyhow::Result<Store> {
        Store::open_named(dir, DEMO_DB, true)
    }

    fn open_named(dir: &Path, name: &'static str, demo: bool) -> anyhow::Result<Store> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(name);
        let db = Connection::open(&path)?;
        // owner-only, also for a file an older run left behind; SQLite's journal copies these permissions
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        schema(&db)?;
        Ok(Store { dir: dir.to_path_buf(), name, db, demo, removed: false, backup_short: None, account: None })
    }

    /// Delete the log's file itself (the demo Listening log, when the real one is deleted: #167). Until the next play
    /// opens a fresh file, it answers as an empty log.
    pub fn remove(&mut self) -> anyhow::Result<()> {
        let empty = Connection::open_in_memory()?;
        schema(&empty)?;
        // (the file's connection closes here, before the file goes)
        self.db = empty;
        self.removed = true;
        remove_files(&self.dir, self.name)
    }

    /// The demo Listening log's files beside this log, for a Daemon that couldn't open it (#167).
    pub fn remove_demo_files(&self) -> anyhow::Result<()> {
        remove_files(&self.dir, DEMO_DB)
    }

    /// The default place: `$XDG_DATA_HOME/singularity`.
    pub fn default_dir() -> PathBuf {
        singularity_config::app_folders::AppFolders::this().data
    }

    pub fn record(&mut self, p: &Play) -> anyhow::Result<()> {
        if self.removed {
            self.db = Store::open_named(&self.dir, self.name, self.demo)?.db;
            self.removed = false;
        }
        self.db.execute(
            "INSERT INTO plays (started_ms, day, track_uri, name, artists, album, context_uri, duration_ms, played_ms, device, album_uri, artist_uris)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                p.started_ms as i64,
                local_day(p.started_ms),
                p.item.uri,
                p.item.name,
                serde_json::to_string(&p.item.artists)?,
                p.item.album,
                p.context_uri,
                p.item.duration_ms as i64,
                p.played_ms as i64,
                p.device,
                p.item.album_uri,
                (!p.item.artist_uris.is_empty()).then(|| serde_json::to_string(&p.item.artist_uris)).transpose()?
            ],
        )?;
        Ok(())
    }

    /// The listening Pane's numbers, as of `now_ms`.
    pub fn summary(&self, now_ms: u64) -> anyhow::Result<ListeningSummary> {
        let today = local_day(now_ms);
        let first = today - LISTENING_DAYS as i64 + 1;
        let mut minutes = vec![0u32; LISTENING_DAYS];
        let mut q = self.db.prepare("SELECT day, SUM(played_ms) FROM plays WHERE day >= ?1 AND day <= ?2 GROUP BY day")?;
        for r in q.query_map(params![first, today], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (day, ms) = r?;
            minutes[(day - first) as usize] = (ms / 60_000) as u32;
        }
        let (y, _, _) = civil(today);
        let year_start = days_from_civil(y, 1, 1);
        let year_ms: i64 = self.db.query_row("SELECT COALESCE(SUM(played_ms), 0) FROM plays WHERE day >= ?1", [year_start], |r| r.get(0))?;
        let top_artist = self
            .db
            .query_row(
                "SELECT json_extract(artists, '$[0]') AS a FROM plays WHERE day >= ?1 AND a IS NOT NULL GROUP BY a ORDER BY SUM(played_ms) DESC LIMIT 1",
                [year_start],
                |r| r.get::<_, String>(0),
            )
            .ok();
        let mut q = self.db.prepare("SELECT DISTINCT day FROM plays WHERE day <= ?1 ORDER BY day DESC")?;
        let days: Vec<i64> = q.query_map([today], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let plays: i64 = self.db.query_row("SELECT COUNT(*) FROM plays", [], |r| r.get(0))?;
        let plays_today: i64 = self.db.query_row("SELECT COUNT(*) FROM plays WHERE day = ?1", [today], |r| r.get(0))?;
        Ok(ListeningSummary {
            minutes,
            today_weekday: weekday(today),
            hours_this_year: year_ms as f32 / 3_600_000.0,
            top_artist,
            streak_days: streak(&days, today),
            plays: plays as u64,
            plays_today: plays_today as u32,
            backup_short: self.backup_shown(),
        })
    }

    /// A live "Wrapped" for `period` (local calendar, weeks from Monday), as of `now_ms`. Every artist on a track gets
    /// its minutes; rankings go by minutes, then plays, then name.
    pub fn stats(&self, period: StatsPeriod, now_ms: u64) -> anyhow::Result<Stats> {
        const TOP: i64 = 50;
        // the whole log: every artist ever played (at most this many), so a Client can tell who is new to you (D106)
        let artists = if period == StatsPeriod::All { 5_000 } else { TOP };
        let today = local_day(now_ms);
        let first_logged: Option<i64> = self.db.query_row("SELECT MIN(day) FROM plays", [], |r| r.get(0))?;
        let from = period_start(period, today, first_logged.unwrap_or(today));
        let range = params![from, today];
        let mins = |ms: i64| ((ms + 30_000) / 60_000) as u32;
        let (ms, plays): (i64, i64) = self.db.query_row("SELECT COALESCE(SUM(played_ms), 0), COUNT(*) FROM plays WHERE day BETWEEN ?1 AND ?2", range, |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut by_hour = vec![0i64; 24];
        let mut q = self.db.prepare("SELECT started_ms, played_ms FROM plays WHERE day BETWEEN ?1 AND ?2")?;
        for r in q.query_map(range, |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))? {
            let (start, played) = r?;
            by_hour[local_hour(start as u64) as usize] += played;
        }
        let mut q = self.db.prepare("SELECT DISTINCT day FROM plays WHERE day <= ?1 ORDER BY day DESC")?;
        let all_days: Vec<i64> = q.query_map([today], |r| r.get(0))?.collect::<Result<_, _>>()?;
        let in_period: Vec<i64> = all_days.iter().rev().copied().filter(|d| *d >= from).collect();
        let row = |r: &rusqlite::Row| -> rusqlite::Result<StatsRow> {
            Ok(StatsRow {
                name: r.get(0)?,
                uri: r.get(1)?,
                track_uri: r.get(2)?,
                subtitle: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                minutes: mins(r.get(4)?),
                plays: r.get::<_, i64>(5)? as u32,
                all_time_plays: r.get::<_, i64>(6)? as u32,
            })
        };
        let top = |sql: &str, most: i64| -> anyhow::Result<Vec<StatsRow>> {
            let mut q = self.db.prepare(sql)?;
            Ok(q.query_map(params![from, today, most], row)?.collect::<Result<_, _>>()?)
        };
        let top_artists = top(
            "SELECT a.value, MAX(json_extract(p.artist_uris, '$[' || a.key || ']')), MAX(p.track_uri), NULL, SUM(p.played_ms) AS ms, COUNT(*) AS n, 0
             FROM plays p, json_each(p.artists) a WHERE p.day BETWEEN ?1 AND ?2 GROUP BY a.value ORDER BY ms DESC, n DESC, 1 LIMIT ?3",
            artists,
        )?;
        let top_tracks = top(
            "SELECT MAX(p.name), p.track_uri, p.track_uri, json_extract(MAX(p.artists), '$[0]'), SUM(p.played_ms) AS ms, COUNT(*) AS n,
                    (SELECT COUNT(*) FROM plays q WHERE q.track_uri = p.track_uri)
             FROM plays p WHERE p.day BETWEEN ?1 AND ?2 GROUP BY p.track_uri ORDER BY ms DESC, n DESC, 1 LIMIT ?3",
            TOP,
        )?;
        let top_albums = top(
            "SELECT p.album, MAX(p.album_uri), MAX(p.track_uri), json_extract(p.artists, '$[0]') AS artist, SUM(p.played_ms) AS ms, COUNT(*) AS n, 0
             FROM plays p WHERE p.day BETWEEN ?1 AND ?2 AND COALESCE(p.album, '') != '' GROUP BY p.album, artist ORDER BY ms DESC, n DESC, 1 LIMIT ?3",
            TOP,
        )?;
        Ok(Stats {
            period,
            from_day: from,
            to_day: today,
            minutes: mins(ms),
            plays: plays as u32,
            streak_days: streak(&all_days, today),
            longest_streak_days: longest_run(&in_period),
            by_hour: by_hour.into_iter().map(mins).collect(),
            top_artists,
            top_tracks,
            top_albums,
        })
    }

    /// Tracks whose plays lack album or artist links (logged before #35), at most `n`: to look up and `backfill`.
    pub fn unlinked_tracks(&self, n: usize) -> anyhow::Result<Vec<String>> {
        let mut q = self.db.prepare("SELECT DISTINCT track_uri FROM plays WHERE (album_uri IS NULL OR artist_uris IS NULL) AND track_uri LIKE 'spotify:track:%' LIMIT ?1")?;
        Ok(q.query_map([n as i64], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    /// Give older plays the links of their tracks, as the Catalogue described them. Returns how many plays changed.
    pub fn backfill(&self, items: &[Item]) -> anyhow::Result<usize> {
        let mut changed = 0;
        for i in items.iter().filter(|i| i.album_uri.is_some() || !i.artist_uris.is_empty()) {
            let artists = (!i.artist_uris.is_empty()).then(|| serde_json::to_string(&i.artist_uris)).transpose()?;
            changed += self.db.execute(
                "UPDATE plays SET album_uri = COALESCE(album_uri, ?1), artist_uris = COALESCE(artist_uris, ?2)
                 WHERE track_uri = ?3 AND (album_uri IS NULL OR artist_uris IS NULL)",
                params![i.album_uri, artists, i.uri],
            )?;
        }
        Ok(changed)
    }

    fn plays_json(&self) -> anyhow::Result<Vec<Value>> {
        let mut q = self.db.prepare("SELECT started_ms, track_uri, name, artists, album, context_uri, duration_ms, played_ms, device, album_uri, artist_uris FROM plays ORDER BY started_ms")?;
        let rows = q.query_map([], |r| {
            Ok(json!({
                "started_ms": r.get::<_, i64>(0)?,
                "track_uri": r.get::<_, String>(1)?,
                "name": r.get::<_, String>(2)?,
                "artists": serde_json::from_str::<Value>(&r.get::<_, String>(3)?).unwrap_or(Value::Null),
                "album": r.get::<_, Option<String>>(4)?,
                "context_uri": r.get::<_, Option<String>>(5)?,
                "duration_ms": r.get::<_, i64>(6)?,
                "played_ms": r.get::<_, i64>(7)?,
                "device": r.get::<_, String>(8)?,
                "album_uri": r.get::<_, Option<String>>(9)?,
                "artist_uris": r.get::<_, Option<String>>(10)?.and_then(|s| serde_json::from_str::<Value>(&s).ok()),
            }))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ── backups ───────────────────────────────────────────────────────

    fn backups_dir(&self) -> anyhow::Result<PathBuf> {
        let d = self.dir.join(BACKUPS);
        std::fs::create_dir_all(&d)?;
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
        Ok(d)
    }

    /// Backups on disk, oldest first: (day, path).
    fn backups(&self) -> Vec<(i64, PathBuf)> {
        let mut v: Vec<(i64, PathBuf)> = std::fs::read_dir(self.dir.join(BACKUPS))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let date = name.strip_prefix("library-")?.strip_suffix(".json")?;
                Some((parse_date(date)?, e.path()))
            })
            .collect();
        v.sort();
        v
    }

    /// The newest backup, and when it was written (Unix ms).
    pub fn latest_backup(&self) -> Option<(u64, Value)> {
        let (_, path) = self.backups().pop()?;
        let at = std::fs::metadata(&path).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
        Some((at, serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?))
    }

    /// Write today's backup (replacing one already taken today), then drop the ones retention doesn't keep.
    pub fn write_backup(&mut self, now_ms: u64, backup: &Value) -> anyhow::Result<PathBuf> {
        let today = local_day(now_ms);
        let path = self.backups_dir()?.join(format!("library-{}.json", date(today)));
        write_private(&path, &serde_json::to_vec_pretty(backup)?)?;
        self.note_backup(backup);
        let days: Vec<i64> = self.backups().iter().map(|(d, _)| *d).collect();
        let keep = retained(&days, today);
        for (d, p) in self.backups() {
            if !keep.contains(&d) {
                let _ = std::fs::remove_file(p);
            }
        }
        Ok(path)
    }

    /// Learn what came back short in the newest backup `b`, and for which account (a backup from before #144 names
    /// none, so says nothing). The demo log never does (D90). Whether the summary changed.
    pub fn note_backup(&mut self, b: &Value) -> bool {
        if self.demo {
            return false;
        }
        let before = self.backup_shown();
        self.backup_short = b["account"].as_str().zip(crate::backup::short_lists(b)).map(|(a, s)| (a.to_string(), s));
        before != self.backup_shown()
    }

    /// The account logged in now (`None`: logged out). Whether the summary changed.
    pub fn set_account(&mut self, account: Option<String>) -> bool {
        let before = self.backup_shown();
        self.account = account;
        before != self.backup_shown()
    }

    /// What the summary says about the newest backup: only when it is the logged-in account's.
    fn backup_shown(&self) -> Option<singularity_proto::BackupShort> {
        self.backup_short.as_ref().filter(|(a, _)| self.account.as_ref() == Some(a)).map(|(_, b)| b.clone())
    }

    // ── export / delete ───────────────────────────────────────────────

    /// The whole log and the latest backup in one file in `to` (normally the Downloads folder).
    pub fn export(&self, to: &Path, now_ms: u64) -> anyhow::Result<PathBuf> {
        let doc = json!({
            "exported_ms": now_ms,
            "plays": self.plays_json()?,
            // (the demo log's export holds no library backup: those are the real account's)
            "library_backup": if self.demo { None } else { self.latest_backup().map(|(_, v)| v) },
        });
        std::fs::create_dir_all(to)?;
        let path = to.join(format!("singularity-listening-{}.json", date(local_day(now_ms))));
        write_private(&path, &serde_json::to_vec_pretty(&doc)?)?;
        Ok(path)
    }

    /// Forget every play and remove every backup.
    pub fn delete_all(&mut self) -> anyhow::Result<()> {
        self.db.execute("DELETE FROM plays", [])?;
        // free the pages too, so nothing lingers in the file
        self.db.execute_batch("VACUUM")?;
        if self.demo {
            return Ok(());
        }
        self.backup_short = None;
        match std::fs::remove_dir_all(self.dir.join(BACKUPS)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

/// Write `data` to `path` with owner-only permissions, atomically (a fresh temp file + rename; a crash mid-write
/// leaves the old file, and a temp file `.<name>.<pid>.<suffix>.tmp` beside it). The folder must exist.
///
/// The temp name is random and created with `create_new` (which refuses an existing path, a symlink included): in a
/// shared folder such as the Downloads folder a predictable `<name>.tmp` could be planted by another local user as a
/// symlink to a file of ours, and a plain `open` would follow it (S2). `rename` replaces a link at the final name
/// itself, never its target. The folder is synced after the rename, so the new name survives a power cut too.
pub(crate) fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::ErrorKind;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "export".into());
    let (tmp, mut f) = loop {
        let candidate = dir.join(format!(".{name}.{}.{}.tmp", std::process::id(), temp_suffix()));
        match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&candidate) {
            Ok(f) => break (candidate, f),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    };
    let written = (|| {
        f.write_all(data)?;
        f.sync_all()?;
        // a file an older build copied in with loose permissions comes out owner-only too
        f.set_permissions(std::fs::Permissions::from_mode(0o600))
    })();
    drop(f);
    match written.and_then(|_| std::fs::rename(&tmp, path)) {
        Ok(()) => {
            // (the file is in place either way: a folder that can't be synced, on some filesystems, isn't a failure)
            let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// A suffix for a temp name: the clock's nanoseconds and a counter, enough that two writers can't collide.
fn temp_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
    nanos.rotate_left(16) ^ COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// The Downloads folder: `$XDG_DOWNLOAD_DIR`, else `user-dirs.dirs`, else `~/Downloads` (or home if that's missing).
pub fn downloads_dir() -> anyhow::Result<PathBuf> {
    Ok(singularity_config::app_folders::AppFolders::from_env()?.downloads()?)
}

// ── what counts as a play ─────────────────────────────────────────────

/// Follows playback and says when a track has been played: at least 30 s of it (half, if it's shorter), logged
/// when the track changes or playback stops.
#[derive(Default)]
pub struct Recorder {
    cur: Option<Current>,
}

struct Current {
    item: Item,
    context_uri: Option<String>,
    device: String,
    started_ms: u64,
    played_ms: u64,
    /// playing since (Unix ms); None while paused
    since: Option<u64>,
    /// the position anchor of the last state seen (position at timestamp, advancing at speed), to spot the same track
    /// starting over
    position_ms: u64,
    timestamp_ms: u64,
    speed: f32,
}

/// How far behind its own progress a state's position may be before it means the track jumped back: Soloist's reports
/// can lag by a second or so.
const RESTART_TOLERANCE_MS: u64 = 5_000;

/// A jump back counts as the track starting over (repeat one, a replay, a seek to the start) only when it lands within
/// this much of the start; a seek back to hear a part again is still the same play.
const RESTART_NEAR_START_MS: u64 = 20_000;

/// Did `s` go back to the start of the same track (near its start, not just behind)? Only a state with a later timestamp can say so (an out-of-order
/// one, or one without a position anchor as some Engines send, says nothing about the track). The position the last
/// state implies at `s`'s timestamp is compared with the position `s` actually reports.
fn restarted(c: &Current, s: &PlaybackState) -> bool {
    if s.timestamp_ms <= c.timestamp_ms {
        return false;
    }
    let elapsed = (s.timestamp_ms - c.timestamp_ms) as f64 * c.speed as f64;
    let expected = c.position_ms as f64 + elapsed.max(0.0);
    s.position_ms <= RESTART_NEAR_START_MS && (s.position_ms as f64) + RESTART_TOLERANCE_MS as f64 + 1.0 < expected
}

impl Recorder {
    pub fn observe(&mut self, s: &PlaybackState, device: &str, now_ms: u64) -> Option<Play> {
        if let Some(c) = self.cur.as_mut()
            && let Some(t) = c.since.take()
        {
            c.played_ms += now_ms.saturating_sub(t);
        }
        let same = matches!((&self.cur, &s.item), (Some(c), Some(i)) if c.item.uri == i.uri) && s.status != PlayStatus::Idle;
        // the same track again, back near its start and well behind its progress: it started over (repeat one, a
        // replay, a seek to the start), so the run so far is one play and this is the next
        let again = same && self.cur.as_ref().is_some_and(|c| restarted(c, s));
        if same && !again {
            let c = self.cur.as_mut().expect("same track");
            c.since = (s.status == PlayStatus::Playing).then_some(now_ms);
            c.position_ms = s.position_ms;
            c.timestamp_ms = s.timestamp_ms;
            c.speed = s.speed;
            return None;
        }
        let done = self.cur.take().and_then(Current::finish);
        if let Some(item) = s.item.clone().filter(|_| s.status != PlayStatus::Idle) {
            self.cur = Some(Current {
                item,
                context_uri: s.context_uri.clone(),
                device: device.into(),
                started_ms: now_ms,
                played_ms: 0,
                since: (s.status == PlayStatus::Playing).then_some(now_ms),
                position_ms: s.position_ms,
                timestamp_ms: s.timestamp_ms,
                speed: s.speed,
            });
        }
        done
    }
}

impl Current {
    fn finish(self) -> Option<Play> {
        let d = self.item.duration_ms;
        let played = if d > 0 { self.played_ms.min(d) } else { self.played_ms };
        let needed = if d > 0 { (d / 2).min(30_000) } else { 30_000 };
        (played >= needed).then_some(Play { started_ms: self.started_ms, item: self.item, context_uri: self.context_uri, played_ms: played, device: self.device })
    }
}

// ── calendar (local days, no time-zone crate) ─────────────────────────

/// The local calendar day of a Unix-ms instant, as days since 1970-01-01.
pub fn local_day(ms: u64) -> i64 {
    let secs = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r only writes the tm we pass
    let off = if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() { 0 } else { tm.tm_gmtoff };
    (secs as i64 + off).div_euclid(86_400)
}

/// 0 = Monday (1970-01-01 was a Thursday).
pub fn weekday(day: i64) -> u8 {
    (day + 3).rem_euclid(7) as u8
}

/// Days since 1970-01-01 → (year, month, day). (H. Hinnant's algorithm.)
pub fn civil(day: i64) -> (i64, u32, u32) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn date(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

fn parse_date(s: &str) -> Option<i64> {
    let mut it = s.split('-');
    let (y, m, d) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    Some(days_from_civil(y, m, d))
}

/// The SQLite file `name` in `dir` and its journals, wherever there are any.
fn remove_files(dir: &Path, name: &str) -> anyhow::Result<()> {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        match std::fs::remove_file(dir.join(format!("{name}{suffix}"))) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(())
}

/// The plays table as this build has it.
fn schema(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS plays (
            id INTEGER PRIMARY KEY,
            started_ms INTEGER NOT NULL,
            day INTEGER NOT NULL,
            track_uri TEXT NOT NULL,
            name TEXT NOT NULL,
            artists TEXT NOT NULL,
            album TEXT,
            context_uri TEXT,
            duration_ms INTEGER NOT NULL,
            played_ms INTEGER NOT NULL,
            device TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS plays_day ON plays(day);",
    )?;
    migrate(db)
}

/// The log's schema: 1 (#23); 2 adds album and artist links and an index for per-track counts (#35). Each step runs
/// once, in place, keeping every row.
fn migrate(db: &Connection) -> rusqlite::Result<()> {
    let v: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if v < 2 {
        db.execute_batch(
            "BEGIN;
             ALTER TABLE plays ADD COLUMN album_uri TEXT;
             ALTER TABLE plays ADD COLUMN artist_uris TEXT;
             CREATE INDEX IF NOT EXISTS plays_track ON plays(track_uri);
             PRAGMA user_version = 2;
             COMMIT;",
        )?;
    }
    Ok(())
}

/// The first local day of `period` around `today` (all time: the first day in the log).
pub fn period_start(period: StatsPeriod, today: i64, first_logged: i64) -> i64 {
    let (y, m, _) = civil(today);
    match period {
        StatsPeriod::Week => today - weekday(today) as i64,
        StatsPeriod::Month => days_from_civil(y, m, 1),
        StatsPeriod::Year => days_from_civil(y, 1, 1),
        StatsPeriod::All => first_logged.min(today),
    }
}

/// The local hour (0–23) of a Unix-ms instant.
pub fn local_hour(ms: u64) -> u8 {
    let secs = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r only writes the tm we pass
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() { 0 } else { tm.tm_hour as u8 }
}

/// The longest run of consecutive days. `days`: oldest first, distinct.
fn longest_run(days: &[i64]) -> u32 {
    let (mut best, mut run) = (0u32, 0u32);
    for (i, d) in days.iter().enumerate() {
        run = if i > 0 && *d == days[i - 1] + 1 { run + 1 } else { 1 };
        best = best.max(run);
    }
    best
}

/// Days in a row with listening, ending today, or yesterday when nothing has played yet today. `days`: newest first.
fn streak(days: &[i64], today: i64) -> u32 {
    let Some(&first) = days.first().filter(|d| **d >= today - 1) else { return 0 };
    days.iter().enumerate().take_while(|(i, d)| **d == first - *i as i64).count() as u32
}

/// Which backup days to keep: the last `KEEP_DAYS` days, plus the first backup of each of the last `KEEP_MONTHS`
/// months. `days`: any order.
fn retained(days: &[i64], today: i64) -> Vec<i64> {
    let (ty, tm, _) = civil(today);
    let month_no = |d: i64| {
        let (y, m, _) = civil(d);
        y * 12 + m as i64
    };
    let now = ty * 12 + tm as i64;
    let mut sorted = days.to_vec();
    sorted.sort();
    let mut keep = vec![];
    let mut months = std::collections::HashSet::new();
    for d in sorted {
        let first_of_month = months.insert(month_no(d));
        if d > today - KEEP_DAYS || (first_of_month && now - month_no(d) < KEEP_MONTHS) {
            keep.push(d);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(uri: &str, ms: u64) -> Item {
        Item { uri: uri.into(), name: uri.into(), artists: vec!["A".into()], duration_ms: ms, ..Default::default() }
    }

    fn state(status: PlayStatus, uri: Option<&str>, ms: u64) -> PlaybackState {
        PlaybackState { status, item: uri.map(|u| item(u, ms)), ..Default::default() }
    }

    #[test]
    fn a_play_counts_after_30_s_or_half_a_short_track() {
        let mut r = Recorder::default();
        assert_eq!(r.observe(&state(PlayStatus::Playing, Some("a"), 200_000), "here", 0), None);
        // 29 s of a, then b: not a play
        let p = r.observe(&state(PlayStatus::Playing, Some("b"), 40_000), "here", 29_000);
        assert_eq!(p, None);
        // 20 s of a 40 s track: half of it, so it counts, logged when playback stops
        let p = r.observe(&state(PlayStatus::Idle, None, 0), "here", 49_000).expect("half of a short track");
        assert_eq!((p.item.uri.as_str(), p.played_ms, p.started_ms), ("b", 20_000, 29_000));
    }

    #[test]
    fn paused_time_does_not_count_and_the_device_is_kept() {
        let mut r = Recorder::default();
        r.observe(&state(PlayStatus::Playing, Some("a"), 200_000), "Kitchen", 0);
        r.observe(&state(PlayStatus::Paused, Some("a"), 200_000), "Kitchen", 20_000);
        // paused for an hour, then 15 s more
        r.observe(&state(PlayStatus::Playing, Some("a"), 200_000), "Kitchen", 3_620_000);
        let p = r.observe(&state(PlayStatus::Playing, Some("b"), 200_000), "Kitchen", 3_635_000).unwrap();
        assert_eq!((p.played_ms, p.device.as_str()), (35_000, "Kitchen"));
    }

    #[test]
    fn calendar_round_trips_and_knows_weekdays() {
        for d in [-1000, 0, 59, 365, 11_016, 20_744, 30_000] {
            let (y, m, dd) = civil(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        assert_eq!(civil(20_744), (2026, 10, 18));
        assert_eq!(weekday(20_744), 6, "2026-10-18 is a Sunday");
        assert_eq!(parse_date("2026-10-18"), Some(20_744));
    }

    #[test]
    fn streaks_end_today_or_yesterday() {
        assert_eq!(streak(&[10, 9, 8, 6], 10), 3);
        assert_eq!(streak(&[9, 8], 10), 2, "nothing yet today keeps yesterday's streak");
        assert_eq!(streak(&[8, 7], 10), 0);
        assert_eq!(streak(&[], 10), 0);
    }

    #[test]
    fn retention_keeps_two_weeks_and_monthly_firsts_for_a_year() {
        let today = days_from_civil(2026, 10, 18);
        let all: Vec<i64> = (today - 500..=today).collect();
        let keep = retained(&all, today);
        assert!((today - 13..=today).all(|d| keep.contains(&d)));
        assert!(!keep.contains(&(today - 14)));
        for (y, m) in [(2026, 9), (2026, 1), (2025, 11)] {
            assert!(keep.contains(&days_from_civil(y, m, 1)), "{y}-{m}");
            assert!(!keep.contains(&days_from_civil(y, m, 2)));
        }
        assert!(!keep.contains(&days_from_civil(2025, 10, 1)), "a year ago is gone");
        assert_eq!(keep.len(), 14 + 12, "two weeks, and the 1st of November 2025 … October 2026");
    }

    /// Local noon of local day `d` (any zone within ±11 h of UTC).
    fn noon(d: i64) -> u64 {
        (d * 86_400_000 + 12 * 3_600_000) as u64
    }

    fn play(store: &mut Store, at: u64, track: &str, artists: &[&str], album: &str, mins: u64) {
        let it = Item {
            uri: format!("spotify:track:{track}"),
            name: format!("Song {track}"),
            artists: artists.iter().map(|a| a.to_string()).collect(),
            artist_uris: artists.iter().map(|a| format!("spotify:artist:{}", a.replace(' ', ""))).collect(),
            album: Some(album.into()),
            album_uri: Some(format!("spotify:album:{}", album.replace(' ', ""))),
            duration_ms: 3_600_000,
            ..Default::default()
        };
        store.record(&Play { started_ms: at, item: it, context_uri: None, played_ms: mins * 60_000, device: "here".into() }).unwrap();
    }

    #[test]
    fn stats_rank_by_minutes_in_calendar_periods() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        // a Wednesday: the week started two days ago
        let today = days_from_civil(2026, 10, 14);
        assert_eq!(weekday(today), 2);
        let now = noon(today);
        play(&mut store, noon(today), "a", &["Nova Drift"], "Orbits", 10);
        play(&mut store, noon(today - 1), "a", &["Nova Drift"], "Orbits", 10);
        // a duet: both artists get its minutes
        play(&mut store, noon(today - 2), "b", &["Mira Vale", "Nova Drift"], "Duets", 25);
        // last Sunday: the month and year, not the week
        play(&mut store, noon(today - 3), "c", &["Glass Harbour"], "Tides", 60);
        // last year
        play(&mut store, noon(days_from_civil(2025, 12, 31)), "c", &["Glass Harbour"], "Tides", 40);

        let w = store.stats(StatsPeriod::Week, now).unwrap();
        assert_eq!((w.from_day, w.to_day, w.minutes, w.plays), (today - 2, today, 45, 3));
        let names = |r: &[StatsRow]| r.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&w.top_artists), ["Nova Drift", "Mira Vale"], "45 min vs 25");
        assert_eq!(w.top_artists[0].plays, 3);
        assert_eq!(w.top_artists[0].uri.as_deref(), Some("spotify:artist:NovaDrift"));
        assert_eq!(names(&w.top_tracks), ["Song b", "Song a"], "25 min beats 20");
        assert_eq!((w.top_tracks[1].plays, w.top_tracks[1].subtitle.as_str()), (2, "Nova Drift"));
        assert_eq!(names(&w.top_albums), ["Duets", "Orbits"]);
        assert_eq!(w.top_albums[0].uri.as_deref(), Some("spotify:album:Duets"));
        assert_eq!(w.by_hour.len(), 24);
        assert_eq!(w.by_hour.iter().sum::<u32>(), 45);
        assert_eq!((w.streak_days, w.longest_streak_days), (4, 3));

        let m = store.stats(StatsPeriod::Month, now).unwrap();
        assert_eq!((m.from_day, m.top_artists[0].name.as_str()), (days_from_civil(2026, 10, 1), "Glass Harbour"));
        let y = store.stats(StatsPeriod::Year, now).unwrap();
        assert_eq!(y.minutes, 105);
        let all = store.stats(StatsPeriod::All, now).unwrap();
        assert_eq!((all.minutes, all.from_day), (145, days_from_civil(2025, 12, 31)));
        let c = all.top_tracks.iter().find(|t| t.track_uri == "spotify:track:c").unwrap();
        assert_eq!((c.plays, c.all_time_plays), (2, 2));
        assert_eq!(y.top_tracks.iter().find(|t| t.track_uri == "spotify:track:c").unwrap().all_time_plays, 2, "played N times counts the whole log");

        // an empty log: zeros, no rows
        let empty = Store::open(&dir.path().join("e")).unwrap().stats(StatsPeriod::Week, now).unwrap();
        assert_eq!((empty.minutes, empty.top_tracks.len(), empty.from_day), (0, 0, today - 2));
    }

    #[test]
    fn an_old_log_migrates_in_place_and_keeps_every_row() {
        let dir = tempfile::tempdir().unwrap();
        {
            // schema 1, as #23 wrote it
            let db = Connection::open(dir.path().join(DB)).unwrap();
            db.execute_batch(
                "CREATE TABLE plays (id INTEGER PRIMARY KEY, started_ms INTEGER NOT NULL, day INTEGER NOT NULL, track_uri TEXT NOT NULL,
                   name TEXT NOT NULL, artists TEXT NOT NULL, album TEXT, context_uri TEXT, duration_ms INTEGER NOT NULL,
                   played_ms INTEGER NOT NULL, device TEXT NOT NULL);
                 CREATE INDEX plays_day ON plays(day);
                 PRAGMA user_version = 1;
                 INSERT INTO plays VALUES (1, 1792000000000, 20740, 'spotify:track:old', 'Old', '[\"Nova Drift\"]', 'Orbits', NULL, 200000, 120000, 'here');",
            )
            .unwrap();
        }
        let store = Store::open(dir.path()).unwrap();
        let v: i64 = store.db.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
        assert_eq!(v, 2);
        let all = store.stats(StatsPeriod::All, 1_792_000_000_000).unwrap();
        assert_eq!(all.plays, 1);
        // no links in old rows: the track is there to find them through
        assert_eq!((all.top_artists[0].uri.clone(), all.top_artists[0].track_uri.as_str()), (None, "spotify:track:old"));
        assert_eq!(all.top_albums[0].uri, None);
        // the Catalogue's description fills the links in, once
        assert_eq!(store.unlinked_tracks(20).unwrap(), ["spotify:track:old"]);
        let described = Item { uri: "spotify:track:old".into(), artist_uris: vec!["spotify:artist:nova".into()], album_uri: Some("spotify:album:orbits".into()), ..Default::default() };
        assert_eq!(store.backfill(std::slice::from_ref(&described)).unwrap(), 1);
        assert_eq!(store.backfill(&[described]).unwrap(), 0);
        let all = store.stats(StatsPeriod::All, 1_792_000_000_000).unwrap();
        assert_eq!((all.top_artists[0].uri.as_deref(), all.top_albums[0].uri.as_deref()), (Some("spotify:artist:nova"), Some("spotify:album:orbits")));
        assert!(store.unlinked_tracks(20).unwrap().is_empty());
        // opening again doesn't migrate twice
        drop(store);
        assert!(Store::open(dir.path()).is_ok());
    }

    /// S2: `export` writes `<name>.tmp` in the Downloads folder and follows it if it is a symlink. A shared
    /// Downloads folder lets another local user point that name at a file of ours: the export then truncates and
    /// overwrites it. (Remove the ignore to watch it fail.)
    #[test]
    fn export_does_not_follow_a_planted_temp_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("store")).unwrap();
        let now = 1_792_000_000_000u64;
        let out = dir.path().join("downloads");
        std::fs::create_dir_all(&out).unwrap();
        let victim = out.join("victim");
        std::fs::write(&victim, "not to be touched").unwrap();
        let tmp = out.join(format!("singularity-listening-{}.tmp", date(local_day(now))));
        std::os::unix::fs::symlink(&victim, &tmp).unwrap();
        let _ = store.export(&out, now);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "not to be touched", "the export followed a symlink planted in the Downloads folder");
    }

    #[test]
    fn the_store_sums_up_exports_and_deletes_with_private_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let now = 1_792_000_000_000u64; // 2026-10-14
        let day = 86_400_000;
        for (i, (back, artist, mins)) in [(0, "Nova Drift", 30), (1, "Nova Drift", 20), (1, "Mira Vale", 10), (3, "Mira Vale", 5)].into_iter().enumerate() {
            let mut it = item(&format!("spotify:track:{i}"), 3_600_000);
            it.artists = vec![artist.into()];
            store.record(&Play { started_ms: now - back * day, item: it, context_uri: None, played_ms: mins * 60_000, device: "here".into() }).unwrap();
        }
        let s = store.summary(now).unwrap();
        assert_eq!(s.minutes.len(), LISTENING_DAYS);
        assert_eq!(&s.minutes[LISTENING_DAYS - 4..], &[5, 0, 30, 30]);
        assert_eq!((s.top_artist.as_deref(), s.streak_days, s.plays, s.plays_today), (Some("Nova Drift"), 2, 4, 1));
        assert!((s.hours_this_year - 65.0 / 60.0).abs() < 1e-4);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join(DB)), 0o600);

        let b = store.write_backup(now, &json!({ "liked": [] })).unwrap();
        assert_eq!((mode(&b), mode(b.parent().unwrap())), (0o600, 0o700));
        let out = dir.path().join("downloads");
        let e = store.export(&out, now).unwrap();
        assert_eq!(mode(&e), 0o600);
        let doc: Value = serde_json::from_slice(&std::fs::read(&e).unwrap()).unwrap();
        assert_eq!(doc["plays"].as_array().unwrap().len(), 4);
        assert_eq!(doc["library_backup"], json!({ "liked": [] }));

        store.delete_all().unwrap();
        let s = store.summary(now).unwrap();
        assert_eq!((s.plays, s.minutes.iter().sum::<u32>()), (0, 0));
        assert!(store.latest_backup().is_none() && !dir.path().join(BACKUPS).exists());
    }

    #[test]
    fn the_summary_speaks_of_the_logged_in_accounts_newest_backup_only() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let now = 1_792_000_000_000u64;
        let short = json!({ "account": "me", "liked": [], "liked_incomplete": "only 0 of its 2 tracks came back",
            "playlists": [{ "uri": "spotify:playlist:a", "tracks": [], "short": { "incomplete": "x" } }, { "uri": "spotify:playlist:b", "tracks": [] }] });
        let want = Some(singularity_proto::BackupShort { lists: 2, kept: 1 });
        // logged out: nothing, even about a short backup
        store.write_backup(now, &short).unwrap();
        assert_eq!(store.summary(now).unwrap().backup_short, None);
        // its account logs in: the line; another account: none
        assert!(store.set_account(Some("me".into())));
        assert_eq!(store.summary(now).unwrap().backup_short, want);
        assert!(store.set_account(Some("someone".into())));
        assert_eq!(store.summary(now).unwrap().backup_short, None);
        assert!(!store.set_account(None));
        // opening reads no backup (that's the backup task's, off the start path): nothing until it's noted
        let mut later = Store::open(dir.path()).unwrap();
        later.set_account(Some("me".into()));
        assert_eq!(later.summary(now).unwrap().backup_short, None);
        assert!(later.note_backup(&later.latest_backup().unwrap().1));
        assert_eq!(later.summary(now).unwrap().backup_short, want);
        // a backup from before #144 names no account: nothing
        let mut unnamed = short.clone();
        unnamed.as_object_mut().unwrap().remove("account");
        assert!(later.note_backup(&unnamed));
        assert_eq!(later.summary(now).unwrap().backup_short, None);
        // the demo log never says
        let mut demo = Store::open_demo(dir.path()).unwrap();
        demo.set_account(Some("me".into()));
        assert!(!demo.note_backup(&short));
        assert_eq!(demo.summary(now).unwrap().backup_short, None);
        // a whole one the next day: nothing to say; nor after a delete
        later.write_backup(now, &short).unwrap();
        later.write_backup(now + 86_400_000, &json!({ "account": "me", "liked": [], "playlists": [] })).unwrap();
        assert_eq!(later.summary(now).unwrap().backup_short, None);
        later.write_backup(now + 2 * 86_400_000, &short).unwrap();
        later.delete_all().unwrap();
        assert_eq!(later.summary(now).unwrap().backup_short, None);
    }

    /// #167: a removed log's file is gone; it answers as empty, and the next play opens a fresh file.
    #[test]
    fn a_removed_log_leaves_no_file_until_its_next_play() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_792_000_000_000u64;
        let it = Item { uri: "spotify:track:a".into(), name: "A".into(), artists: vec!["Nova Drift".into()], duration_ms: 600_000, ..Default::default() };
        let p = Play { started_ms: now, item: it, context_uri: None, played_ms: 120_000, device: "here".into() };
        let mut demo = Store::open_demo(dir.path()).unwrap();
        demo.record(&p).unwrap();
        demo.remove().unwrap();
        assert!(!dir.path().join(DEMO_DB).exists());
        assert_eq!((demo.summary(now).unwrap().plays, demo.stats(StatsPeriod::All, now).unwrap().plays), (0, 0));
        assert!(!dir.path().join(DEMO_DB).exists(), "asking doesn't bring it back");
        demo.record(&p).unwrap();
        assert_eq!(demo.summary(now).unwrap().plays, 1);
        let mode = std::fs::metadata(dir.path().join(DEMO_DB)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(Store::open_demo(dir.path()).unwrap().summary(now).unwrap().plays, 1, "on disk");
        // a Daemon that couldn't open the demo log removes it by its path, beside the real one
        drop(demo);
        Store::open(dir.path()).unwrap().remove_demo_files().unwrap();
        assert!(!dir.path().join(DEMO_DB).exists() && dir.path().join(DB).exists());
    }
}
