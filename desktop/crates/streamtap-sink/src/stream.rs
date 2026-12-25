//! The live stream of a running capture: `GET http://127.0.0.1:<port>/live/<capture>` with a token of its own.
//!
//! The listener is not the one of the extension. It is there only while somebody asked for a running capture
//! ([`Live::open`], through the sink's `control` message) and binds loopback; no flag changes that. The media comes
//! from the files of the capture: one thread per capture that is watched reads the index as it grows
//! (`follow.rs`), so the capture itself knows nothing of its readers and never waits for one.

use super::*;
use crate::follow::{follow, View};
use crate::ring::Ring;
use streamtap_core::live::Read as Place;

/// Readers at the same time, of all captures together. Each holds one segment in memory.
pub(crate) const MAX_READERS: usize = 4;
/// Connections that are not readers (yet).
const MAX_ASKING: usize = 8;
/// Tokens at the same time.
const MAX_GRANTS: usize = 16;
/// A token nobody reads with ends after this.
const UNUSED: Duration = Duration::from_mins(1);
/// The request has to be in by then.
const HEAD_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_HEAD: usize = 8 * 1024;
/// How long a reader waits for the first media of a capture.
const FIRST_MEDIA: Duration = Duration::from_secs(10);
/// How often the listener looks for a connection and for tokens that are over.
const ACCEPT_POLL: Duration = Duration::from_millis(25);
/// How often a reader that waits looks whether it still may, and whether somebody is there.
const READER_POLL: Duration = Duration::from_millis(250);
/// How often a full socket is tried again.
const WRITE_POLL: Duration = Duration::from_millis(5);
/// A reader that takes nothing any more is let go this long after the end of the capture; every reader of one that is
/// only watched, for its media goes then.
const AFTER_END: Duration = Duration::from_mins(1);

/// A capture that runs, as its connection (`Session`) and its readers know it.
pub(crate) struct Capture {
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    /// A track of it was refused as DRM: it has no stream, from then on.
    pub(crate) drm: AtomicBool,
    /// `WebM` or the sequence mode of a `SourceBuffer` came: this version cannot put it into the stream.
    pub(crate) unsupported: AtomicBool,
    /// The connection is over; everything is written.
    pub(crate) over: AtomicBool,
    /// When that was.
    ended: std::sync::OnceLock<Instant>,
    /// Its media, when it is only watched; a capture that is kept has it in files of its own.
    pub(crate) ring: Option<Arc<Ring>>,
    pub(crate) view: Mutex<View>,
    pub(crate) news: Condvar,
    followed: AtomicBool,
}

impl Capture {
    pub(crate) fn view(&self) -> std::sync::MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `len` bytes of a part.
    pub(crate) fn read(&self, sb: u32, part: u32, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        match &self.ring {
            Some(ring) => ring.read(sb, part, offset, len),
            None => crate::follow::read_at(&self.dir, sb, part, offset, len),
        }
    }

    fn refusal(&self) -> Option<Refused> {
        if self.drm.load(Ordering::SeqCst) {
            Some(Refused::Drm)
        } else if self.unsupported.load(Ordering::SeqCst) {
            Some(Refused::Unsupported)
        } else {
            None
        }
    }
}

/// Why there is no stream: a word for the program and a sentence for its user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refused {
    NotLive,
    Drm,
    Unsupported,
    TooMany,
    Failed,
}

impl Refused {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::NotLive => "not-live",
            Self::Drm => "drm",
            Self::Unsupported => "unsupported",
            Self::TooMany => "busy",
            Self::Failed => "failed",
        }
    }

    pub(crate) fn sentence(self) -> &'static str {
        match self {
            Self::NotLive => "this capture does not run (any more)",
            Self::Drm => "this capture is DRM-protected and has no stream",
            Self::Unsupported => {
                "this capture holds WebM or was appended in sequence mode; the live stream carries fragmented MP4 only"
            }
            Self::TooMany => "too many streams are open",
            Self::Failed => "the stream could not be opened",
        }
    }
}

