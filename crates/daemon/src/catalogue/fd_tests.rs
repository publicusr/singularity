//! #203: a Daemon that kept losing the network ran out of file descriptors, because every session it replaced kept
//! its sockets open. These drive the reconnects against a local stand-in for the network (sessions reach it as their
//! proxy, so nothing ever goes to Spotify) and count the connections the sessions still hold open.

use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// The network, on a local port. A plain request gets an empty `200` and its connection is kept open, as HTTP
/// keep-alive does; a `CONNECT` tunnel (TLS to apresolve, the access point) is refused, so that attempt fails, as
/// when Spotify can't be reached. `open` counts the connections whose other end hasn't closed them; `held`, those of them that answered a
/// plain request (the sessions' own, kept apart from the tunnels their failing requests open and close meanwhile).
struct FakeNet {
    port: u16,
    open: Arc<AtomicUsize>,
    held: Arc<AtomicUsize>,
}

impl FakeNet {
    async fn start() -> FakeNet {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (open, held) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (counted, kept) = (open.clone(), held.clone());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                counted.fetch_add(1, SeqCst);
                let (counted, kept) = (counted.clone(), kept.clone());
                tokio::spawn(async move {
                    let (mut buf, mut have, mut plain) = ([0u8; 4096], Vec::new(), false);
                    'conn: while let Ok(n @ 1..) = s.read(&mut buf).await {
                        have.extend_from_slice(&buf[..n]);
                        while let Some(end) = have.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head: Vec<u8> = have.drain(..end + 4).collect();
                            let reply: &[u8] = if head.starts_with(b"CONNECT") {
                                b"HTTP/1.1 403 Forbidden\r\ncontent-length: 0\r\n\r\n"
                            } else {
                                if !std::mem::replace(&mut plain, true) {
                                    kept.fetch_add(1, SeqCst);
                                }
                                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\n\r\n{}"
                            };
                            if s.write_all(reply).await.is_err() {
                                break 'conn;
                            }
                            // no tunnel: the attempt fails, and the connection is counted until the other end closes it
                            if head.starts_with(b"CONNECT") && s.shutdown().await.is_err() {
                                break 'conn;
                            }
                        }
                    }
                    counted.fetch_sub(1, SeqCst);
                    if plain {
                        kept.fetch_sub(1, SeqCst);
                    }
                });
            }
        });
        FakeNet { port, open, held }
    }

    /// A session's settings that reach only this network.
    fn config(&self) -> SessionConfig {
        SessionConfig { proxy: Some(format!("http://127.0.0.1:{}", self.port).parse().unwrap()), ..SessionConfig::default() }
    }

    fn open(&self) -> usize {
        self.open.load(SeqCst)
    }

    fn held(&self) -> usize {
        self.held.load(SeqCst)
    }

    /// `count` once it's had up to `wait` to come down to `want`.
    async fn after(&self, count: impl Fn(&FakeNet) -> usize, want: usize, wait: Duration) -> usize {
        let until = Instant::now() + wait;
        while count(self) > want && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        count(self)
    }
}

/// A session that holds one connection to `net` for as long as it lives (its HTTP client keeps it for the next
/// request), as a logged-in session holds its access point and the dealer's.
async fn holding(net: &FakeNet) -> Session {
    let session = Session::new(net.config(), None);
    let ask = http::Request::get("http://catalogue.invalid/hold").body(bytes::Bytes::new()).unwrap();
    session.http_client().request_body(ask).await.expect("the stand-in answers");
    session
}

/// What the counts below rest on: a session holds its connection while it lives, and lets go of it once it's gone.
#[tokio::test]
async fn a_session_holds_its_connection_while_it_lives() {
    let net = FakeNet::start().await;
    let (a, b) = (holding(&net).await, holding(&net).await);
    assert_eq!(net.held(), 2);
    drop(a);
    assert_eq!(net.after(FakeNet::held, 1, Duration::from_secs(3)).await, 1);
    drop(b);
    assert_eq!(net.after(FakeNet::held, 0, Duration::from_secs(3)).await, 0);
}

