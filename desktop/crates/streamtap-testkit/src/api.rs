//! An example client of the capture API, and the checks an implementation of it has to pass.
//!
//! Written from `docs/API.md` alone: it uses nothing of the app, the sink or their crates, so it shows that a program
//! that knows only that page can talk to streamtap. Copy it, or read it next to the page. The example
//! `capture_client` is a program around it.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use hmac::{Hmac, KeyInit, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

/// The longest line the app sends: the list of a thousand captures.
const MAX_LINE: u64 = 16 * 1024 * 1024;

/// What `api.json` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub port: u16,
    pub key: String,
}

impl Endpoint {
    /// Reads `api.json` in the app's config directory.
    ///
    /// # Errors
    /// When it is not there (the app does not run) or names no port and key.
    pub fn read(dir: &Path) -> io::Result<Self> {
        let value: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("api.json"))?)?;
        let port = value["port"].as_u64().and_then(|p| u16::try_from(p).ok());
        port.zip(value["key"].as_str())
            .map(|(port, key)| Self {
                port,
                key: key.to_owned(),
            })
            .ok_or_else(|| wrong("api.json names no port and key"))
    }
}

/// What a program keeps once it is paired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pairing {
    pub client: String,
    pub token: String,
}

fn wrong(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

/// The proof of `role` (`app` or `program`) with `secret` over both nonces.
pub fn proof(secret: &str, role: &str, program_nonce: &str, app_nonce: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any length");
    mac.update(format!("streamtap-api/1\n{role}\n{program_nonce}\n{app_nonce}").as_bytes());
    hex(&mac.finalize().into_bytes())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// 32 random bytes as hex.
pub fn nonce() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("randomness");
    hex(&bytes)
}

/// A connection that sends and reads lines of JSON.
pub struct Wire {
    lines: BufReader<TcpStream>,
}

impl Wire {
    /// # Errors
    /// When nobody listens there.
    pub fn connect(port: u16, wait: Duration) -> io::Result<Self> {
        let stream = TcpStream::connect(("127.0.0.1", port))?;
        stream.set_read_timeout(Some(wait))?;
        Ok(Self {
            lines: BufReader::new(stream),
        })
    }

    /// # Errors
    /// When the connection is gone.
    pub fn send(&mut self, msg: &Value) -> io::Result<()> {
        self.send_raw(format!("{msg}\n").as_bytes())
    }

    /// # Errors
    /// When the connection is gone.
    pub fn send_raw(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.lines.get_mut().write_all(bytes)
    }

    /// The next message; None at the end of the connection.
    ///
    /// # Errors
    /// When nothing comes in time, or no JSON.
    pub fn read(&mut self) -> io::Result<Option<Value>> {
        let mut line = Vec::new();
        let read = (&mut self.lines)
            .take(MAX_LINE)
            .read_until(b'\n', &mut line);
        match read {
            // A connection the app ended while something was on its way to it.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted
                ) =>
            {
                Ok(None)
            }
            Err(e) => Err(e),
            Ok(0) => Ok(None),
            Ok(_) => Ok(Some(serde_json::from_slice(&line)?)),
        }
    }

    /// The first half of the handshake: says hello and checks that the app proves `secret`. Returns the app's hello
    /// and the proof the program has to send next.
    ///
    /// # Errors
    /// When the other end does not prove the secret: it is not the app, or the pairing was revoked.
    pub fn hello(&mut self, client: Option<&str>, secret: &str) -> io::Result<(Value, String)> {
        let own = nonce();
        let mut hello = json!({ "t": "hello", "versions": [1], "nonce": own });
        if let Some(client) = client {
            hello["client"] = client.into();
        }
        self.send(&hello)?;
        let answer = self.read()?.ok_or_else(|| wrong("no hello"))?;
        if answer["version"] != 1 {
            return Err(wrong("the app does not speak version 1"));
        }
        let theirs = answer["nonce"].as_str().unwrap_or("").to_owned();
        if answer["proof"] != proof(secret, "app", &own, &theirs) {
            return Err(wrong("not the app, or not paired any more"));
        }
        let mine = proof(secret, "program", &own, &theirs);
        Ok((answer, mine))
    }
}

