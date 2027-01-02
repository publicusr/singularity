//! The real Catalogue at its own interface (D78), `CatCmd` in and `CatEvent` out, over a fixtures adapter for the
//! query port. It runs logged out of Spotify: queries go through the port either way, and nothing else is reached.
//! What these catch: what is asked, in what order, what is kept and reused, how pages and failures come out. What
//! they can't: Spotify's real answers changing shape (the recorded fixtures stay as they were).

use super::*;
use std::sync::{Arc, Mutex};

/// How a fixture answers one query.
type Answer = Arc<dyn Fn(&str, &Value) -> anyhow::Result<Value> + Send + Sync>;

/// The query port answered from recorded fixtures by a rule, every question written down.
#[derive(Clone)]
struct Fixtures {
    answer: Answer,
    asked: Arc<Mutex<Vec<(String, Value)>>>,
    /// how long each operation takes to answer (Spotify's latency, #81)
    latency: Arc<dyn Fn(&str) -> Duration + Send + Sync>,
    /// queries out right now, and the most there have been at once
    out: Arc<std::sync::atomic::AtomicUsize>,
    most_out: Arc<std::sync::atomic::AtomicUsize>,
}

impl Fixtures {
    fn new(answer: impl Fn(&str, &Value) -> anyhow::Result<Value> + Send + Sync + 'static) -> Fixtures {
        Fixtures { answer: Arc::new(answer), asked: Default::default(), latency: Arc::new(|_| Duration::ZERO), out: Default::default(), most_out: Default::default() }
    }

    /// The same answers, each `latency(op)` late.
    fn slow(self, latency: impl Fn(&str) -> Duration + Send + Sync + 'static) -> Fixtures {
        Fixtures { latency: Arc::new(latency), ..self }
    }

    fn asked(&self, op: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|(o, _)| o == op).count()
    }

    fn most_out(&self) -> usize {
        self.most_out.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The operations asked for, in order, a search with its words.
    fn order(&self) -> Vec<String> {
        self.asked.lock().unwrap().iter().map(|(op, v)| format!("{op} {}", v["searchTerm"].as_str().unwrap_or("")).trim_end().to_string()).collect()
    }
}

impl Fetch for Fixtures {
    async fn query(&mut self, op: &str, vars: Value) -> anyhow::Result<Value> {
        use std::sync::atomic::Ordering::SeqCst;
        self.asked.lock().unwrap().push((op.into(), vars.clone()));
        let now = self.out.fetch_add(1, SeqCst) + 1;
        self.most_out.fetch_max(now, SeqCst);
        let wait = (self.latency)(op);
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        self.out.fetch_sub(1, SeqCst);
        (self.answer)(op, &vars)
    }
}

/// A library as Spotify pages it (`libraryV3`): each folder's items by its URI ("" the top level), as (kind, name);
/// a folder's URI is its name.
fn paged_library(tree: &HashMap<String, Vec<(&'static str, String)>>, vars: &Value) -> Value {
    let level = tree.get(vars["folderUri"].as_str().unwrap_or("")).cloned().unwrap_or_default();
    let (offset, limit) = (vars["offset"].as_u64().unwrap() as usize, vars["limit"].as_u64().unwrap() as usize);
    let items: Vec<Value> = level
        .iter()
        .skip(offset)
        .take(limit)
        .map(|(kind, name)| match *kind {
            "folder" => json!({ "item": { "data": { "__typename": "Folder", "name": name, "uri": name } } }),
            _ => json!({ "item": { "data": { "__typename": "Playlist", "name": name, "uri": format!("spotify:playlist:{name}") } } }),
        })
        .collect();
    json!({ "data": { "me": { "libraryV3": { "totalCount": level.len(), "items": items } } } })
}

/// The library as a walk one request at a time gives it: each folder's contents right after it.
fn walked(tree: &HashMap<String, Vec<(&'static str, String)>>, folder: &str, out: &mut Vec<String>) {
    for (kind, name) in tree.get(folder).cloned().unwrap_or_default() {
        out.push(name.clone());
        if kind == "folder" {
            walked(tree, &name, out);
        }
    }
}

/// A top level of three pages with three folders: one of two pages holding a folder, one small, one empty.
fn big_library() -> HashMap<String, Vec<(&'static str, String)>> {
    let pl = |prefix: &str, n: usize| (0..n).map(|i| ("playlist", format!("{prefix}{i}"))).collect::<Vec<_>>();
    let mut top = pl("top", 120);
    top[10] = ("folder", "spotify:folder:a".into());
    top[70] = ("folder", "spotify:folder:b".into());
    top[110] = ("folder", "spotify:folder:c".into());
    let mut a = pl("a", 60);
    a[55] = ("folder", "spotify:folder:a-inner".into());
    HashMap::from([("".into(), top), ("spotify:folder:a".into(), a), ("spotify:folder:b".into(), pl("b", 5)), ("spotify:folder:c".into(), vec![]), ("spotify:folder:a-inner".into(), pl("inner", 3))])
}

/// #81: a fresh Daemon fetched its library one request after another. The pages of a level and the folders of a
/// depth now go out together (never more than `PARALLEL`), and the sidebar comes out in the same order.
#[tokio::test]
async fn the_library_pages_and_folders_are_asked_for_together_in_the_same_order() {
    let tree = Arc::new(big_library());
    let t = tree.clone();
    let latency = Duration::from_millis(200);
    let f = Fixtures::new(move |_, vars| Ok(paged_library(&t, vars))).slow(move |_| latency);
    let (_dir, tx, mut ev) = catalogue(&f);
    let began = std::time::Instant::now();
    tx.send(CatCmd::Library).await.unwrap();
    let lib = next(&mut ev, |e| if let CatEvent::Library(l) = e { Some(l) } else { None }).await;
    let took = began.elapsed();
    let mut want = vec![];
    walked(&tree, "", &mut want);
    let got: Vec<String> = lib.items.iter().map(|i| i.name.clone()).collect();
    assert_eq!(got, want, "the same order as one request at a time");
    let inner = lib.items.iter().find(|i| i.name == "inner0").unwrap();
    assert_eq!(inner.depth, 2, "a folder's folder is one level deeper still");
    // 3 top-level pages, 2 + 1 + 1 for the folders, 1 for the folder inside one
    let asked = f.asked("libraryV3");
    assert_eq!(asked, 8);
    assert!((2..=PARALLEL).contains(&f.most_out()), "out at once: {}", f.most_out());
    // one at a time it takes 8 × latency; together, five rounds (top, its pages, the folders, a's second page, a's folder)
    eprintln!("the library: {} ms for {asked} requests of {} ms each (one at a time: {} ms)", took.as_millis(), latency.as_millis(), asked as u128 * latency.as_millis());
    assert!(took < latency * 7, "{took:?}");
}

/// #81: after a login, Home and the library are asked for at once, each sent as soon as it's in.
#[tokio::test]
async fn home_and_the_library_are_fetched_side_by_side() {
    // the top level as recorded, its folder empty
    let f = Fixtures::new(|op, vars| Ok(if op == "libraryV3" && !vars["folderUri"].is_string() { fixture("library.json") } else { json!({}) }))
        .slow(|op| Duration::from_millis(if op == "home" { 400 } else { 100 }));
    let (_dir, tx, mut ev) = catalogue(&f);
    let began = std::time::Instant::now();
    tx.send(CatCmd::HomeAndLibrary).await.unwrap();
    let mut order = vec![];
    while order.len() < 2 {
        let e = next(&mut ev, |e| match e {
            CatEvent::Home(_) => Some("home"),
            CatEvent::Library(_) => Some("library"),
            _ => None,
        })
        .await;
        order.push(e);
    }
    let took = began.elapsed();
    assert_eq!(order, ["library", "home"], "the library didn't wait for the slower Home");
    // Home 400 ms alongside the library's two requests of 100 ms each (top level, then its folder)
    eprintln!("Home and the library: {} ms (one after the other: 600 ms)", took.as_millis());
    assert!(took < Duration::from_millis(580), "{took:?}");
}

/// Spotify asking to slow down (a 429, or librespot's own limiter): the page is asked once more after a pause, and
/// a second refusal fails the library instead of asking again and again.
#[tokio::test]
async fn a_library_page_refused_for_the_rate_is_asked_once_more_after_a_pause() {
    let refusals = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    let left = refusals.clone();
    let f = Fixtures::new(move |_, vars| {
        if vars["folderUri"].is_string() {
            return Ok(json!({}));
        }
        if left.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            left.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return Err(librespot_core::Error::resource_exhausted("rate limited for at least another 3 seconds").into());
        }
        Ok(fixture("library.json"))
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    let began = std::time::Instant::now();
    tx.send(CatCmd::Library).await.unwrap();
    let lib = next(&mut ev, |e| if let CatEvent::Library(l) = e { Some(l) } else { None }).await;
    assert!(began.elapsed() >= BACKOFF, "it waited before asking again");
    assert_eq!(lib.items.len(), 5);
    assert_eq!(f.asked("libraryV3"), 3, "the top level twice, then its folder");
    // refused twice: the library fails, asked no more than that
    refusals.store(2, std::sync::atomic::Ordering::SeqCst);
    tx.send(CatCmd::Library).await.unwrap();
    let err = next(&mut ev, |e| if let CatEvent::Error(m) = e { Some(m) } else { None }).await;
    assert!(err.contains("Library unavailable"), "{err}");
    assert_eq!(f.asked("libraryV3"), 5);
}

/// Spotify's side failing (a 503) on Home: asked once more after a pause, like a 429; a request it got wrong (a 400)
/// is not asked again.
#[tokio::test]
async fn home_failing_on_spotifys_side_is_asked_once_more_and_a_bad_request_is_not() {
    let fails = Arc::new(std::sync::atomic::AtomicUsize::new(1));
    let left = fails.clone();
    let f = Fixtures::new(move |_, _| {
        if left.load(std::sync::atomic::Ordering::SeqCst) > 0 {
            left.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            return Err(librespot_core::Error::unavailable("Response status code: 503 Service Unavailable").into());
        }
        Ok(json!({}))
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    let began = std::time::Instant::now();
    tx.send(CatCmd::Home).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Home(_)).then_some(())).await;
    assert!(began.elapsed() >= BACKOFF);
    assert_eq!(f.asked("home"), 2);
    let f = Fixtures::new(|_, _| Err(librespot_core::Error::invalid_argument("Response status code: 400 Bad Request").into()));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Home).await.unwrap();
    let err = next(&mut ev, |e| if let CatEvent::Error(m) = e { Some(m) } else { None }).await;
    assert!(err.contains("Home feed unavailable"), "{err}");
    assert_eq!(f.asked("home"), 1);
}

/// #81 with #126: a search typed while the start's Home and library load is made at once, beside them, not after
/// the whole library; the library still comes, whole.
#[tokio::test]
async fn a_search_during_the_start_fetch_does_not_wait_for_it() {
    // forty pages at the top, 200 ms each, four at a time: about two seconds
    let tree = Arc::new(HashMap::from([("".to_string(), (0..2000).map(|i| ("playlist", format!("p{i}"))).collect::<Vec<_>>())]));
    let t = tree.clone();
    let f = Fixtures::new(move |op, vars| Ok(if op == "libraryV3" { paged_library(&t, vars) } else { json!({}) }))
        .slow(|op| Duration::from_millis(if op == "searchDesktop" { 0 } else { 200 }));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::HomeAndLibrary).await.unwrap();
    until_asked(&f, "libraryV3", 2).await;
    let typed = std::time::Instant::now();
    tx.send(CatCmd::Search("nova".into())).await.unwrap();
    let first = next(&mut ev, |e| match e {
        CatEvent::Search(_) => Some("search"),
        CatEvent::Library(_) => Some("library"),
        _ => None,
    })
    .await;
    assert_eq!(first, "search", "the search waited for the library");
    assert!(typed.elapsed() < Duration::from_millis(500), "{:?}", typed.elapsed());
    let lib = next(&mut ev, |e| if let CatEvent::Library(l) = e { Some(l) } else { None }).await;
    assert_eq!(lib.items.len(), 2000);
}

/// Home and the library share one gate: never more than `PARALLEL` out between them, however big the library.
#[tokio::test]
async fn home_and_a_big_library_never_have_more_than_the_gate_out() {
    // eight pages at the top: seven wanted at once after the first, beside Home
    let tree = Arc::new(HashMap::from([("".to_string(), (0..400).map(|i| ("playlist", format!("p{i}"))).collect::<Vec<_>>())]));
    let t = tree.clone();
    let f = Fixtures::new(move |op, vars| Ok(if op == "libraryV3" { paged_library(&t, vars) } else { json!({}) }))
        .slow(|op| Duration::from_millis(if op == "home" { 300 } else { 50 }));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::HomeAndLibrary).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Library(_)).then_some(())).await;
    assert_eq!(f.most_out(), PARALLEL, "Home counts against the gate too");
}