/// What the app gets when it asks for the stream of `capture` for the program `client`.
pub(crate) fn control(live: &Arc<Live>, capture: &str, client: &str) -> serde_json::Value {
    match live.open(capture, client) {
        Ok((port, token)) => serde_json::json!({ "ok": true, "port": port, "token": token }),
        Err(why) => {
            serde_json::json!({ "ok": false, "error": why.sentence(), "code": why.code() })
        }
    }
}

/// The right to read one capture.
struct Grant {
    token: Secret,
    /// The program it was made for, an id of the app's.
    client: String,
    capture: Arc<Capture>,
    readers: AtomicUsize,
    /// When it was made or its last reader went.
    used: Mutex<Instant>,
    /// Taken back: its readers end at once.
    revoked: AtomicBool,
}

impl Grant {
    fn used(&self) -> Instant {
        *self.used.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn unused_for(&self) -> Duration {
        if self.readers.load(Ordering::SeqCst) > 0 {
            Duration::ZERO
        } else {
            self.used().elapsed()
        }
    }
}

#[derive(Default)]
struct State {
    running: HashMap<String, Arc<Capture>>,
    grants: Vec<Arc<Grant>>,
    /// Where the listener is, while there is one.
    at: Option<std::net::SocketAddr>,
}

/// The running captures of this sink and who may watch them.
pub(crate) struct Live {
    /// How far back a reader can begin (microseconds).
    window: i64,
    unused: Duration,
    /// See [`AFTER_END`].
    pub(crate) after_end: Duration,
    state: Mutex<State>,
    readers: AtomicUsize,
    asking: AtomicUsize,
}

/// The place of a running capture; it is over when this is dropped.
pub(crate) struct Running {
    live: Arc<Live>,
    pub(crate) capture: Arc<Capture>,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.capture.ended.set(Instant::now());
        self.capture.over.store(true, Ordering::SeqCst);
        let mut state = self.live.state();
        state.running.remove(&self.capture.name);
        // Who reads now gets the rest; nobody new comes in.
        state
            .grants
            .retain(|g| !Arc::ptr_eq(&g.capture, &self.capture));
        drop(state);
        self.capture.news.notify_all();
    }
}

impl Live {
    pub(crate) fn new(window: Duration) -> Arc<Self> {
        Self::with_unused(window, UNUSED)
    }

