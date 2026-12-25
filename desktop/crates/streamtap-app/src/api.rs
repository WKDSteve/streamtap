//! The capture API: how another program on this computer finds, starts, stops and follows captures (`docs/API.md`).
//!
//! A loopback socket of its own, one JSON object per line. `api.json` names the port and a key, both new at each start;
//! only a program that proves the key may ask to be paired, and only the user pairs it (the same question and the same
//! list as for a browser). A paired program gets an id and a token of its own and proves the token over fresh nonces
//! on every connection. Before that proof the app says nothing but its half of the handshake.
//!
//! The token of a program is derived from a secret that stays in `api-secret.json`, so no list of tokens is kept: the
//! approvals (`pairings.json`) hold the ids, and an id that is not there (any more) is nobody.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;
use serde_json::{json, Value};
use streamtap_core::overview::{codecs, overview, BufferView};
use streamtap_core::wire::IndexRow;
use streamtap_host::auth::{self, Role};
use streamtap_host::framing::read_line;
use streamtap_host::proto::SourceState;

use crate::captures::{self, CaptureInfo};
use crate::hub::{read_line_until, Hub, TabView, NO_WATCH};
use crate::paths;
use crate::secret::Token;
use crate::AppState;

/// The versions this app speaks.
const VERSIONS: [u32; 1] = [1];
/// What a program can ask for, by name: a later version of the app adds names, it does not take one away.
const CAPABILITIES: [&str; 6] = [
    "sessions",
    "control",
    "events",
    "captures",
    "live",
    "watch-only",
];
/// Port and key for the programs of this user.
pub(crate) const API_FILE: &str = "api.json";
/// What the tokens are derived from; for the app only.
pub(crate) const SECRET_FILE: &str = "api-secret.json";
/// Connections at once, proven or not.
const MAX_CONNECTIONS: usize = 8;
/// Of those, the ones that have not yet proved the key or a token (the handshake takes up to
/// `HANDSHAKE_TIMEOUT`): a small share, so that programs without the key cannot take the places of paired ones.
const MAX_UNPROVEN: usize = 3;
/// Longest line a program may send.
const MAX_LINE: usize = 4096;
/// The whole handshake has to be over by then.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the question to the user stays open.
const PAIR_TIMEOUT: Duration = Duration::from_secs(120);
/// Longest a write may block: a program that does not read is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
/// How often a connection looks for news, and whether its program is still paired.
const TICK: Duration = Duration::from_millis(500);
/// The list of captures is read from disk at most this often, however many ask.
const LIST_AGE: Duration = Duration::from_millis(400);
/// Most of an index that is read; what lies behind it is left out and the answer says so.
const MAX_INDEX: u64 = 32 * 1024 * 1024;
/// Events of one kind for one `SourceBuffer` in one tick: a page can switch as often as it likes.
const MAX_EVENTS: usize = 32;
const MAX_NAME: usize = 40;

/// The first two lines of a program.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case", deny_unknown_fields)]
enum Opening {
    Hello {
        versions: Vec<u32>,
        nonce: String,
        #[serde(default)]
        client: Option<String>,
    },
    Auth {
        proof: String,
    },
    Pair {
        name: String,
        proof: String,
    },
}

/// What a paired program may ask.
#[derive(Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case", deny_unknown_fields)]
enum Request {
    Ping {
        id: u64,
    },
    Sessions {
        id: u64,
    },
    Start {
        id: u64,
        session: String,
        #[serde(default)]
        keep: Option<bool>,
    },
    Stop {
        id: u64,
        session: String,
    },
    Captures {
        id: u64,
    },
    Capture {
        id: u64,
        capture: String,
    },
    Stream {
        id: u64,
        capture: String,
    },
    Subscribe {
        id: u64,
    },
}

/// Why a request was refused: a word for the program and a sentence for its user.
struct Refusal(&'static str, String);

type Answer = Result<Value, Refusal>;

fn refuse(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal(code, message.into())
}

/// A name a program gives itself: it is what the user decides on, so plain ASCII that cannot pretend much.
fn name_ok(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ._-".contains(&b))
        && name.trim() == name
}

/// The rows of one index, read on from where the last look ended.
#[derive(Default)]
struct Rows {
    pos: u64,
    rows: Vec<IndexRow>,
}

impl Rows {
    /// Reads what the index gained; whether all of it was read.
    fn update(&mut self, path: &Path) -> bool {
        let Ok(mut f) = File::open(path) else {
            return true;
        };
        let len = f.metadata().map_or(0, |m| m.len());
        if len < self.pos {
            *self = Self::default();
        }
        let room = MAX_INDEX.saturating_sub(self.pos);
        let mut data = Vec::new();
        if f.seek(SeekFrom::Start(self.pos)).is_err()
            || f.take(room).read_to_end(&mut data).is_err()
        {
            return false;
        }
        let end = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        // A line that is no row (a crash in the middle of a write) is left out, as the mux does.
        self.rows.extend(
            data[..end]
                .split(|b| *b == b'\n')
                .filter_map(|l| serde_json::from_slice::<IndexRow>(l).ok()),
        );
        self.pos += end as u64;
        len <= MAX_INDEX
    }
}

struct Shared {
    state: AppState,
    hub: Arc<Hub>,
    key: Token,
    secret: Token,
    open: AtomicUsize,
    /// How many of `open` have not proved anything yet.
    unproven: AtomicUsize,
    list: Mutex<Option<(Instant, Arc<Listing>)>>,
    /// The captures somebody got a live stream of, with their site and title. A thread looks after them while there
    /// is one (`guard`).
    lent: Mutex<BTreeMap<String, (String, String)>>,
}

/// The captures as they were last read.
struct Listing {
    root: PathBuf,
    captures: Vec<CaptureInfo>,
    /// Why `root` could not be read this time; `captures` are then the ones known from before. A folder that cannot be
    /// read is not an empty one: the captures in it are still there and would all look new after the next good look.
    failed: Option<std::io::Error>,
}

/// The listening side. Dropping it removes `api.json`, so nobody looks for a dead port.
pub(crate) struct Server {
    file: PathBuf,
    #[cfg(test)]
    pub(crate) port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.file);
    }
}

/// Writes `value` to `file` through a temporary one; on Unix nobody but the user can read it.
fn write_private(file: &Path, value: &Value) -> Result<(), String> {
    let tmp = file.with_extension("json.tmp");
    let write = || -> std::io::Result<()> {
        let _ = fs::remove_file(&tmp);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
            .open(&tmp)?
            .write_all(value.to_string().as_bytes())?;
        fs::rename(&tmp, file)
    };
    write().map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// The secret of this installation, made on first use. A file that cannot be read is an error and stays as it is: a
/// new secret would unpair every program without a word.
fn load_secret(dir: &Path) -> Result<Token, String> {
    let file = dir.join(SECRET_FILE);
    match fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| Some(v.get("secret")?.as_str()?.to_owned()))
            .filter(|s| auth::is_nonce(s))
            .map(Token::from)
            .ok_or_else(|| format!("{} holds no secret", file.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let secret = auth::nonce().map_err(|e| e.to_string())?;
            write_private(&file, &json!({ "secret": secret }))?;
            Ok(Token::from(secret))
        }
        Err(e) => Err(format!("cannot read {}: {e}", file.display())),
    }
}

impl Server {
    /// Listens on a loopback port of the system's choosing and names it in `dir/api.json`.
    pub(crate) fn start(state: &AppState, dir: &Path) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("cannot open the capture API: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let secret = load_secret(dir)?;
        let key = auth::nonce().map_err(|e| e.to_string())?;
        let file = dir.join(API_FILE);
        write_private(&file, &json!({ "port": port, "key": key }))?;
        let hub = Arc::clone(&state.lock().hub);
        let shared = Arc::new(Shared {
            state: state.clone(),
            hub,
            key: Token::from(key),
            secret,
            open: AtomicUsize::new(0),
            unproven: AtomicUsize::new(0),
            list: Mutex::new(None),
            lent: Mutex::new(BTreeMap::new()),
        });
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                // The places are taken here, before a thread exists: a flood of connections costs no threads
                // beyond `MAX_CONNECTIONS`.
                let open = shared.open.fetch_add(1, Ordering::SeqCst);
                let unproven = shared.unproven.fetch_add(1, Ordering::SeqCst);
                if open >= MAX_CONNECTIONS || unproven >= MAX_UNPROVEN {
                    shared.open.fetch_sub(1, Ordering::SeqCst);
                    shared.unproven.fetch_sub(1, Ordering::SeqCst);
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                let shared = Arc::clone(&shared);
                std::thread::spawn(move || {
                    let _slot = Slot(&shared.open);
                    serve(&shared, &stream, Slot(&shared.unproven));
                    let _ = stream.shutdown(Shutdown::Both);
                });
            }
        });
        Ok(Self {
            file,
            #[cfg(test)]
            port,
        })
    }
}