fn fixture(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()).unwrap()
}

/// Until `f` has been asked `op` at least `n` times (the work holding it is under way).
async fn until_asked(f: &Fixtures, op: &str, n: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while f.asked(op) < n {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("never asked");
}

/// A raw query as a command (it waits in browsing's queue like any other); its answer is dropped.
fn query(op: &str) -> CatCmd {
    CatCmd::Query { op: op.into(), vars: json!({}), reply: tokio::sync::oneshot::channel().0 }
}

/// Where `what` was asked, among everything asked.
fn at(order: &[String], what: &str) -> usize {
    order.iter().position(|o| o == what).unwrap_or_else(|| panic!("{what} wasn't asked: {order:?}"))
}

/// A Catalogue over `f`, in a scratch dir.
fn catalogue(f: &Fixtures) -> (tempfile::TempDir, mpsc::Sender<CatCmd>, mpsc::Receiver<CatEvent>) {
    no_real_login();
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
    let f = f.clone();
    let (tx, ev) = spawn_with(dirs, Identity::default(), move |_| f.clone());
    (dir, tx, ev)
}

/// The next event `pick` takes, skipping the rest (status changes); a test fails rather than wait for ever.
async fn next<T>(ev: &mut mpsc::Receiver<CatEvent>, pick: impl Fn(CatEvent) -> Option<T>) -> T {
    let wait = async {
        loop {
            if let Some(t) = pick(ev.recv().await.expect("the Catalogue stopped")) {
                return t;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), wait).await.expect("no such event from the Catalogue")
}

#[tokio::test]
async fn the_library_is_walked_into_its_folders() {
    let f = Fixtures::new(|op, vars| {
        assert_eq!(op, "libraryV3");
        // the top level as recorded, and an empty folder
        Ok(if vars["folderUri"].is_string() { json!({}) } else { fixture("library.json") })
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Library).await.unwrap();
    let lib = next(&mut ev, |e| if let CatEvent::Library(l) = e { Some(l) } else { None }).await;
    let kinds: Vec<&str> = lib.items.iter().map(|i| i.kind.as_str()).collect();
    assert_eq!(kinds, ["liked", "playlist", "folder", "album", "artist"]);
    assert_eq!(f.asked("libraryV3"), 2, "the top level, then the folder");
}

#[tokio::test]
async fn a_search_is_kept_and_asked_for_once() {
    let f = Fixtures::new(|op, _| {
        assert_eq!(op, "searchDesktop");
        Ok(json!({}))
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    for q in ["nova", " Nova "] {
        tx.send(CatCmd::Search(q.into())).await.unwrap();
        let r = next(&mut ev, |e| if let CatEvent::Search(r) = e { Some(r) } else { None }).await;
        assert_eq!(r.query, q, "the answer carries the words as typed");
        assert!(r.error.is_none());
    }
    assert_eq!(f.asked("searchDesktop"), 1, "matched ignoring case and outer spaces");
}

#[tokio::test]
async fn a_failed_search_is_answered_with_its_error_and_not_kept() {
    let f = Fixtures::new(|_, _| anyhow::bail!("Spotify didn't answer within 12 s"));
    let (_dir, tx, mut ev) = catalogue(&f);
    for _ in 0..2 {
        tx.send(CatCmd::Search("nova".into())).await.unwrap();
        let r = next(&mut ev, |e| if let CatEvent::Search(r) = e { Some(r) } else { None }).await;
        assert!(r.error.as_deref().is_some_and(|e| e.contains("12 s")), "{:?}", r.error);
    }
    assert_eq!(f.asked("searchDesktop"), 2, "a failure is asked again");
}

#[tokio::test]
async fn a_track_spotify_cannot_describe_fails_alone_and_is_not_asked_about_again() {
    let f = Fixtures::new(|op, vars| {
        assert_eq!(op, "getTrack");
        if vars["uri"] == "spotify:track:gone" { anyhow::bail!("404") } else { Ok(json!({})) }
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Describe(vec!["spotify:track:gone".into()])).await.unwrap();
    let failed = next(&mut ev, |e| if let CatEvent::DescribeFailed(u) = e { Some(u) } else { None }).await;
    assert_eq!(failed, ["spotify:track:gone"]);
    tx.send(CatCmd::Describe(vec!["spotify:track:gone".into()])).await.unwrap();
    let failed = next(&mut ev, |e| if let CatEvent::DescribeFailed(u) = e { Some(u) } else { None }).await;
    assert_eq!(failed, ["spotify:track:gone"], "still reported, so nothing waits on it");
    assert_eq!(f.asked("getTrack"), 1, "not asked again within DESCRIBE_RETRY");
}

#[tokio::test]
async fn a_track_list_is_sent_and_kept() {
    let f = Fixtures::new(|op, _| {
        assert_eq!(op, "fetchPlaylist");
        Ok(fixture("playlist.json"))
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    let uri = "spotify:playlist:p";
    for _ in 0..2 {
        tx.send(CatCmd::Tracks(uri.into())).await.unwrap();
        let page = next(&mut ev, |e| if let CatEvent::Tracks(p) = e { Some(p) } else { None }).await;
        assert_eq!(page.uri, uri);
        assert!(!page.tracks.is_empty());
    }
    assert_eq!(f.asked("fetchPlaylist"), 1, "the second open comes from what was kept");
}

#[tokio::test]
async fn a_long_track_list_comes_page_by_page() {
    let f = Fixtures::new(|op, _| {
        assert_eq!(op, "fetchPlaylist");
        let mut v = fixture("playlist.json");
        v["data"]["playlistV2"]["content"]["totalCount"] = json!(250);
        Ok(v)
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Tracks("spotify:playlist:p".into())).await.unwrap();
    let mut offsets = vec![];
    for _ in 0..3 {
        offsets.push(next(&mut ev, |e| if let CatEvent::Tracks(p) = e { Some(p.offset) } else { None }).await);
    }
    assert_eq!(offsets, [0, 100, 200], "each page sent as it arrives");
    let asked: Vec<u64> = f.asked.lock().unwrap().iter().map(|(_, v)| v["offset"].as_u64().unwrap()).collect();
    assert_eq!(asked, [0, 100, 200]);
}

/// #128: demo Home's quiet look at a long playlist asks for its first page only, and a failure is answered with
/// neither page, not with a toast.
#[tokio::test]
async fn a_peek_asks_for_one_page_and_fails_quietly() {
    let f = Fixtures::new(|op, v| match op {
        "fetchPlaylist" => {
            let mut v = fixture("playlist.json");
            v["data"]["playlistV2"]["content"]["totalCount"] = json!(250);
            Ok(v)
        }
        _ => anyhow::bail!("offline ({})", v["uri"]),
    });
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Peek("spotify:playlist:p".into())).await.unwrap();
    let (tracks, artist) = next(&mut ev, |e| if let CatEvent::Peeked { tracks, artist, .. } = e { Some((tracks.clone(), artist.clone())) } else { None }).await;
    let page = tracks.expect("the first page");
    assert_eq!((page.offset, page.total, artist.is_none()), (0, 250, true));
    assert_eq!(f.asked("fetchPlaylist"), 1, "one page, not the whole list");
    tx.send(CatCmd::Peek("spotify:artist:a".into())).await.unwrap();
    let got = next(&mut ev, |e| match e {
        CatEvent::Peeked { tracks, artist, .. } => Some(Some((tracks.is_none(), artist.is_none()))),
        CatEvent::Error(_) => Some(None),
        _ => None,
    })
    .await;
    assert_eq!(got, Some((true, true)), "a failure: neither, and no toast first");
}

/// While typing, only the newest search matters: the ones it replaces aren't asked for. It goes ahead of the browsing
/// work waiting (#126), and what waited runs after it, in the order it was asked for.
#[tokio::test]
async fn the_newest_search_goes_first_and_the_rest_keep_their_order() {
    let f = Fixtures::new(|op, _| Ok(if op == "libraryV3" { fixture("library.json") } else { json!({}) }));
    let (_dir, tx, mut ev) = catalogue(&f);
    // all four wait in the channel before the Catalogue reads any (this test's runtime has one thread)
    for c in [CatCmd::Tracks("spotify:playlist:p".into()), CatCmd::Search("no".into()), CatCmd::Library, CatCmd::Search("nova".into())] {
        tx.send(c).await.unwrap();
    }
    next(&mut ev, |e| matches!(e, CatEvent::Library(_)).then_some(())).await;
    assert_eq!(f.order()[..3], ["searchDesktop nova", "fetchPlaylist", "libraryV3"]);
}

/// #126: a search typed while a long track list loads is made between two of its pages, not after the last.
#[tokio::test]
async fn a_search_is_made_between_the_pages_of_a_long_track_list() {
    let f = Fixtures::new(|op, _| {
        let mut v = fixture("playlist.json");
        v["data"]["playlistV2"]["content"]["totalCount"] = json!(1000);
        Ok(if op == "searchDesktop" { json!({}) } else { v })
    })
    .slow(|_| Duration::from_millis(20));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Tracks("spotify:playlist:p".into())).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Tracks(_)).then_some(())).await;
    tx.send(CatCmd::Search("nova".into())).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Search(_)).then_some(())).await;
    let order = f.order();
    let at = order.iter().position(|o| o == "searchDesktop nova").unwrap();
    assert!(at <= 2, "the search waited for the whole list: {order:?}");
    assert!(next(&mut ev, |e| if let CatEvent::Tracks(p) = e { Some(p.offset) } else { None }).await > 0, "and the list carries on where it was");
}

/// #126: naming a whole queue (a `getTrack` each) lets a search through between two tracks.
#[tokio::test]
async fn a_search_is_made_between_the_tracks_of_a_queue_being_named() {
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(|_| Duration::from_millis(20));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Describe((0..30).map(|i| format!("spotify:track:t{i}")).collect())).await.unwrap();
    until_asked(&f, "getTrack", 1).await;
    tx.send(CatCmd::Search("nova".into())).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Search(_)).then_some(())).await;
    let order = f.order();
    assert!(at(&order, "searchDesktop nova") <= 2, "the search waited for the whole queue: {order:?}");
    next(&mut ev, |e| matches!(e, CatEvent::DescribeFailed(_)).then_some(())).await;
    assert_eq!(f.asked("getTrack"), 30, "and the queue is still named, every track");
}