    pub(crate) fn with_unused(window: Duration, unused: Duration) -> Arc<Self> {
        Arc::new(Self {
            window: i64::try_from(window.as_micros()).unwrap_or(i64::MAX),
            unused,
            after_end: AFTER_END,
            state: Mutex::default(),
            readers: AtomicUsize::new(0),
            asking: AtomicUsize::new(0),
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the listener is, if there is one.
    #[cfg(test)]
    pub(crate) fn address(&self) -> Option<std::net::SocketAddr> {
        self.state().at
    }

    /// How many read right now.
    #[cfg(test)]
    pub(crate) fn reading(&self) -> usize {
        self.readers.load(Ordering::SeqCst)
    }

    /// A capture began in `dir`; its name is that of the folder.
    pub(crate) fn enter(self: &Arc<Self>, dir: &Path) -> Running {
        self.place(dir, None)
    }

    /// The same for one that is only watched, with its media in `ring`. It is followed from the beginning, whether
    /// somebody watches or not: only the follower knows what can go.
    pub(crate) fn enter_watched(
        self: &Arc<Self>,
        dir: &Path,
        ring: Arc<Ring>,
    ) -> io::Result<Running> {
        let running = self.place(dir, Some(ring));
        self.follow(&running.capture)?;
        Ok(running)
    }

    /// The captures that are only watched: what each holds on the disk now, and how much of the stream that is.
    pub(crate) fn watched(&self) -> Vec<serde_json::Value> {
        let running: Vec<_> = self.state().running.values().cloned().collect();
        let watched = running.iter().filter_map(|c| {
            let ring = c.ring.as_ref()?;
            let seconds = c.view().window.held() / 1_000_000;
            Some(serde_json::json!({ "capture": c.name, "bytes": ring.used(), "seconds": seconds }))
        });
        watched.collect()
    }

    /// How far back a reader can begin.
    pub(crate) fn window(&self) -> Duration {
        Duration::from_micros(self.window.unsigned_abs())
    }

    fn place(self: &Arc<Self>, dir: &Path, ring: Option<Arc<Ring>>) -> Running {
        let name = dir.file_name().unwrap_or_default();
        let capture = Arc::new(Capture {
            name: name.to_string_lossy().into_owned(),
            dir: dir.to_owned(),
            drm: AtomicBool::new(false),
            unsupported: AtomicBool::new(false),
            over: AtomicBool::new(false),
            ended: std::sync::OnceLock::new(),
            ring,
            view: Mutex::new(View::new(self.window)),
            news: Condvar::new(),
            followed: AtomicBool::new(false),
        });
        let mut state = self.state();
        state
            .running
            .insert(capture.name.clone(), Arc::clone(&capture));
        Running {
            live: Arc::clone(self),
            capture,
        }
    }

    /// A token for the capture `name`, and the port to use it on.
    pub(crate) fn open(
        self: &Arc<Self>,
        name: &str,
        client: &str,
    ) -> Result<(u16, String), Refused> {
        let mut state = self.state();
        let capture = state.running.get(name).ok_or(Refused::NotLive)?;
        let capture = Arc::clone(capture);
        if let Some(why) = capture.refusal() {
            return Err(why);
        }
        if state.grants.len() >= MAX_GRANTS {
            // The one that waits longest for its reader makes room.
            let idle = state.grants.iter().enumerate();
            let idle = idle.filter(|(_, g)| g.readers.load(Ordering::SeqCst) == 0);
            let oldest = idle.min_by_key(|(_, g)| g.used()).map(|(i, _)| i);
            state.grants.remove(oldest.ok_or(Refused::TooMany)?);
        }
        let token = new_token().map_err(|()| Refused::Failed)?;
        let port = match state.at {
            Some(at) => at.port(),
            None => self.listen(&mut state).map_err(|e| {
                eprintln!("live stream: cannot listen: {e}");
                Refused::Failed
            })?,
        };
        self.follow(&capture).map_err(|e| {
            eprintln!("live stream: cannot start a thread: {e}");
            Refused::Failed
        })?;
        state.grants.push(Arc::new(Grant {
            token: Secret(token.clone().into_bytes()),
            client: client.to_owned(),
            capture,
            readers: AtomicUsize::new(0),
            used: Mutex::new(Instant::now()),
            revoked: AtomicBool::new(false),
        }));
        Ok((port, token))
    }

    /// Takes back every token of the program `client`, or every token of `capture`; their readers end.
    pub(crate) fn revoke(&self, client: &str, capture: &str) -> usize {
        let mut state = self.state();
        let before = state.grants.len();
        state.grants.retain(|g| {
            let stays = g.client != client && g.capture.name != capture;
            if !stays {
                g.revoked.store(true, Ordering::SeqCst);
                g.capture.news.notify_all();
            }
            stays
        });
        before - state.grants.len()
    }

    /// Starts the thread that reads the index of `capture`, unless it runs.
    fn follow(self: &Arc<Self>, capture: &Arc<Capture>) -> io::Result<()> {
        if capture.followed.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        *capture.view() = View::new(self.window);
        let (live, followed) = (Arc::clone(self), Arc::clone(capture));
        let started = std::thread::Builder::new().spawn(move || {
            let capture = followed;
            follow(&capture, || {
                // Decided under the lock `open` holds, so no new token finds a thread that is about to go.
                let state = live.state();
                let wanted = capture.ring.is_some()
                    || capture.over.load(Ordering::SeqCst)
                    || state
                        .grants
                        .iter()
                        .any(|g| Arc::ptr_eq(&g.capture, &capture));
                if !wanted {
                    capture.followed.store(false, Ordering::SeqCst);
                }
                wanted
            });
        });
        if started.is_err() {
            capture.followed.store(false, Ordering::SeqCst);
        }
        started.map(|_| ())
    }

    /// Opens the listener and serves it until no token is left.
    fn listen(self: &Arc<Self>, state: &mut State) -> io::Result<u16> {
        // Loopback only. Binding anything else is not an option, not a flag.
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let at = listener.local_addr()?;
        let live = Arc::clone(self);
        std::thread::Builder::new().spawn(move || live.serve(&listener, at.port()))?;
        state.at = Some(at);
        println!("live stream: listening on http://{at}");
        Ok(at.port())
    }

    fn serve(self: &Arc<Self>, listener: &TcpListener, port: u16) {
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    // The place is taken before the thread exists.
                    if self.asking.fetch_add(1, Ordering::SeqCst) >= MAX_ASKING {
                        self.asking.fetch_sub(1, Ordering::SeqCst);
                        continue;
                    }
                    let live = Arc::clone(self);
                    let started = std::thread::Builder::new().spawn(move || {
                        let asking = Slot(&live.asking);
                        live.answer(stream, port, asking);
                    });
                    if started.is_err() {
                        self.asking.fetch_sub(1, Ordering::SeqCst);
                    }
                    continue;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => eprintln!("live stream: accept failed: {e}"),
            }
            let mut state = self.state();
            state
                .grants
                .retain(|g| g.unused_for() < self.unused && !g.capture.drm.load(Ordering::SeqCst));
            if state.grants.is_empty() {
                state.at = None;
                println!("live stream: closed, nobody has a token any more");
                return;
            }
            drop(state);
            std::thread::sleep(ACCEPT_POLL);
        }
    }

    /// The grant of a request, with a place for its reader.
    fn admit(&self, asked: &Asked) -> Result<Reader<'_>, Status> {
        let state = self.state();
        // Every token is compared, so the time says nothing about which one fits.
        let mut found = None;
        for grant in &state.grants {
            if grant.token.matches(&asked.token) {
                found = Some(grant);
            }
        }
        let grant = found
            .filter(|g| g.capture.name == asked.capture)
            .ok_or(Status::Unauthorized)?;
        if self.readers.fetch_add(1, Ordering::SeqCst) >= MAX_READERS {
            self.readers.fetch_sub(1, Ordering::SeqCst);
            return Err(Status::Full);
        }
        grant.readers.fetch_add(1, Ordering::SeqCst);
        Ok(Reader {
            all: &self.readers,
            after_end: self.after_end,
            grant: Arc::clone(grant),
        })
    }

