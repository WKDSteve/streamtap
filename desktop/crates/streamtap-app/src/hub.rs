//! The app's end of the browser link: the bridge the host connects to, the
//! pairing decisions and the tab lists.
//!
//! A host connects to a loopback socket the app opens (its port and a random
//! key, new at each start, are written to `bridge.json`). Both ends prove that
//! key to each other (`streamtap_host::auth`; it is never sent), then the host
//! says who it is (`hello`) and relays the extension's messages. The hub:
//!
//! - gives a connection that does not prove the key no slot and no prompt;
//! - refuses any origin but the streamtap extension's;
//! - sends port and token only to a browser the user approved (now, or at an
//!   earlier time: `pairings.json`), and never anything but a state before that;
//! - keeps the tab list of each approved connection and passes a tap request
//!   on only for a tab that connection reported, and none that would capture
//!   nothing (DRM, a locked source group);
//! - keeps what each approved connection says about its source policy, and
//!   passes the user's changes on.
//!
//! Page-controlled strings (titles, hosts) are already cleaned and bounded by
//! the message schema; the UI shows them as text only.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use streamtap_host::auth::{self, Role};
use streamtap_host::framing::read_line;
use streamtap_host::proto::{
    clean_host, BridgeMsg, HostMsg, Pairing, SourceState, Sources, TabInfo, TabSource, WatchState,
    ALLOWED_ORIGIN, BRIDGE_FILE, MAX_BRIDGE_LINE, MAX_SOURCE_HOSTS,
};

use crate::pairings::{Approval, Store};
use crate::secret::Token;

/// Hosts connected at once (one per browser profile, with room to spare).
const MAX_CONNECTIONS: usize = 16;
/// A connection that has not proved the bridge key by then (the whole
/// handshake, both of its lines) is dropped.
const KEY_TIMEOUT: Duration = Duration::from_secs(2);
/// A connection that has not said hello by then is dropped.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// The origin of a program at the capture API in the list of approvals. A browser's origin has a scheme.
const PROGRAM_ORIGIN: &str = "program";
/// Longest a write to a host may block.
const WRITE_TIMEOUT: Duration = Duration::from_secs(2);

/// The sink's port and token, handed to approved browsers only.
#[derive(Clone, Debug)]
struct Credentials {
    port: u16,
    token: Token,
}

struct Conn {
    out: Box<dyn Write + Send>,
    close: Box<dyn Fn() + Send>,
    /// Set by `hello`.
    who: Option<Who>,
    approved: bool,
    tabs: Vec<TabInfo>,
    sources: Option<SourcesView>,
    /// How often this browser told its source policy.
    sources_told: u64,
}

/// The source policy of a browser profile as its extension reported it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct SourcesView {
    #[serde(flatten)]
    pub(crate) set: Sources,
    /// The groups that are locked by default.
    pub(crate) lockable: Vec<String>,
}

#[derive(Clone)]
struct Who {
    origin: String,
    instance: String,
    browser: String,
    version: String,
}

impl Conn {
    /// What a browser gets when it is approved: where to send, and the
    /// question how its source policy is set.
    fn welcome(&mut self, creds: &Credentials) {
        self.approved = true;
        self.push(&HostMsg::state(Pairing::Approved));
        self.push(&HostMsg::credentials(creds.port, creds.token.expose()));
        self.push(&HostMsg::watch());
        self.push(&HostMsg::sources(None));
    }

    fn push(&mut self, msg: &HostMsg) {
        if let Ok(mut line) = serde_json::to_vec(msg) {
            line.push(b'\n');
            if self
                .out
                .write_all(&line)
                .and_then(|()| self.out.flush())
                .is_err()
            {
                (self.close)();
            }
        }
    }
}

/// A program at the capture API that asks to be paired (see `api`).
struct Program {
    name: String,
    instance: String,
    answer: Option<bool>,
}

struct Inner {
    store: Store,
    creds: Credentials,
    conns: BTreeMap<u64, Conn>,
    /// The programs that wait for the user, under ids of the same row as `conns`.
    programs: BTreeMap<u64, Program>,
    /// The paired programs that are connected, one entry per connection.
    online: Vec<String>,
    next_id: u64,
}

pub(crate) struct Hub(Mutex<Inner>);

/// Why a tab cannot be only watched.
pub(crate) const NO_WATCH: &str =
    "the extension of this browser is too old to leave a tab only watched, it would be kept";

#[derive(Serialize)]
pub(crate) struct TabView {
    pub(crate) id: u32,
    pub(crate) title: String,
    pub(crate) host: String,
    pub(crate) favicon: Option<String>,
    pub(crate) drm: bool,
    pub(crate) tapping: bool,
    pub(crate) active: bool,
    pub(crate) source: Option<TabSource>,
    /// `None`: the extension cannot leave a tab only watched.
    pub(crate) watch: Option<WatchState>,
}

#[derive(Serialize)]
pub(crate) struct ConnView {
    pub(crate) id: u64,
    pub(crate) browser: String,
    pub(crate) version: String,
    /// First characters of the instance id: tells two profiles apart.
    pub(crate) profile: String,
    pub(crate) approved: bool,
    pub(crate) tabs: Vec<TabView>,
    /// None until the extension said it (an older one never does).
    pub(crate) sources: Option<SourcesView>,
}

#[derive(Serialize)]
pub(crate) struct ApprovalView {
    pub(crate) instance: String,
    pub(crate) profile: String,
    pub(crate) browser: String,
    pub(crate) approved_at: u64,
    pub(crate) connected: bool,
}

#[derive(Serialize)]
pub(crate) struct HubView {
    pub(crate) connections: Vec<ConnView>,
    pub(crate) approvals: Vec<ApprovalView>,
    pub(crate) store_error: Option<String>,
}