/// Asks to be paired as `name` and waits for the user, two minutes at most.
///
/// # Errors
/// When the user says no, does not answer, or another program is asking.
pub fn pair(at: &Endpoint, name: &str) -> io::Result<Pairing> {
    let mut wire = Wire::connect(at.port, Duration::from_secs(130))?;
    let (_, proof) = wire.hello(None, &at.key)?;
    wire.send(&json!({ "t": "pair", "name": name, "proof": proof }))?;
    loop {
        let Some(msg) = wire.read()? else {
            return Err(wrong("nobody answered"));
        };
        match msg["t"].as_str() {
            Some("pending") => {}
            Some("paired") => {
                let text = |key: &str| msg[key].as_str().unwrap_or("").to_owned();
                return Ok(Pairing {
                    client: text("client"),
                    token: text("token"),
                });
            }
            _ => return Err(wrong(format!("not paired: {msg}"))),
        }
    }
}

/// A paired program's connection.
pub struct Client {
    wire: Wire,
    next: u64,
    events: VecDeque<Value>,
    /// The app's hello: its version and what it can do.
    pub app: Value,
}

impl Client {
    /// # Errors
    /// When the app does not run or the pairing is not valid (any more).
    pub fn connect(at: &Endpoint, pairing: &Pairing) -> io::Result<Self> {
        let mut wire = Wire::connect(at.port, Duration::from_secs(10))?;
        let (app, proof) = wire.hello(Some(&pairing.client), &pairing.token)?;
        wire.send(&json!({ "t": "auth", "proof": proof }))?;
        match wire.read()? {
            Some(msg) if msg["t"] == "ready" => Ok(Self {
                wire,
                next: 1,
                events: VecDeque::new(),
                app,
            }),
            _ => Err(wrong("the app ended the connection")),
        }
    }

    /// Sends `request` (without its `id`) and returns the whole answer, a `result` or an `error`. Events that come in
    /// between are kept for [`Client::event`].
    ///
    /// # Errors
    /// When the connection ends or nothing comes in time.
    pub fn ask(&mut self, mut request: Value) -> io::Result<Value> {
        let id = self.next;
        self.next += 1;
        request["id"] = id.into();
        self.wire.send(&request)?;
        loop {
            let msg = self
                .wire
                .read()?
                .ok_or_else(|| wrong("the app ended the connection"))?;
            if msg["t"] == "event" {
                self.events.push_back(msg);
            } else if msg["id"] == id {
                return Ok(msg);
            }
        }
    }

    /// The next event, waiting for it up to the time limit of the connection.
    ///
    /// # Errors
    /// When the connection ends or no event comes in time.
    pub fn event(&mut self) -> io::Result<Value> {
        if let Some(event) = self.events.pop_front() {
            return Ok(event);
        }
        loop {
            match self.wire.read()? {
                Some(msg) if msg["t"] == "event" => return Ok(msg),
                Some(_) => {}
                None => return Err(wrong("the app ended the connection")),
            }
        }
    }

    /// How long a read waits from now on.
    ///
    /// # Errors
    /// When the connection is gone.
    pub fn wait(&mut self, wait: Duration) -> io::Result<()> {
        self.wire.lines.get_ref().set_read_timeout(Some(wait))
    }
}

fn expect(holds: bool, what: &str, got: &impl std::fmt::Debug) -> Result<(), String> {
    if holds {
        Ok(())
    } else {
        Err(format!("{what}: {got:?}"))
    }
}

