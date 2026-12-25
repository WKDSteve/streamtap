//! Security tests of the sink's front door, as raw TCP bytes (TST-01, SRV-23, SRV-07).
//!
//! The real binary is started on port 0 (the port it prints is the start signal, TST-14) with its
//! capture folder under the system temp folder (TST-03), and a hand-made WebSocket client talks to
//! it: no library on this side, so a frame the library would refuse to build can be sent. Nothing
//! here touches the user's ports, `AppData` or `captures/`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use streamtap_testkit::{lavfi, say_skipped};

const TOKEN: &str = "tok-test-123";
const ORIGIN: &str = "http://test.invalid";

/// A running sink and its capture folder; both are removed on drop.
struct Sink {
    child: Child,
    port: u16,
    out: PathBuf,
}

impl Sink {
    fn start(name: &str, extra: &[&str]) -> Self {
        let out =
            std::env::temp_dir().join(format!("streamtap-sink-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let mut child = Command::new(env!("CARGO_BIN_EXE_streamtap-sink"))
            .args([
                "serve",
                "--token",
                TOKEN,
                "--port",
                "0",
                "--allow-origin",
                ORIGIN,
                "--out",
            ])
            .arg(&out)
            .args(extra)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the sink");
        let mut lines = BufReader::new(child.stdout.take().expect("stdout"));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = lines.read_line(&mut line);
            let _ = tx.send(line);
            // Keep reading so the sink never blocks on a full pipe.
            let _ = std::io::copy(&mut lines, &mut std::io::sink());
        });
        let line = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("the sink prints its start line");
        let port = line
            .split("ws://127.0.0.1:")
            .nth(1)
            .and_then(|r| r.split_whitespace().next())
            .and_then(|p| p.parse().ok())
            .unwrap_or_else(|| panic!("no port in the start line {line:?}"));
        Self { child, port, out }
    }

    fn connect(&self) -> Client {
        let s = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        Client {
            s,
            host: format!("127.0.0.1:{}", self.port),
        }
    }

    /// Files and folders the sink wrote into its capture folder.
    fn written(&self) -> Vec<String> {
        std::fs::read_dir(&self.out)
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.out);
    }
}

struct Client {
    s: TcpStream,
    /// What the upgrade names as `Host`: the sink's address with its port, as a browser sends it.
    host: String,
}

impl Client {
    fn handshake_request(&self, origin: &str) -> String {
        let host = &self.host;
        format!(
            "GET / HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\
             Origin: {origin}\r\n\r\n"
        )
    }

    /// The WebSocket upgrade; true on `101 Switching Protocols`.
    fn handshake(&mut self) -> bool {
        let request = self.handshake_request(ORIGIN);
        self.s
            .write_all(request.as_bytes())
            .expect("send the upgrade");
        self.s
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut got = Vec::new();
        let mut b = [0u8; 1];
        while !got.ends_with(b"\r\n\r\n") {
            match self.s.read(&mut b) {
                Ok(1) => got.push(b[0]),
                _ => return false,
            }
        }
        got.starts_with(b"HTTP/1.1 101")
    }

    /// One client frame (masked, as the protocol demands; the mask is all zero, so the payload
    /// stays readable in a dump).
    fn frame(&mut self, opcode: u8, payload: &[u8]) {
        let mut f = vec![0x80 | opcode];
        match payload.len() {
            n if n < 126 => f.push(0x80 | u8::try_from(n).unwrap()),
            n if n <= 0xffff => {
                f.push(0x80 | 0x7e);
                f.extend_from_slice(&u16::try_from(n).unwrap().to_be_bytes());
            }
            n => {
                f.push(0x80 | 0x7f);
                f.extend_from_slice(&u64::try_from(n).unwrap().to_be_bytes());
            }
        }
        f.extend_from_slice(&[0; 4]);
        f.extend_from_slice(payload);
        // A closed peer fails the write; that is a legitimate answer for these tests.
        let _ = self.s.write_all(&f);
    }

    fn binary(&mut self, header_len: u32, header: &[u8], payload: &[u8]) {
        let mut m = header_len.to_le_bytes().to_vec();
        m.extend_from_slice(header);
        m.extend_from_slice(payload);
        self.frame(0x2, &m);
    }

    /// A well-formed message: the true header length.
    fn message(&mut self, header: &str, payload: &[u8]) {
        self.binary(
            u32::try_from(header.len()).unwrap(),
            header.as_bytes(),
            payload,
        );
    }