    fn answer(&self, mut stream: TcpStream, port: u16, asking: Slot<'_>) {
        // An accepted socket takes this over from the listener on some systems.
        if stream.set_nonblocking(false).is_err() {
            return;
        }
        let _ = stream.set_nodelay(true);
        let admitted = read_head(&mut stream)
            .ok_or(Status::Bad)
            .and_then(|head| parse(&head, port))
            .and_then(|asked| Ok((self.admit(&asked)?, asked)));
        let result = match admitted {
            Ok((reader, asked)) => {
                drop(asking);
                reader.serve(&mut stream, &asked)
            }
            Err(status) => Err(status),
        };
        if let Err(status) = result {
            status.send(&mut stream);
        }
    }
}

/// One of a counted number of places, given back when dropped.
struct Slot<'a>(&'a AtomicUsize);

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// 32 random bytes in hex.
fn new_token() -> Result<String, ()> {
    use std::fmt::Write as _;
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| ())?;
    Ok(bytes.iter().fold(String::new(), |mut hex, b| {
        let _ = write!(hex, "{b:02x}");
        hex
    }))
}

/// What a request that is allowed to be read asks for.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    capture: String,
    token: Vec<u8>,
    /// Microseconds behind the newest media.
    back: i64,
    /// HTTP/1.1: the answer comes in chunks. An older client reads until the end of the connection.
    chunked: bool,
}