/// Before the proof an implementation says nothing but its half of the handshake. Needs no pairing.
///
/// # Errors
/// The first rule of the page that does not hold.
pub fn check_handshake(at: &Endpoint) -> Result<(), String> {
    let io = |e: io::Error| e.to_string();
    let wire = || Wire::connect(at.port, Duration::from_secs(10)).map_err(io);
    let hello = |nonce: &str| json!({ "t": "hello", "versions": [1], "nonce": nonce }).to_string();

    for first in [
        "\n".to_owned(),
        "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n".to_owned(),
        "{\"t\":\"sessions\",\"id\":1}\n".to_owned(),
        format!("{}\n", hello("short")),
        format!("{}\n", hello(&nonce().to_uppercase())),
        format!("{}\n", "x".repeat(8192)),
    ] {
        let mut w = wire()?;
        // The end may come while the line is still being written.
        let _ = w.send_raw(first.as_bytes());
        let got = w.read().map_err(io)?;
        let start: String = first.chars().take(40).collect();
        expect(
            got.is_none(),
            &format!("an answer to {start:?} as first line"),
            &got,
        )?;
    }

    let mut w = wire()?;
    w.send(&json!({ "t": "hello", "versions": [4_000_000], "nonce": nonce() }))
        .map_err(io)?;
    let got = w.read().map_err(io)?.unwrap_or_default();
    expect(
        got["versions"] == json!([1]) && got["version"].is_null() && got["proof"].is_null(),
        "a version nobody speaks gets the versions and no more",
        &got,
    )?;
    expect(w.read().map_err(io)?.is_none(), "then the end", &())?;

    // The app proves the key first, over the nonce of this connection.
    let mut w = wire()?;
    let (app, _) = w.hello(None, &at.key).map_err(io)?;
    expect(
        app["capabilities"].is_array(),
        "the hello names what the app can do",
        &app,
    )?;
    // Whoever sends something else than the right proof hears nothing more.
    let good = |t: &str, proof: &str| json!({ "t": t, "name": "check", "proof": proof });
    let wrong_proof = proof(&nonce(), "program", &nonce(), &nonce());
    let theirs = app["proof"].as_str().unwrap_or("");
    for (what, msg) in [
        ("a wrong proof", good("pair", &wrong_proof)),
        ("the app's own proof played back", good("pair", theirs)),
        ("a request instead", json!({ "t": "sessions", "id": 1 })),
    ] {
        let mut w = wire()?;
        w.hello(None, &at.key).map_err(io)?;
        w.send(&msg).map_err(io)?;
        let got = w.read().map_err(io)?;
        expect(got.is_none(), &format!("an answer to {what}"), &got)?;
    }
    // The key pairs, it does not open.
    let mut w = wire()?;
    let (_, key_proof) = w.hello(None, &at.key).map_err(io)?;
    w.send(&json!({ "t": "auth", "proof": key_proof }))
        .map_err(io)?;
    let got = w.read().map_err(io)?;
    expect(got.is_none(), "an answer to the key as a token", &got)?;
    // An id nobody has: the app answers with the key's proof, and the key does not help.
    let mut w = wire()?;
    let (_, key_proof) = w.hello(Some(&nonce()[..32]), &at.key).map_err(io)?;
    w.send(&json!({ "t": "auth", "proof": key_proof }))
        .map_err(io)?;
    let got = w.read().map_err(io)?;
    expect(got.is_none(), "an answer to an unknown program", &got)
}

fn is_text(v: &Value) -> bool {
    v.is_string()
}

/// A field and what its value has to be.
type Field<'a> = (&'a str, fn(&Value) -> bool);