fn short(instance: &str) -> String {
    instance.chars().take(8).collect()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Hub {
    pub(crate) fn new(store: Store, port: u16, token: &Token) -> Self {
        Self(Mutex::new(Inner {
            store,
            creds: Credentials {
                port,
                token: token.clone(),
            },
            conns: BTreeMap::new(),
            programs: BTreeMap::new(),
            online: Vec::new(),
            next_id: 1,
        }))
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A new, still anonymous connection. `None` when there are too many.
    pub(crate) fn attach(
        &self,
        out: Box<dyn Write + Send>,
        close: Box<dyn Fn() + Send>,
    ) -> Option<u64> {
        let mut g = self.lock();
        if g.conns.len() >= MAX_CONNECTIONS {
            return None;
        }
        let id = g.next_id;
        g.next_id += 1;
        g.conns.insert(
            id,
            Conn {
                out,
                close,
                who: None,
                approved: false,
                tabs: Vec::new(),
                sources: None,
                sources_told: 0,
            },
        );
        Some(id)
    }

    pub(crate) fn is_attached(&self, id: u64) -> bool {
        self.lock().conns.contains_key(&id)
    }

    /// Connection slots in use (named or not).
    #[cfg(test)]
    fn slots(&self) -> usize {
        self.lock().conns.len()
    }

    /// The host named itself. Any origin but the extension's is refused; a
    /// browser approved before is approved again at once, any other waits for
    /// the user.
    pub(crate) fn hello(
        &self,
        id: u64,
        origin: &str,
        instance: &str,
        browser: &str,
        version: &str,
    ) {
        let mut g = self.lock();
        if origin != ALLOWED_ORIGIN {
            if let Some(mut c) = g.conns.remove(&id) {
                c.push(&HostMsg::error("origin-not-allowed"));
                (c.close)();
            }
            return;
        }
        // A newer connection of the same browser profile replaces the older one.
        let stale: Vec<u64> = g
            .conns
            .iter()
            .filter(|(k, c)| {
                **k != id
                    && c.who
                        .as_ref()
                        .is_some_and(|w| w.origin == origin && w.instance == instance)
            })
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            if let Some(c) = g.conns.remove(&k) {
                (c.close)();
            }
        }
        let known = g.store.contains(origin, instance);
        let creds = g.creds.clone();
        let Some(conn) = g.conns.get_mut(&id) else {
            return;
        };
        conn.who = Some(Who {
            origin: origin.to_string(),
            instance: instance.to_string(),
            browser: browser.to_string(),
            version: version.to_string(),
        });
        if known {
            conn.welcome(&creds);
        } else {
            conn.push(&HostMsg::state(Pairing::Pending));
        }
    }

    /// The tab list of an approved connection; from an unapproved one it is ignored.
    pub(crate) fn tabs(&self, id: u64, tabs: Vec<TabInfo>) {
        if let Some(c) = self.lock().conns.get_mut(&id) {
            if c.approved {
                c.tabs = tabs;
            }
        }
    }

    /// The source policy of an approved connection; from an unapproved one it is ignored.
    pub(crate) fn sources(&self, id: u64, set: Sources, lockable: Vec<String>) {
        if let Some(c) = self.lock().conns.get_mut(&id) {
            if c.approved {
                c.sources = Some(SourcesView { set, lockable });
                c.sources_told += 1;
            }
        }
    }

    /// Asks the browser of connection `id` to take these settings of its source
    /// policy. The hosts come as typed; one that is none is named in the error,
    /// and nothing is sent then.
    pub(crate) fn request_sources(&self, id: u64, mut set: Sources) -> Result<(), String> {
        for hosts in [&mut set.own, &mut set.learning] {
            let mut clean: Vec<String> = Vec::new();
            for typed in hosts.iter().filter(|h| !h.trim().is_empty()) {
                let host = clean_host(typed).ok_or_else(|| {
                    let typed: String = typed.trim().chars().take(60).collect();
                    format!("\"{typed}\" is no host name")
                })?;
                if !clean.contains(&host) {
                    clean.push(host);
                }
            }
            if clean.len() > MAX_SOURCE_HOSTS {
                return Err(format!("more than {MAX_SOURCE_HOSTS} hosts in one list"));
            }
            *hosts = clean;
        }
        let mut g = self.lock();
        let c = g
            .conns
            .get_mut(&id)
            .ok_or("this browser is not connected")?;
        let known = c
            .sources
            .as_ref()
            .filter(|_| c.approved)
            .ok_or("this browser has not told its source policy")?;
        if !set.unlocked.iter().all(|g| known.lockable.contains(g)) {
            return Err("this browser has no such group to unlock".into());
        }
        let msg = HostMsg::sources(Some(set));
        msg.to_bytes()
            .map_err(|_| "the lists are too long together")?;
        c.push(&msg);
        Ok(())
    }

    /// As `request_sources`, and waits until the browser told what it holds
    /// now, so the page shows that and not the settings before the change.
    pub(crate) fn change_sources(
        &self,
        id: u64,
        set: Sources,
        limit: Duration,
    ) -> Result<(), String> {
        let told = |h: &Self| h.lock().conns.get(&id).map(|c| c.sources_told);
        let before = told(self);
        self.request_sources(id, set)?;
        let start = Instant::now();
        while start.elapsed() < limit {
            match told(self) {
                // The connection went while we waited: nothing was confirmed.
                None => return Err("the browser went away before it answered".into()),
                now if now != before => return Ok(()),
                _ => {}
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("the browser did not answer".into())
    }

    /// Puts the question of a program to the user, next to those of the browsers. One at a time: None while
    /// another one waits.
    pub(crate) fn ask_program(&self, name: &str, instance: &str) -> Option<u64> {
        let mut g = self.lock();
        if !g.programs.is_empty() {
            return None;
        }
        let id = g.next_id;
        g.next_id += 1;
        let program = Program {
            // The name is the program's own word; the mark is the app's.
            name: format!("{name} (API)"),
            instance: instance.to_string(),
            answer: None,
        };
        g.programs.insert(id, program);
        Some(id)
    }

    /// What the user said so far.
    pub(crate) fn program_answer(&self, id: u64) -> Option<bool> {
        self.lock().programs.get(&id)?.answer
    }

    /// Takes the question back and gives the answer, if there was one.
    pub(crate) fn forget_program(&self, id: u64) -> Option<bool> {
        self.lock().programs.remove(&id)?.answer
    }

    /// Whether `instance` is a program the user paired and did not revoke.
    pub(crate) fn program_known(&self, instance: &str) -> bool {
        self.lock().store.contains(PROGRAM_ORIGIN, instance)
    }

    /// A connection of a paired program begins or ends.
    pub(crate) fn program_online(&self, instance: &str, begins: bool) {
        let mut g = self.lock();
        if begins {
            g.online.push(instance.to_string());
        } else if let Some(i) = g.online.iter().position(|x| x == instance) {
            g.online.swap_remove(i);
        }
    }

    /// The user's answer to a pending pairing.
    pub(crate) fn decide(&self, id: u64, approve: bool) -> Result<(), String> {
        let mut g = self.lock();
        if let Some(p) = g.programs.get(&id) {
            if p.answer.is_some() {
                return Err("already answered".into());
            }
            let approval = Approval {
                origin: PROGRAM_ORIGIN.into(),
                instance: p.instance.clone(),
                browser: p.name.clone(),
                approved_at: now_secs(),
            };
            if approve {
                g.store.add(approval)?;
            }
            if let Some(p) = g.programs.get_mut(&id) {
                p.answer = Some(approve);
            }
            return Ok(());
        }
        let creds = g.creds.clone();
        let who = match g.conns.get(&id) {
            Some(c) if c.approved => return Err("already approved".into()),
            Some(Conn { who: Some(w), .. }) => w.clone(),
            _ => return Err("this request is gone".into()),
        };
        if !approve {
            if let Some(mut c) = g.conns.remove(&id) {
                c.push(&HostMsg::state(Pairing::Denied));
                (c.close)();
            }
            return Ok(());
        }
        g.store.add(Approval {
            origin: who.origin,
            instance: who.instance,
            browser: who.browser,
            approved_at: now_secs(),
        })?;
        if let Some(c) = g.conns.get_mut(&id) {
            c.welcome(&creds);
        }
        Ok(())
    }

    /// Takes the approval of a browser profile back and ends its connections.
    pub(crate) fn revoke(&self, instance: &str) -> Result<(), String> {
        let mut g = self.lock();
        g.store.remove(instance)?;
        let ids: Vec<u64> = g
            .conns
            .iter()
            .filter(|(_, c)| c.who.as_ref().is_some_and(|w| w.instance == instance))
            .map(|(k, _)| *k)
            .collect();
        for id in ids {
            if let Some(mut c) = g.conns.remove(&id) {
                c.push(&HostMsg::state(Pairing::Revoked));
                (c.close)();
            }
        }
        Ok(())
    }

    /// Asks the browser of connection `id` to switch capture of `tab`. Only a
    /// tab that connection reported is accepted, and to switch on only one
    /// the extension would copy: a refusal here is better than a capture that
    /// silently stays empty. Without `keep` the tab is only watched, which an
    /// extension that does not know it would not heed: it is refused there.
    pub(crate) fn request_tap(
        &self,
        id: u64,
        tab: u32,
        on: bool,
        keep: bool,
    ) -> Result<(), String> {
        let mut g = self.lock();
        let c = g
            .conns
            .get_mut(&id)
            .ok_or("this browser is not connected")?;
        if !c.approved {
            return Err("this browser is not paired".into());
        }
        let t = c
            .tabs
            .iter()
            .find(|t| t.id == tab)
            .ok_or("this tab is not in the list (any more)")?;
        if on && t.drm {
            return Err("this tab is DRM-protected".into());
        }
        if on
            && t.source
                .as_ref()
                .is_some_and(|s| s.state == SourceState::Locked)
        {
            return Err("the source group of this tab is locked (Settings, Sources)".into());
        }
        if on && !keep {
            if t.watch.is_none() {
                return Err(NO_WATCH.into());
            }
            c.push(&HostMsg::tap_watched(tab));
        } else {
            c.push(&HostMsg::tap(tab, on));
        }
        Ok(())
    }

    /// The sink's settings changed: approved browsers get the new ones.
    pub(crate) fn set_credentials(&self, port: u16, token: &Token) {
        let mut g = self.lock();
        g.creds = Credentials {
            port,
            token: token.clone(),
        };
        for c in g.conns.values_mut().filter(|c| c.approved) {
            c.push(&HostMsg::credentials(port, token.expose()));
        }
    }

    pub(crate) fn disconnect(&self, id: u64) {
        if let Some(c) = self.lock().conns.remove(&id) {
            (c.close)();
        }
    }

    /// Ends every connection (the app exits).
    pub(crate) fn close_all(&self) {
        let conns = std::mem::take(&mut self.lock().conns);
        for c in conns.into_values() {
            (c.close)();
        }
    }

    pub(crate) fn view(&self) -> HubView {
        let g = self.lock();
        let connections = g
            .conns
            .iter()
            .filter_map(|(id, c)| {
                let who = c.who.as_ref()?;
                Some(ConnView {
                    id: *id,
                    browser: who.browser.clone(),
                    version: who.version.clone(),
                    profile: short(&who.instance),
                    approved: c.approved,
                    tabs: c
                        .tabs
                        .iter()
                        .map(|t| TabView {
                            id: t.id,
                            title: t.title.clone(),
                            host: t.host.clone(),
                            favicon: t.favicon.clone(),
                            drm: t.drm,
                            tapping: t.tapping,
                            active: t.active,
                            source: t.source.clone(),
                            watch: t.watch,
                        })
                        .collect(),
                    sources: c.sources.clone(),
                })
            })
            .chain(
                g.programs
                    .iter()
                    .filter(|(_, p)| p.answer.is_none())
                    .map(|(id, p)| ConnView {
                        id: *id,
                        browser: p.name.clone(),
                        version: String::new(),
                        profile: short(&p.instance),
                        approved: false,
                        tabs: Vec::new(),
                        sources: None,
                    }),
            )
            .collect();
        let approvals = g
            .store
            .list()
            .iter()
            .map(|a| ApprovalView {
                instance: a.instance.clone(),
                profile: short(&a.instance),
                browser: a.browser.clone(),
                approved_at: a.approved_at,
                connected: g.online.contains(&a.instance)
                    || g.conns
                        .values()
                        .any(|c| c.who.as_ref().is_some_and(|w| w.instance == a.instance)),
            })
            .collect();
        HubView {
            connections,
            approvals,
            store_error: g.store.error.clone(),
        }
    }
}

/// The listening side: accepts hosts and feeds the hub. Dropping it (or
/// `stop`) removes `bridge.json` so a host does not find a dead port.
pub(crate) struct Server {
    file: PathBuf,
}

impl Server {
    /// Opens the bridge on a loopback port of the system's choosing and
    /// writes the port and a new random key into `dir/bridge.json`. Only a
    /// connection that proves that key first gets a slot in the hub.
    pub(crate) fn start(hub: &Arc<Hub>, dir: &Path) -> Result<Self, String> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| format!("cannot open the browser bridge: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let key = Arc::new(Token::generate());
        let file = dir.join(BRIDGE_FILE);
        let tmp = file.with_extension("json.tmp");
        let text = serde_json::json!({ "port": port, "key": key.expose() }).to_string();
        std::fs::write(&tmp, text)
            .and_then(|()| std::fs::rename(&tmp, &file))
            .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        let hub = Arc::clone(hub);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (hub, key) = (Arc::clone(&hub), Arc::clone(&key));
                std::thread::spawn(move || serve_connection(&hub, stream, &key));
            }
        });
        Ok(Self { file })
    }

    pub(crate) fn stop(&self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reads one line of a handshake: at most `max` bytes and until `deadline` in
/// total, not per read, so a client that trickles in a byte now and then is
/// cut off as well. None for a timeout, a closed or failed connection, a line
/// that is too long or one without its end.
pub(crate) fn read_line_until(
    lines: &mut BufReader<TcpStream>,
    max: usize,
    deadline: Instant,
) -> Option<Vec<u8>> {
    let mut line = Vec::new();
    loop {
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())?;
        lines.get_ref().set_read_timeout(Some(left)).ok()?;
        let buf = lines.fill_buf().ok()?;
        if buf.is_empty() {
            return None;
        }
        let (take, found) = buf
            .iter()
            .position(|&b| b == b'\n')
            .map_or((buf.len(), false), |i| (i, true));
        if line.len() + take > max {
            return None;
        }
        line.extend_from_slice(&buf[..take]);
        lines.consume(take + usize::from(found));
        if found {
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return Some(line);
        }
    }
}

/// The app's side of the bridge handshake (`streamtap_host::auth`): the host
/// greets with a nonce, the app answers with a nonce of its own and its proof
/// of the key, and the host's proof must follow, all before `deadline`. The
/// app's answer tells a stranger nothing it could use: it holds for these two
/// nonces and for the app's role only.
fn prove_and_check(lines: &mut BufReader<TcpStream>, key: &Token, deadline: Instant) -> bool {
    let Some(first) = read_line_until(lines, auth::MAX_AUTH_LINE, deadline) else {
        return false;
    };
    let Some(host_nonce) = auth::parse_greeting(&first) else {
        return false;
    };
    let Ok(app_nonce) = auth::nonce() else {
        return false;
    };
    let answer = auth::answer_line(key.expose(), host_nonce, &app_nonce);
    let mut out: &TcpStream = lines.get_ref();
    if out.write_all(answer.as_bytes()).is_err() || out.flush().is_err() {
        return false;
    }
    read_line_until(lines, auth::MAX_AUTH_LINE, deadline)
        .as_deref()
        .and_then(|l| std::str::from_utf8(l).ok())
        .is_some_and(|claimed| {
            auth::proves(key.expose(), Role::Host, host_nonce, &app_nonce, claimed)
        })
}

fn serve_connection(hub: &Hub, stream: TcpStream, key: &Token) {
    let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
    // The handshake comes first, within a short time in total and small
    // bounds; without the host's proof the connection gets no slot and no
    // prompt.
    let deadline = Instant::now() + KEY_TIMEOUT;
    let mut lines = BufReader::new(stream);
    let proven = prove_and_check(&mut lines, key, deadline);
    let stream = lines.get_ref();
    if !proven {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    }
    let (Ok(writer), Ok(closer)) = (stream.try_clone(), stream.try_clone()) else {
        return;
    };
    let Some(id) = hub.attach(
        Box::new(writer),
        Box::new(move || {
            let _ = closer.shutdown(Shutdown::Both);
        }),
    ) else {
        let _ = stream.shutdown(Shutdown::Both);
        return;
    };
    let _ = stream.set_read_timeout(Some(HELLO_TIMEOUT));
    // The first line must be the hello.
    let first = read_line(&mut lines, MAX_BRIDGE_LINE)
        .ok()
        .flatten()
        .and_then(|l| BridgeMsg::parse(&l).ok());
    let Some(BridgeMsg::Hello {
        origin,
        instance,
        browser,
        version,
        ..
    }) = first
    else {
        hub.disconnect(id);
        return;
    };
    hub.hello(id, &origin, &instance, &browser, &version);
    let _ = lines.get_ref().set_read_timeout(None);
    while hub.is_attached(id) {
        let Some(msg) = read_line(&mut lines, MAX_BRIDGE_LINE)
            .ok()
            .flatten()
            .and_then(|l| BridgeMsg::parse(&l).ok())
        else {
            break;
        };
        match msg {
            BridgeMsg::Tabs { tabs, .. } => hub.tabs(id, tabs),
            BridgeMsg::Sources {
                sources, lockable, ..
            } => hub.sources(id, sources, lockable),
            BridgeMsg::Ping { .. } => {}
            BridgeMsg::Hello { .. } => break,
        }
    }
    hub.disconnect(id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    /// What a connection was sent, and whether it was closed.
    #[derive(Clone, Default)]
    struct Wire {
        data: Arc<Mutex<Vec<u8>>>,
        closed: Arc<AtomicBool>,
    }
    impl Write for Wire {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.data.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl Wire {
        fn sent(&self) -> Vec<HostMsg> {
            let data = self.data.lock().unwrap().clone();
            String::from_utf8(data)
                .unwrap()
                .lines()
                .map(|l| HostMsg::parse(l.as_bytes()).unwrap())
                .collect()
        }
        fn has_credentials(&self) -> bool {
            self.sent()
                .iter()
                .any(|m| matches!(m, HostMsg::Credentials { .. }))
        }
        fn closed(&self) -> bool {
            self.closed.load(Ordering::SeqCst)
        }
    }

    fn hub(name: &str) -> (Hub, PathBuf) {
        let dir = std::env::temp_dir().join(format!("streamtap-hub-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::load(&dir.join("pairings.json"));
        (Hub::new(store, 17650, &SECRET.into()), dir)
    }

    fn connect(h: &Hub) -> (u64, Wire) {
        let w = Wire::default();
        let flag = Arc::clone(&w.closed);
        let id = h
            .attach(
                Box::new(w.clone()),
                Box::new(move || flag.store(true, Ordering::SeqCst)),
            )
            .unwrap();
        (id, w)
    }

    fn hello(h: &Hub, id: u64, instance: &str) {
        h.hello(id, ALLOWED_ORIGIN, instance, "chrome", "0.3.0");
    }

    fn tab(id: u32) -> TabInfo {
        TabInfo {
            id,
            title: "t".into(),
            host: "video.example".into(),
            favicon: None,
            drm: false,
            tapping: false,
            active: true,
            source: None,
            watch: None,
        }
    }

    fn policy(own: &[&str], unlocked: &[&str]) -> Sources {
        let list = |l: &[&str]| l.iter().map(|s| (*s).to_string()).collect();
        Sources {
            on: true,
            unlocked: list(unlocked),
            own: list(own),
            learning: Vec::new(),
        }
    }

    #[test]
    fn the_source_policy_is_asked_for_shown_and_changed_for_a_paired_browser_only() {
        let (h, dir) = hub("sources");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        let lockable = vec!["obfuscated".to_string(), "social".to_string()];
        h.sources(id, policy(&[], &[]), lockable.clone());
        assert!(
            h.view().connections[0].sources.is_none(),
            "not paired, not kept"
        );
        assert!(h.request_sources(id, policy(&[], &[])).is_err());

        h.decide(id, true).unwrap();
        assert_eq!(*w.sent().last().unwrap(), HostMsg::sources(None));
        assert!(
            h.request_sources(id, policy(&[], &[])).is_err(),
            "an extension that never answered cannot be set"
        );
        h.sources(id, policy(&["tv.lan"], &[]), lockable);
        let view = serde_json::to_value(h.view().connections[0].sources.as_ref().unwrap()).unwrap();
        assert_eq!(
            view,
            serde_json::json!({"on": true, "unlocked": [], "own": ["tv.lan"], "learning": [],
                "lockable": ["obfuscated", "social"]})
        );

        let typed = policy(
            &[" https://TV.lan:8096/ ", "", "tv.lan", "nas.lan"],
            &["social"],
        );
        h.request_sources(id, typed).unwrap();
        assert_eq!(
            *w.sent().last().unwrap(),
            HostMsg::sources(Some(policy(&["tv.lan", "nas.lan"], &["social"])))
        );
        let before = w.sent().len();
        let bad = h.request_sources(id, policy(&["tv.lan", "no host"], &[]));
        assert_eq!(bad, Err("\"no host\" is no host name".to_string()));
        assert!(h.request_sources(id, policy(&[], &["drm"])).is_err());
        let long: Vec<String> = (0..MAX_SOURCE_HOSTS)
            .map(|i| format!("{}{i}.example", "x".repeat(200)))
            .collect();
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        assert!(
            h.request_sources(id, policy(&long, &[])).is_err(),
            "more than the browser takes in one message"
        );
        assert_eq!(w.sent().len(), before, "nothing refused was sent");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_change_of_the_source_policy_waits_for_the_answer_of_the_browser() {
        let (h, dir) = hub("sources-wait");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        h.decide(id, true).unwrap();
        h.sources(id, policy(&[], &[]), Vec::new());
        let silent = h.change_sources(id, policy(&["a.lan"], &[]), Duration::from_millis(60));
        assert_eq!(silent, Err("the browser did not answer".to_string()));
        std::thread::scope(|s| {
            let change =
                s.spawn(|| h.change_sources(id, policy(&["b.lan"], &[]), Duration::from_secs(20)));
            let asked = HostMsg::sources(Some(policy(&["b.lan"], &[])));
            while !w.sent().contains(&asked) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(!change.is_finished(), "nothing told yet");
            h.sources(id, policy(&["b.lan"], &[]), Vec::new());
            assert_eq!(change.join().unwrap(), Ok(()));
        });
        let held = h.view().connections[0].sources.clone().unwrap();
        assert_eq!(held.set.own, ["b.lan"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_change_of_the_source_policy_fails_when_the_browser_goes_away() {
        let (h, dir) = hub("sources-gone");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        h.decide(id, true).unwrap();
        h.sources(id, policy(&[], &[]), Vec::new());
        std::thread::scope(|s| {
            let change =
                s.spawn(|| h.change_sources(id, policy(&["c.lan"], &[]), Duration::from_secs(20)));
            let asked = HostMsg::sources(Some(policy(&["c.lan"], &[])));
            while !w.sent().contains(&asked) {
                std::thread::sleep(Duration::from_millis(5));
            }
            h.disconnect(id);
            assert_eq!(
                change.join().unwrap(),
                Err("the browser went away before it answered".to_string())
            );
        });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tab_that_would_capture_nothing_is_refused_with_the_reason() {
        let (h, dir) = hub("locked");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        h.decide(id, true).unwrap();
        let judged = |n: u32, state| TabInfo {
            source: Some(TabSource {
                group: Some("social".into()),
                state,
            }),
            ..tab(n)
        };
        let mut drm = tab(4);
        drm.drm = true;
        h.tabs(
            id,
            vec![
                judged(1, SourceState::Locked),
                judged(2, SourceState::Partly),
                judged(3, SourceState::Unlocked),
                drm,
            ],
        );
        let before = w.sent().len();
        let locked = h.request_tap(id, 1, true, true).unwrap_err();
        assert!(locked.contains("locked"), "{locked}");
        assert!(h
            .request_tap(id, 4, true, true)
            .unwrap_err()
            .contains("DRM"));
        assert_eq!(w.sent().len(), before);
        // Switching off is always possible: the group may have been locked since.
        h.request_tap(id, 1, false, true).unwrap();
        h.request_tap(id, 2, true, true).unwrap();
        h.request_tap(id, 3, true, true).unwrap();
        assert_eq!(w.sent().len(), before + 3);
        let shown = &h.view().connections[0].tabs[0];
        assert_eq!(shown.source.as_ref().unwrap().state, SourceState::Locked);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_tab_that_can_be_only_watched_is_asked_to() {
        let (h, dir) = hub("watch");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        assert!(!w.sent().contains(&HostMsg::watch()), "not paired");
        h.decide(id, true).unwrap();
        assert!(w.sent().contains(&HostMsg::watch()));
        let with = |n, watch| TabInfo { watch, ..tab(n) };
        let mut drm = with(4, Some(WatchState::Ready));
        drm.drm = true;
        let kept = with(2, Some(WatchState::Ready));
        h.tabs(id, vec![tab(1), kept, with(3, Some(WatchState::Only)), drm]);
        let before = w.sent().len();
        assert_eq!(h.request_tap(id, 1, true, false), Err(NO_WATCH.into()));
        assert!(h
            .request_tap(id, 4, true, false)
            .unwrap_err()
            .contains("DRM"));
        assert_eq!(w.sent().len(), before);
        h.request_tap(id, 2, true, false).unwrap();
        h.request_tap(id, 3, true, true).unwrap();
        h.request_tap(id, 3, false, false).unwrap();
        h.request_tap(id, 1, false, false).unwrap();
        assert_eq!(
            w.sent()[before..],
            [
                HostMsg::tap_watched(2),
                HostMsg::tap(3, true),
                HostMsg::tap(3, false),
                HostMsg::tap(1, false)
            ]
        );
        assert_eq!(
            h.view().connections[0].tabs[2].watch,
            Some(WatchState::Only)
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_unknown_browser_gets_no_credentials_until_the_user_approves() {
        let (h, dir) = hello_dir("pending");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        assert_eq!(w.sent(), [HostMsg::state(Pairing::Pending)]);
        assert!(!w.has_credentials());
        // Its tab list is not kept either.
        h.tabs(id, vec![tab(1)]);
        assert!(h.view().connections[0].tabs.is_empty());
        assert!(h.request_tap(id, 1, true, true).is_err());

        h.decide(id, true).unwrap();
        assert!(w.has_credentials());
        assert_eq!(w.sent()[1], HostMsg::state(Pairing::Approved));
        h.tabs(id, vec![tab(1)]);
        assert_eq!(h.view().connections[0].tabs.len(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn hello_dir(name: &str) -> (Hub, PathBuf) {
        hub(name)
    }

    #[test]
    fn a_foreign_origin_is_rejected_and_closed() {
        let (h, dir) = hub("origin");
        let (id, w) = connect(&h);
        h.hello(
            id,
            "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/",
            "profile-aaaa",
            "chrome",
            "1",
        );
        assert_eq!(w.sent(), [HostMsg::error("origin-not-allowed")]);
        assert!(w.closed());
        assert!(!h.is_attached(id));
        assert!(h.decide(id, true).is_err(), "nothing to approve");
        assert!(!w.has_credentials());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_denied_browser_is_closed_and_never_stored() {
        let (h, dir) = hub("deny");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        h.decide(id, false).unwrap();
        assert_eq!(
            w.sent(),
            [
                HostMsg::state(Pairing::Pending),
                HostMsg::state(Pairing::Denied)
            ]
        );
        assert!(w.closed());
        assert!(h.view().approvals.is_empty());
        // Asking again is a new question.
        let (id2, w2) = connect(&h);
        hello(&h, id2, "profile-aaaa");
        assert_eq!(w2.sent(), [HostMsg::state(Pairing::Pending)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_approved_profile_is_known_again_after_a_restart() {
        let (h, dir) = hub("again");
        let (id, _) = connect(&h);
        hello(&h, id, "profile-aaaa");
        h.decide(id, true).unwrap();
        // A new hub over the same file: the app was restarted.
        let h2 = Hub::new(
            Store::load(&dir.join("pairings.json")),
            17651,
            &SECRET.into(),
        );
        let (id, w) = connect(&h2);
        hello(&h2, id, "profile-aaaa");
        assert_eq!(w.sent()[0], HostMsg::state(Pairing::Approved));
        assert!(w.has_credentials());
        // Another profile of the same browser asks again.
        let (id, w) = connect(&h2);
        hello(&h2, id, "profile-bbbb");
        assert_eq!(w.sent(), [HostMsg::state(Pairing::Pending)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn revoking_ends_the_connection_and_the_next_hello_asks_again() {
        let (h, dir) = hub("revoke");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        h.decide(id, true).unwrap();
        h.revoke("profile-aaaa").unwrap();
        assert_eq!(*w.sent().last().unwrap(), HostMsg::state(Pairing::Revoked));
        assert!(w.closed());
        assert!(h.view().approvals.is_empty());
        let (id, w2) = connect(&h);
        hello(&h, id, "profile-aaaa");
        assert_eq!(w2.sent(), [HostMsg::state(Pairing::Pending)]);
        assert!(!w2.has_credentials());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What the app does on a revoke: the approval goes, then the new token
    /// is handed out. The revoked browser never sees it.
    #[test]
    fn a_token_set_after_a_revoke_reaches_the_others_only() {
        let (h, dir) = hub("revoke-rotate");
        let (a, wa) = connect(&h);
        hello(&h, a, "profile-aaaa");
        h.decide(a, true).unwrap();
        let (b, wb) = connect(&h);
        hello(&h, b, "profile-bbbb");
        h.decide(b, true).unwrap();
        h.revoke("profile-aaaa").unwrap();
        let before = wa.sent().len();
        h.set_credentials(17650, &"fedcba9876543210fedcba9876543210".into());
        assert_eq!(wa.sent().len(), before, "the revoked browser gets nothing");
        assert_eq!(*wa.sent().last().unwrap(), HostMsg::state(Pairing::Revoked));
        assert_eq!(
            wb.sent().pop().unwrap(),
            HostMsg::credentials(17650, "fedcba9876543210fedcba9876543210")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_tap_request_needs_an_approved_browser_and_a_reported_tab() {
        let (h, dir) = hub("tap");
        let (id, w) = connect(&h);
        hello(&h, id, "profile-aaaa");
        h.decide(id, true).unwrap();
        h.tabs(id, vec![tab(7)]);
        assert!(
            h.request_tap(id, 8, true, true).is_err(),
            "a tab nobody reported"
        );
        h.request_tap(id, 7, true, true).unwrap();
        assert_eq!(*w.sent().last().unwrap(), HostMsg::tap(7, true));
        assert!(
            h.request_tap(999, 7, true, true).is_err(),
            "unknown connection"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn changed_settings_reach_approved_browsers_only() {
        let (h, dir) = hub("creds");
        let (a, wa) = connect(&h);
        hello(&h, a, "profile-aaaa");
        h.decide(a, true).unwrap();
        let (b, wb) = connect(&h);
        hello(&h, b, "profile-bbbb");
        h.set_credentials(17999, &"fedcba9876543210fedcba9876543210".into());
        let last = wa.sent().pop().unwrap();
        assert!(matches!(last, HostMsg::Credentials { port: 17999, .. }));
        assert!(!wb.has_credentials(), "a pending browser gets nothing");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_connection_of_the_same_profile_replaces_the_old_one() {
        let (h, dir) = hub("replace");
        let (a, wa) = connect(&h);
        hello(&h, a, "profile-aaaa");
        let (b, _) = connect(&h);
        hello(&h, b, "profile-aaaa");
        assert!(wa.closed());
        assert!(!h.is_attached(a) && h.is_attached(b));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn connections_are_bounded() {
        let (h, dir) = hub("bound");
        for _ in 0..MAX_CONNECTIONS {
            connect(&h);
        }
        assert!(h
            .attach(Box::new(Wire::default()), Box::new(|| {}))
            .is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn credentials_do_not_print_their_token() {
        let c = Credentials {
            port: 1,
            token: SECRET.into(),
        };
        assert!(!format!("{c:?}").contains(SECRET));
    }

    fn hello_line(origin: &str) -> Vec<u8> {
        let hello = BridgeMsg::Hello {
            v: 1,
            origin: origin.into(),
            instance: "profile-aaaa".into(),
            browser: "edge".into(),
            version: "0.3.0".into(),
        };
        let mut line = serde_json::to_vec(&hello).unwrap();
        line.push(b'\n');
        line
    }

    /// The first answer to a hello on `s`, or none when the bridge closed without one.
    fn hello_answer(mut s: TcpStream) -> Option<HostMsg> {
        // The bridge may already have closed after a failed handshake.
        let _ = s.write_all(&hello_line(ALLOWED_ORIGIN));
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s);
        read_line(&mut r, 4096)
            .ok()
            .flatten()
            .and_then(|l| HostMsg::parse(&l).ok())
    }

    /// Sends `first` instead of a handshake, then a hello; returns the first
    /// message that comes back, or none when the bridge closed without one.
    fn talk_raw(port: u16, first: &[u8]) -> Option<HostMsg> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _ = s.write_all(first);
        hello_answer(s)
    }

    /// Every byte the bridge sends to a client that opens with `first` and
    /// then only listens, until the bridge closes the connection.
    fn said_to(port: u16, first: &[u8]) -> Vec<u8> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let _ = s.write_all(first);
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut said = Vec::new();
        let _ = std::io::Read::read_to_end(&mut s, &mut said);
        said
    }

    /// A connection that went through the handshake as a host with `key`.
    fn proven(port: u16, key: &str) -> std::io::Result<TcpStream> {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        auth::host_handshake(&mut s, key).map(|()| s)
    }

    /// The handshake by hand up to the app's answer: (stream, host nonce, app nonce, the app's proof).
    fn greeted(port: u16) -> (TcpStream, String, String, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let host_nonce = auth::nonce().unwrap();
        s.write_all(auth::greeting_line(&host_nonce).as_bytes())
            .unwrap();
        let mut answer = Vec::new();
        let mut byte = [0u8; 1];
        while std::io::Read::read(&mut s, &mut byte).unwrap_or(0) == 1 && byte[0] != b'\n' {
            answer.push(byte[0]);
        }
        let answer = String::from_utf8(answer).unwrap();
        let (app_nonce, app_proof) = answer.split_once(' ').expect("nonce and proof");
        (s, host_nonce, app_nonce.to_owned(), app_proof.to_owned())
    }

    /// Without the proof of the key from `bridge.json` a connection gets no
    /// slot and no pairing prompt: silent ones, the key itself as the old
    /// protocol sent it, a hello, a greeting that is not one.
    #[test]
    fn the_bridge_wants_the_handshake_before_anything_else() {
        let (h, dir) = hub("key");
        let hub = Arc::new(h);
        let server = Server::start(&hub, &dir).unwrap();
        let bridge = streamtap_host::relay::read_bridge(&dir).unwrap();
        let key = bridge.key().to_string();
        assert_eq!(key.len(), 64);

        // More silent connections than there are slots: none takes one.
        let silent: Vec<TcpStream> = (0..=MAX_CONNECTIONS)
            .map(|_| TcpStream::connect(("127.0.0.1", bridge.port)).unwrap())
            .collect();
        let nonce = auth::nonce().unwrap();
        for first in [
            // The key itself: what a host of the old protocol sent first. It opens nothing any more.
            format!("{key}\n").into_bytes(),
            hello_line(ALLOWED_ORIGIN),
            b"\n".to_vec(),
            format!("streamtap-bridge/1 {nonce}\n").into_bytes(),
            format!("streamtap-bridge/2 {}\n", &nonce[..63]).into_bytes(),
            format!("streamtap-bridge/2 {key}{key}{key}\n").into_bytes(),
            auth::greeting_line(&nonce).into_bytes()[..40].to_vec(),
        ] {
            assert_eq!(
                talk_raw(bridge.port, &first),
                None,
                "{}",
                String::from_utf8_lossy(&first)
            );
            // Not even the app's own proof goes to a client that did not greet.
            assert_eq!(
                said_to(bridge.port, &first),
                b"",
                "{}",
                String::from_utf8_lossy(&first)
            );
        }
        assert_eq!(hub.slots(), 0, "no slot without the proof");
        assert!(hub.view().connections.is_empty(), "no prompt");

        // The handshake works, although the silent ones are still open.
        let ok = hello_answer(proven(bridge.port, &key).expect("the handshake"));
        assert_eq!(ok, Some(HostMsg::state(Pairing::Pending)));
        drop(silent);
        server.stop();
        hub.close_all();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The app's answer is a proof of its own, for the host's nonce: a client
    /// that does not know the key cannot go on from it. A wrong proof, the
    /// app's own proof sent back, a proof for another connection's nonces and
    /// no proof at all get no slot.
    #[test]
    fn a_client_that_cannot_prove_the_key_gets_no_slot() {
        /// What a client sends as its proof, from (host nonce, app nonce, the app's proof).
        type Forge = Box<dyn Fn(&str, &str, &str) -> String>;
        let (h, dir) = hub("noproof");
        let hub = Arc::new(h);
        let server = Server::start(&hub, &dir).unwrap();
        let bridge = streamtap_host::relay::read_bridge(&dir).unwrap();
        let (port, key) = (bridge.port, bridge.key().to_string());

        // The app proves the key first, over the host's nonce and one of its own.
        let (s, host_nonce, app_nonce, app_proof) = greeted(port);
        assert!(auth::proves(
            &key,
            Role::App,
            &host_nonce,
            &app_nonce,
            &app_proof
        ));
        assert!(!app_proof.contains(&key) && !app_nonce.contains(&key));
        drop(s);
        // Each connection gets a nonce of its own.
        let (other, _, other_nonce, _) = greeted(port);
        assert_ne!(app_nonce, other_nonce);
        drop(other);

        let stale = auth::proof(&key, Role::Host, &host_nonce, &app_nonce);
        let attempts: [(&str, Forge); 5] = [
            (
                "a proof made with another key",
                Box::new(|h, a, _| auth::proof(&"ab".repeat(32), Role::Host, h, a)),
            ),
            (
                "the app's own proof sent back",
                Box::new(|_, _, p| p.to_owned()),
            ),
            (
                "the host proof of another connection",
                Box::new(move |_, _, _| stale.clone()),
            ),
            (
                "the key itself",
                Box::new({
                    let key = key.clone();
                    move |_, _, _| key.clone()
                }),
            ),
            ("an empty line", Box::new(|_, _, _| String::new())),
        ];
        for (what, forge) in &attempts {
            let (mut s, h, a, p) = greeted(port);
            let _ = s.write_all(format!("{}\n", forge(&h, &a, &p)).as_bytes());
            assert_eq!(hello_answer(s), None, "{what}");
            assert_eq!(hub.slots(), 0, "{what}: no slot");
        }
        assert!(hub.view().connections.is_empty(), "no prompt");
        // The right proof for this connection's nonces is what opens it.
        let (mut s, h, a, _) = greeted(port);
        s.write_all(format!("{}\n", auth::proof(&key, Role::Host, &h, &a)).as_bytes())
            .unwrap();
        assert_eq!(hello_answer(s), Some(HostMsg::state(Pairing::Pending)));
        server.stop();
        hub.close_all();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The handshake's time limit counts in total: a client that sends a byte
    /// of a greeting now and then (each read is quick) is cut off all the same.
    #[test]
    fn a_trickled_handshake_is_cut_off_after_the_time_limit() {
        use std::io::Read as _;
        let (h, dir) = hub("trickle");
        let hub = Arc::new(h);
        let server = Server::start(&hub, &dir).unwrap();
        let bridge = streamtap_host::relay::read_bridge(&dir).unwrap();
        let greeting = auth::greeting_line(&auth::nonce().unwrap()).into_bytes();
        let mut s = TcpStream::connect(("127.0.0.1", bridge.port)).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        let start = Instant::now();
        let mut sent = 0;
        let closed = loop {
            if start.elapsed() > KEY_TIMEOUT * 3 {
                break false;
            }
            if s.write_all(&greeting[sent..=sent]).is_err() {
                break true;
            }
            sent += 1;
            let mut b = [0u8; 1];
            match s.read(&mut b) {
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                _ => break true,
            }
            std::thread::sleep(Duration::from_millis(400));
        };
        assert!(closed, "still open after {:?}", start.elapsed());
        assert!(
            start.elapsed() < KEY_TIMEOUT * 2,
            "closed only after {:?}",
            start.elapsed()
        );
        assert!(sent < greeting.len(), "the greeting was never complete");
        assert_eq!(hub.slots(), 0);
        server.stop();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_start_writes_a_new_key() {
        let (h, dir) = hub("newkey");
        let hub = Arc::new(h);
        let first = Server::start(&hub, &dir).unwrap();
        let a = streamtap_host::relay::read_bridge(&dir).unwrap();
        drop(first);
        let second = Server::start(&hub, &dir).unwrap();
        let b = streamtap_host::relay::read_bridge(&dir).unwrap();
        assert_ne!(a.key(), b.key());
        // The old key does not open the new bridge: the app's proof does not hold for it.
        let refused = proven(b.port, a.key()).expect_err("the old key");
        assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied);
        assert_eq!(hub.slots(), 0);
        drop(second);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The real bridge over a socket: a host-like client says hello, is told
    /// it is pending, and its unknown origin is turned away.
    #[test]
    fn the_server_writes_its_port_and_speaks_the_line_protocol() {
        let (h, dir) = hub("server");
        let hub = Arc::new(h);
        let server = Server::start(&hub, &dir).unwrap();
        let bridge = streamtap_host::relay::read_bridge(&dir).unwrap();
        let port = bridge.port;
        let key = bridge.key().to_string();

        let talk = |origin: &str| {
            let mut s = proven(port, &key).expect("the handshake");
            let hello = BridgeMsg::Hello {
                v: 1,
                origin: origin.into(),
                instance: "profile-aaaa".into(),
                browser: "edge".into(),
                version: "0.3.0".into(),
            };
            let mut line = serde_json::to_vec(&hello).unwrap();
            line.push(b'\n');
            s.write_all(&line).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut r = BufReader::new(s);
            let reply = read_line(&mut r, 4096).unwrap().unwrap();
            HostMsg::parse(&reply).unwrap()
        };
        assert_eq!(talk(ALLOWED_ORIGIN), HostMsg::state(Pairing::Pending));
        assert_eq!(
            talk("chrome-extension://cccccccccccccccccccccccccccccccc/"),
            HostMsg::error("origin-not-allowed")
        );
        // A line after the handshake that is not a hello is dropped without an answer.
        let mut s = proven(port, &key).expect("the handshake");
        s.write_all(b"{\"t\":\"ping\",\"v\":1}\n").unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s);
        assert!(read_line(&mut r, 4096).unwrap().is_none());

        server.stop();
        assert!(streamtap_host::relay::read_bridge(&dir).is_err());
        hub.close_all();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