/// #126: the ♥ checks a page sends (50 at a time) let a search through between two batches.
#[tokio::test]
async fn a_search_is_made_between_two_batches_of_heart_checks() {
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(|_| Duration::from_millis(20));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::CheckSaved((0..150).map(|i| format!("spotify:track:t{i}")).collect())).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Saved(_)).then_some(())).await;
    tx.send(CatCmd::Search("nova".into())).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Search(_)).then_some(())).await;
    let order = f.order();
    assert!(at(&order, "searchDesktop nova") <= 2, "the search waited for every batch: {order:?}");
    until_asked(&f, "areEntitiesInLibrary", 3).await;
}

/// #126 (review): a login or logout queued behind long work isn't jumped by a search made between two of the work's
/// requests: the search would go out on the old session. (A reconnect stands in for both here: it reaches nothing.)
#[tokio::test]
async fn a_search_never_goes_ahead_of_a_queued_session_change() {
    let f = Fixtures::new(|op, _| {
        let mut v = fixture("playlist.json");
        v["data"]["playlistV2"]["content"]["totalCount"] = json!(500);
        Ok(if op == "fetchPlaylist" { v } else { json!({}) })
    })
    .slow(|_| Duration::from_millis(20));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Tracks("spotify:playlist:p".into())).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Tracks(_)).then_some(())).await;
    tx.send(CatCmd::Reconnect).await.unwrap();
    tx.send(CatCmd::Search("nova".into())).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Search(_)).then_some(())).await;
    let order = f.order();
    assert_eq!(f.asked("fetchPlaylist"), 5, "the list finished first: {order:?}");
    assert_eq!(order.last().map(String::as_str), Some("searchDesktop nova"));
}

/// #126 (review): searches go ahead of queued work at most `SEARCHES_IN_A_ROW` times in a row; then a queued command
/// runs before the next one, so typing can't hold everything else back.
#[tokio::test]
async fn a_stream_of_searches_lets_queued_work_through() {
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(|_| Duration::from_millis(20));
    let (_dir, tx, _ev) = catalogue(&f);
    for c in [query("qA"), query("qB"), CatCmd::Search("s1".into())] {
        tx.send(c).await.unwrap();
    }
    // each next search comes while the one before is with Spotify
    type_while_searching(&f, &tx, &["s2", "s3", "s4"]).await;
    until_asked(&f, "qB", 1).await;
    let order = f.order();
    let order: Vec<&str> = order.iter().map(|o| o.strip_prefix("searchDesktop ").unwrap_or(o)).collect();
    assert_eq!(order, ["s1", "s2", "s3", "qA", "s4", "qB"]);
}

/// The words of the next `n` search answers, in the order they come.
async fn answers(ev: &mut mpsc::Receiver<CatEvent>, n: usize) -> Vec<String> {
    let mut got = vec![];
    while got.len() < n {
        got.push(next(ev, |e| if let CatEvent::Search(r) = e { Some(r.query) } else { None }).await);
    }
    got
}

/// #176, #181 (Q211): typing on while a search is with Spotify sends a search at each pause. The newest goes out at
/// once, beside the one with Spotify (it used to wait for that answer); those the user typed past meanwhile are never
/// made. Both answers come back, the older one too (the Client keeps it by its words).
#[tokio::test]
async fn the_newest_search_goes_out_beside_the_one_with_spotify() {
    let latency = Duration::from_millis(400);
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(move |_| latency);
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Search("red".into())).await.unwrap();
    until_asked(&f, "searchDesktop", 1).await;
    let typed = std::time::Instant::now();
    for q in ["red hot", "red hot chili", "red hot chili peppers"] {
        tx.send(CatCmd::Search(q.into())).await.unwrap();
    }
    until_asked(&f, "searchDesktop", 2).await;
    assert!(typed.elapsed() < latency / 2, "the newest search waited {:?} for the one with Spotify", typed.elapsed());
    let mut got = answers(&mut ev, 2).await;
    let answered = typed.elapsed();
    got.sort();
    assert_eq!(got, ["red", "red hot chili peppers"]);
    assert!(answered < latency * 3 / 2, "the newest search was answered {answered:?} after it was typed");
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(f.order(), ["searchDesktop red", "searchDesktop red hot chili peppers"], "no more requests than went out");
    assert_eq!(f.most_out(), 2);
}