    fn hello(&mut self, token: &str) {
        self.message(
            &format!(r#"{{"type":"hello","token":"{token}","session":"s1","url":"http://x.invalid/","title":"t"}}"#),
            b"",
        );
    }

    /// True when the sink closed the connection within `within`; false when it is still open.
    fn closed_within(&mut self, within: Duration) -> bool {
        let end = Instant::now() + within;
        let mut buf = [0u8; 4096];
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            self.s.set_read_timeout(Some(left)).unwrap();
            match self.s.read(&mut buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return false
                }
                Err(_) => return true,
            }
        }
    }
}

const SOON: Duration = Duration::from_secs(5);

/// The files of the captures that are only watched.
fn watched_files(out: &Path) -> Vec<String> {
    let Ok(folders) = std::fs::read_dir(out.join("live")) else {
        return Vec::new();
    };
    let files = folders.flatten().map(|f| std::fs::read_dir(f.path()));
    files
        .flat_map(|d| d.expect("a folder").flatten())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect()
}

/// A sink that is killed while something is only watched leaves none of the media, and the next one clears away the
/// title and the address.
#[test]
fn a_killed_sink_leaves_no_media_of_what_was_only_watched() {
    let mut sink = Sink::start("killed", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.message(
        &format!(
            r#"{{"type":"hello","token":"{TOKEN}","session":"s1","url":"http://x.invalid/","title":"t","keep":false}}"#
        ),
        b"",
    );
    // The sink says that it knows what that means, before any media.
    let mut answer = [0u8; 256];
    let n = c.s.read(&mut answer).expect("an answer");
    let answer = String::from_utf8_lossy(&answer[2..n]);
    assert!(
        answer.contains(r#""keep":false"#) && answer.contains(r#""t":"hello""#),
        "{answer}"
    );
    c.message(
        r#"{"type":"segment","sb":1,"seq":1,"mime":"video/mp4","kind":"mp4","isInit":false,"tfdt":0,"timescale":1000,"len":8}"#,
        &streamtap_testkit::moof(0),
    );
    let index = || {
        let live = std::fs::read_dir(sink.out.join("live")).expect("live");
        let folder = live.flatten().next().expect("a capture").path();
        std::fs::read_to_string(folder.join("index.jsonl")).unwrap_or_default()
    };
    let end = Instant::now() + SOON;
    while index().is_empty() {
        assert!(Instant::now() < end, "the media was not written");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(sink.written(), ["live"], "nothing among the captures");
    sink.child.kill().expect("kill");
    sink.child.wait().expect("over");
    let end = Instant::now() + SOON;
    let left = loop {
        let mut left = watched_files(&sink.out);
        left.sort();
        if !left.iter().any(|f| f.starts_with('m')) || Instant::now() > end {
            break left;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(left, ["index.jsonl", "lock", "session.json"]);
    let sweep = || {
        let done = Command::new(env!("CARGO_BIN_EXE_streamtap-sink"))
            .args(["sweep", "--out"])
            .arg(&sink.out)
            .output()
            .expect("the sink runs");
        assert!(done.status.success());
        String::from_utf8_lossy(&done.stderr).into_owned()
    };
    // The next one, on the same folder.
    let mut next = Command::new(env!("CARGO_BIN_EXE_streamtap-sink"))
        .args(["serve", "--token", TOKEN, "--port", "0", "--out"])
        .arg(&sink.out)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start the sink");
    let mut said = String::new();
    BufReader::new(next.stdout.take().expect("stdout"))
        .read_line(&mut said)
        .expect("a line");
    assert!(said.contains("ws://127.0.0.1:"), "{said}");
    let end = Instant::now() + SOON;
    while !sink.written().is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(sink.written(), [""; 0]);
    let _ = next.kill();
    let _ = next.wait();
    // Without a next one it is a command.
    let folder = sink.out.join("live/1_a-watch");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("session.json"), r#"{"keep":false}"#).expect("file");
    std::fs::write(folder.join("lock"), "").expect("file");
    assert!(sweep().contains("1_a-watch: cleared away"));
    assert_eq!(sink.written(), [""; 0]);
    assert_eq!(sweep(), "", "nothing there is no error");
}

fn no_session(sink: &Sink) {
    assert_eq!(
        sink.written(),
        Vec::<String>::new(),
        "nothing may be written"
    );
}

#[test]
fn binds_loopback_only() {
    let mut sink = Sink::start("loopback", &[]);
    // The start line names 127.0.0.1 (the parse in `start` needs it) and a connect on it works.
    assert!(sink.connect().handshake());
    assert!(sink.alive());
}

/// SRV-03: a local request must name this sink, a loopback name with the port it is bound to. A page whose own
/// host name was pointed at 127.0.0.1 (DNS rebinding) names that host; it stops at the handshake although the
/// origin is the allowed one, and with the token in hand it still writes nothing.
#[test]
fn a_handshake_for_another_host_is_refused() {
    let sink = Sink::start("host", &[]);
    let port = sink.port;
    for host in [
        format!("rebound.example:{port}"),
        "rebound.example".to_owned(),
        // The right name, but not this sink's port (another service of the machine), or none at all.
        format!("127.0.0.1:{}", if port == 1 { 2 } else { 1 }),
        "127.0.0.1".to_owned(),
        format!("127.0.0.1:{port}.rebound.example"),
        format!("127.0.0.1.rebound.example:{port}"),
        format!("user@127.0.0.1:{port}"),
        format!("127.0.0.2:{port}"),
        String::new(),
    ] {
        let mut c = sink.connect();
        c.host.clone_from(&host);
        assert!(!c.handshake(), "Host {host:?} must be refused");
        c.hello(TOKEN);
        assert!(
            c.closed_within(SOON),
            "Host {host:?}: the connection stays open"
        );
    }
    no_session(&sink);
    // The names a client of this machine uses, in any case.
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("LocalHost:{port}"),
        format!("[::1]:{port}"),
    ] {
        let mut c = sink.connect();
        c.host.clone_from(&host);
        assert!(c.handshake(), "Host {host:?} is this sink");
    }
}

/// A request without any `Host` line is not a local client's either.
#[test]
fn a_handshake_without_a_host_is_refused() {
    let sink = Sink::start("nohost", &[]);
    let mut c = sink.connect();
    let request = c
        .handshake_request(ORIGIN)
        .replace(&format!("Host: {}\r\n", c.host), "");
    assert!(!request.contains("Host"));
    c.s.write_all(request.as_bytes()).expect("send the upgrade");
    let mut answer = [0u8; 12];
    c.s.set_read_timeout(Some(SOON)).unwrap();
    let _ = c.s.read_exact(&mut answer);
    assert_ne!(&answer, b"HTTP/1.1 101", "no upgrade without a Host");
    c.hello(TOKEN);
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn silent_connection_is_closed_after_the_hello_timeout() {
    let sink = Sink::start("silent", &["--hello-timeout-secs", "1"]);
    let mut c = sink.connect();
    assert!(
        c.closed_within(SOON),
        "a connection that never speaks must be closed"
    );
    no_session(&sink);
}

#[test]
fn a_trickling_handshake_does_not_restart_the_deadline() {
    let sink = Sink::start("trickle", &["--hello-timeout-secs", "1"]);
    let mut c = sink.connect();
    let start = Instant::now();
    let request = c.handshake_request(ORIGIN);
    let mut bytes = request.bytes();
    // One byte every 300 ms would keep a per-read timeout of 1 s alive for ever.
    let closed = loop {
        match bytes.next() {
            Some(b) => {
                if c.s.write_all(&[b]).is_err() {
                    break true;
                }
            }
            None => break false,
        }
        if c.closed_within(Duration::from_millis(300)) {
            break true;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "still open after 8 s"
        );
    };
    assert!(closed);
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[test]
fn handshake_without_hello_is_closed() {
    let sink = Sink::start("nohello", &["--hello-timeout-secs", "1"]);
    let mut c = sink.connect();
    assert!(c.handshake());
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn wrong_token_closes_and_writes_nothing() {
    let sink = Sink::start("wrongtoken", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.hello("not-the-token");
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn a_hello_after_the_deadline_is_not_taken() {
    let sink = Sink::start("late", &["--hello-timeout-secs", "1"]);
    let mut c = sink.connect();
    assert!(c.handshake());
    std::thread::sleep(Duration::from_millis(1600));
    c.hello(TOKEN);
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn a_header_over_64_kib_closes() {
    let sink = Sink::start("bighdr", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.binary(64 * 1024 + 1, &vec![b' '; 64 * 1024 + 1], b"");
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn a_message_over_64_mib_closes() {
    let sink = Sink::start("bigmsg", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    // Only the frame header claims 65 MiB; the sink must refuse on the header, not wait for the bytes.
    let mut f = vec![0x82, 0x80 | 0x7f];
    f.extend_from_slice(&(65u64 * 1024 * 1024).to_be_bytes());
    f.extend_from_slice(&[0; 4]);
    c.s.write_all(&f).unwrap();
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn a_header_length_beyond_the_message_closes() {
    let sink = Sink::start("hlenbeyond", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.binary(100, b"{}", b"");
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn a_broken_json_header_closes() {
    let sink = Sink::start("badjson", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.message(r#"{"type":"hello","token":"#, b"");
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn a_text_frame_is_no_hello() {
    let sink = Sink::start("textframe", &["--hello-timeout-secs", "1"]);
    let mut c = sink.connect();
    assert!(c.handshake());
    let hello = format!(r#"{{"type":"hello","token":"{TOKEN}","session":"s1"}}"#);
    c.frame(0x1, hello.as_bytes());
    // Ignored, not taken for a hello: the deadline ends it and nothing is written.
    assert!(c.closed_within(SOON));
    no_session(&sink);
}

#[test]
fn the_connection_after_the_limit_is_refused() {
    let sink = Sink::start("limit", &["--max-connections", "2"]);
    let mut a = sink.connect();
    let mut b = sink.connect();
    assert!(a.handshake() && b.handshake());
    let mut third = sink.connect();
    assert!(
        third.closed_within(Duration::from_secs(3)),
        "the 3rd connection must be refused"
    );
    // The two in place are unharmed, and a place frees when one goes.
    assert!(!a.closed_within(Duration::from_millis(300)));
    drop(b);
    std::thread::sleep(Duration::from_millis(500));
    let mut again = sink.connect();
    assert!(again.handshake(), "a freed place can be taken");
}

/// How the limits count is tested without waiting in `src/serve.rs`; here, that a hello ends its own.
#[test]
fn a_quiet_session_after_hello_outlives_the_hello_timeout() {
    let sink = Sink::start("idle", &["--hello-timeout-secs", "1"]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.hello(TOKEN);
    assert!(
        !c.closed_within(Duration::from_millis(1500)),
        "closed by the hello deadline"
    );
}

#[test]
fn a_stream_of_pings_does_not_keep_an_idle_session_open() {
    let sink = Sink::start(
        "pings",
        &["--hello-timeout-secs", "60", "--idle-timeout-secs", "2"],
    );
    let mut c = sink.connect();
    assert!(c.handshake());
    c.hello(TOKEN);
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(6) {
        if c.closed_within(Duration::from_millis(200)) {
            let took = start.elapsed();
            assert!(took >= Duration::from_secs(1), "closed too early: {took:?}");
            return;
        }
        c.frame(0x9, b"still here");
    }
    panic!("the pings kept the session open past the idle timeout");
}

#[test]
fn silent_connections_do_not_lock_out_a_client() {
    // Well above --max-connections: a local process that keeps connecting and says nothing.
    let sink = Sink::start("lockout", &["--max-connections", "8"]);
    let mut settled = sink.connect();
    assert!(settled.handshake());
    settled.hello(TOKEN);
    std::thread::sleep(Duration::from_millis(300));
    let silent: Vec<Client> = (0..20).map(|_| sink.connect()).collect();
    std::thread::sleep(Duration::from_millis(300));

    let mut late = sink.connect();
    assert!(late.handshake(), "a new client gets past the silent ones");
    late.hello(TOKEN);
    assert!(
        !late.closed_within(Duration::from_millis(300)),
        "and stays connected"
    );
    assert!(
        !settled.closed_within(Duration::from_millis(100)),
        "a session after hello is never pushed out"
    );
    drop(silent);
}

#[test]
fn hostile_boxes_do_not_stop_the_sink() {
    let mut sink = Sink::start("hostile", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.hello(TOKEN);
    let init = r#"{"type":"segment","sb":0,"seq":0,"isInit":true,"kind":"mp4"}"#;
    let media = |seq: u32| {
        format!(r#"{{"type":"segment","sb":0,"seq":{seq},"kind":"mp4","tfdt":0,"timescale":1000}}"#)
    };
    let be = |n: u32| n.to_be_bytes().to_vec();
    let boxed = |size: u32, kind: &[u8; 4], rest: &[u8]| {
        let mut v = be(size);
        v.extend_from_slice(kind);
        v.extend_from_slice(rest);
        v
    };
    // A truncated ftyp, a box of size 0, a box that claims 4 GiB, a moof without tfdt, a moof that
    // ends inside its own header, an empty payload.
    c.message(init, &boxed(100, b"ftyp", b"isom"));
    c.message(&media(1), &boxed(0, b"moof", b""));
    c.message(&media(2), &boxed(u32::MAX, b"mdat", b"x"));
    c.message(&media(3), &boxed(24, b"moof", &boxed(16, b"mfhd", &[0; 8])));
    c.message(&media(4), &boxed(12, b"moof", &[0xff; 4]));
    c.message(&media(5), b"");
    std::thread::sleep(Duration::from_millis(500));
    assert!(sink.alive(), "the sink must outlive hostile input");
    let mut next = sink.connect();
    assert!(next.handshake(), "and take the next client");
}

#[test]
fn files_stay_inside_the_capture_folder() {
    // The session id is the page's: a path in it must not leave the folder.
    let sink = Sink::start("traversal", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.message(
        &format!(
            r#"{{"type":"hello","token":"{TOKEN}","session":"../../escape","url":"u","title":"t"}}"#
        ),
        b"",
    );
    std::thread::sleep(Duration::from_millis(500));
    let outside: &Path = sink.out.parent().unwrap();
    assert!(!outside.join("escape").exists());
    assert!(!outside.parent().unwrap().join("escape").exists());
}

fn ffmpeg(args: &[impl AsRef<std::ffi::OsStr>]) -> Vec<u8> {
    let out = Command::new("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("run ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// One hash over every picture of `file` as it is decoded.
fn pictures(file: &Path) -> String {
    let file = file.to_str().expect("a path of a test");
    let args = ["-v", "error", "-i", file, "-map", "0:v"];
    let out = ffmpeg(&[&args[..], &["-fps_mode", "passthrough", "-f", "md5", "-"]].concat());
    String::from_utf8(out).expect("text")
}

/// A real recording through the real sink: ffmpeg makes it, a client appends it fragment by fragment, with the init and
/// a fragment sent twice as after a seek, and `mux` makes a file of it with every picture. CI sets
/// `STREAMTAP_FFMPEG_TESTS=1`: there ffmpeg must be found.
#[test]
fn a_lavfi_recording_is_captured_byte_for_byte_and_muxed() {
    let found = Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !found {
        assert!(
            std::env::var_os("STREAMTAP_FFMPEG_TESTS").is_none(),
            "ffmpeg is not in PATH"
        );
        say_skipped(
            "a_lavfi_recording_is_captured_byte_for_byte_and_muxed",
            "ffmpeg is not in PATH",
        );
        return;
    }
    let file = ffmpeg(&lavfi::args(3));
    let recording = lavfi::Fragmented::new(&file);
    assert_eq!(recording.media.len(), 3, "a fragment a second");

    let sink = Sink::start("lavfi", &[]);
    let mut c = sink.connect();
    assert!(c.handshake());
    c.hello(TOKEN);
    let mut seq = 0;
    let mut append = |tfdt: Option<u64>, bytes: &[u8]| {
        seq += 1;
        let header = serde_json::json!({
            "type": "segment", "sb": 1, "seq": seq, "mime": "video/mp4", "kind": "mp4",
            "isInit": tfdt.is_none(), "tfdt": tfdt,
        });
        c.message(&header.to_string(), bytes);
    };
    append(None, &recording.init);
    for f in &recording.media {
        append(Some(f.tfdt), &f.bytes);
    }
    append(None, &recording.init);
    append(Some(recording.media[1].tfdt), &recording.media[1].bytes);
    drop(c);

    let until = Instant::now() + Duration::from_secs(20);
    let capture = loop {
        let ended = sink.written().into_iter().find(|name| {
            std::fs::read_to_string(sink.out.join(name).join("session.json"))
                .is_ok_and(|text| text.contains("\"ended\""))
        });
        if let Some(name) = ended {
            break sink.out.join(name);
        }
        assert!(Instant::now() < until, "the capture did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut want = recording.init.clone();
    for f in &recording.media {
        want.extend_from_slice(&f.bytes);
    }
    let got = std::fs::read(capture.join("sb1.p0.bin")).expect("the part");
    assert!(
        got == want,
        "{} bytes captured, {} appended without the repeated ones",
        got.len(),
        want.len()
    );

    let muxed = Command::new(env!("CARGO_BIN_EXE_streamtap-sink"))
        .arg("mux")
        .arg(&capture)
        .stdin(Stdio::null())
        .output()
        .expect("run mux");
    assert!(
        muxed.status.success(),
        "mux: {}",
        String::from_utf8_lossy(&muxed.stderr)
    );
    let original = sink.out.join("original.mp4");
    std::fs::write(&original, &file).expect("the original");
    assert_eq!(pictures(&capture.join("out.mp4")), pictures(&original));
}