/// The process's open fds, for the log (the counted connections are what's asserted: other tests in this binary
/// open and close fds meanwhile).
fn fds() -> usize {
    crate::fds::open().unwrap_or_default()
}

/// A browsing State over `slot` in a scratch dir, not running; its events go nowhere.
fn idle_state(slot: SessionSlot) -> (State<NoQueries>, tempfile::TempDir) {
    no_real_login();
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
    let (ev_tx, mut ev) = mpsc::channel(1024);
    tokio::spawn(async move { while ev.recv().await.is_some() {} });
    let (connect_tx, connect_rx) = mpsc::unbounded_channel();
    std::mem::forget(connect_rx);
    let (browse_tx, browse_rx) = mpsc::unbounded_channel();
    (State::new(dirs, NoQueries, slot, ev_tx, connect_tx, Default::default(), browse_rx, browse_tx.downgrade()), dir)
}

/// Connect's remote on a session that holds a connection, then the Catalogue logs in again and replaces the session,
/// `n` times over, as on a network that keeps dropping: each new login gets a new remote (its dealer belongs to one
/// session). However many sessions came and went, each replaced one is shut down, and none still holds its connection
/// (#203).
#[tokio::test]
async fn a_replaced_session_lets_go_of_its_sockets() {
    const N: usize = 20;
    let net = FakeNet::start().await;
    let slot = session_slot();
    let (mut st, _dir) = idle_state(slot.clone());
    let (ev_tx, mut ev) = mpsc::channel(256);
    let (browse_tx, _browse_rx) = mpsc::unbounded_channel::<CatCmd>();
    let mut connect = connect::Connect::new(Identity::default(), slot.clone(), Default::default(), ev_tx, browse_tx.downgrade());
    // Spotify's dealer, without Spotify: the remote's streams come from the session's own dealer, as the real start's do
    connect.start = Arc::new(|session: Session| {
        Box::pin(async move {
            let updates: crate::connect::ClusterStream = session.dealer().listen_for("hm://connect-state/v1/cluster", librespot_core::dealer::protocol::Message::from_raw::<librespot_protocol::connect::ClusterUpdate>)?;
            let ids: crate::connect::ConnectionIds = session.dealer().listen_for("hm://pusher/v1/connections/", |_| Ok(String::new()))?;
            Ok((ConnectRemote::idle(session), Default::default(), updates, ids))
        })
    });
    let (to_connect, cmds) = mpsc::unbounded_channel();
    tokio::spawn(connect.run(cmds));
    let before = fds();
    let mut last: Option<Session> = None;
    for _ in 0..N {
        // the Catalogue logs in again: a new session in its place
        let session = holding(&net).await;
        st.set_session(Some(session.clone()));
        if let Some(old) = last.replace(session) {
            assert!(old.is_invalid(), "the session it replaced wasn't shut down");
        }
        to_connect.send(CatCmd::Devices).unwrap();
        let devices = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(e) = ev.recv().await {
                if matches!(e, CatEvent::Devices(_)) {
                    return;
                }
            }
        });
        devices.await.expect("the remote started");
    }
    // logged out: the last one goes too
    st.set_session(None);
    assert!(last.take().is_some_and(|s| s.is_invalid()), "the last session wasn't shut down");
    to_connect.send(CatCmd::Devices).unwrap();
    let left = net.after(FakeNet::held, 0, Duration::from_secs(3)).await;
    eprintln!("#203: {N} sessions replaced; connections still open {left}; the process's fds {before} -> {}", fds());
    assert_eq!(left, 0, "replaced sessions still hold their sockets");
}