/// Send each of `words` as a search `ms` after `began`; each must be asked of Spotify within `soon` of being sent.
async fn type_at(f: &Fixtures, tx: &mpsc::Sender<CatCmd>, began: std::time::Instant, words: &[(&str, u64)], soon: Duration) -> Vec<String> {
    let mut bad = vec![];
    for (q, ms) in words {
        tokio::time::sleep_until((began + Duration::from_millis(*ms)).into()).await;
        tx.send(CatCmd::Search(q.to_string())).await.unwrap();
        let asked = tokio::time::timeout(soon, async {
            while !f.order().contains(&format!("searchDesktop {q}")) {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await;
        if asked.is_err() {
            bad.push(format!("{q} wasn't asked within {soon:?} of being sent"));
        }
    }
    bad
}

/// The searches asked of Spotify, in order, without the operation's name.
fn searches(f: &Fixtures) -> Vec<String> {
    f.order().iter().map(|o| o.strip_prefix("searchDesktop ").unwrap_or(o).to_string()).collect()
}

/// #181 (Q211): each search typed while the one before it is with Spotify goes out at once, one request each, and
/// every answer comes back (Spotify takes 300 ms; each is typed while only the one before it is out).
#[tokio::test]
async fn searches_typed_one_after_another_never_wait_for_spotify() {
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(|_| Duration::from_millis(300));
    let (_dir, tx, mut ev) = catalogue(&f);
    let bad = type_at(&f, &tx, std::time::Instant::now(), &[("s1", 0), ("s2", 150), ("s3", 330), ("s4", 480)], Duration::from_millis(100)).await;
    assert!(bad.is_empty(), "{bad:?}");
    let mut got = answers(&mut ev, 4).await;
    got.sort();
    assert_eq!(got, ["s1", "s2", "s3", "s4"]);
    assert_eq!(searches(&f), ["s1", "s2", "s3", "s4"]);
    assert_eq!(f.most_out(), 2);
}

/// #181 (review): at most two searches are with Spotify at once, the one it is answering and the newest beside it.
/// Searches typed while two are out wait, the newest replacing the older (#126), and goes out when one comes back.
/// Here five typed during one slow answer make three requests (the order before #181 made two: "s1", then "s5"; with
/// no limit all five went out).
#[tokio::test]
async fn at_most_two_searches_are_with_spotify_at_once() {
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(|_| Duration::from_millis(600));
    let (_dir, tx, mut ev) = catalogue(&f);
    let began = std::time::Instant::now();
    for (q, ms) in [("s1", 0), ("s2", 100), ("s3", 200), ("s4", 300), ("s5", 400)] {
        tokio::time::sleep_until((began + Duration::from_millis(ms)).into()).await;
        tx.send(CatCmd::Search(q.into())).await.unwrap();
    }
    let mut got = answers(&mut ev, 3).await;
    got.sort();
    assert_eq!(got, ["s1", "s2", "s5"]);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(searches(&f), ["s1", "s2", "s5"]);
    assert_eq!(f.most_out(), 2);
}

/// #181 (review): words already with Spotify don't go out again (typed on and back, matched as the Daemon matches):
/// that answer is theirs too, sent once.
#[tokio::test]
async fn words_already_with_spotify_are_not_asked_again() {
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(|_| Duration::from_millis(400));
    let (_dir, tx, mut ev) = catalogue(&f);
    tx.send(CatCmd::Search("red".into())).await.unwrap();
    until_asked(&f, "searchDesktop", 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    tx.send(CatCmd::Search("Red ".into())).await.unwrap();
    assert_eq!(answers(&mut ev, 1).await, ["red"]);
    tx.send(CatCmd::Search("red hot".into())).await.unwrap();
    assert_eq!(answers(&mut ev, 1).await, ["red hot"], "no second answer for “Red ”");
    assert_eq!(searches(&f), ["red", "red hot"]);
}

/// #181 (review): Home and the library are fetched beside a search, so typing doesn't hold them back: the newest
/// search goes out at once there too, after more than `SEARCHES_IN_A_ROW` of them.
#[tokio::test]
async fn searches_during_the_start_fetch_never_wait_for_spotify() {
    let tree = Arc::new(HashMap::from([("".to_string(), (0..2000).map(|i| ("playlist", format!("p{i}"))).collect::<Vec<_>>())]));
    let t = tree.clone();
    let f = Fixtures::new(move |op, vars| Ok(if op == "libraryV3" { paged_library(&t, vars) } else { json!({}) }))
        .slow(|op| Duration::from_millis(if op == "searchDesktop" { 300 } else { 400 }));
    let (_dir, tx, _ev) = catalogue(&f);
    tx.send(CatCmd::HomeAndLibrary).await.unwrap();
    until_asked(&f, "libraryV3", 2).await;
    let words = [("s1", 0), ("s2", 150), ("s3", 330), ("s4", 480), ("s5", 660), ("s6", 810)];
    let bad = type_at(&f, &tx, std::time::Instant::now(), &words, Duration::from_millis(100)).await;
    assert!(bad.is_empty(), "{bad:?}");
}

/// Send each of `words` as a search while the one before it is with Spotify.
async fn type_while_searching(f: &Fixtures, tx: &mpsc::Sender<CatCmd>, words: &[&str]) {
    for (i, q) in words.iter().enumerate() {
        until_asked(f, "searchDesktop", i + 1).await;
        tx.send(CatCmd::Search(q.to_string())).await.unwrap();
    }
}

/// #126 (review): a lyrics lookup lets a search through before going to LRCLIB (which can take seconds). Three
/// searches have just gone ahead, so the lyrics run first and the fourth search comes in the middle of them.
#[tokio::test]
async fn a_search_is_made_before_a_lyrics_lookup_goes_to_lrclib() {
    let f = Fixtures::new(|_, _| Ok(json!({}))).slow(|_| Duration::from_millis(20));
    let (_dir, tx, mut ev) = catalogue(&f);
    // no name for the track: it is looked up (`getTrack`), finds none, and LRCLIB is never reached
    let lyrics = CatCmd::Lyrics { uri: "spotify:track:t".into(), meta: None, words: false };
    for c in [lyrics, CatCmd::Search("s1".into())] {
        tx.send(c).await.unwrap();
    }
    type_while_searching(&f, &tx, &["s2", "s3", "s4"]).await;
    next(&mut ev, |e| matches!(e, CatEvent::Lyrics(_)).then_some(())).await;
    let order = f.order();
    let order: Vec<&str> = order.iter().map(|o| o.strip_prefix("searchDesktop ").unwrap_or(o)).collect();
    assert_eq!(order, ["s1", "s2", "s3", "s4", "getTrack"]);
}

/// #8: a search waited behind Connect work in the Catalogue's one loop, here the resume after an update, which
/// retries for 6.5 s while this computer's device comes back (an Engine's own commands could wait 20 s for it).
#[tokio::test]
async fn a_search_is_answered_while_connect_is_busy() {
    let f = Fixtures::new(|_, _| Ok(json!({})));
    let (_dir, tx, mut ev) = catalogue(&f);
    let resume = crate::engine::Resume { context_uri: None, track_uri: "spotify:track:t".into(), position_ms: 0, paused: false };
    tx.send(CatCmd::Resume(resume)).await.unwrap();
    tx.send(CatCmd::Search("nova".into())).await.unwrap();
    let answered = tokio::time::timeout(Duration::from_secs(1), next(&mut ev, |e| if let CatEvent::Search(r) = e { Some(r) } else { None })).await;
    assert!(answered.is_ok(), "the search waited for Connect");
}

#[test]
fn connect_work_goes_to_connect_and_browsing_stays() {
    let resume = crate::engine::Resume { context_uri: None, track_uri: "spotify:track:t".into(), position_ms: 0, paused: false };
    let play_from = CatCmd::PlayFrom { context_uri: "spotify:playlist:p".into(), index: 0, track_uri: None };
    for c in [CatCmd::Devices, CatCmd::Transfer("d".into()), CatCmd::DeviceVolume { device: "d".into(), percent: 50 }, CatCmd::StartJam, CatCmd::EndJam, CatCmd::Remote(Command::Next), CatCmd::Engine(Command::Pause), CatCmd::Queue(QueueEdit::Clear), play_from, CatCmd::Resume(resume)] {
        assert!(is_connect(&c), "{c:?}");
    }
    for c in [CatCmd::Search("x".into()), CatCmd::Library, CatCmd::Home, CatCmd::HomeAndLibrary, CatCmd::Describe(vec![]), CatCmd::Login, CatCmd::Logout, CatCmd::Reconnect] {
        assert!(!is_connect(&c), "{c:?}");
    }
}

/// A stand-in for LRCLIB, by track: the Catalogue's lookup of that track goes to it instead of the network. It's told
/// what the lookup is for (`lyrics::Want`).
type FakeLrclib = Arc<dyn Fn(crate::lyrics::Want) -> futures_util::future::BoxFuture<'static, Result<Option<singularity_proto::Lyrics>, String>> + Send + Sync>;

static FAKE_LRCLIB: Mutex<Option<HashMap<String, FakeLrclib>>> = Mutex::new(None);

/// The stand-in's answer for `uri`, if a test put one there.
pub(super) fn fake_lrclib(uri: &str, want: crate::lyrics::Want) -> Option<futures_util::future::BoxFuture<'static, Result<Option<singularity_proto::Lyrics>, String>>> {
    FAKE_LRCLIB.lock().unwrap().as_ref()?.get(uri).map(|f| f(want))
}

/// LRCLIB runs beside browsing: a search is answered while it takes its time, its answer reaches the Clients and is
/// kept, and the same track asked again meanwhile (a second Client, a reconnect) starts no second lookup.
#[tokio::test]
async fn lrclib_is_asked_beside_browsing_once_a_track() {
    // (`catalogue` sees to it too: never the real login)
    no_real_login();
    const URI: &str = "spotify:track:lrclibbeside";
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let c = calls.clone();
    let fake: FakeLrclib = Arc::new(move |_| {
        c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async {
            tokio::time::sleep(Duration::from_millis(1_500)).await;
            let lines = vec![singularity_proto::LyricLine { start_ms: 1_000, text: "Invented line".into(), ..Default::default() }];
            Ok(Some(singularity_proto::Lyrics { uri: URI.into(), synced: true, lines, source: "LRCLIB".into(), ..Default::default() }))
        })
    });
    FAKE_LRCLIB.lock().unwrap().get_or_insert_default().insert(URI.into(), fake);
    let f = Fixtures::new(|_, _| Ok(json!({})));
    let (_dir, tx, mut ev) = catalogue(&f);
    let meta = || Some(singularity_proto::Item { uri: URI.into(), name: "Invented".into(), artists: vec!["Nobody".into()], duration_ms: 200_000, ..Default::default() });
    let asked = Instant::now();
    tx.send(CatCmd::Lyrics { uri: URI.into(), meta: meta(), words: true }).await.unwrap();
    tx.send(CatCmd::Lyrics { uri: URI.into(), meta: meta(), words: true }).await.unwrap();
    tx.send(CatCmd::Search("nova".into())).await.unwrap();
    // browsing answers the search while LRCLIB takes its 1.5 s
    next(&mut ev, |e| matches!(e, CatEvent::Search(_)).then_some(())).await;
    assert!(asked.elapsed() < Duration::from_millis(1_000), "the search waited {:?}", asked.elapsed());
    let l = next(&mut ev, |e| if let CatEvent::Lyrics(l) = e { Some(l) } else { None }).await;
    assert!(asked.elapsed() >= Duration::from_millis(1_500));
    assert_eq!((l.uri.as_str(), l.lines[0].text.as_str(), l.source.as_str()), (URI, "Invented line", "LRCLIB"));
    // one answer for both requests: no second lookup, no second answer
    assert!(tokio::time::timeout(Duration::from_millis(300), next(&mut ev, |e| matches!(e, CatEvent::Lyrics(_)).then_some(()))).await.is_err(), "a second answer");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    // kept: asked again later, answered at once from what was kept
    let again = Instant::now();
    tx.send(CatCmd::Lyrics { uri: URI.into(), meta: meta(), words: true }).await.unwrap();
    let l = next(&mut ev, |e| if let CatEvent::Lyrics(l) = e { Some(l) } else { None }).await;
    assert!(l.lines[0].text == "Invented line" && again.elapsed() < Duration::from_millis(500));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// Q183: LRCLIB's lookup is told what it is for. Without a Karaoke Widget on screen, `/api/get` alone; a line-timed
/// answer found so is kept, and a Karaoke Widget asking later has LRCLIB searched for a word-timed version, the get not
/// asked again, and only once.
#[tokio::test]
async fn lrclib_is_told_whether_a_karaoke_widget_is_on_screen() {
    use crate::lyrics::Want;
    let (told, tx, mut ev, _dir) = karaoke_lrclib("spotify:track:lrclibkaraoke", Duration::ZERO);
    let lyrics = |words| CatCmd::Lyrics { uri: "spotify:track:lrclibkaraoke".into(), meta: invented(), words };
    tx.send(lyrics(false)).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Lyrics(_)).then_some(())).await;
    assert_eq!(*told.lock().unwrap(), [Want::Lines]);
    // a Karaoke Widget now: the kept lines at once, and LRCLIB's search alone
    tx.send(lyrics(true)).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Lyrics(_)).then_some(())).await;
    told_within(&told, 2).await;
    assert_eq!(*told.lock().unwrap(), [Want::Lines, Want::SearchOnly]);
    // and not again
    tx.send(lyrics(true)).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Lyrics(_)).then_some(())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*told.lock().unwrap(), [Want::Lines, Want::SearchOnly]);
}

/// #166 review: a Karaoke Widget asking while LRCLIB is being asked without one (the same track: no second lookup) has
/// the search made once that answer arrives.
#[tokio::test]
async fn a_karaoke_widget_asking_during_a_lookup_without_one_gets_the_search_after_it() {
    use crate::lyrics::Want;
    const URI: &str = "spotify:track:lrclibrace";
    let (told, tx, mut ev, _dir) = karaoke_lrclib(URI, Duration::from_millis(600));
    tx.send(CatCmd::Lyrics { uri: URI.into(), meta: invented(), words: false }).await.unwrap();
    told_within(&told, 1).await;
    tx.send(CatCmd::Lyrics { uri: URI.into(), meta: invented(), words: true }).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Lyrics(_)).then_some(())).await;
    told_within(&told, 2).await;
    assert_eq!(*told.lock().unwrap(), [Want::Lines, Want::SearchOnly]);
    // with a Karaoke Widget all along, its lookup had the search in it: nothing more
    const URI2: &str = "spotify:track:lrclibrace2";
    let (told, tx, mut ev, _dir) = karaoke_lrclib(URI2, Duration::from_millis(600));
    tx.send(CatCmd::Lyrics { uri: URI2.into(), meta: invented(), words: true }).await.unwrap();
    told_within(&told, 1).await;
    tx.send(CatCmd::Lyrics { uri: URI2.into(), meta: invented(), words: true }).await.unwrap();
    next(&mut ev, |e| matches!(e, CatEvent::Lyrics(_)).then_some(())).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*told.lock().unwrap(), [Want::Words]);
}

/// A track's details as a Client sends them, invented.
fn invented() -> Option<singularity_proto::Item> {
    Some(singularity_proto::Item { name: "Invented".into(), artists: vec!["Nobody".into()], duration_ms: 200_000, ..Default::default() })
}

/// A Catalogue whose LRCLIB stand-in for `uri` answers line-timed lines after `delay`, writing down what each lookup
/// was for.
type Told = Arc<Mutex<Vec<crate::lyrics::Want>>>;
fn karaoke_lrclib(uri: &'static str, delay: Duration) -> (Told, mpsc::Sender<CatCmd>, mpsc::Receiver<CatEvent>, tempfile::TempDir) {
    no_real_login();
    let told: Told = Arc::default();
    let t = told.clone();
    let fake: FakeLrclib = Arc::new(move |want| {
        t.lock().unwrap().push(want);
        Box::pin(async move {
            tokio::time::sleep(delay).await;
            let lines = vec![singularity_proto::LyricLine { start_ms: 1_000, text: "Invented line".into(), ..Default::default() }];
            Ok(Some(singularity_proto::Lyrics { uri: uri.into(), synced: true, lines, source: "LRCLIB".into(), ..Default::default() }))
        })
    });
    FAKE_LRCLIB.lock().unwrap().get_or_insert_default().insert(uri.into(), fake);
    let f = Fixtures::new(|_, _| Ok(json!({})));
    let (dir, tx, ev) = catalogue(&f);
    (told, tx, ev, dir)
}