/// The answers that are not the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Bad,
    Unauthorized,
    Forbidden,
    Method,
    Unsupported,
    Full,
    NoMedia,
}

impl Status {
    fn send(self, stream: &mut TcpStream) {
        let (line, more, body) = match self {
            Self::Bad => ("400 Bad Request", "", "bad-request"),
            Self::Unauthorized => (
                "401 Unauthorized",
                "WWW-Authenticate: Bearer\r\n",
                "unauthorized",
            ),
            Self::Forbidden => ("403 Forbidden", "", "forbidden"),
            Self::Method => ("405 Method Not Allowed", "Allow: GET\r\n", "method"),
            Self::Unsupported => ("409 Conflict", "", "unsupported"),
            Self::Full => ("503 Service Unavailable", "Retry-After: 5\r\n", "busy"),
            Self::NoMedia => ("503 Service Unavailable", "Retry-After: 1\r\n", "no-media"),
        };
        let text = format!(
            "HTTP/1.1 {line}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n{more}{COMMON}\r\n{body}\n",
            body.len() + 1
        );
        let _ = stream.set_write_timeout(Some(HEAD_TIMEOUT));
        if stream.write_all(text.as_bytes()).is_err() {
            return;
        }
        let _ = stream.shutdown(std::net::Shutdown::Write);
        // What the client still sends is read for a moment: closing on unread bytes would take the answer back.
        let _ = stream.set_read_timeout(Some(READER_POLL));
        let mut rest = [0u8; 1024];
        for _ in 0..64 {
            if !matches!(stream.read(&mut rest), Ok(n) if n > 0) {
                break;
            }
        }
    }
}

const COMMON: &str = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
     Cross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n";

/// The head of a request, up to the empty line. `None` when it is too long, too slow or cut.
fn read_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let until = Instant::now() + HEAD_TIMEOUT;
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        if let Some(end) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            head.truncate(end);
            return Some(head);
        }
        let left = until.saturating_duration_since(Instant::now());
        if head.len() > MAX_HEAD || left.is_zero() {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return None,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
}

/// Reads a request head. The order of the checks: a web page learns nothing, not even whether a path exists.
fn parse(head: &[u8], port: u16) -> Result<Asked, Status> {
    let head = std::str::from_utf8(head).map_err(|_| Status::Bad)?;
    let mut lines = head.split("\r\n");
    let mut words = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return Err(Status::Bad);
    };
    let chunked = match version {
        "HTTP/1.1" => true,
        "HTTP/1.0" => false,
        _ => return Err(Status::Bad),
    };
    let (mut host, mut authorization, mut origin) = (Vec::new(), Vec::new(), false);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(Status::Bad)?;
        if name.is_empty() || name.contains([' ', '\t']) {
            return Err(Status::Bad);
        }
        let value = value.trim_matches([' ', '\t']);
        match name.to_ascii_lowercase().as_str() {
            "host" => host.push(value),
            "authorization" => authorization.push(value),
            "origin" => origin = true,
            _ => {}
        }
    }
    // Another name for this computer is how a page of another site would get here (DNS rebinding), and a program that
    // plays has no origin.
    if !matches!(host[..], [host] if is_loopback_host(host.as_bytes(), port)) || origin {
        return Err(Status::Forbidden);
    }
    if method != "GET" {
        return Err(Status::Method);
    }
    let token = match authorization[..] {
        [value] => value
            .split_once(' ')
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer")),
        _ => None,
    };
    let (_, token) = token.ok_or(Status::Unauthorized)?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let capture = path.strip_prefix("/live/").ok_or(Status::Unauthorized)?;
    let mut back = 0;
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let seconds = pair.strip_prefix("back=").ok_or(Status::Bad)?;
        let seconds: u32 = seconds.parse().map_err(|_| Status::Bad)?;
        back = i64::from(seconds) * 1_000_000;
    }
    Ok(Asked {
        capture: capture.to_owned(),
        token: token.trim_start_matches(' ').as_bytes().to_vec(),
        back,
        chunked,
    })
}