fn has(value: &Value, what: &str, fields: &[Field<'_>]) -> Result<(), String> {
    for (field, holds) in fields {
        expect(holds(&value[*field]), &format!("{what}: {field}"), value)?;
    }
    Ok(())
}

/// What a paired program may rely on: the shape of every answer, the errors, and that a protected session never starts.
///
/// # Errors
/// The first rule of the page that does not hold.
pub fn check_paired(at: &Endpoint, pairing: &Pairing) -> Result<(), String> {
    // The id of a paired program is no secret: without the proof of its token it opens nothing.
    for own in [true, false] {
        let mut w = Wire::connect(at.port, Duration::from_secs(10)).map_err(|e| e.to_string())?;
        let (app, _) = w
            .hello(Some(&pairing.client), &pairing.token)
            .map_err(|e| e.to_string())?;
        let forged = if own {
            app["proof"].clone()
        } else {
            nonce().into()
        };
        w.send(&json!({ "t": "auth", "proof": forged }))
            .map_err(|e| e.to_string())?;
        let got = w.read().map_err(|e| e.to_string())?;
        expect(got.is_none(), "an answer to a forged proof", &got)?;
    }

    let mut c = Client::connect(at, pairing).map_err(|e| e.to_string())?;
    let mut ask = |request: Value| c.ask(request).map_err(|e| e.to_string());
    let got = ask(json!({ "t": "ping" }))?;
    expect(got["t"] == "result", "ping", &got)?;
    for (request, code) in [
        (json!({ "t": "no-such-request" }), "bad-request"),
        (json!({ "t": "ping", "surplus": 1 }), "bad-request"),
        (json!({ "t": "start", "session": "none" }), "not-found"),
        (json!({ "t": "stop", "session": "4000000-1" }), "not-found"),
        (json!({ "t": "capture", "capture": "../.." }), "not-found"),
    ] {
        let got = ask(request.clone())?;
        expect(
            got["t"] == "error" && got["code"] == code && got["message"].is_string(),
            &format!("{request} is {code}"),
            &got,
        )?;
    }

    let got = ask(json!({ "t": "sessions" }))?["result"].take();
    has(&got, "sessions", &[("sink_running", Value::is_boolean)])?;
    for s in got["sessions"].as_array().ok_or("sessions is no list")? {
        has(
            s,
            "a session",
            &[
                ("session", is_text),
                ("browser", is_text),
                ("tab", Value::is_u64),
                ("title", is_text),
                ("host", is_text),
                ("active", Value::is_boolean),
                ("drm", Value::is_boolean),
                ("locked", Value::is_boolean),
                ("capturing", Value::is_boolean),
                ("captures", Value::is_array),
                ("codecs", Value::is_array),
            ],
        )?;
        if s["drm"] == true {
            expect(s["locked"] == true, "a DRM session is locked", s)?;
            let got = ask(json!({ "t": "start", "session": s["session"] }))?;
            expect(got["code"] == "drm", "a DRM session does not start", &got)?;
        } else if s["locked"] == true {
            let got = ask(json!({ "t": "start", "session": s["session"] }))?;
            expect(
                got["code"] == "locked",
                "a locked session does not start",
                &got,
            )?;
        }
    }

    let list = ask(json!({ "t": "captures" }))?["result"]["captures"].take();
    check_captures(&mut ask, &list)?;
    let got = ask(json!({ "t": "subscribe" }))?;
    expect(got["t"] == "result", "subscribe", &got)
}

/// The shape of the summaries and of the whole capture behind each.
fn check_captures(
    ask: &mut impl FnMut(Value) -> Result<Value, String>,
    list: &Value,
) -> Result<(), String> {
    for summary in list.as_array().ok_or("captures is no list")? {
        let id = &summary["capture"];
        let whole = ask(json!({ "t": "capture", "capture": id }))?["result"].take();
        for c in [summary, &whole] {
            has(
                c,
                "a capture",
                &[
                    ("capture", is_text),
                    ("title", is_text),
                    ("host", is_text),
                    ("started", Value::is_u64),
                    ("duration_ms", Value::is_u64),
                    ("bytes", Value::is_u64),
                    ("live", Value::is_boolean),
                    ("drm", Value::is_boolean),
                    ("muxed", Value::is_boolean),
                    ("source_buffers", Value::is_array),
                ],
            )?;
        }
        has(
            &whole,
            "a whole capture",
            &[("complete", Value::is_boolean), ("folder", is_text)],
        )?;
        for b in whole["source_buffers"].as_array().into_iter().flatten() {
            has(
                b,
                "a source buffer",
                &[
                    ("source_buffer", Value::is_u64),
                    ("container", is_text),
                    ("parts", Value::is_array),
                    ("quality_changes", Value::is_u64),
                    ("gaps", |v| v.is_array() || v.is_null()),
                ],
            )?;
        }
    }
    Ok(())
}