/// Waits (3 s at most) until `n` lookups were made.
async fn told_within(told: &Told, n: usize) {
    let asked = Instant::now();
    while told.lock().unwrap().len() < n && asked.elapsed() < Duration::from_secs(3) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A browsing State as `run` makes one, not yet started, with a session that logged in `ago` and reaches nothing
/// (never connected), and `clients` Clients connected; idle browsing looks every 10 ms.
fn ended_soon(ago: Duration, clients: usize) -> (State<Fixtures>, Session, mpsc::Receiver<CatEvent>, mpsc::UnboundedSender<CatCmd>, tempfile::TempDir) {
    no_real_login();
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
    let (ev_tx, ev) = mpsc::channel(64);
    let (connect_tx, connect_rx) = mpsc::unbounded_channel();
    std::mem::forget(connect_rx);
    let (browse_tx, browse_rx) = mpsc::unbounded_channel();
    let mut st = State::new(dirs, Fixtures::new(|_, _| Ok(json!({}))), session_slot(), ev_tx, connect_tx, Default::default(), browse_rx, browse_tx.downgrade());
    st.redial.every = Duration::from_millis(10);
    st.clients = Box::leak(Box::new(std::sync::atomic::AtomicUsize::new(clients)));
    let session = Session::new(SessionConfig::default(), None);
    st.set_session(Some(session.clone()));
    st.redial.logged_in(Instant::now() - ago);
    (st, session, ev, browse_tx, dir)
}

/// The next status from the Catalogue within `wait`, if any.
async fn status_within(ev: &mut mpsc::Receiver<CatEvent>, wait: Duration) -> Option<CatalogueStatus> {
    tokio::time::timeout(wait, next(ev, |e| if let CatEvent::Status(s) = e { Some(s) } else { None })).await.ok()
}

/// Q171: with a Client connected, Spotify ending the session is seen while idle and the login is tried again then,
/// with no request to set it off. With no saved login found then (a keyring that doesn't answer), it isn't taken for
/// a logout (that forgets Home and the library): it's a failed try, tried again later.
#[tokio::test]
async fn a_session_spotify_ended_is_replaced_without_a_request() {
    let (st, session, mut ev, _browse, _dir) = ended_soon(STEADY, 1);
    tokio::spawn(browse(st));
    // the start: no saved login in the scratch dirs
    assert!(matches!(status_within(&mut ev, Duration::from_secs(5)).await, Some(CatalogueStatus::LoggedOut)));
    // nothing is asked of it; Spotify ends the session
    session.shutdown();
    assert!(matches!(status_within(&mut ev, Duration::from_secs(5)).await, Some(CatalogueStatus::Unavailable { .. })), "a failed try, not a logout");
    assert!(status_within(&mut ev, Duration::from_millis(300)).await.is_none(), "the next try waits");
}

/// Q171: with no Client connected, an ended session isn't replaced in the background; the next request does it.
#[tokio::test]
async fn with_no_client_the_next_request_logs_in_again() {
    let (st, session, mut ev, browse_tx, _dir) = ended_soon(STEADY, 0);
    tokio::spawn(browse(st));
    assert!(matches!(status_within(&mut ev, Duration::from_secs(5)).await, Some(CatalogueStatus::LoggedOut)));
    session.shutdown();
    assert!(status_within(&mut ev, Duration::from_millis(300)).await.is_none(), "no one's here: no login in the background");
    browse_tx.send(query("x")).unwrap();
    assert!(matches!(status_within(&mut ev, Duration::from_secs(5)).await, Some(CatalogueStatus::Unavailable { .. })), "the request tried");
}

/// Q171 (review): a session that ends soon after its login waits before the background login, and says so; a request
/// meanwhile still logs in again at once.
#[tokio::test]
async fn a_request_logs_in_again_at_once_while_the_background_waits() {
    let (st, session, mut ev, browse_tx, _dir) = ended_soon(Duration::ZERO, 1);
    tokio::spawn(browse(st));
    assert!(matches!(status_within(&mut ev, Duration::from_secs(5)).await, Some(CatalogueStatus::LoggedOut)));
    session.shutdown();
    match status_within(&mut ev, Duration::from_secs(5)).await {
        Some(CatalogueStatus::Unavailable { message }) => assert!(message.contains("logging in again in 5 s"), "{message}"),
        other => panic!("the wait isn't said: {other:?}"),
    }
    assert!(status_within(&mut ev, Duration::from_millis(300)).await.is_none(), "the background waits");
    browse_tx.send(query("x")).unwrap();
    match status_within(&mut ev, Duration::from_millis(500)).await {
        Some(CatalogueStatus::Unavailable { message }) => assert!(message.contains("saved Spotify login"), "the request tried at once: {message}"),
        other => panic!("the request didn't log in again: {other:?}"),
    }
}

/// The `Unavailable` statuses from the Catalogue within `wait`.
async fn failed_tries_within(ev: &mut mpsc::Receiver<CatEvent>, wait: Duration) -> usize {
    let mut n = 0;
    let deadline = tokio::time::Instant::now() + wait;
    while let Ok(Some(e)) = tokio::time::timeout_at(deadline, ev.recv()).await {
        n += matches!(e, CatEvent::Status(CatalogueStatus::Unavailable { .. })) as usize;
    }
    n
}

/// Q171 (re-review): while Spotify can't be reached, a request soon after a failed login doesn't try again: it fails
/// at once instead of waiting for a login (each could take a minute) and asking Spotify over and over.
#[tokio::test]
async fn a_request_during_the_failure_wait_does_not_log_in() {
    let (st, session, mut ev, browse_tx, _dir) = ended_soon(STEADY, 0);
    tokio::spawn(browse(st));
    assert!(matches!(status_within(&mut ev, Duration::from_secs(5)).await, Some(CatalogueStatus::LoggedOut)));
    session.shutdown();
    browse_tx.send(query("x")).unwrap();
    assert_eq!(failed_tries_within(&mut ev, Duration::from_millis(300)).await, 1, "the first request after the end tries");
    for _ in 0..3 {
        browse_tx.send(query("x")).unwrap();
    }
    assert_eq!(failed_tries_within(&mut ev, Duration::from_millis(300)).await, 0, "the next ones don't");
}

/// Q171 (re-review): one command tries at most one login, however many queries it makes.
#[tokio::test]
async fn a_describe_of_many_tracks_tries_one_login() {
    let (st, session, mut ev, browse_tx, _dir) = ended_soon(STEADY, 0);
    tokio::spawn(browse(st));
    assert!(matches!(status_within(&mut ev, Duration::from_secs(5)).await, Some(CatalogueStatus::LoggedOut)));
    session.shutdown();
    // (the first try is allowed at once; make the wait over too, so only the per-command rule holds them back)
    browse_tx.send(CatCmd::Describe((0..50).map(|i| format!("spotify:track:t{i}")).collect())).unwrap();
    assert_eq!(failed_tries_within(&mut ev, Duration::from_millis(500)).await, 1);
}

/// Q171 (re-review): the once-per-command rule on its own: past the failure wait, a command's second query still
/// doesn't try again; the next command does.
#[tokio::test]
async fn one_login_try_per_command_even_past_the_wait() {
    let (mut st, session, mut ev, _browse, _dir) = ended_soon(STEADY, 0);
    session.shutdown();
    let was = st.begin("Describe".into());
    st.session().await;
    assert_eq!(failed_tries_within(&mut ev, Duration::from_millis(50)).await, 1);
    st.redial.last_try = Some(Instant::now() - REDIAL_FIRST);
    st.session().await;
    assert_eq!(failed_tries_within(&mut ev, Duration::from_millis(50)).await, 0, "the same command");
    st.end(was);
    let was = st.begin("Describe".into());
    st.session().await;
    st.end(was);
    assert_eq!(failed_tries_within(&mut ev, Duration::from_millis(50)).await, 1, "the next command, past the wait");
}

/// When a fake Spotify was asked to log in.
type Tries = Arc<Mutex<Vec<Instant>>>;

/// A Spotify that never answers a login (no network yet), or refuses it from the `refuse_from`-th try on, and when it
/// was asked.
fn fake_spotify(refuse_from: usize) -> (Dial, Tries) {
    let tries: Tries = Default::default();
    let asked = tries.clone();
    let dial: Dial = Arc::new(move |_, _| {
        let mut tries = asked.lock().unwrap();
        tries.push(Instant::now());
        let e = if tries.len() > refuse_from {
            librespot_core::Error::permission_denied("Login failed with reason: Bad credentials")
        } else {
            librespot_core::Error::unavailable("couldn't connect: network is unreachable")
        };
        Box::pin(async move { Err(e) })
    });
    (dial, tries)
}

/// A Spotify that lets every login in, as the made-up account "someone", and when it was asked. (It takes the
/// login's file out of `creds` first, as Spotify's own login moves it to the keyring: a test login must never write
/// the fallback secrets file every test in this binary reads.)
fn open_spotify(creds: std::path::PathBuf) -> (Dial, Tries) {
    let tries: Tries = Default::default();
    let asked = tries.clone();
    let dial: Dial = Arc::new(move |session: Session, _| {
        asked.lock().unwrap().push(Instant::now());
        let _ = std::fs::remove_file(creds.join("credentials.json"));
        session.set_username("someone");
        session.set_user_attribute("type", "premium");
        Box::pin(async move { Ok(()) })
    });
    (dial, tries)
}

/// A `LoginWanted` asked at `asked` that no play waits on.
fn wanted(asked: Instant) -> CatCmd {
    CatCmd::LoginWanted { asked, then: None }
}

/// The start-up tries 200 times faster: about 10 ms, doubling up to 300 ms, for 3 s.
const FAST_START: StartPace = StartPace { first: Duration::from_millis(10), longest: Duration::from_millis(300), stop_after: Duration::from_secs(3) };

/// A browsing State as `run` makes one, not yet started, with a saved login in its scratch dir, no Client connected
/// and Spotify as `fake_spotify(refuse_from)`; idle browsing looks every 5 ms and the start-up tries go `FAST_START`.
fn starting(refuse_from: usize) -> (State<Fixtures>, Tries, mpsc::Receiver<CatEvent>, mpsc::UnboundedSender<CatCmd>, tempfile::TempDir) {
    let (mut st, _, ev, browse_tx, dir) = starting_with(true);
    let (dial, tries) = fake_spotify(refuse_from);
    st.dial = dial;
    (st, tries, ev, browse_tx, dir)
}

/// `starting`, with a saved login or none, and a Spotify that lets the login in (`open_spotify`).
fn starting_with(saved: bool) -> (State<Fixtures>, Tries, mpsc::Receiver<CatEvent>, mpsc::UnboundedSender<CatCmd>, tempfile::TempDir) {
    no_real_login();
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
    if saved {
        cache(&dirs).unwrap().save_credentials(&Credentials::with_access_token("not a real token"));
    }
    let (ev_tx, ev) = mpsc::channel(256);
    let (connect_tx, connect_rx) = mpsc::unbounded_channel();
    std::mem::forget(connect_rx);
    let (browse_tx, browse_rx) = mpsc::unbounded_channel();
    let mut st = State::new(dirs, Fixtures::new(|_, _| Ok(json!({}))), session_slot(), ev_tx, connect_tx, Default::default(), browse_rx, browse_tx.downgrade());
    st.redial.every = Duration::from_millis(5);
    st.redial.pace = FAST_START;
    st.clients = Box::leak(Box::new(std::sync::atomic::AtomicUsize::new(0)));
    let (dial, tries) = open_spotify(st.dirs.credentials.clone());
    st.dial = dial;
    (st, tries, ev, browse_tx, dir)
}

/// Every status the Catalogue sent within `wait`.
async fn statuses_within(ev: &mut mpsc::Receiver<CatEvent>, wait: Duration) -> Vec<CatalogueStatus> {
    let mut seen = vec![];
    let deadline = tokio::time::Instant::now() + wait;
    while let Ok(Some(e)) = tokio::time::timeout_at(deadline, ev.recv()).await {
        if let CatEvent::Status(s) = e {
            seen.push(s);
        }
    }
    seen
}

/// #168 (Q184): a start-up login that can't reach Spotify is tried again in the background, with no Client connected
/// and no request, the wait growing each time up to the longest, until the tries run out. Then nothing more is tried
/// (a request doesn't either), the error stays, and the user is never logged out over it. (Timing is checked only
/// where a busy machine can't throw it off: no wait is shorter than planned. The rest counts tries.)
#[tokio::test]
async fn a_start_up_login_without_a_network_is_tried_again_for_a_while() {
    let (st, tries, mut ev, browse_tx, _dir) = starting(usize::MAX);
    let began = Instant::now();
    tokio::spawn(browse(st));
    let seen = statuses_within(&mut ev, FAST_START.stop_after + Duration::from_millis(1500)).await;
    let tries = tries.lock().unwrap().clone();
    let gaps: Vec<Duration> = tries.windows(2).map(|w| w[1] - w[0]).collect();
    // planned: 0, 10, 30, 70, 150, 310 ms, then every 300 ms to 3 s (the jitter adds a few)
    assert!((6..=30).contains(&tries.len()), "{} tries, gaps {gaps:?}", tries.len());
    // each wait about twice the last (a jitter takes up to a quarter off), up to the longest
    let mut want = FAST_START.first;
    for g in &gaps {
        assert!(*g >= want.mul_f64(0.75), "a wait shorter than {want:?}: {gaps:?}");
        want = (want * 2).min(FAST_START.longest);
    }
    let last = *tries.last().unwrap() - began;
    assert!(last >= FAST_START.stop_after, "stopped early, at {last:?}");
    assert!(!seen.iter().any(|s| matches!(s, CatalogueStatus::LoggedOut)), "never logged out: {seen:?}");
    match seen.last() {
        Some(CatalogueStatus::Unavailable { message }) => assert!(message.contains("couldn't reach Spotify"), "{message}"),
        other => panic!("the login error isn't the last word: {other:?}"),
    }
    // they ran out: nothing more, not even for a request
    browse_tx.send(query("x")).unwrap();
    assert!(statuses_within(&mut ev, Duration::from_millis(500)).await.is_empty(), "tried again after the tries ran out");
}

/// #168 (Q184): once the start-up tries ran out, a Client connecting or asking to play (`LoginWanted`) tries once
/// more, and that try failing starts no new run of tries. Asks close together make one try: none if a try started
/// since the ask, or within `REDIAL_FIRST`.
#[tokio::test]
async fn after_the_tries_ran_out_a_client_sets_off_one_try() {
    let (mut st, tries, mut ev, _browse, _dir) = starting(usize::MAX);
    st.reusable = saved_credentials(&st.dirs);
    st.redial.start = AtStart::GaveUp;
    let long_ago = Instant::now() - REDIAL_FIRST;
    st.redial.last_try = Some(long_ago);
    handle(&mut st, wanted(Instant::now())).await;
    assert_eq!(tries.lock().unwrap().len(), 1, "a Client's ask tries");
    assert!(st.redial.start == AtStart::GaveUp && !st.redial.owed, "and starts no new run");
    handle(&mut st, wanted(Instant::now())).await;
    assert_eq!(tries.lock().unwrap().len(), 1, "another ask within 5 s: none");
    st.redial.last_try = Some(long_ago);
    handle(&mut st, wanted(long_ago - Duration::from_secs(1))).await;
    assert_eq!(tries.lock().unwrap().len(), 1, "asked before the last try started: none");
    handle(&mut st, wanted(Instant::now())).await;
    assert_eq!(tries.lock().unwrap().len(), 2, "a new ask, 5 s on: one");
    assert_eq!(failed_tries_within(&mut ev, Duration::from_millis(100)).await, 2);
}

/// #168, #126: a `LoginWanted` waiting doesn't hold a search back unless it may log in (during the start-up tries,
/// #175, or once they gave up).
#[tokio::test]
async fn a_login_wanted_holds_a_search_back_only_while_it_may_log_in() {
    let (mut st, _tries, _ev, _browse, _dir) = starting(usize::MAX);
    let later = Instant::now() + Duration::from_secs(60);
    for (start, held) in [(AtStart::No, false), (AtStart::Until(later), true), (AtStart::GaveUp, true)] {
        st.redial.start = start;
        st.waiting = VecDeque::from([wanted(Instant::now())]);
        st.pending.send_replace(Some(("x".into(), Instant::now())));
        assert_eq!(st.search_between().await, !held, "{start:?}");
    }
}

/// #168: a start-up login Spotify refuses isn't tried again, in the background or for a Client.
#[tokio::test]
async fn a_refused_start_up_login_is_not_tried_again() {
    let (st, tries, mut ev, browse_tx, _dir) = starting(0);
    tokio::spawn(browse(st));
    let seen = statuses_within(&mut ev, Duration::from_millis(500)).await;
    assert!(matches!(seen.last(), Some(CatalogueStatus::Unavailable { message }) if message.contains("Bad credentials")), "the error at once: {seen:?}");
    browse_tx.send(wanted(Instant::now())).unwrap();
    assert!(statuses_within(&mut ev, Duration::from_millis(500)).await.is_empty());
    assert_eq!(tries.lock().unwrap().len(), 1);
}

/// #168: Spotify refusing one of the later tries (the network came back, the login didn't) ends them there.
#[tokio::test]
async fn a_refusal_ends_the_start_up_tries() {
    let (st, tries, mut ev, browse_tx, _dir) = starting(2);
    tokio::spawn(browse(st));
    statuses_within(&mut ev, Duration::from_millis(1000)).await;
    browse_tx.send(wanted(Instant::now())).unwrap();
    statuses_within(&mut ev, Duration::from_millis(500)).await;
    assert_eq!(tries.lock().unwrap().len(), 3, "two unreachable, then the refusal");
}

/// #168 (review): only Spotify's own "login failed" is a refusal. A connection this computer blocked (a firewall or a
/// VPN's kill switch at boot: EPERM/EACCES, which librespot passes on as `PermissionDenied`) is a failure to reach
/// Spotify, tried again; so is "try another access point" after the last one.
#[test]
fn only_spotify_s_login_failed_is_a_refusal() {
    use librespot_core::Error;
    assert!(spotify_refused(&Error::permission_denied("Login failed with reason: Bad credentials")));
    assert!(spotify_refused(&Error::permission_denied("Login failed with reason: Premium account required")));
    let blocked = Error::from(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    assert_eq!(blocked.kind, librespot_core::error::ErrorKind::PermissionDenied, "librespot keeps the kind");
    assert!(!spotify_refused(&blocked), "blocked here");
    assert!(!spotify_refused(&Error::permission_denied("Login failed with reason: Try another access point")));
    assert!(!spotify_refused(&Error::unavailable("couldn't connect: network is unreachable")));
}

/// Every event the Catalogue sent within `wait`, or until `enough` says so.
async fn events_until(ev: &mut mpsc::Receiver<CatEvent>, wait: Duration, enough: impl Fn(&CatEvent) -> bool) -> Vec<CatEvent> {
    let mut seen = vec![];
    let deadline = tokio::time::Instant::now() + wait;
    while let Ok(Some(e)) = tokio::time::timeout_at(deadline, ev.recv()).await {
        let done = enough(&e);
        seen.push(e);
        if done {
            break;
        }
    }
    seen
}

fn is_logged_out(e: &CatEvent) -> bool {
    matches!(e, CatEvent::Status(CatalogueStatus::LoggedOut))
}

fn is_ready(e: &CatEvent) -> bool {
    matches!(e, CatEvent::Status(CatalogueStatus::Ready { .. }))
}

fn looked_for_the_login(e: &CatEvent) -> bool {
    matches!(e, CatEvent::Status(CatalogueStatus::Unavailable { message }) if message == singularity_proto::NO_SAVED_LOGIN)
}

/// #175 (Q200): logged in last time, but the saved login can't be read at start (the keyring isn't ready yet after
/// boot). It isn't a logout: the account is named at once (its last Home and library show), the login is looked for
/// again with the start-up tries' growing wait, and once the keyring has it, it logs in. Never a `LoggedOut` (that
/// would forget Home and the library). A play asked for while that login is under way hears it's in once it is
/// (Q202), with no second try.
#[tokio::test]
async fn a_keyring_not_ready_at_start_is_looked_at_again_and_is_not_a_logout() {
    let (st, tries, mut ev, browse_tx, _dir) = starting_with(false);
    let dirs = st.dirs.clone();
    mark_logged_in(&dirs, "someone");
    tokio::spawn(browse(st));
    let early = events_until(&mut ev, Duration::from_millis(400), |_| false).await;
    assert!(matches!(early.first(), Some(CatEvent::Account(name)) if name == "someone"), "the account first: {early:?}");
    assert!(early.iter().filter(|e| looked_for_the_login(e)).count() >= 3, "looked again, the wait growing: {early:?}");
    assert!(!early.iter().any(is_logged_out), "a logout: {early:?}");
    assert!(tries.lock().unwrap().is_empty(), "Spotify asked with no login");
    // the keyring answers now: the next look logs in (it takes a while: the account's details never come)
    cache(&dirs).unwrap().save_credentials(&Credentials::with_access_token("not a real token"));
    let under_way = events_until(&mut ev, Duration::from_secs(5), |e| matches!(e, CatEvent::Status(CatalogueStatus::Connecting))).await;
    assert!(!under_way.iter().any(is_logged_out), "a logout: {under_way:?}");
    let (then, heard) = tokio::sync::oneshot::channel();
    browse_tx.send(CatCmd::LoginWanted { asked: Instant::now(), then: Some(then) }).unwrap();
    let later = events_until(&mut ev, Duration::from_secs(10), is_ready).await;
    assert!(later.last().is_some_and(is_ready), "logged in: {later:?}");
    assert!(!later.iter().any(is_logged_out), "a logout: {later:?}");
    assert_eq!(tokio::time::timeout(Duration::from_secs(10), heard).await.unwrap(), Ok(true), "the play hears the login is in");
    assert_eq!(tries.lock().unwrap().len(), 1);
    assert_eq!(logged_in_last_time(&dirs).as_deref(), Some("someone"), "still marked");
}

/// #175 (Q202, review): with no start-up login left to try (here: never logged in), a play's `LoginWanted` is answered
/// at once, not after the browsing queued ahead of it (a long track list).
#[tokio::test]
async fn with_no_start_up_login_to_try_a_play_hears_at_once() {
    let f = Fixtures::new(|_, _| Ok(fixture("playlist.json"))).slow(|_| Duration::from_secs(3));
    let (_dir, tx, mut ev) = catalogue(&f);
    assert!(matches!(next(&mut ev, |e| if let CatEvent::Status(s) = e { Some(s) } else { None }).await, CatalogueStatus::LoggedOut));
    tx.send(CatCmd::Tracks("spotify:playlist:p".into())).await.unwrap();
    until_asked(&f, "fetchPlaylist", 1).await;
    let (then, heard) = tokio::sync::oneshot::channel();
    tx.send(CatCmd::LoginWanted { asked: Instant::now(), then: Some(then) }).await.unwrap();
    assert_eq!(tokio::time::timeout(Duration::from_millis(500), heard).await, Ok(Ok(false)), "it waited behind the track list");
}

/// #175 (Q200): a saved login the keyring never gives (it stays locked, or the login is gone) is shown as logged out
/// once the start-up tries run out (`NoSavedLogin`, never a plain `LoggedOut`, which forgets the copy on disk), and
/// the mark stays: only a real logout removes it. Spotify is never asked.
#[tokio::test]
async fn a_keyring_that_never_answers_is_shown_logged_out_when_the_tries_run_out() {
    let (st, tries, mut ev, browse_tx, _dir) = starting_with(false);
    let dirs = st.dirs.clone();
    mark_logged_in(&dirs, "someone");
    let began = Instant::now();
    tokio::spawn(browse(st));
    let shown_out = |e: &CatEvent| matches!(e, CatEvent::NoSavedLogin);
    let seen = events_until(&mut ev, FAST_START.stop_after + Duration::from_secs(3), shown_out).await;
    assert!(seen.last().is_some_and(shown_out), "shown as logged out at the end: {seen:?}");
    assert!(!seen.iter().any(is_logged_out), "a logout that forgets: {seen:?}");
    assert!(began.elapsed() >= FAST_START.stop_after, "logged out early, at {:?}", began.elapsed());
    assert!(seen.iter().filter(|e| looked_for_the_login(e)).count() >= 6, "{seen:?}");
    assert_eq!(logged_in_last_time(&dirs).as_deref(), Some("someone"), "the mark stays");
    // logged out: nothing more is tried, for a Client either
    browse_tx.send(wanted(Instant::now())).unwrap();
    assert!(statuses_within(&mut ev, Duration::from_millis(300)).await.is_empty());
    assert!(tries.lock().unwrap().is_empty());
}

/// A browsing State whose start-up tries just ended without the saved login (`NoSavedLogin`), the way `reconnect` gets
/// there; Spotify as `starting_with` makes it.
async fn never_found() -> (State<Fixtures>, Tries, mpsc::Receiver<CatEvent>, tempfile::TempDir) {
    let (mut st, tries, mut ev, _browse, dir) = starting_with(false);
    mark_logged_in(&st.dirs, "someone");
    st.unread = true;
    st.redial.start = AtStart::GaveUp;
    st.reconnect().await;
    assert!(events_until(&mut ev, Duration::from_millis(100), |_| false).await.iter().any(|e| matches!(e, CatEvent::NoSavedLogin)));
    (st, tries, ev, dir)
}

fn the_keyring_has_the_login(dirs: &Dirs) {
    cache(dirs).unwrap().save_credentials(&Credentials::with_access_token("not a real token"));
}

/// #182 (Q215): once the start-up tries ended without the saved login, a Client connecting (`LookForLogin`) has the
/// keyring looked at once more, with no new run of tries. Still absent: nothing changes (still shown logged out,
/// nothing planned, Spotify not asked). There now: it logs in as usual, and Home and the library are fetched.
#[tokio::test]
async fn after_no_saved_login_a_client_connecting_looks_for_it_once_more() {
    let (mut st, tries, mut ev, _dir) = never_found().await;
    for _ in 0..2 {
        handle(&mut st, CatCmd::LookForLogin).await;
        let seen = events_until(&mut ev, Duration::from_millis(100), |_| false).await;
        assert!(seen.is_empty(), "something changed: {seen:?}");
        assert!(!st.redial.owed && st.redial.at.is_none() && !st.redial.at_start(), "tries planned: {:?}", st.redial);
    }
    // the keyring has it now: the background doesn't look, a Client connecting does
    the_keyring_has_the_login(&st.dirs);
    st.look().await;
    assert!(tries.lock().unwrap().is_empty(), "looked with no Client connecting");
    handle(&mut st, CatCmd::LookForLogin).await;
    assert_eq!(tries.lock().unwrap().len(), 1);
    let seen = events_until(&mut ev, Duration::from_millis(100), |_| false).await;
    assert!(seen.last().is_some_and(is_ready), "logged in: {seen:?}");
    assert!(!seen.iter().any(is_logged_out), "a logout: {seen:?}");
    assert!(st.waiting.iter().any(|c| matches!(c, CatCmd::HomeAndLibrary)), "Home and the library aren't fetched: {:?}", st.waiting);
    handle(&mut st, CatCmd::LookForLogin).await;
    assert_eq!(tries.lock().unwrap().len(), 1, "logged in: no more looks");
}

/// #182: the look is only for that state. A user who logged out since (the mark goes with the login), or never
/// logged in, isn't logged in by a Client connecting, even with a login in the keyring.
#[tokio::test]
async fn a_look_for_the_login_never_logs_in_someone_who_logged_out() {
    let (mut st, tries, _ev, _dir) = never_found().await;
    st.logout().await;
    the_keyring_has_the_login(&st.dirs);
    handle(&mut st, CatCmd::LookForLogin).await;
    assert!(tries.lock().unwrap().is_empty(), "logged in after a logout");
    let (mut fresh, fresh_tries, _ev, _browse, _fresh_dir) = starting_with(true);
    handle(&mut fresh, CatCmd::LookForLogin).await;
    assert!(fresh_tries.lock().unwrap().is_empty(), "logged in with no NoSavedLogin");
}

/// #182 (review): a code login started after `NoSavedLogin` ends the looks, even when it doesn't finish: a Client
/// connecting afterwards doesn't log back in to the old saved login (the Hub stopped asking at its first status too).
#[tokio::test]
async fn a_code_login_that_fails_ends_the_looks() {
    let (mut st, tries, mut ev, _dir) = never_found().await;
    st.ask_code = Arc::new(|| {
        Box::pin(async { Ok(CodeAsked { url: "https://example.invalid/pair".into(), code: "ABCD".into(), token: Box::pin(async { Err(anyhow::anyhow!("the code ran out")) }) }) })
    });
    handle(&mut st, CatCmd::Login).await;
    let seen = statuses_within(&mut ev, Duration::from_millis(100)).await;
    assert!(matches!(seen.as_slice(), [CatalogueStatus::LoginPending { .. }, CatalogueStatus::LoggedOut]), "{seen:?}");
    the_keyring_has_the_login(&st.dirs);
    handle(&mut st, CatCmd::LookForLogin).await;
    assert!(tries.lock().unwrap().is_empty(), "logged back in to the old login");
}

/// Q278 (review): "Log in to Spotify" while logged in, whose code runs out, isn't a logout: the session it had stays,
/// and the Catalogue says `Ready` again (librespot plays on as that login, and the Hub forgets nothing on disk).
#[tokio::test]
async fn a_code_login_that_runs_out_while_logged_in_keeps_the_login() {
    let (mut st, mut ev, _dir) = logged_in_with_a_code(|| Err(anyhow::anyhow!("the code ran out"))).await;
    handle(&mut st, CatCmd::Login).await;
    let seen = statuses_within(&mut ev, Duration::from_millis(100)).await;
    assert!(matches!(seen.as_slice(), [CatalogueStatus::LoginPending { .. }, CatalogueStatus::Ready { username, premium: true, .. }] if username == "someone"), "{seen:?}");
    assert!(st.session.is_some(), "the session went");
    assert_eq!(logged_in_last_time(&st.dirs).as_deref(), Some("someone"), "the logged-in mark went");
}

/// A browsing State logged in as "someone" (its statuses so far read), and a code login whose code gives `token()`.
async fn logged_in_with_a_code(token: impl Fn() -> anyhow::Result<String> + Send + Sync + Clone + 'static) -> (State<Fixtures>, mpsc::Receiver<CatEvent>, tempfile::TempDir) {
    let (mut st, _tries, mut ev, _browse, dir) = starting_with(true);
    st.dial = open_spotify(st.dirs.credentials.clone()).0;
    assert!(st.connect(saved_credentials(&st.dirs)).await, "logged in");
    statuses_within(&mut ev, Duration::from_millis(50)).await;
    st.ask_code = Arc::new(move || {
        let token = token.clone();
        Box::pin(async move { Ok(CodeAsked { url: "https://example.invalid/pair".into(), code: "ABCD".into(), token: Box::pin(async move { token() }) }) })
    });
    (st, ev, dir)
}

/// Q278 (re-review): the code login's new login failing while logged in says why, and then `Ready` with the login it
/// had.
#[tokio::test]
async fn a_new_login_that_fails_while_logged_in_says_why_and_keeps_the_login() {
    let (mut st, mut ev, _dir) = logged_in_with_a_code(|| Ok("a new token".into())).await;
    st.dial = fake_spotify(usize::MAX).0;
    handle(&mut st, CatCmd::Login).await;
    let seen = events_until(&mut ev, Duration::from_millis(100), |_| false).await;
    assert!(seen.iter().any(|e| matches!(e, CatEvent::Error(m) if m.contains("network is unreachable"))), "no reason shown: {seen:?}");
    assert!(matches!(seen.last(), Some(CatEvent::Status(CatalogueStatus::Ready { username, .. })) if username == "someone"), "{seen:?}");
}

/// Q278 (re-review): a code login can wait for minutes. If Spotify ended the session it had meanwhile, its failing
/// doesn't claim that session is still there: "Spotify ended the session", and browsing logs in again as it does
/// after any ended session. Never a logout.
#[tokio::test]
async fn a_code_login_that_fails_after_spotify_ended_the_session_says_so() {
    let ended: Arc<Mutex<Option<Session>>> = Default::default();
    let ends = ended.clone();
    let (mut st, mut ev, _dir) = logged_in_with_a_code(move || {
        // Spotify ends the session while the code is waited for
        if let Some(s) = ends.lock().unwrap().take() {
            s.shutdown();
        }
        Err(anyhow::anyhow!("the code ran out"))
    })
    .await;
    *ended.lock().unwrap() = st.session.clone();
    handle(&mut st, CatCmd::Login).await;
    let seen = statuses_within(&mut ev, Duration::from_millis(100)).await;
    assert!(!seen.iter().any(|s| matches!(s, CatalogueStatus::Ready { .. } | CatalogueStatus::LoggedOut)), "{seen:?}");
    assert!(matches!(seen.last(), Some(CatalogueStatus::Unavailable { message }) if message.starts_with("Spotify ended the session")), "{seen:?}");
}

/// #182, #126: a `LookForLogin` waiting holds a search back only while it may log in (after `NoSavedLogin`); once
/// that's over (here a logout), it's nothing to wait for.
#[tokio::test]
async fn a_look_for_the_login_holds_a_search_back_only_while_it_may_log_in() {
    let (mut st, _tries, _ev, _dir) = never_found().await;
    for held in [true, false] {
        st.waiting = VecDeque::from([CatCmd::LookForLogin]);
        st.pending.send_replace(Some(("x".into(), Instant::now())));
        assert_eq!(st.search_between().await, !held, "held: {held}");
        st.logout().await;
    }
}

/// #182 (Q202): while the look's login is under way, a play's `LoginWanted` goes to browsing (`run` reads
/// `start_tries`), so the play waits for that login instead of hearing "not logged in" at once.
#[tokio::test]
async fn a_play_during_the_look_s_login_waits_for_it() {
    let (mut st, _tries, _ev, _dir) = never_found().await;
    let (start_tries, creds) = (st.start_tries.clone(), st.dirs.credentials.clone());
    st.start_tries.store(false, std::sync::atomic::Ordering::SeqCst);
    let during: Arc<Mutex<Vec<bool>>> = Default::default();
    let seen = during.clone();
    let open = open_spotify(creds).0;
    st.dial = Arc::new(move |session, c| {
        seen.lock().unwrap().push(start_tries.load(std::sync::atomic::Ordering::SeqCst));
        open(session, c)
    });
    the_keyring_has_the_login(&st.dirs);
    handle(&mut st, CatCmd::LookForLogin).await;
    assert_eq!(*during.lock().unwrap(), [true], "a play's ask would be answered at once");
}

/// #182: a login the look finds that can't reach Spotify is then like a start-up login whose tries ran out (#168):
/// nothing is planned, and a Client connecting or asking to play tries once more. Never a logout.
#[tokio::test]
async fn a_login_the_look_finds_that_cannot_reach_spotify_waits_for_a_client() {
    let (mut st, _open, mut ev, _dir) = never_found().await;
    let (dial, tries) = fake_spotify(usize::MAX);
    st.dial = dial;
    the_keyring_has_the_login(&st.dirs);
    handle(&mut st, CatCmd::LookForLogin).await;
    assert_eq!(tries.lock().unwrap().len(), 1);
    assert!(st.redial.start == AtStart::GaveUp && !st.redial.owed && st.redial.at.is_none(), "{:?}", st.redial);
    st.redial.last_try = Some(Instant::now() - REDIAL_FIRST);
    handle(&mut st, wanted(Instant::now())).await;
    assert_eq!(tries.lock().unwrap().len(), 2, "a Client's ask tries once more");
    assert!(!events_until(&mut ev, Duration::from_millis(100), |_| false).await.iter().any(is_logged_out));
}

/// #175 (Q200): never logged in (no mark) and no saved login: logged out at once, as before. Nothing is looked for.
#[tokio::test]
async fn never_logged_in_is_logged_out_at_once() {
    let (st, tries, mut ev, _browse, _dir) = starting_with(false);
    tokio::spawn(browse(st));
    let seen = events_until(&mut ev, Duration::from_millis(400), |_| false).await;
    assert!(matches!(seen.as_slice(), [CatEvent::Status(CatalogueStatus::LoggedOut)]), "{seen:?}");
    assert!(tries.lock().unwrap().is_empty());
}

/// #175 (Q200): a login marks the Daemon logged in (owner-only, naming the account); a logout removes the mark, so a
/// user who logged out is never kept logged in by it.
#[tokio::test]
async fn a_login_marks_the_daemon_logged_in_and_a_logout_unmarks_it() {
    let (mut st, _tries, mut ev, _browse, _dir) = starting_with(true);
    assert_eq!(logged_in_last_time(&st.dirs), None);
    assert!(st.connect(saved_credentials(&st.dirs)).await, "logged in");
    assert_eq!(logged_in_last_time(&st.dirs).as_deref(), Some("someone"));
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(st.dirs.credentials.join(LOGGED_IN)).unwrap().permissions().mode() & 0o777, 0o600, "owner-only");
    st.logout().await;
    assert_eq!(logged_in_last_time(&st.dirs), None, "the mark went");
    assert!(st.dirs.credentials.join(LOGGED_IN).symlink_metadata().is_err());
    assert!(events_until(&mut ev, Duration::from_millis(100), |_| false).await.iter().any(is_logged_out));
}

/// #175 (Q199): a login Spotify refuses ends the tries after a dropped session too (#164's), not only the start-up
/// ones: nothing is planned, a request and Connect's "it ended" don't try either. The login's error stays.
#[tokio::test]
async fn a_refusal_ends_the_tries_after_a_dropped_session() {
    let (mut st, session, mut ev, _browse, _dir) = ended_soon(STEADY, 1);
    let (dial, tries) = fake_spotify(0);
    st.dial = dial;
    st.reusable = Some(Credentials::with_access_token("not a real token"));
    session.shutdown();
    st.look().await;
    assert_eq!(tries.lock().unwrap().len(), 1, "logged in again at once");
    match statuses_within(&mut ev, Duration::from_millis(100)).await.last() {
        Some(CatalogueStatus::Unavailable { message }) => assert!(message.contains("Bad credentials"), "{message}"),
        other => panic!("the login error isn't shown: {other:?}"),
    }
    assert!(!st.redial.owed && st.redial.at.is_none(), "another try planned: {:?}", st.redial);
    // long past any wait: still nothing
    st.redial.last_try = Some(Instant::now() - REDIAL_MAX);
    st.look().await;
    st.session().await;
    handle(&mut st, CatCmd::Reconnect).await;
    handle(&mut st, wanted(Instant::now())).await;
    assert_eq!(tries.lock().unwrap().len(), 1, "tried again after a refusal");
}

/// #175 (Q198): during the start-up tries (not only after them), a Client connecting or asking to play tries at once
/// instead of waiting for the next planned try; asks within 5 s of a try make none, and the tries go on as planned. A
/// play's ask hears the login failed.
#[tokio::test]
async fn during_the_start_up_tries_a_client_tries_at_once() {
    let (mut st, tries, _ev, _browse, _dir) = starting(usize::MAX);
    st.reusable = saved_credentials(&st.dirs);
    // the first try failed; the next is a minute away
    st.redial.pace = StartPace { first: Duration::from_secs(60), longest: Duration::from_secs(60), stop_after: Duration::from_secs(600) };
    let failed = Instant::now() - REDIAL_FIRST;
    st.redial.trying(failed);
    st.redial.failed_at_start(failed);
    let (then, heard) = tokio::sync::oneshot::channel();
    handle(&mut st, CatCmd::LoginWanted { asked: Instant::now(), then: Some(then) }).await;
    assert_eq!(tries.lock().unwrap().len(), 1, "a Client's ask tries at once");
    assert_eq!(heard.await, Ok(false), "and hears it failed");
    assert!(matches!(st.redial.start, AtStart::Until(_)) && st.redial.owed && st.redial.at.is_some(), "the tries go on: {:?}", st.redial);
    handle(&mut st, wanted(Instant::now())).await;
    assert_eq!(tries.lock().unwrap().len(), 1, "another ask within 5 s: none");
}

/// #175 (Q202): a play asked for while a login was under way is answered by that try, rather than setting off another
/// once it's over.
#[test]
fn an_ask_made_during_a_try_is_answered_by_that_try() {
    let mut r = Redial::new();
    let began = Instant::now() - Duration::from_secs(30);
    r.trying(began);
    let asked = began + Duration::from_secs(1);
    r.failed_at_start(began + Duration::from_secs(29));
    let now = Instant::now();
    assert!(r.tried_since(asked, now), "the try ended after the ask");
    assert!(!r.tried_since(now, now + REDIAL_FIRST), "a new ask, 5 s on, tries");
}

/// "Log in to Spotify" while logged in, as somebody else or as the same account: Liked Songs kept for the first account
/// are sent only to that account.
#[tokio::test]
async fn another_accounts_login_never_gets_the_lists_kept_for_the_last_one() {
    for (name, kept) in [("somebody else", false), ("someone", true)] {
        let (mut st, mut ev, _dir) = logged_in_with_a_code(|| Ok("a new token".into())).await;
        let f = Fixtures::new(|op, _| if op == "fetchLibraryTracks" { Ok(fixture("liked.json")) } else { Err(anyhow::anyhow!("not asked here")) });
        st.queries = f.clone();
        handle(&mut st, CatCmd::Tracks(library::LIKED.into())).await;
        let asked = f.asked.lock().unwrap().len();
        assert!(asked > 0);
        st.dial = Arc::new(move |s: Session, _| {
            s.set_username(name);
            s.set_user_attribute("type", "premium");
            Box::pin(async move { Ok(()) })
        });
        handle(&mut st, CatCmd::Login).await;
        events_until(&mut ev, Duration::from_millis(100), |_| false).await;
        handle(&mut st, CatCmd::Tracks(library::LIKED.into())).await;
        assert!(events_until(&mut ev, Duration::from_millis(100), |_| false).await.iter().any(|e| matches!(e, CatEvent::Tracks(_))));
        assert_eq!(f.asked.lock().unwrap().len() == asked, kept, "{name}");
    }
}

/// A list or an artist page that fails says which one it was, after the error that says why: a Client waiting for it
/// can stop saying "loading…".
#[tokio::test]
async fn a_failed_page_is_named() {
    let f = Fixtures::new(|_, _| Err(anyhow::anyhow!("timed out")));
    let (_dir, tx, mut ev) = catalogue(&f);
    for (cmd, uri) in [(CatCmd::Tracks as fn(String) -> CatCmd, "spotify:playlist:p"), (CatCmd::Artist, "spotify:artist:a")] {
        tx.send(cmd(uri.into())).await.unwrap();
        let why = next(&mut ev, |e| if let CatEvent::Error(m) = e { Some(m) } else { None }).await;
        assert!(why.contains("timed out"), "{why}");
        assert_eq!(next(&mut ev, |e| if let CatEvent::PageFailed(u) = e { Some(u) } else { None }).await, uri);
    }
}