/// Whether a capture belongs to a tab by its title: the capture's title starts with the tab's. A tab without a title
/// names nothing, so it matches only a capture that has none either, not every capture of its site.
fn same_title(capture: &str, tab: &str) -> bool {
    capture.starts_with(tab) && (!tab.is_empty() || capture.is_empty())
}

/// A connection's place (or its share among the unproven); freed when dropped.
struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn send(mut to: &TcpStream, msg: &Value) -> bool {
    let mut line = msg.to_string().into_bytes();
    line.push(b'\n');
    to.write_all(&line).and_then(|()| to.flush()).is_ok()
}

/// The handshake, then the questions. Whoever proves nothing gets no word but the app's `hello`.
fn serve(api: &Arc<Shared>, stream: &TcpStream, unproven: Slot<'_>) {
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut lines = BufReader::new(reader);
    let until = Instant::now() + HANDSHAKE_TIMEOUT;
    let mut opening = || {
        read_line_until(&mut lines, MAX_LINE, until)
            .and_then(|l| serde_json::from_slice::<Opening>(&l).ok())
    };
    let Some(Opening::Hello {
        versions,
        nonce,
        client,
    }) = opening()
    else {
        return;
    };
    if !auth::is_nonce(&nonce) {
        return;
    }
    let Some(version) = VERSIONS.iter().rev().find(|v| versions.contains(v)) else {
        send(stream, &json!({ "t": "hello", "versions": VERSIONS }));
        return;
    };
    // An id nobody has is answered like no id at all: the program sees that the proof is not made with its token.
    let client = client.filter(|c| api.hub.program_known(c));
    let secret = client.as_ref().map_or_else(
        || api.key.clone(),
        |c| Token::from(auth::derive(api.secret.expose(), c)),
    );
    let Ok(own) = auth::nonce() else { return };
    let hello = json!({
        "t": "hello",
        "versions": VERSIONS,
        "version": version,
        "app": env!("CARGO_PKG_VERSION"),
        "capabilities": CAPABILITIES,
        "nonce": own,
        "proof": auth::proof(secret.expose(), Role::ApiApp, &nonce, &own),
    });
    if !send(stream, &hello) {
        return;
    }
    let proves =
        |claimed: &str| auth::proves(secret.expose(), Role::ApiProgram, &nonce, &own, claimed);
    match (opening(), client) {
        (Some(Opening::Auth { proof }), Some(client)) if proves(&proof) => {
            drop(unproven);
            converse(api, stream, &mut lines, &client);
        }
        (Some(Opening::Pair { name, proof }), None) if proves(&proof) && name_ok(&name) => {
            drop(unproven);
            pair(api, stream, &name);
        }
        _ => {}
    }
}

/// Asks the user and tells the program what they said. It ends with the connection: a paired program connects anew.
fn pair(api: &Shared, stream: &TcpStream, name: &str) {
    let Ok(id) = auth::nonce().map(|n| n[..32].to_owned()) else {
        return;
    };
    let Some(question) = api.hub.ask_program(name, &id) else {
        send(stream, &json!({ "t": "busy" }));
        return;
    };
    let mut answer = None;
    if send(stream, &json!({ "t": "pending" })) {
        let until = Instant::now() + PAIR_TIMEOUT;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
        while Instant::now() < until {
            answer = api.hub.program_answer(question);
            // The program has nothing to say now: a byte or the end of the stream withdraws the question.
            let quiet = matches!(stream.peek(&mut [0u8; 1]), Err(e) if matches!(
                e.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ));
            if answer.is_some() || !quiet {
                break;
            }
        }
    }
    // An answer given in the last moment counts: `forget` returns it.
    match api.hub.forget_program(question).or(answer) {
        Some(true) => {
            let token = auth::derive(api.secret.expose(), &id);
            send(
                stream,
                &json!({ "t": "paired", "client": id, "token": token }),
            );
        }
        Some(false) => {
            send(stream, &json!({ "t": "denied" }));
        }
        None => {}
    }
}

/// Answers a paired program until it goes or loses its pairing.
fn converse(api: &Arc<Shared>, stream: &TcpStream, lines: &mut BufReader<TcpStream>, client: &str) {
    let _online = Online::new(&api.hub, client);
    // Windows keeps the time limits of a socket per handle: each is set on the clone it is meant for.
    let _ = lines.get_ref().set_read_timeout(None);
    let Ok(out) = stream.try_clone() else { return };
    let _ = out.set_write_timeout(Some(WRITE_TIMEOUT));
    // Answers and events come from two threads; a line is written whole.
    let out = Arc::new(Mutex::new(out));
    let say = |msg: &Value| send(&out.lock().unwrap_or_else(PoisonError::into_inner), msg);
    if !say(&json!({ "t": "ready" })) {
        return;
    }
    let news: Arc<Mutex<Option<News>>> = Arc::default();
    let over = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (api, out, news, over) = (
            Arc::clone(api),
            Arc::clone(&out),
            Arc::clone(&news),
            Arc::clone(&over),
        );
        let client = client.to_owned();
        std::thread::spawn(move || watch(&api, &client, &out, &news, &over))
    };
    while let Ok(Some(line)) = read_line(lines, MAX_LINE) {
        if !api.hub.program_known(client) {
            break;
        }
        let (id, answer) = match serde_json::from_slice::<Request>(&line) {
            Ok(request) => api.answer(request, client, &news),
            Err(e) => {
                let id = serde_json::from_slice::<Value>(&line)
                    .ok()
                    .and_then(|v| v.get("id")?.as_u64());
                (id, Err(refuse("bad-request", e.to_string())))
            }
        };
        let msg = match answer {
            Ok(result) => json!({ "t": "result", "id": id, "result": result }),
            Err(Refusal(code, message)) => {
                json!({ "t": "error", "id": id, "code": code, "message": message })
            }
        };
        if !say(&msg) {
            break;
        }
    }
    over.store(true, Ordering::SeqCst);
    let _ = watcher.join();
}

/// Marks a program as connected while its connection lives.
struct Online<'a>(&'a Hub, &'a str);

impl<'a> Online<'a> {
    fn new(hub: &'a Hub, client: &'a str) -> Self {
        hub.program_online(client, true);
        Self(hub, client)
    }
}

impl Drop for Online<'_> {
    fn drop(&mut self) {
        self.0.program_online(self.1, false);
    }
}

/// Every tick: ends the connection of a program that was revoked, and tells a subscriber the news.
fn watch(
    api: &Shared,
    client: &str,
    out: &Mutex<TcpStream>,
    news: &Mutex<Option<News>>,
    over: &AtomicBool,
) {
    while !over.load(Ordering::SeqCst) {
        std::thread::sleep(TICK);
        let mut alive = api.hub.program_known(client);
        if alive {
            // Held while they are sent, so the answer to `subscribe` is never behind the first event.
            let mut news = news.lock().unwrap_or_else(PoisonError::into_inner);
            let events = news.as_mut().map_or_else(Vec::new, |n| n.look(api));
            let out = out.lock().unwrap_or_else(PoisonError::into_inner);
            alive = events.iter().all(|e| send(&out, e));
        }
        if !alive {
            let _ = out
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .shutdown(Shutdown::Both);
            return;
        }
    }
}

fn text(value: &str, max: usize) -> String {
    captures::display_text(value, max)
}

fn codecs_of(mime: &str) -> Vec<String> {
    codecs(&text(mime, 200))
}

fn ms(us: i64) -> i64 {
    us / 1000
}

/// What the list of captures says about one of them.
fn summary(c: &CaptureInfo) -> Value {
    let buffers: Vec<Value> = c
        .source_buffers
        .iter()
        .map(|b| {
            json!({
                "source_buffer": b.sb,
                "container": text(&b.kind, 20),
                "codecs": codecs_of(&b.mime),
                "bytes": b.bytes,
                "segments": b.segments,
            })
        })
        .collect();
    json!({
        "capture": c.id,
        "title": c.title,
        "host": c.host,
        "started": c.started,
        "duration_ms": c.duration_ms,
        "bytes": c.bytes,
        "live": c.live,
        "kept": c.kept,
        "drm": c.drm,
        "muxed": c.muxed,
        "source_buffers": buffers,
    })
}