/// One that reads: its place and the token it came with.
struct Reader<'a> {
    all: &'a AtomicUsize,
    after_end: Duration,
    grant: Arc<Grant>,
}

impl Drop for Reader<'_> {
    fn drop(&mut self) {
        *self
            .grant
            .used
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Instant::now();
        self.grant.readers.fetch_sub(1, Ordering::SeqCst);
        self.all.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The reader or its right to read is gone.
struct Gone;

impl Reader<'_> {
    fn may_go_on(&self) -> bool {
        let capture = &self.grant.capture;
        let ended = capture.ended.get().filter(|_| capture.ring.is_some());
        !self.grant.revoked.load(Ordering::SeqCst)
            && capture.refusal().is_none()
            && ended.is_none_or(|ended| ended.elapsed() < self.after_end)
    }

    /// Sends the stream: one section, from a place `back` behind the newest media. It ends where the section does, when
    /// the reader fell behind the window, and with the capture.
    fn serve(&self, stream: &mut TcpStream, asked: &Asked) -> Result<(), Status> {
        let capture = &self.grant.capture;
        let until = Instant::now() + FIRST_MEDIA;
        let (mut at, section, joined) = {
            let mut view = capture.view();
            loop {
                if capture.refusal() == Some(Refused::Unsupported) {
                    return Err(Status::Unsupported);
                }
                if let Some((at, section, joined)) = view.start(asked.back) {
                    break (at, section, joined.ok_or(Status::Unsupported)?);
                }
                if view.done || !self.may_go_on() || Instant::now() >= until {
                    return Err(Status::NoMedia);
                }
                view = wait(capture, view);
            }
        };
        println!("live stream: {} has a reader", capture.name);
        let coding = if asked.chunked {
            "Transfer-Encoding: chunked\r\n"
        } else {
            ""
        };
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nAccept-Ranges: none\r\n{coding}{COMMON}\r\n"
        );
        // From here on the answer has begun: whatever happens, no other one can follow.
        let _ = stream
            .set_nonblocking(true)
            .map_err(|_| Gone)
            .and_then(|()| self.write(stream, head.as_bytes(), at))
            .and_then(|()| self.chunk(stream, &joined.init, at, asked.chunked))
            .and_then(|()| {
                let mut number = 1;
                // Tracks that wait for a segment a decoder can start with, after one that was left out.
                let mut broken = std::collections::HashSet::new();
                while let Some(entry) = self.next(stream, at)? {
                    if entry.section != section {
                        break;
                    }
                    at += 1;
                    let s = entry.segment;
                    if broken.contains(&s.sb) && !s.sync {
                        continue;
                    }
                    let media = capture
                        .read(s.sb, s.part, s.offset, s.len)
                        .ok()
                        .and_then(|bytes| joined.segment(s.sb, &bytes, s.tso, &mut number).ok());
                    if let Some(media) = media {
                        broken.remove(&s.sb);
                        self.chunk(stream, &media, at, asked.chunked)?;
                    } else {
                        broken.insert(s.sb);
                    }
                }
                // The end is only an end when it was said: a cut answer has none.
                if asked.chunked {
                    self.write(stream, b"0\r\n\r\n", at)?;
                }
                Ok(())
            });
        let _ = stream.shutdown(std::net::Shutdown::Write);
        println!("live stream: a reader of {} is done", capture.name);
        Ok(())
    }

    /// The entry of number `at`, as soon as there is one; `None` at the end of what can be read.
    fn next(
        &self,
        stream: &TcpStream,
        at: u64,
    ) -> Result<Option<streamtap_core::live::Entry>, Gone> {
        let capture = &self.grant.capture;
        let mut view = capture.view();
        loop {
            if !self.may_go_on() {
                return Err(Gone);
            }
            match view.window.read(at) {
                Place::Entry(entry) => return Ok(Some(entry)),
                Place::Behind => return Ok(None),
                Place::Wait if view.done => return Ok(None),
                Place::Wait => {}
            }
            // Nothing to send: only a look tells whether somebody is still there.
            match stream.peek(&mut [0u8; 1]) {
                Ok(0) => return Err(Gone),
                Err(e) if e.kind() != io::ErrorKind::WouldBlock => return Err(Gone),
                _ => {}
            }
            view = wait(capture, view);
        }
    }

    fn chunk(
        &self,
        stream: &mut TcpStream,
        bytes: &[u8],
        at: u64,
        chunked: bool,
    ) -> Result<(), Gone> {
        if bytes.is_empty() {
            return Ok(());
        }
        if !chunked {
            return self.write(stream, bytes, at);
        }
        self.write(stream, format!("{:x}\r\n", bytes.len()).as_bytes(), at)?;
        self.write(stream, bytes, at)?;
        self.write(stream, b"\r\n", at)
    }

    /// Writes all of it, however slowly it is taken: a paused player keeps its connection as long as the window still
    /// holds the entry `at`, which it wants next.
    fn write(&self, stream: &mut TcpStream, mut bytes: &[u8], at: u64) -> Result<(), Gone> {
        let capture = &self.grant.capture;
        let mut looked = Instant::now();
        let mut stuck: Option<Instant> = None;
        while !bytes.is_empty() {
            match stream.write(bytes) {
                Ok(0) => return Err(Gone),
                Ok(n) => {
                    bytes = &bytes[n..];
                    stuck = None;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    std::thread::sleep(WRITE_POLL);
                    if looked.elapsed() < READER_POLL {
                        continue;
                    }
                    looked = Instant::now();
                    let view = capture.view();
                    let behind = matches!(view.window.read(at), Place::Behind);
                    // After the end nothing moves the window any more.
                    let over = view.done
                        && stuck.get_or_insert_with(Instant::now).elapsed() > self.after_end;
                    drop(view);
                    if behind || over {
                        return Err(Gone);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return Err(Gone),
            }
            if !self.may_go_on() {
                return Err(Gone);
            }
        }
        Ok(())
    }
}

fn wait<'a>(
    capture: &'a Capture,
    view: std::sync::MutexGuard<'a, View>,
) -> std::sync::MutexGuard<'a, View> {
    let waited = capture.news.wait_timeout(view, READER_POLL);
    waited.unwrap_or_else(PoisonError::into_inner).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head(first: &str, more: &[&str]) -> Vec<u8> {
        [&[first][..], more].concat().join("\r\n").into_bytes()
    }

    const HOST: &str = "Host: 127.0.0.1:4711";
    const TOKEN: &str = "Authorization: Bearer abc";

    #[test]
    fn a_player_is_understood() {
        let asked = parse(
            &head(
                "GET /live/17_a?back=90 HTTP/1.1",
                &[
                    "host: localhost:4711",
                    "User-Agent: a: b",
                    "AUTHORIZATION:  bearer  abc ",
                ],
            ),
            4711,
        );
        let mut want = Asked {
            capture: "17_a".into(),
            token: b"abc".to_vec(),
            back: 90_000_000,
            chunked: true,
        };
        assert_eq!(asked.as_ref(), Ok(&want));
        want.back = 0;
        want.chunked = false;
        let old = parse(&head("GET /live/17_a HTTP/1.0", &[HOST, TOKEN]), 4711);
        assert_eq!(old, Ok(want));
    }

    /// The first thing that is wrong decides: a web page is told the same whatever it asks for.
    #[test]
    fn everything_else_is_refused() {
        let get = "GET /live/17_a HTTP/1.1";
        for (first, more, status) in [
            (get, &[TOKEN][..], Status::Forbidden),
            (get, &["Host: 127.0.0.1:4712", TOKEN], Status::Forbidden),
            (get, &["Host: evil.example:4711", TOKEN], Status::Forbidden),
            (get, &[HOST, HOST, TOKEN], Status::Forbidden),
            (get, &[HOST, TOKEN, "Origin: null"], Status::Forbidden),
            (
                "POST /live/17_a HTTP/1.1",
                &[HOST, "Origin: http://a.example"],
                Status::Forbidden,
            ),
            ("POST /live/17_a HTTP/1.1", &[HOST, TOKEN], Status::Method),
            ("HEAD /live/17_a HTTP/1.1", &[HOST, TOKEN], Status::Method),
            (get, &[HOST], Status::Unauthorized),
            (get, &[HOST, TOKEN, TOKEN], Status::Unauthorized),
            (
                get,
                &[HOST, "Authorization: Basic abc"],
                Status::Unauthorized,
            ),
            (get, &[HOST, "Authorization: abc"], Status::Unauthorized),
            ("GET / HTTP/1.1", &[HOST, TOKEN], Status::Unauthorized),
            (
                "GET /live/17_a?back=-1 HTTP/1.1",
                &[HOST, TOKEN],
                Status::Bad,
            ),
            (
                "GET /live/17_a?token=abc HTTP/1.1",
                &[HOST, TOKEN],
                Status::Bad,
            ),
            ("GET /live/17_a HTTP/2", &[HOST, TOKEN], Status::Bad),
            ("GET /live/17_a", &[HOST, TOKEN], Status::Bad),
            ("GET /live/17_a x HTTP/1.1", &[HOST, TOKEN], Status::Bad),
            (get, &[HOST, TOKEN, "no colon"], Status::Bad),
            (
                get,
                &[HOST, TOKEN, "Origin : http://a.example"],
                Status::Bad,
            ),
            (get, &[HOST, TOKEN, " folded: x"], Status::Bad),
        ] {
            assert_eq!(
                parse(&head(first, more), 4711),
                Err(status),
                "{first} {more:?}"
            );
        }
        assert_eq!(parse(b"GET /\xff HTTP/1.1", 4711), Err(Status::Bad));
    }

    #[test]
    fn a_token_is_new_each_time_and_not_shown() {
        let live = Live::new(Duration::from_mins(10));
        let running = live.enter(Path::new("caps/17_a"));
        let (port, one) = live.open("17_a", "me").expect("a stream");
        let (same, two) = live.open("17_a", "me").expect("a stream");
        assert_eq!(port, same, "one listener for all");
        assert_ne!(one, two);
        assert!(one.len() == 64 && one.bytes().all(|c| c.is_ascii_hexdigit()));
        assert!(!format!("{:?}", live.state().grants[0].token).contains(&one));
        drop(running);
    }

    /// Old tokens nobody reads with make room; one with a reader stays.
    #[test]
    fn the_number_of_tokens_is_bounded() {
        let live = Live::new(Duration::from_mins(10));
        let _running = live.enter(Path::new("caps/17_a"));
        for i in 0..MAX_GRANTS + 3 {
            live.open("17_a", &i.to_string()).expect("a stream");
            live.state().grants[0].readers.store(1, Ordering::SeqCst);
        }
        let clients: Vec<String> = {
            let state = live.state();
            state.grants.iter().map(|g| g.client.clone()).collect()
        };
        assert_eq!(clients.len(), MAX_GRANTS);
        assert_eq!(
            clients[..2],
            ["0", "4"],
            "the first has a reader, 1 to 3 made room"
        );
        for grant in &live.state().grants {
            grant.readers.store(1, Ordering::SeqCst);
        }
        assert_eq!(live.open("17_a", "x"), Err(Refused::TooMany));
    }
}