/// Logins that fail (Spotify unreachable: no way through to apresolve or the access point), `n` times over, as the
/// Catalogue retries every few minutes on a broken network: each attempt lets go of its sockets.
#[tokio::test]
async fn failed_logins_let_go_of_their_sockets() {
    const N: usize = 10;
    no_real_login();
    let net = FakeNet::start().await;
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
    cache(&dirs).unwrap().save_credentials(&Credentials::with_access_token("not a real token"));
    let (ev_tx, mut ev) = mpsc::channel(1024);
    tokio::spawn(async move { while ev.recv().await.is_some() {} });
    let (connect_tx, _connect_rx) = mpsc::unbounded_channel();
    let (browse_tx, browse_rx) = mpsc::unbounded_channel();
    let mut st = State::new(dirs, NoQueries, session_slot(), ev_tx, connect_tx, Default::default(), browse_rx, browse_tx.downgrade());
    st.config = net.config();
    let before = fds();
    for _ in 0..N {
        tokio::time::timeout(Duration::from_secs(30), st.reconnect()).await.expect("a failing login ends");
        assert!(st.session.is_none(), "the stand-in let a login in");
    }
    let left = net.after(FakeNet::open, 0, Duration::from_secs(3)).await;
    eprintln!("#203: {N} failed logins; connections still open {left}; the process's fds {before} -> {}", fds());
    assert_eq!(left, 0, "failed logins still hold their sockets");
}

/// The Catalogue shuts down the session it replaces (librespot's dealer on it is closed too, which these can't see
/// without Spotify), and only that one: the same session set again stays.
#[tokio::test]
async fn the_catalogue_shuts_down_the_session_it_replaces() {
    let (ev_tx, _ev) = mpsc::channel(16);
    let (connect_tx, _connect_rx) = mpsc::unbounded_channel();
    let (browse_tx, browse_rx) = mpsc::unbounded_channel();
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
    let mut st = State::new(dirs, NoQueries, session_slot(), ev_tx, connect_tx, Default::default(), browse_rx, browse_tx.downgrade());
    let (a, b) = (Session::new(SessionConfig::default(), None), Session::new(SessionConfig::default(), None));
    st.set_session(Some(a.clone()));
    st.set_session(Some(a.clone()));
    assert!(!a.is_invalid(), "set again, it was shut down");
    st.set_session(Some(b.clone()));
    assert!(a.is_invalid(), "replaced, it wasn't shut down");
    st.set_session(None);
    assert!(b.is_invalid(), "gone, it wasn't shut down");
}

/// A Catalogue that panics with a session in its slot: the supervisor starts it again, and shuts that session down
/// (the dead one's State can't), so it lets go of its sockets (#203).
#[tokio::test]
async fn a_catalogue_that_panics_shuts_its_session_down() {
    no_real_login();
    let net = FakeNet::start().await;
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs { credentials: dir.path().join("creds"), queries: dir.path().join("q.json") };
    let session = holding(&net).await;
    // the first Catalogue is logged in (its session in the slot); its query port panics when asked
    let first = Arc::new(std::sync::Mutex::new(Some(session.clone())));
    let (tx, mut ev) = spawn_with(dirs, Identity::default(), move |slot| {
        if let Some(s) = first.lock().unwrap().take() {
            slot.send_replace(Some(s));
        }
        Panics
    });
    let (reply, _answer) = tokio::sync::oneshot::channel();
    tx.send(CatCmd::Query { op: "x".into(), vars: Value::Null, reply }).await.unwrap();
    let stopped = tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(e) = ev.recv().await {
            if matches!(e, CatEvent::TaskStopped(..)) {
                return;
            }
        }
    });
    stopped.await.expect("the Catalogue didn't panic");
    assert!(session.is_invalid(), "the dead Catalogue's session wasn't shut down");
    drop(session);
    assert_eq!(net.after(FakeNet::held, 0, Duration::from_secs(3)).await, 0, "it still holds its socket");
}

/// A query port that panics when asked: a bug in the Catalogue.
#[derive(Clone)]
struct Panics;

impl Fetch for Panics {
    async fn query(&mut self, op: &str, _: Value) -> anyhow::Result<Value> {
        panic!("a bug, asked {op}")
    }
}

/// A query port that's never asked.
#[derive(Clone)]
struct NoQueries;

impl Fetch for NoQueries {
    async fn query(&mut self, op: &str, _: Value) -> anyhow::Result<Value> {
        anyhow::bail!("{op} wasn't expected")
    }
}