/// One `SourceBuffer` with its parts and gaps.
fn detail(b: &BufferView) -> Value {
    let parts: Vec<Value> = b
        .parts
        .iter()
        .map(|p| {
            json!({
                "part": p.part,
                "codecs": codecs_of(&p.mime),
                "bytes": p.bytes,
                "segments": p.segments,
                "start_ms": p.range.map(|r| ms(r.0)),
                "end_ms": p.range.map(|r| ms(r.1)),
            })
        })
        .collect();
    let gaps: Option<Vec<Value>> = b.gaps.as_ref().map(|g| {
        g.iter()
            .map(|(from, to)| json!({ "start_ms": ms(*from), "end_ms": ms(*to) }))
            .collect()
    });
    json!({
        "source_buffer": b.sb,
        "media_source": b.ms,
        "container": text(&b.kind, 20),
        "parts": parts,
        "quality_changes": b.order.len().saturating_sub(1),
        "gaps": gaps,
    })
}

impl Shared {
    fn sink_runs(&self) -> bool {
        let mut g = self.state.lock();
        g.refresh_sink();
        g.sink_running()
    }

    fn captures(&self) -> Arc<Listing> {
        let mut list = self.list.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, seen)) = list.as_ref().filter(|(at, _)| at.elapsed() < LIST_AGE) {
            return Arc::clone(seen);
        }
        let mut g = self.state.lock();
        g.refresh_sink();
        let (root, run) = (g.settings.captures_dir.clone(), g.sink_run());
        let (captures, failed) =
            match captures::scan(&root, &mut g.index_cache, run, SystemTime::now()) {
                Ok(captures) => (captures, None),
                Err(e) => {
                    let known = list.as_ref().filter(|(_, seen)| seen.root == root);
                    let known = known.map(|(_, seen)| seen.captures.clone());
                    (known.unwrap_or_default(), Some(e))
                }
            };
        let seen = Arc::new(Listing {
            root,
            captures,
            failed,
        });
        *list = Some((Instant::now(), Arc::clone(&seen)));
        seen
    }

    /// The tabs of the paired browsers that hold a video, by id. A capture is not told which tab it came from, so
    /// the running ones are found by site and title.
    fn sessions(&self) -> BTreeMap<String, Value> {
        let list = self.captures();
        let mut out = BTreeMap::new();
        for c in self.hub.view().connections.iter().filter(|c| c.approved) {
            for t in &c.tabs {
                let title = text(&t.title, 300);
                let running: Vec<&CaptureInfo> = list
                    .captures
                    .iter()
                    .filter(|x| t.tapping && x.live && x.host == t.host)
                    .filter(|x| same_title(x.title.trim(), title.trim()))
                    .collect();
                let mut found: Vec<String> = Vec::new();
                for codec in running
                    .iter()
                    .flat_map(|x| &x.source_buffers)
                    .flat_map(|b| codecs_of(&b.mime))
                {
                    if !found.contains(&codec) {
                        found.push(codec);
                    }
                }
                let source = t.source.as_ref();
                let locked = t.drm || source.is_some_and(|s| s.state == SourceState::Locked);
                let id = format!("{}-{}", c.id, t.id);
                let session = json!({
                    "session": id,
                    "browser": c.browser,
                    "tab": t.id,
                    "title": title,
                    "host": t.host,
                    "active": t.active,
                    "drm": t.drm,
                    "locked": locked,
                    "capturing": t.tapping,
                    "watch": t.watch,
                    "captures": running.iter().map(|x| &x.id).collect::<Vec<_>>(),
                    "codecs": found,
                });
                out.insert(id, session);
            }
        }
        out
    }

    /// `keep` as the program said it. When it did not, a tab that is only watched stays that: nobody but the user, or a
    /// program that says so, turns it into one that is kept.
    fn switch(&self, session: &str, on: bool, keep: Option<bool>) -> Answer {
        let gone = || refuse("not-found", "no such session");
        let (conn, tab) = session.split_once('-').ok_or_else(gone)?;
        let conn: u64 = conn.parse().map_err(|_| gone())?;
        let tab: u32 = tab.parse().map_err(|_| gone())?;
        let sessions = self.sessions();
        let known = sessions.get(session).ok_or_else(gone)?;
        if on {
            if known["drm"] == true {
                return Err(refuse(
                    "drm",
                    "this session is DRM-protected and never captured",
                ));
            }
            if known["locked"] == true {
                return Err(refuse(
                    "locked",
                    "the source group of this session is locked in the app",
                ));
            }
            if !self.sink_runs() {
                return Err(refuse("sink-stopped", "the sink is not running"));
            }
        }
        let keep = keep.unwrap_or(known["watch"] != "only" && known["watch"] != "refused");
        if on && !keep && known["watch"].is_null() {
            return Err(refuse("unsupported", NO_WATCH));
        }
        self.hub
            .request_tap(conn, tab, on, keep)
            .map_err(|e| refuse("failed", e))?;
        Ok(json!({}))
    }

    fn capture(&self, id: &str) -> Answer {
        let gone = || refuse("not-found", "no such capture");
        let list = self.captures();
        let info = list.captures.iter().find(|c| c.id == id).ok_or_else(gone)?;
        let root = self.state.lock().settings.captures_dir.clone();
        let dir = info.dir(&root).map_err(|_| gone())?;
        let mut rows = Rows::default();
        let complete = rows.update(&dir.join("index.jsonl"));
        let mut out = summary(info);
        out["source_buffers"] = overview(&rows.rows).iter().map(detail).collect();
        out["complete"] = complete.into();
        // The folder of one that is only watched is nothing to rely on: it goes with the capture.
        out["folder"] = info.kept.then(|| dir.display().to_string()).into();
        out["result"] = paths::result_file(&dir)
            .map(|(file, _)| file.display().to_string())
            .into();
        Ok(out)
    }

    /// Whether the capture of this site and title comes from a tab whose source the user locked. The title of a page can
    /// change while it runs: when no tab has that of the capture any more, one locked tab of its site is enough.
    fn is_locked(&self, host: &str, title: &str) -> bool {
        let view = self.hub.view();
        let tabs = view.connections.iter().filter(|c| c.approved);
        let tabs = tabs.flat_map(|c| &c.tabs).filter(|t| t.host == host);
        let locked = |t: &TabView| {
            let source = t.source.as_ref();
            source.is_some_and(|s| s.state == SourceState::Locked)
        };
        let (own, others): (Vec<&TabView>, Vec<&TabView>) =
            tabs.partition(|t| same_title(title.trim(), text(&t.title, 300).trim()));
        if own.is_empty() {
            return others.into_iter().any(locked);
        }
        own.into_iter().any(|t| t.drm || locked(t))
    }

    fn lent(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, (String, String)>> {
        self.lent.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that somebody gets a stream of this capture, before there is one.
    fn lend(self: &Arc<Self>, info: &CaptureInfo) -> std::io::Result<()> {
        let mut lent = self.lent();
        if lent.is_empty() {
            let api = Arc::clone(self);
            std::thread::Builder::new().spawn(move || api.guard())?;
        }
        lent.insert(info.id.clone(), (info.host.clone(), info.title.clone()));
        Ok(())
    }

    /// Every tick, while a capture is lent: ends the streams of those whose source was locked. The page's side only
    /// stops copying then; its capture stays open, and a reader could go on with what is in the window.
    fn guard(&self) {
        loop {
            std::thread::sleep(TICK);
            // Read before the look at the sink: what is lent after that look is not judged by it.
            let lent = self.lent().clone();
            let runs = self.sink_runs();
            let list = self.captures();
            let known = |id: &str| list.captures.iter().find(|c| c.id == id).map(|c| c.live);
            let over = |id: &str| is_over(list.failed.is_none(), known(id));
            for (id, of) in lent {
                if !runs || over(&id) {
                    self.lent().remove(&id);
                } else if self.is_locked(&of.0, &of.1) {
                    // Taken out before the streams end: one that is lent anew meanwhile, unlocked again, stays in.
                    self.lent().remove(&id);
                    if !self.end_streams(&id) {
                        // A sink that did not answer is asked again at the next tick.
                        self.lent().insert(id, of);
                    }
                }
            }
            // Decided under the lock `lend` holds, so no capture is lent to a guard that is about to go.
            let lent = self.lent();
            if lent.is_empty() {
                return;
            }
        }
    }

    fn end_streams(&self, capture: &str) -> bool {
        let (port, token) = self.sink_door();
        crate::phones::end_streams_of(port, &token, capture)
    }

    fn sink_door(&self) -> (u16, Token) {
        let g = self.state.lock();
        (g.settings.port, g.settings.token.clone())
    }

    /// The address and the token of the live stream of a running capture, made by the sink for `client`.
    fn stream(self: &Arc<Self>, id: &str, client: &str) -> Answer {
        let list = self.captures();
        let info = list.captures.iter().find(|c| c.id == id);
        let info = info.ok_or_else(|| refuse("not-found", "no such capture"))?;
        if info.drm {
            return Err(refuse(
                "drm",
                "this capture is DRM-protected and has no stream",
            ));
        }
        if !info.live {
            return Err(refuse("not-live", "this capture is over"));
        }
        let locked = || {
            let why = "the source group of this capture is locked in the app";
            refuse("locked", why)
        };
        if self.is_locked(&info.host, &info.title) {
            return Err(locked());
        }
        if !self.sink_runs() {
            return Err(refuse("sink-stopped", "the sink is not running"));
        }
        // Asked without the lock: the page and the other programs do not wait for the sink's answer.
        let (port, token) = self.sink_door();
        self.lend(info)
            .map_err(|e| refuse("failed", format!("cannot look after the stream: {e}")))?;
        let (at, stream) =
            crate::phones::open_stream(port, &token, id, client).map_err(|(code, sentence)| {
                let known = ["not-live", "unsupported", "drm"];
                let code = known.into_iter().find(|k| *k == code);
                refuse(code.unwrap_or("failed"), sentence)
            })?;
        // Revoked while the sink was asked: the streams were taken back before this one was there.
        if !self.hub.program_known(client) {
            crate::phones::end_streams(port, &token, client);
            return Err(refuse("failed", "the pairing was revoked"));
        }
        if self.is_locked(&info.host, &info.title) {
            self.end_streams(id);
            return Err(locked());
        }
        Ok(json!({ "url": format!("http://127.0.0.1:{at}/live/{id}"), "token": stream }))
    }

    fn answer(
        self: &Arc<Self>,
        request: Request,
        client: &str,
        news: &Mutex<Option<News>>,
    ) -> (Option<u64>, Answer) {
        match request {
            Request::Ping { id } => (Some(id), Ok(json!({}))),
            Request::Sessions { id } => {
                let sessions: Vec<Value> = self.sessions().into_values().collect();
                let sink = self.sink_runs();
                (
                    Some(id),
                    Ok(json!({ "sink_running": sink, "sessions": sessions })),
                )
            }
            Request::Start { id, session, keep } => (Some(id), self.switch(&session, true, keep)),
            Request::Stop { id, session } => (Some(id), self.switch(&session, false, None)),
            Request::Captures { id } => {
                let list = self.captures();
                // The folder does not exist before the first capture: that is an empty list, not a failure.
                let failed = list.failed.as_ref();
                let failed = failed.filter(|e| e.kind() != std::io::ErrorKind::NotFound);
                let answer = if let Some(e) = failed {
                    let why = format!("cannot read the captures directory: {e}");
                    Err(refuse("failed", why))
                } else {
                    let all: Vec<Value> = list.captures.iter().map(summary).collect();
                    Ok(json!({ "captures": all }))
                };
                (Some(id), answer)
            }
            Request::Capture { id, capture } => (Some(id), self.capture(&capture)),
            Request::Stream { id, capture } => (Some(id), self.stream(&capture, client)),
            Request::Subscribe { id } => {
                let mut news = news.lock().unwrap_or_else(PoisonError::into_inner);
                if news.is_none() {
                    *news = Some(News::now(self));
                }
                (Some(id), Ok(json!({})))
            }
        }
    }
}

/// What a subscriber was told already.
struct News {
    sessions: BTreeMap<String, Value>,
    /// The folder whose captures are known; None until one was read.
    root: Option<PathBuf>,
    /// Every capture seen so far; one that is live with what is known of it.
    captures: HashMap<String, Option<Live>>,
}

/// A running capture as the subscriber knows it.
#[derive(Default)]
struct Live {
    rows: Rows,
    /// What the list last said about it, for the end of one that goes with its folder.
    last: Value,
    /// Per `SourceBuffer`: the runs of media and the starts of the gaps that were told.
    told: HashMap<u32, (usize, HashSet<i64>)>,
}

impl Live {
    fn look(&mut self, id: &str, dir: &Path) -> Vec<Value> {
        self.rows.update(&dir.join("index.jsonl"));
        let mut events = Vec::new();
        for b in overview(&self.rows.rows) {
            let (runs, gaps) = self.told.entry(b.sb).or_default();
            // The first run is the start, not a change.
            for part in b.order.iter().skip((*runs).max(1)).take(MAX_EVENTS) {
                let mime = b.parts.iter().find(|p| p.part == *part);
                events.push(json!({
                    "t": "event", "event": "quality", "capture": id, "source_buffer": b.sb,
                    "part": part, "codecs": codecs_of(mime.map_or("", |p| &p.mime)),
                }));
            }
            *runs = b.order.len();
            let mut left = MAX_EVENTS;
            for (from, to) in b.gaps.unwrap_or_default() {
                if gaps.insert(from) && left > 0 {
                    left -= 1;
                    events.push(json!({
                        "t": "event", "event": "gap", "capture": id, "source_buffer": b.sb,
                        "start_ms": ms(from), "end_ms": ms(to),
                    }));
                }
            }
        }
        events
    }
}

impl News {
    /// The state a subscription begins with: only what changes after it is an event.
    fn now(api: &Shared) -> Self {
        let mut news = Self {
            sessions: BTreeMap::new(),
            root: None,
            captures: HashMap::new(),
        };
        // What runs is read, so its past makes no events.
        let _ = news.look(api);
        news
    }

    /// The events since the last look.
    fn look(&mut self, api: &Shared) -> Vec<Value> {
        let mut events = Vec::new();
        let sessions = api.sessions();
        let mut say = |change: &str, session: &Value| {
            events.push(
                json!({ "t": "event", "event": "session", "change": change, "session": session }),
            );
        };
        for (id, session) in &sessions {
            match self.sessions.get(id) {
                None => say("new", session),
                Some(before) if before != session => say("changed", session),
                Some(_) => {}
            }
        }
        for (id, session) in &self.sessions {
            if !sessions.contains_key(id) {
                say("gone", session);
            }
        }
        self.sessions = sessions;

        let seen = api.captures();
        // Not read: nothing is known to have changed, and nothing may be forgotten.
        if seen.failed.is_some() {
            return events;
        }
        let (root, list) = (&seen.root, &seen.captures);
        // The first look at a folder (also after the user chose another one): what is over there is known and done.
        let same_root = self.root.as_ref() == Some(root);
        if !same_root {
            self.root = Some(root.clone());
            for c in list.iter().filter(|c| !c.live) {
                self.captures.insert(c.id.clone(), None);
            }
        }
        // The oldest first, as they happened.
        for c in list.iter().rev() {
            let new = !self.captures.contains_key(&c.id);
            let known = self
                .captures
                .entry(c.id.clone())
                .or_insert_with(|| Some(Live::default()));
            let Some(live) = known else { continue };
            if new {
                events.push(
                    json!({ "t": "event", "event": "capture-started", "capture": summary(c) }),
                );
            }
            if let Ok(dir) = c.dir(root) {
                events.extend(live.look(&c.id, &dir));
            }
            live.last = summary(c);
            if !c.live {
                *known = None;
                events
                    .push(json!({ "t": "event", "event": "capture-ended", "capture": summary(c) }));
            }
        }
        // The end of one that was only watched is that it is not there any more.
        self.captures.retain(|id, known| {
            let there = list.iter().any(|c| c.id == *id);
            if let Some(live) = known.as_mut().filter(|_| !there && same_root) {
                let mut gone = live.last.take();
                gone["live"] = false.into();
                events.push(json!({ "t": "event", "event": "capture-ended", "capture": gone }));
            }
            there
        });
        events
    }
}

/// Whether a capture is over, by what the list says of it (`live`; `None`: it is not there). One that is only watched is
/// in no list any more then. A list that could not be read says nothing.
fn is_over(read: bool, live: Option<bool>) -> bool {
    read && live != Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{built_sink, free_port, state, wait_for};
    use streamtap_host::proto::{HostMsg, TabInfo, TabSource, WatchState, ALLOWED_ORIGIN};
    use streamtap_testkit::api::{
        check_handshake, check_paired, pair, Client, Endpoint, Pairing, Wire,
    };

    /// A server of its own with a config directory of its own.
    fn api(name: &str) -> (AppState, PathBuf, Server, Endpoint) {
        let (st, dir) = state(name);
        let server = Server::start(&st, &dir).unwrap();
        let at = Endpoint::read(&dir).unwrap();
        assert_eq!(at.port, server.port);
        (st, dir, server, at)
    }

    fn hub(st: &AppState) -> Arc<Hub> {
        Arc::clone(&st.lock().hub)
    }

    /// The question that waits for the user.
    fn question(st: &AppState) -> (u64, String) {
        wait_for("the question", || {
            let view = hub(st).view();
            let c = view.connections.iter().find(|c| !c.approved)?;
            Some((c.id, c.browser.clone()))
        })
    }

    /// Pairs a program through the socket, with the answer of the user.
    fn paired(st: &AppState, at: &Endpoint, yes: bool) -> std::io::Result<Pairing> {
        let at = at.clone();
        let program = std::thread::spawn(move || pair(&at, "my player"));
        let (id, name) = question(st);
        assert_eq!(name, "my player (API)", "the user sees who asks");
        hub(st).decide(id, yes).unwrap();
        program.join().unwrap()
    }

    /// What the browser was sent.
    #[derive(Clone, Default)]
    struct Browser(Arc<Mutex<Vec<u8>>>);

    impl Write for Browser {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Browser {
        fn taps(&self) -> Vec<HostMsg> {
            String::from_utf8(self.0.lock().unwrap().clone())
                .unwrap()
                .lines()
                .map(|l| HostMsg::parse(l.as_bytes()).unwrap())
                .filter(|m| matches!(m, HostMsg::Tap { .. }))
                .collect()
        }
    }

    fn tab(id: u32, drm: bool, state: SourceState) -> TabInfo {
        TabInfo {
            id,
            title: format!("Tab {id}"),
            host: "video.example".into(),
            favicon: None,
            drm,
            tapping: false,
            active: false,
            source: Some(TabSource { group: None, state }),
            watch: None,
        }
    }

    /// A paired browser with three tabs: a free one, a protected one and one of a locked group.
    fn browser(st: &AppState) -> (u64, Browser) {
        let hub = hub(st);
        let out = Browser::default();
        let id = hub.attach(Box::new(out.clone()), Box::new(|| {})).unwrap();
        hub.hello(id, ALLOWED_ORIGIN, "abcd1234-ef", "chrome", "0.3.0");
        hub.decide(id, true).unwrap();
        hub.tabs(
            id,
            vec![
                tab(1, false, SourceState::Unknown),
                tab(2, true, SourceState::Unknown),
                tab(3, false, SourceState::Locked),
            ],
        );
        (id, out)
    }

    /// Writes a capture as the sink of process `pid` does.
    fn write_capture(root: &Path, id: &str, pid: u32, state: &str, index: &str) {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        let started: u64 = id.split('_').next().unwrap().parse().unwrap();
        let meta = json!({
            "url": "https://video.example/watch?secret=1", "title": "Tab 1", "started": started,
            "state": state, "sink_pid": pid,
        });
        fs::write(dir.join("index.jsonl"), index).unwrap();
        fs::write(dir.join("session.json"), meta.to_string()).unwrap();
    }

    fn line(part: u32, start: u64, init: bool) -> String {
        json!({
            "sb": 1, "ms": 1, "part": part, "offset": start, "len": 100, "is_init": init,
            "tfdt": if init { None } else { Some(start) }, "timescale": 1000, "dur": 2000,
            "mime": format!("video/mp4; codecs=\"avc1.{part}\""), "kind": "mp4",
        })
        .to_string()
            + "\n"
    }

    #[test]
    fn the_handshake_holds_the_rules_of_the_page() {
        let (_st, dir, server, at) = api("api-handshake");
        check_handshake(&at).unwrap();
        drop(server);
        assert!(!dir.join(API_FILE).exists(), "nobody looks for a dead port");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_program_is_paired_by_the_user_and_may_then_ask() {
        let (st, dir, server, at) = api("api-paired");
        browser(&st);
        write_capture(
            &st.lock().settings.captures_dir.clone(),
            "1730000000_done",
            1,
            "ended",
            &[line(0, 0, true), line(0, 0, false), line(1, 8000, false)].concat(),
        );
        let first = paired(&st, &at, true).unwrap();
        check_paired(&at, &first).unwrap();

        let mut c = Client::connect(&at, &first).unwrap();
        let whole = c
            .ask(json!({ "t": "capture", "capture": "1730000000_done" }))
            .unwrap();
        let buffer = &whole["result"]["source_buffers"][0];
        assert_eq!(
            buffer["gaps"],
            json!([{ "start_ms": 2000, "end_ms": 8000 }])
        );
        assert_eq!(buffer["quality_changes"], 1);
        assert_eq!(buffer["parts"][1]["codecs"], json!(["avc1.1"]));
        assert!(
            !whole.to_string().contains("secret"),
            "no address of the page: {whole}"
        );

        // After a restart of the app the port and the key are new, the pairing holds.
        drop(server);
        let _server = Server::start(&st, &dir).unwrap();
        let new = Endpoint::read(&dir).unwrap();
        assert_ne!(new.key, at.key);
        assert!(Client::connect(&new, &first).is_ok());
        // Another token, or the token of another program, opens nothing.
        let second = paired(&st, &new, true).unwrap();
        for token in [second.token.clone(), new.key.clone()] {
            let forged = Pairing {
                token,
                ..first.clone()
            };
            assert!(Client::connect(&new, &forged).is_err());
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn revoking_a_program_ends_its_connection_and_leaves_the_sinks_token() {
        let (st, dir, _server, at) = api("api-revoked");
        let one = paired(&st, &at, true).unwrap();
        let other = paired(&st, &at, true).unwrap();
        let mut c = Client::connect(&at, &one).unwrap();
        let mut stays = Client::connect(&at, &other).unwrap();
        let shown = |instance: &str| {
            let view = hub(&st).view();
            let a = view.approvals.into_iter().find(|a| a.instance == instance);
            a.map(|a| a.connected)
        };
        assert_eq!(shown(&one.client), Some(true));
        let token = st.lock().settings.token.expose().to_owned();
        crate::revoke_browser(&st, &one.client, None).unwrap();
        let end = c.event().unwrap_err().to_string();
        assert!(end.contains("ended"), "without a request: {end}");
        assert!(Client::connect(&at, &one).is_err());
        assert_eq!(shown(&one.client), None);
        assert_eq!(stays.ask(json!({ "t": "ping" })).unwrap()["t"], "result");
        assert_eq!(st.lock().settings.token.expose(), token);
        drop(stays);
        wait_for("the end of the other one", || {
            (shown(&other.client) == Some(false)).then_some(())
        });
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_the_user_pairs_and_one_program_asks_at_a_time() {
        let (st, dir, _server, at) = api("api-denied");
        let no = paired(&st, &at, false).unwrap_err().to_string();
        assert!(no.contains("denied"), "{no}");
        assert!(hub(&st).view().approvals.is_empty());

        // A program that goes takes its question with it.
        let mut w = Wire::connect(at.port, Duration::from_secs(10)).unwrap();
        let (_, proof) = w.hello(None, &at.key).unwrap();
        w.send(&json!({ "t": "pair", "name": "first", "proof": proof }))
            .unwrap();
        assert_eq!(w.read().unwrap().unwrap()["t"], "pending");
        let (id, _) = question(&st);
        let busy = pair(&at, "second").unwrap_err().to_string();
        assert!(busy.contains("busy"), "{busy}");
        drop(w);
        wait_for("the question to go", || {
            hub(&st).view().connections.is_empty().then_some(())
        });
        assert!(hub(&st).decide(id, true).is_err());
        assert!(hub(&st).view().approvals.is_empty());

        // A name that could mislead the user is not shown at all.
        let long = "x".repeat(41);
        for name in ["", " a", "a\u{202e}b", "<b>", long.as_str()] {
            assert!(pair(&at, name).is_err(), "{name:?}");
        }
        assert!(hub(&st).view().connections.is_empty());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_connection_too_many_is_closed_and_a_place_comes_back() {
        let (st, dir, _server, at) = api("api-slots");
        let program = paired(&st, &at, true).unwrap();
        let mut open: Vec<Client> = (0..MAX_CONNECTIONS)
            .map(|_| Client::connect(&at, &program).unwrap())
            .collect();
        assert!(Client::connect(&at, &program).is_err());
        open.pop();
        wait_for("a free place", || Client::connect(&at, &program).ok());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn connections_that_prove_nothing_hold_only_a_small_share_of_the_places() {
        use std::io::Read;
        let (st, dir, _server, at) = api("api-unproven");
        let program = paired(&st, &at, true).unwrap();
        // Whoever has no key can only connect and keep quiet, for as long as the handshake may take. The app
        // closes what it has no place for at once; what it keeps stays silent until the handshake is over.
        let mut held = 0;
        let silent: Vec<std::net::TcpStream> = (0..MAX_CONNECTIONS * 2)
            .map(|_| std::net::TcpStream::connect(("127.0.0.1", at.port)).unwrap())
            .collect();
        for mut s in &silent {
            s.set_read_timeout(Some(Duration::from_millis(700)))
                .unwrap();
            if matches!(s.read(&mut [0; 1]), Err(e) if e.kind() != std::io::ErrorKind::ConnectionReset)
            {
                held += 1;
            }
        }
        assert!(held <= 3, "{held} connections without proof were kept");
        drop(silent);
        // They gave their places back when they ended: all of them go to paired programs.
        let kept: Vec<Client> = (0..MAX_CONNECTIONS)
            .map(|_| wait_for("a place", || Client::connect(&at, &program).ok()))
            .collect();
        assert_eq!(kept.len(), MAX_CONNECTIONS);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_silent_program_stays_connected_after_the_handshake() {
        let (st, dir, _server, at) = api("api-silent");
        let program = paired(&st, &at, true).unwrap();
        let mut silent = Client::connect(&at, &program).unwrap();
        // Longer than the handshake may take: that limit is over with it.
        std::thread::sleep(HANDSHAKE_TIMEOUT + Duration::from_secs(1));
        assert_eq!(silent.ask(json!({ "t": "ping" })).unwrap()["t"], "result");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_secret_that_cannot_be_read_is_not_replaced() {
        let (st, dir) = state("api-secret");
        fs::write(dir.join(SECRET_FILE), "broken").unwrap();
        assert!(Server::start(&st, &dir).is_err());
        assert_eq!(fs::read_to_string(dir.join(SECRET_FILE)).unwrap(), "broken");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn end_to_end_a_capture_is_started_and_followed_over_the_api() {
        let (st, dir, _server, at) = api("api-events");
        let (conn, sent) = browser(&st);
        let program = paired(&st, &at, true).unwrap();
        let mut c = Client::connect(&at, &program).unwrap();
        let free = format!("{conn}-1");
        let got = c.ask(json!({ "t": "start", "session": free })).unwrap();
        assert_eq!(got["code"], "sink-stopped");
        assert_eq!(sent.taps(), []);

        {
            let mut g = st.lock();
            g.settings.port = free_port();
            crate::launch_sink_locked(&st, &mut g, &built_sink()).unwrap();
        }
        let run = st.lock().sink_run().unwrap();
        let root = st.lock().settings.captures_dir.clone();
        let (old, id) = (
            format!("{}_old", run.since),
            format!("{}_new", run.since + 1),
        );
        // It runs before the subscription: what it holds by then is no event.
        let mut before = [
            line(0, 0, true),
            line(0, 0, false),
            line(0, 6000, false),
            line(1, 8000, false),
        ]
        .concat();
        write_capture(&root, &old, run.pid, "open", &before);
        std::thread::sleep(LIST_AGE);
        c.ask(json!({ "t": "subscribe" })).unwrap();
        for (session, code) in [
            (format!("{conn}-2"), "drm"),
            (format!("{conn}-3"), "locked"),
        ] {
            let got = c.ask(json!({ "t": "start", "session": session })).unwrap();
            assert_eq!(got["code"], code);
        }
        let got = c.ask(json!({ "t": "start", "session": free })).unwrap();
        assert_eq!(got["t"], "result", "{got}");
        assert_eq!(sent.taps(), [HostMsg::tap(1, true)]);

        // The browser taps the tab and closes the others.
        let mut tapped = tab(1, false, SourceState::Unknown);
        tapped.tapping = true;
        hub(&st).tabs(conn, vec![tapped]);
        let mut gone = Vec::new();
        for _ in 0..3 {
            let e = c.event().unwrap();
            assert_eq!(e["event"], "session", "{e}");
            gone.push(format!("{} {}", e["change"], e["session"]["tab"]));
        }
        gone.sort();
        assert_eq!(gone, ["\"changed\" 1", "\"gone\" 2", "\"gone\" 3"]);

        before.push_str(&line(0, 20_000, false));
        write_capture(&root, &old, run.pid, "ended", &before);
        let names = |c: &mut Client, n: usize| -> Vec<Value> {
            // The session changes with its captures; that is looked at below.
            std::iter::repeat_with(|| c.event().unwrap())
                .filter(|e| e["event"] != "session")
                .take(n)
                .collect()
        };
        let got = names(&mut c, 3);
        assert_eq!(got[0]["event"], "quality");
        assert_eq!(
            (&got[0]["part"], &got[0]["codecs"]),
            (&json!(0), &json!(["avc1.0"]))
        );
        assert_eq!(
            (&got[1]["event"], &got[1]["start_ms"], &got[1]["end_ms"]),
            (&json!("gap"), &json!(10_000), &json!(20_000)),
            "the gap from before is not told"
        );
        assert_eq!(got[2]["event"], "capture-ended");
        assert_eq!(got[2]["capture"]["capture"], old.as_str());

        write_capture(&root, &id, run.pid, "open", &line(0, 0, false));
        let got = names(&mut c, 1);
        assert_eq!(got[0]["event"], "capture-started");
        assert_eq!(got[0]["capture"]["live"], true);
        std::thread::sleep(LIST_AGE);
        let got = c.ask(json!({ "t": "sessions" })).unwrap();
        let session = &got["result"]["sessions"][0];
        assert_eq!(session["captures"], json!([id]));
        assert_eq!(session["codecs"], json!(["avc1.0"]));

        // A tab without a title is not the owner of every capture of its site.
        let mut nameless = tab(1, false, SourceState::Unknown);
        nameless.tapping = true;
        nameless.title = "  ".into();
        hub(&st).tabs(conn, vec![nameless]);
        std::thread::sleep(LIST_AGE);
        let got = c.ask(json!({ "t": "sessions" })).unwrap();
        let session = &got["result"]["sessions"][0];
        assert_eq!(session["captures"], json!([]), "{session}");
        assert_eq!(session["codecs"], json!([]), "{session}");
        st.shutdown();
        fs::remove_dir_all(&dir).unwrap();
    }

    type Page = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

    /// A page: its connection to the sink, with its hello said.
    fn page(port: u16, token: &str, name: &str, keep: bool) -> Page {
        use tungstenite::client::IntoClientRequest;
        let mut request = format!("ws://127.0.0.1:{port}/")
            .into_client_request()
            .unwrap();
        let origin = ALLOWED_ORIGIN.trim_end_matches('/').parse().unwrap();
        request.headers_mut().insert("origin", origin);
        let mut ws = wait_for("the sink", || {
            tungstenite::connect(request.clone()).ok().map(|(ws, _)| ws)
        });
        let mut hello = json!({
            "type": "hello", "token": token, "session": name, "url": "https://video.example/", "title": "x",
        });
        if !keep {
            hello["keep"] = false.into();
        }
        append(&mut ws, &hello, b"");
        ws
    }

    fn append(ws: &mut Page, header: &Value, bytes: &[u8]) {
        let frame = crate::tests::frame(header, bytes);
        ws.send(tungstenite::Message::binary(frame)).unwrap();
    }

    /// What a page appends: the init, or second `at`.
    fn head(kind: &str, at: Option<usize>) -> Value {
        json!({
            "type": "segment", "sb": 1, "seq": at.map_or(1, |i| i + 2), "isInit": at.is_none(), "kind": kind,
            "mime": format!("video/{kind}"), "timescale": 1000, "tfdt": at.map(|i| i * 1000),
            "dur": at.map(|_| 1000),
        })
    }

    fn video() -> streamtap_testkit::lavfi::Fragmented {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"));
        let fixture = fixture.join("../streamtap-sink/tests/fixtures/switch-low.mp4");
        streamtap_testkit::lavfi::Fragmented::new(&fs::read(fixture).unwrap())
    }

    /// Who may say `keep`, and what holds when nobody does.
    #[test]
    fn a_program_can_have_a_tab_only_watched_and_never_changes_that_unasked() {
        let (st, dir, _server, at) = api("api-watch-start");
        let (conn, sent) = browser(&st);
        let program = paired(&st, &at, true).unwrap();
        let mut c = Client::connect(&at, &program).unwrap();
        {
            let mut g = st.lock();
            g.settings.port = free_port();
            crate::launch_sink_locked(&st, &mut g, &built_sink()).unwrap();
        }
        let mut start = |tab: u32, more: Value| {
            let mut ask = json!({ "t": "start", "session": format!("{conn}-{tab}") });
            ask.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            c.ask(ask).unwrap()
        };
        // Its extension is too old: it would be kept.
        let got = start(1, json!({ "keep": false }));
        assert_eq!(got["code"], "unsupported", "{got}");
        assert_eq!(sent.taps(), []);
        let with = |id, drm, watch| TabInfo {
            watch: Some(watch),
            ..tab(id, drm, SourceState::Unknown)
        };
        let tabs = vec![
            with(1, false, WatchState::Ready),
            with(2, true, WatchState::Ready),
            with(3, false, WatchState::Only),
            with(4, false, WatchState::Refused),
        ];
        hub(&st).tabs(conn, tabs);
        assert_eq!(start(2, json!({ "keep": false }))["code"], "drm");
        for (tab, more) in [
            (1, json!({ "keep": false })),
            (1, json!({})),
            (3, json!({})),
            (4, json!({})),
            (3, json!({ "keep": true })),
        ] {
            let got = start(tab, more);
            assert_eq!(got["t"], "result", "{got}");
        }
        let wanted = [
            HostMsg::tap_watched(1),
            HostMsg::tap(1, true),
            HostMsg::tap_watched(3),
            HostMsg::tap_watched(4),
            HostMsg::tap(3, true),
        ];
        assert_eq!(sent.taps(), wanted);
        let got = c.ask(json!({ "t": "sessions" })).unwrap();
        let said: Vec<&Value> = got["result"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| &s["watch"])
            .collect();
        assert_eq!(said, ["ready", "ready", "only", "refused"]);
        st.shutdown();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_is_in_no_list_any_more_is_over() {
        assert!(is_over(true, None), "only watched, and gone");
        assert!(is_over(true, Some(false)));
        assert!(!is_over(true, Some(true)));
        assert!(!is_over(false, None), "the list was not read");
    }

    /// The whole way of a page that is only watched: a program sees it run and end, and nothing of it stays.
    #[test]
    #[allow(clippy::too_many_lines, reason = "one story, told in order")]
    fn end_to_end_what_is_only_watched_runs_and_leaves_nothing() {
        let (st, dir, _server, at) = api("api-watched");
        let program = paired(&st, &at, true).unwrap();
        let mut c = Client::connect(&at, &program).unwrap();
        let (port, token) = {
            let mut g = st.lock();
            g.settings.port = free_port();
            crate::launch_sink_locked(&st, &mut g, &built_sink()).unwrap();
            (g.settings.port, g.settings.token.clone())
        };
        let root = st.lock().settings.captures_dir.clone();
        c.ask(json!({ "t": "subscribe" })).unwrap();
        let cut = video();
        let watch = |name: &str| {
            let mut ws = page(port, token.expose(), name, false);
            let said = ws.read().unwrap().into_text().unwrap();
            let said: Value = serde_json::from_str(said.as_str()).unwrap();
            assert_eq!(said, json!({ "t": "hello", "keep": false }));
            append(&mut ws, &head("mp4", None), &cut.init);
            append(&mut ws, &head("mp4", Some(0)), &cut.media[0].bytes);
            ws
        };
        let ws = watch("one");
        let begun = c.event().unwrap();
        assert_eq!(begun["event"], "capture-started");
        assert_eq!(begun["capture"]["kept"], false);
        let id = begun["capture"]["capture"].as_str().unwrap().to_owned();
        let whole = wait_for("its media", || {
            std::thread::sleep(LIST_AGE);
            let got = c.ask(json!({ "t": "capture", "capture": id })).unwrap();
            let media = &got["result"]["source_buffers"][0]["parts"][0]["segments"];
            (*media == 1).then(|| got["result"].clone())
        });
        assert_eq!(
            (&whole["folder"], &whole["result"]),
            (&Value::Null, &Value::Null)
        );
        assert_eq!(
            (&whole["live"], &whole["kept"]),
            (&json!(true), &json!(false))
        );
        let held = wait_for("what it holds", || {
            let held = crate::phones::held(port, &token).unwrap();
            (held[0].bytes > cut.media[0].bytes.len() as u64).then_some(held)
        });
        assert_eq!((held.len(), held[0].capture.as_str()), (1, id.as_str()));
        let got = c.ask(json!({ "t": "stream", "capture": id })).unwrap();
        assert!(got["result"]["url"].as_str().is_some(), "{got}");
        // The page goes, and with it the capture.
        drop(ws);
        let end = c.event().unwrap();
        assert_eq!(
            (&end["event"], &end["capture"]["capture"]),
            (&json!("capture-ended"), &json!(id))
        );
        assert_eq!(
            (&end["capture"]["live"], &end["capture"]["kept"]),
            (&json!(false), &json!(false))
        );
        let live = root.join("live");
        // The folder of them all goes with the last one.
        let left = || fs::read_dir(&live).map_or(0, Iterator::count);
        wait_for("its folder to go", || (left() == 0).then_some(()));
        let got = c.ask(json!({ "t": "capture", "capture": id })).unwrap();
        assert_eq!(got["code"], "not-found");

        // The user stops the sink in the middle: it is killed, and cannot clear away what it wrote.
        let started = |c: &mut Client| {
            let e = c.event().unwrap();
            assert_eq!(e["event"], "capture-started", "{e}");
            e["capture"]["capture"].clone()
        };
        let ended = |c: &mut Client, id: &Value| {
            let e = c.event().unwrap();
            assert_eq!(
                (&e["event"], &e["capture"]["capture"]),
                (&json!("capture-ended"), id)
            );
        };
        let ws = watch("two");
        let id = started(&mut c);
        st.lock().stop_sink();
        assert_eq!(left(), 0);
        ended(&mut c, &id);
        drop(ws);

        // The sink is killed by somebody else: the app clears away as soon as it sees that.
        crate::launch_sink_locked(&st, &mut st.lock(), &built_sink()).unwrap();
        let ws = watch("three");
        let id = started(&mut c);
        st.lock().sink.as_mut().unwrap().child.kill().unwrap();
        wait_for("the end of the sink", || {
            let mut g = st.lock();
            g.refresh_sink();
            g.crashed.is_some().then_some(())
        });
        assert_eq!(left(), 0);
        ended(&mut c, &id);
        drop(ws);

        // Another folder is chosen: what runs in the old one did not end.
        crate::launch_sink_locked(&st, &mut st.lock(), &built_sink()).unwrap();
        let _ws = watch("four");
        started(&mut c);
        let other = dir.join("captures-b");
        fs::create_dir_all(&other).unwrap();
        st.lock().settings.captures_dir = other.clone();
        std::thread::sleep(TICK * 2 + LIST_AGE);
        let aside = dir.join("written");
        write_capture(&aside, "1700000005_new", 1, "ended", &line(0, 0, false));
        fs::rename(aside.join("1700000005_new"), other.join("1700000005_new")).unwrap();
        assert_eq!(started(&mut c), "1700000005_new");
        st.shutdown();
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The whole way: the page's connection fills the real sink, a paired program asks for the stream and reads it.
    #[test]
    #[allow(clippy::too_many_lines, reason = "one story, told in order")]
    fn end_to_end_a_paired_program_watches_a_running_capture() {
        use std::io::BufRead;

        let (st, dir, _server, at) = api("api-stream");
        let program = paired(&st, &at, true).unwrap();
        let mut c = Client::connect(&at, &program).unwrap();
        let mut ask = |capture: &str| c.ask(json!({ "t": "stream", "capture": capture })).unwrap();
        assert_eq!(ask("1730000000_none")["code"], "not-found");
        let root = st.lock().settings.captures_dir.clone();
        write_capture(&root, "1730000000_done", 1, "ended", &line(0, 0, false));
        std::thread::sleep(LIST_AGE);
        assert_eq!(
            ask("1730000000_done")["code"],
            "not-live",
            "whether the sink runs or not"
        );
        let port = {
            let mut g = st.lock();
            g.settings.port = free_port();
            crate::launch_sink_locked(&st, &mut g, &built_sink()).unwrap();
            g.settings.port
        };

        let sink_token = st.lock().settings.token.expose().to_owned();
        // A page: its connection to the sink, and what it appends.
        let page = |name: &str| page(port, &sink_token, name, true);
        let running = |name: &str| {
            wait_for("the capture", || {
                let found = fs::read_dir(&root).ok()?.flatten().find_map(|e| {
                    let id = e.file_name().to_string_lossy().into_owned();
                    (id.ends_with(name) && e.path().join("index.jsonl").exists()).then_some(id)
                });
                std::thread::sleep(LIST_AGE);
                found
            })
        };
        let cut = video();

        let mut other = page("webm");
        append(&mut other, &head("webm", Some(0)), b"\x1f\x43\xb6\x75\x80");
        let webm = running("webm");
        wait_for("the media", || {
            (ask(&webm)["code"] == "unsupported").then_some(())
        });

        let mut ws = page("mp4");
        append(&mut ws, &head("mp4", None), &cut.init);
        append(&mut ws, &head("mp4", Some(0)), &cut.media[0].bytes);
        let id = running("mp4");
        let got = ask(&id);
        let (url, token) = (&got["result"]["url"], &got["result"]["token"]);
        let (url, token) = (url.as_str().expect("a url"), token.as_str().unwrap());
        assert!(!url.contains(token));
        let (host, path) = url
            .strip_prefix("http://")
            .unwrap()
            .split_once('/')
            .unwrap();
        assert!(host.starts_with("127.0.0.1:") && host != format!("127.0.0.1:{port}"));
        assert_eq!(path, format!("live/{id}"));

        let get = |host: &str, token: &str| {
            let mut stream = TcpStream::connect(host).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(20)))
                .unwrap();
            let request = format!(
                "GET /{path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {token}\r\n\r\n"
            );
            stream.write_all(request.as_bytes()).unwrap();
            let mut answer = BufReader::new(stream);
            let mut first = String::new();
            answer.read_line(&mut first).unwrap();
            assert_eq!(first, "HTTP/1.1 200 OK\r\n");
            answer
        };
        let is_cut = |mut answer: BufReader<TcpStream>| {
            let mut rest = Vec::new();
            let end = answer.read_to_end(&mut rest);
            assert!(
                end.is_ok(),
                "the connection is over, not only silent: {end:?}"
            );
            assert!(!rest.ends_with(b"0\r\n\r\n"), "cut, not ended");
        };
        let mut answer = get(host, token);
        // The picture of the page, as it came.
        let media = &cut.media[0].bytes;
        let data = &media[media.len() - 200..];
        let mut seen = Vec::new();
        while !seen.windows(data.len()).any(|w| w == data) {
            let mut some = [0; 4096];
            let n = answer.read(&mut some).unwrap();
            assert!(n > 0, "the answer ended without the media");
            seen.extend_from_slice(&some[..n]);
        }

        // The user locks the source of the page: nobody reads on, and nobody gets a new stream until it is unlocked.
        let (conn, _browser) = browser(&st);
        let tabs = |list: &[(&str, SourceState)]| {
            let tab = |(i, (title, state)): (u32, &(&str, SourceState))| TabInfo {
                title: (*title).into(),
                tapping: true,
                ..tab(i, false, *state)
            };
            hub(&st).tabs(conn, (1..).zip(list).map(tab).collect());
        };
        tabs(&[("x", SourceState::Locked)]);
        is_cut(answer);
        assert_eq!(ask(&id)["code"], "locked");
        // The page has another title by now.
        tabs(&[("The next lecture", SourceState::Locked)]);
        assert_eq!(ask(&id)["code"], "locked");
        // Another tab of the same site is locked, this one is not.
        tabs(&[("x", SourceState::Unlocked), ("y", SourceState::Locked)]);
        let got = ask(&id);
        let (url, again) = (&got["result"]["url"], &got["result"]["token"]);
        let (url, again) = (url.as_str().expect("a url"), again.as_str().unwrap());
        assert_ne!(again, token);
        let host = url["http://".len()..].split_once('/').unwrap().0;
        let answer = get(host, again);

        // The user takes the pairing back: the stream ends too, though the capture goes on.
        crate::revoke_browser(&st, &program.client, None).unwrap();
        is_cut(answer);
        assert!(running("mp4") == id && ws.can_write());
        let log: Vec<String> = st.lock().log.iter().cloned().collect();
        assert!(
            log.iter().any(|l| l.contains("live stream: listening on")),
            "{log:?}"
        );
        assert!(
            !log.iter().any(|l| l.contains(token) || l.contains(again)),
            "{log:?}"
        );
        st.shutdown();
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Captures that are over are no news, also not after a look at the folder that failed or in another folder.
    #[test]
    fn a_folder_that_cannot_be_read_does_not_make_old_captures_new() {
        let (st, dir, _server, at) = api("api-unread");
        let program = paired(&st, &at, true).unwrap();
        let mut c = Client::connect(&at, &program).unwrap();
        let first = dir.join("captures-a");
        let other = dir.join("captures-b");
        write_capture(&first, "1700000001_old", 1, "ended", &line(0, 0, false));
        write_capture(&other, "1700000002_old", 1, "ended", &line(0, 0, false));
        st.lock().settings.captures_dir = first.clone();
        std::thread::sleep(LIST_AGE);
        c.ask(json!({ "t": "subscribe" })).unwrap();
        // The next events are those of `id`, which begins and ends between two looks.
        let next = |c: &mut Client, root: &Path, id: &str| {
            let aside = dir.join("written");
            write_capture(&aside, id, 1, "ended", &line(0, 0, false));
            fs::rename(aside.join(id), root.join(id)).unwrap();
            for event in ["capture-started", "capture-ended"] {
                let e = c.event().unwrap();
                assert_eq!(
                    (&e["event"], &e["capture"]["capture"]),
                    (&json!(event), &json!(id))
                );
            }
        };
        next(&mut c, &first, "1700000003_new");

        // A look can hold the folder open for a moment, then Windows refuses the rename.
        let mv = |from: &Path, to: &Path| wait_for("the rename", || fs::rename(from, to).ok());
        let away = dir.join("away");
        mv(&first, &away);
        // A file in its place: not a missing folder but one that cannot be read.
        fs::write(&first, b"").unwrap();
        std::thread::sleep(TICK * 2 + LIST_AGE);
        let got = c.ask(json!({ "t": "captures" })).unwrap();
        assert_eq!(got["code"], "failed", "not an empty list: {got}");
        wait_for("the removal", || fs::remove_file(&first).ok());
        std::thread::sleep(TICK * 2 + LIST_AGE);
        mv(&away, &first);
        std::thread::sleep(TICK * 2 + LIST_AGE);
        next(&mut c, &first, "1700000004_new");

        st.lock().settings.captures_dir = other.clone();
        std::thread::sleep(TICK * 2 + LIST_AGE);
        next(&mut c, &other, "1700000005_new");
        drop(c);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The page and the code speak the same language: every example is JSON, and the app takes those of a program.
    #[test]
    fn the_examples_of_the_page_are_what_the_app_reads() {
        let page = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/API.md");
        let page = fs::read_to_string(page).unwrap();
        let mut kinds = HashSet::new();
        for block in page.split("```json").skip(1) {
            for text in block.split("```").next().unwrap().trim().lines() {
                let v: Value = serde_json::from_str(text).expect(text);
                let kind = v["t"].as_str().expect(text).to_owned();
                let ours = v.get("proof").is_some() && v.get("app").is_some();
                match kind.as_str() {
                    "result" | "error" | "event" => {}
                    "hello" if ours => {
                        assert_eq!(v["capabilities"], json!(CAPABILITIES));
                        assert_eq!(v["versions"], json!(VERSIONS));
                    }
                    "hello" | "auth" | "pair" => {
                        serde_json::from_str::<Opening>(text)
                            .map_err(|e| e.to_string())
                            .expect(text);
                    }
                    _ => {
                        serde_json::from_str::<Request>(text)
                            .map_err(|e| e.to_string())
                            .expect(text);
                    }
                }
                kinds.insert(kind);
            }
        }
        for kind in [
            "hello",
            "auth",
            "pair",
            "ping",
            "sessions",
            "start",
            "stop",
            "captures",
            "capture",
            "stream",
            "subscribe",
            "event",
        ] {
            assert!(kinds.contains(kind), "no example of {kind}");
        }
    }
}
