//! The messages of the browser link, with a strict schema.
//!
//! Three hops carry them:
//!
//! - extension -> host (`ExtMsg`) and host -> extension (`HostMsg`) over the
//!   browser's native messaging pipe (4 byte length + JSON, see `framing`);
//! - host <-> app (`BridgeMsg` towards the app, `HostMsg` back) as one JSON
//!   object per line over a loopback socket.
//!
//! Every message is an object with a `"t"` type and `"v": 1`; unknown fields
//! and unknown types are refused (`deny_unknown_fields`), every string is
//! bounded and checked. Strings that a web page controls (a tab's title, its
//! host) are untrusted: titles are cleaned and cut here, hosts must look like
//! a host name, a favicon must be a small `data:` URL of an image type.
//! Nothing here logs: the credentials message never prints its token (`Debug`
//! is written by hand).

use std::fmt;

use serde::{Deserialize, Serialize};

/// Name of the native messaging host (the key under `NativeMessagingHosts`).
pub const HOST_NAME: &str = "io.github.wkdsteve.streamtap";
/// The one origin that may talk to the host: the streamtap extension, whose id
/// the manifest `key` pins. Native messaging origins end in a slash.
pub const ALLOWED_ORIGIN: &str = "chrome-extension://oggpddakdbffbjhkjmcakidgmhpgakia/";
/// The app's identifier (Tauri names the config directory after it).
pub const APP_IDENTIFIER: &str = "io.github.wkdsteve.streamtap";
/// File in the app's config directory that names the bridge port and key.
pub const BRIDGE_FILE: &str = "bridge.json";
/// Shortest bridge key accepted (hex digits).
pub const MIN_BRIDGE_KEY: usize = 32;
/// Longest bridge key accepted (hex digits). The key is proved to the app,
/// never sent (`auth`).
pub const MAX_BRIDGE_KEY: usize = 128;
/// The protocol version in every message.
pub const PROTOCOL_VERSION: u8 = 1;

/// Largest message the host takes from the extension (a tab list with icons).
pub const MAX_FROM_EXTENSION: usize = 512 * 1024;
/// Largest message the host sends to the extension (the browser's own limit is 1 MiB).
pub const MAX_TO_EXTENSION: usize = 16 * 1024;
/// Largest line on the bridge in either direction.
pub const MAX_BRIDGE_LINE: usize = MAX_FROM_EXTENSION + 4096;

/// Tabs in one list.
pub const MAX_TABS: usize = 32;
/// Characters of a tab title kept.
pub const MAX_TITLE_CHARS: usize = 200;
/// Longest host name (DNS limit).
pub const MAX_HOST_LEN: usize = 253;
/// Longest favicon `data:` URL.
pub const MAX_FAVICON_LEN: usize = 8 * 1024;

/// Hosts in one list of the source policy (the extension keeps as many).
pub const MAX_SOURCE_HOSTS: usize = 200;
/// Groups of the source policy in one list.
const MAX_SOURCE_GROUPS: usize = 16;

const MIN_PORT: u16 = 1024;
const MIN_TOKEN_LEN: usize = 16;
const MAX_TOKEN_LEN: usize = 256;

/// Why a message was refused. The text never contains message content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtoError(pub &'static str);

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for ProtoError {}

/// How the extension's source policy judges a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceState {
    /// The policy is off: every site without DRM is captured.
    Off,
    Released,
    /// In a locked group the user unlocked.
    Unlocked,
    /// In no list: captured, with a hint.
    Unknown,
    /// Nothing of the tab is copied.
    Locked,
    /// One of the players on the page is locked, another is not.
    Partly,
}

/// The group a tab belongs to and what that means for a capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabSource {
    #[serde(default)]
    pub group: Option<String>,
    pub state: SourceState,
}

/// How a tab stands for being only watched: the sink then keeps nothing of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WatchState {
    /// It can be only watched. When it is tapped now, it is kept.
    Ready,
    /// It is only watched.
    Only,
    /// It was to be, but no sink confirmed that it keeps nothing, so nothing is sent.
    Refused,
}

/// The settings of the source policy. They live in the extension, one set per
/// browser profile; the app shows and changes them. There is no field for DRM.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    pub on: bool,
    /// The locked groups that are unlocked.
    pub unlocked: Vec<String>,
    /// Hosts of the user's own servers.
    pub own: Vec<String>,
    /// Hosts of learning platforms that allow downloads.
    pub learning: Vec<String>,
}

/// A host as the user typed it: lower case, without scheme, path, port and
/// outer dots. `None` when that leaves no plain DNS name or IPv4 address. The
/// same rule as `spCleanHost` in extension/src/source-policy.js.
#[must_use]
pub fn clean_host(typed: &str) -> Option<String> {
    let lower = typed.trim().to_lowercase();
    let mut host = lower.as_str();
    if let Some((scheme, rest)) = host.split_once("://") {
        let mut letters = scheme.bytes();
        if letters.next().is_some_and(|b| b.is_ascii_lowercase())
            && letters.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-'))
        {
            host = rest;
        }
    }
    host = host.split(['/', '?', '#']).next().unwrap_or_default();
    if let Some((name, port)) = host.rsplit_once(':') {
        if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) {
            host = name;
        }
    }
    let host = host.trim_matches('.');
    is_source_host(host).then(|| host.to_string())
}

fn is_source_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_HOST_LEN
        && !host.contains("..")
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
}

fn check_group(group: &str) -> Result<(), ProtoError> {
    let ok = (1..=32).contains(&group.len()) && group.bytes().all(|b| b.is_ascii_lowercase());
    ok.then_some(()).ok_or(ProtoError("sources: bad group"))
}

fn check_groups(groups: &[String]) -> Result<(), ProtoError> {
    if groups.len() > MAX_SOURCE_GROUPS {
        return Err(ProtoError("sources: too many groups"));
    }
    groups.iter().try_for_each(|g| check_group(g))
}

fn check_sources(s: &Sources) -> Result<(), ProtoError> {
    check_groups(&s.unlocked)?;
    for hosts in [&s.own, &s.learning] {
        if hosts.len() > MAX_SOURCE_HOSTS {
            return Err(ProtoError("sources: too many hosts"));
        }
        if !hosts.iter().all(|h| is_source_host(h)) {
            return Err(ProtoError("sources: bad host"));
        }
    }
    Ok(())
}

/// One tab that holds a `MediaSource`, as the extension reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TabInfo {
    pub id: u32,
    pub title: String,
    pub host: String,
    /// A small `data:image/...;base64,` URL, or none.
    #[serde(default)]
    pub favicon: Option<String>,
    pub drm: bool,
    pub tapping: bool,
    pub active: bool,
    /// Absent from an extension that does not know the message `sources`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<TabSource>,
    /// Absent from an extension that does not know the message `watch`: it would keep what is only to be watched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<WatchState>,
}

/// Extension -> host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum ExtMsg {
    /// First message: who is asking. `instance` is a random id the extension
    /// keeps per browser profile.
    Hello {
        v: u8,
        instance: String,
        browser: String,
        version: String,
    },
    Tabs {
        v: u8,
        tabs: Vec<TabInfo>,
    },
    /// The settings of the source policy and the groups that are locked by
    /// default; sent once the app asked, and after every change.
    Sources {
        v: u8,
        sources: Sources,
        lockable: Vec<String>,
    },
    Ping {
        v: u8,
    },
}

/// Host -> app: the extension's messages, with the origin the browser named
/// added by the host to the hello.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum BridgeMsg {
    Hello {
        v: u8,
        origin: String,
        instance: String,
        browser: String,
        version: String,
    },
    Tabs {
        v: u8,
        tabs: Vec<TabInfo>,
    },
    /// The settings of the source policy and the groups that are locked by
    /// default; sent once the app asked, and after every change.
    Sources {
        v: u8,
        sources: Sources,
        lockable: Vec<String>,
    },
    Ping {
        v: u8,
    },
}

/// Where a pairing stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pairing {
    Pending,
    Approved,
    Denied,
    Revoked,
}

/// App -> host -> extension.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum HostMsg {
    State {
        v: u8,
        pairing: Pairing,
    },
    /// Port and token of the sink; only ever sent after the user approved.
    Credentials {
        v: u8,
        port: u16,
        token: String,
    },
    /// Switch capture of one tab on or off. `keep` false: it is only watched. Absent it is kept, so that nothing
    /// changes for an extension that does not know the field.
    Tap {
        v: u8,
        tab: u32,
        on: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep: Option<bool>,
    },
    /// The app knows tabs that are only watched, and asks how each stands (`TabInfo::watch`). An extension that does
    /// not know it ignores it.
    Watch {
        v: u8,
    },
    /// Asks for the settings of the source policy; with `set` the extension
    /// takes these first. An extension that does not know it ignores it.
    Sources {
        v: u8,
        set: Option<Sources>,
    },
    Error {
        v: u8,
        code: String,
    },
}

// By hand: the token must not end up in a log or a panic message.
impl fmt::Debug for HostMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::State { pairing, .. } => write!(f, "State({pairing:?})"),
            Self::Credentials { port, .. } => write!(f, "Credentials(port {port}, token hidden)"),
            Self::Tap { tab, on, keep, .. } => match keep {
                Some(false) => write!(f, "Tap(tab {tab}, {on}, only watched)"),
                _ => write!(f, "Tap(tab {tab}, {on})"),
            },
            Self::Watch { .. } => write!(f, "Watch"),
            Self::Sources { set, .. } => write!(f, "Sources(set: {})", set.is_some()),
            Self::Error { code, .. } => write!(f, "Error({code})"),
        }
    }
}

impl HostMsg {
    #[must_use]
    pub fn state(pairing: Pairing) -> Self {
        Self::State {
            v: PROTOCOL_VERSION,
            pairing,
        }
    }

    #[must_use]
    pub fn credentials(port: u16, token: &str) -> Self {
        Self::Credentials {
            v: PROTOCOL_VERSION,
            port,
            token: token.to_string(),
        }
    }

    #[must_use]
    pub fn tap(tab: u32, on: bool) -> Self {
        Self::Tap {
            v: PROTOCOL_VERSION,
            tab,
            on,
            keep: None,
        }
    }

    /// Switches a tab on that is only watched.
    #[must_use]
    pub fn tap_watched(tab: u32) -> Self {
        Self::Tap {
            v: PROTOCOL_VERSION,
            tab,
            on: true,
            keep: Some(false),
        }
    }

    #[must_use]
    pub fn watch() -> Self {
        Self::Watch {
            v: PROTOCOL_VERSION,
        }
    }

    #[must_use]
    pub fn sources(set: Option<Sources>) -> Self {
        Self::Sources {
            v: PROTOCOL_VERSION,
            set,
        }
    }

    #[must_use]
    pub fn error(code: &str) -> Self {
        Self::Error {
            v: PROTOCOL_VERSION,
            code: code.chars().take(32).collect(),
        }
    }

    /// Parses and checks one message from the app.
    ///
    /// # Errors
    /// When the bytes are no valid message of the schema.
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtoError> {
        let msg: Self =
            serde_json::from_slice(bytes).map_err(|_| ProtoError("not a valid host message"))?;
        match &msg {
            Self::State { v, .. } | Self::Tap { v, .. } | Self::Watch { v } => version(*v)?,
            Self::Credentials { v, port, token } => {
                version(*v)?;
                if *port < MIN_PORT {
                    return Err(ProtoError("credentials: port out of range"));
                }
                if token.len() < MIN_TOKEN_LEN
                    || token.len() > MAX_TOKEN_LEN
                    || !token.chars().all(|c| c.is_ascii_graphic())
                    || token.starts_with('-')
                {
                    return Err(ProtoError("credentials: token has a bad shape"));
                }
            }
            Self::Sources { v, set } => {
                version(*v)?;
                set.as_ref().map_or(Ok(()), check_sources)?;
            }
            Self::Error { v, code } => {
                version(*v)?;
                if code.is_empty()
                    || code.len() > 32
                    || !code.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                {
                    return Err(ProtoError("error: bad code"));
                }
            }
        }
        Ok(msg)
    }

    /// The JSON bytes, within the browser-facing limit.
    ///
    /// # Errors
    /// When the message is larger than `MAX_TO_EXTENSION`.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ProtoError> {
        let bytes =
            serde_json::to_vec(self).map_err(|_| ProtoError("cannot serialise the message"))?;
        if bytes.len() > MAX_TO_EXTENSION {
            return Err(ProtoError("message to the extension is too large"));
        }
        Ok(bytes)
    }
}

fn version(v: u8) -> Result<(), ProtoError> {
    if v == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(ProtoError("unsupported protocol version"))
    }
}

fn check_hello(instance: &str, browser: &str, version_text: &str) -> Result<(), ProtoError> {
    let plain = |s: &str, min: usize, max: usize, extra: &[u8]| {
        s.len() >= min
            && s.len() <= max
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
    };
    if !plain(instance, 8, 64, b"-_") {
        return Err(ProtoError("hello: bad instance id"));
    }
    if !matches!(browser, "chrome" | "edge" | "brave" | "other") {
        return Err(ProtoError("hello: unknown browser"));
    }
    if !plain(version_text, 1, 32, b"._-") {
        return Err(ProtoError("hello: bad version"));
    }
    Ok(())
}

/// A title cleaned for display: control, line-break and direction-override
/// characters are dropped, runs of blanks collapse, the length is cut.
#[must_use]
pub fn clean_title(raw: &str) -> String {
    let mut out = String::new();
    let mut blank = true;
    for c in raw.chars() {
        let hidden = matches!(c,
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}' | '\u{feff}');
        if hidden {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            if !blank {
                out.push(' ');
                blank = true;
            }
        } else {
            out.push(c);
            blank = false;
        }
        if out.chars().count() >= MAX_TITLE_CHARS {
            break;
        }
    }
    out.trim_end().to_string()
}

fn check_host(host: &str) -> Result<(), ProtoError> {
    let ok = host.len() <= MAX_HOST_LEN
        && host.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b':' | b'[' | b']')
        });
    if ok {
        Ok(())
    } else {
        Err(ProtoError("tab: bad host"))
    }
}

/// Base64 starts of the image types a favicon may have; the claimed type in
/// the URL must match what the bytes begin with.
const FAVICON_KINDS: [(&str, &str); 5] = [
    ("data:image/png;base64,", "iVBORw0KGgo"),
    ("data:image/jpeg;base64,", "/9j/"),
    ("data:image/gif;base64,", "R0lGOD"),
    ("data:image/webp;base64,", "UklG"),
    ("data:image/x-icon;base64,", "AAABAA"),
];

fn check_favicon(url: &str) -> Result<(), ProtoError> {
    if url.len() > MAX_FAVICON_LEN {
        return Err(ProtoError("tab: favicon too large"));
    }
    let Some((_, magic)) = FAVICON_KINDS.iter().find(|(p, _)| url.starts_with(p)) else {
        return Err(ProtoError("tab: favicon is no data URL of an image type"));
    };
    let body = &url[url.find(',').map_or(0, |i| i + 1)..];
    let b64 = body
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='));
    if !b64 || !body.starts_with(magic) {
        return Err(ProtoError("tab: favicon does not match its image type"));
    }
    Ok(())
}

fn check_tabs(tabs: &mut [TabInfo]) -> Result<(), ProtoError> {
    if tabs.len() > MAX_TABS {
        return Err(ProtoError("tabs: too many tabs"));
    }
    for t in tabs.iter_mut() {
        t.title = clean_title(&t.title);
        check_host(&t.host)?;
        if let Some(f) = &t.favicon {
            check_favicon(f)?;
        }
        if let Some(g) = t.source.as_ref().and_then(|s| s.group.as_deref()) {
            check_group(g)?;
        }
    }
    Ok(())
}

impl ExtMsg {
    /// Parses and checks one message from the extension; titles come back cleaned.
    ///
    /// # Errors
    /// When the bytes are no valid message of the schema.
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut msg: Self = serde_json::from_slice(bytes)
            .map_err(|_| ProtoError("not a valid extension message"))?;
        match &mut msg {
            Self::Hello {
                v,
                instance,
                browser,
                version: ver,
            } => {
                version(*v)?;
                check_hello(instance, browser, ver)?;
            }
            Self::Tabs { v, tabs } => {
                version(*v)?;
                check_tabs(tabs)?;
            }
            Self::Sources {
                v,
                sources,
                lockable,
            } => {
                version(*v)?;
                check_sources(sources)?;
                check_groups(lockable)?;
            }
            Self::Ping { v } => version(*v)?,
        }
        Ok(msg)
    }

    /// The same message for the bridge; a hello gets the browser's origin.
    #[must_use]
    pub fn into_bridge(self, origin: &str) -> BridgeMsg {
        match self {
            Self::Hello {
                v,
                instance,
                browser,
                version,
            } => BridgeMsg::Hello {
                v,
                origin: origin.to_string(),
                instance,
                browser,
                version,
            },
            Self::Tabs { v, tabs } => BridgeMsg::Tabs { v, tabs },
            Self::Sources {
                v,
                sources,
                lockable,
            } => BridgeMsg::Sources {
                v,
                sources,
                lockable,
            },
            Self::Ping { v } => BridgeMsg::Ping { v },
        }
    }
}

impl BridgeMsg {
    /// Parses and checks one line from the host. The origin is *not* judged
    /// here: the app decides on it (`ALLOWED_ORIGIN`).
    ///
    /// # Errors
    /// When the bytes are no valid message of the schema.
    pub fn parse(bytes: &[u8]) -> Result<Self, ProtoError> {
        let mut msg: Self =
            serde_json::from_slice(bytes).map_err(|_| ProtoError("not a valid bridge message"))?;
        match &mut msg {
            Self::Hello {
                v,
                origin,
                instance,
                browser,
                version: ver,
            } => {
                version(*v)?;
                if origin.len() > 128 {
                    return Err(ProtoError("hello: origin too long"));
                }
                check_hello(instance, browser, ver)?;
            }
            Self::Tabs { v, tabs } => {
                version(*v)?;
                check_tabs(tabs)?;
            }
            Self::Sources {
                v,
                sources,
                lockable,
            } => {
                version(*v)?;
                check_sources(sources)?;
                check_groups(lockable)?;
            }
            Self::Ping { v } => version(*v)?,
        }
        Ok(msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello() -> String {
        r#"{"t":"hello","v":1,"instance":"abcd1234-ef","browser":"chrome","version":"0.3.0"}"#
            .to_string()
    }

    #[test]
    fn a_valid_hello_parses() {
        let m = ExtMsg::parse(hello().as_bytes()).unwrap();
        assert!(matches!(m, ExtMsg::Hello { ref browser, .. } if browser == "chrome"));
    }

    #[test]
    fn unknown_fields_types_and_versions_are_refused() {
        let extra = hello().replace("\"v\":1", "\"v\":1,\"admin\":true");
        assert!(ExtMsg::parse(extra.as_bytes()).is_err(), "unknown field");
        let kind = hello().replace("hello", "shell");
        assert!(ExtMsg::parse(kind.as_bytes()).is_err(), "unknown type");
        let ver = hello().replace("\"v\":1", "\"v\":2");
        assert!(ExtMsg::parse(ver.as_bytes()).is_err(), "other version");
        assert!(ExtMsg::parse(b"[]").is_err());
        assert!(ExtMsg::parse(b"{\"t\":\"ping\"}").is_err(), "no version");
        assert!(ExtMsg::parse(&[0xff, 0xfe]).is_err(), "not UTF-8");
    }

    #[test]
    fn hello_fields_are_checked() {
        for bad in [
            hello().replace("abcd1234-ef", "short"),
            hello().replace("abcd1234-ef", "has space 1234"),
            hello().replace("chrome", "firefox"),
            hello().replace("0.3.0", "<script>"),
        ] {
            assert!(ExtMsg::parse(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn titles_are_cleaned_and_cut() {
        assert_eq!(clean_title("a\u{0}b\r\n  c\u{202e}d"), "a b cd");
        assert_eq!(clean_title("  x  "), "x");
        assert_eq!(
            clean_title(&"y".repeat(500)).chars().count(),
            MAX_TITLE_CHARS
        );
        assert_eq!(clean_title("\u{200b}\u{feff}"), "");
    }

    fn tab(host: &str, favicon: Option<&str>) -> String {
        let fav = favicon.map_or("null".to_string(), |f| format!("\"{f}\""));
        format!(
            r#"{{"t":"tabs","v":1,"tabs":[{{"id":7,"title":"T\u0007itle","host":"{host}","favicon":{fav},"drm":false,"tapping":false,"active":true}}]}}"#
        )
    }

    #[test]
    fn tabs_are_validated_and_titles_come_back_clean() {
        let ok = ExtMsg::parse(tab("video.example", None).as_bytes()).unwrap();
        let ExtMsg::Tabs { tabs, .. } = ok else {
            panic!("tabs")
        };
        assert_eq!(tabs[0].title, "T itle");
        assert!(ExtMsg::parse(tab("evil host/<x>", None).as_bytes()).is_err());
        let many = format!(
            r#"{{"t":"tabs","v":1,"tabs":[{}]}}"#,
            vec![
                r#"{"id":1,"title":"t","host":"h","drm":false,"tapping":false,"active":false}"#;
                MAX_TABS + 1
            ]
            .join(",")
        );
        assert!(
            ExtMsg::parse(many.as_bytes()).is_err(),
            "more tabs than allowed"
        );
    }

    #[test]
    fn a_tab_may_say_how_the_source_policy_judges_it() {
        let with = |source: &str| {
            let text = tab("h", None).replace(
                r#""active":true"#,
                &format!(r#""active":true,"source":{source}"#),
            );
            ExtMsg::parse(text.as_bytes())
        };
        let ExtMsg::Tabs { tabs, .. } = with(r#"{"group":"social","state":"locked"}"#).unwrap()
        else {
            panic!("tabs")
        };
        let source = tabs[0].source.as_ref().unwrap();
        assert_eq!(source.group.as_deref(), Some("social"));
        assert_eq!(source.state, SourceState::Locked);
        assert!(with(r#"{"group":null,"state":"unknown"}"#).is_ok());
        assert!(
            with("null").is_ok(),
            "an extension that does not know better"
        );
        for bad in [
            r#"{"group":"social","state":"open"}"#,
            r#"{"group":"<b>","state":"locked"}"#,
            r#"{"group":"social","state":"locked","drm":false}"#,
            r#"{"group":"social"}"#,
        ] {
            assert!(with(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_tab_may_say_how_it_stands_for_being_only_watched() {
        let with = |watch: &str| {
            let text =
                tab("h", None).replace(r#""active":true"#, &format!(r#""active":true{watch}"#));
            ExtMsg::parse(text.as_bytes()).map(|msg| match msg {
                ExtMsg::Tabs { tabs, .. } => tabs[0].watch,
                _ => panic!("tabs"),
            })
        };
        assert_eq!(with(""), Ok(None), "an extension that does not know it");
        for (text, state) in [
            ("ready", WatchState::Ready),
            ("only", WatchState::Only),
            ("refused", WatchState::Refused),
        ] {
            assert_eq!(with(&format!(r#","watch":"{text}""#)), Ok(Some(state)));
        }
        assert!(with(r#","watch":"yes""#).is_err());
        assert!(with(r#","watch":true"#).is_err());
    }

    #[test]
    fn a_tap_says_only_what_is_not_as_before() {
        let text = |m: &HostMsg| String::from_utf8(m.to_bytes().unwrap()).unwrap();
        assert_eq!(
            text(&HostMsg::tap(7, true)),
            r#"{"t":"tap","v":1,"tab":7,"on":true}"#
        );
        assert_eq!(
            text(&HostMsg::tap_watched(7)),
            r#"{"t":"tap","v":1,"tab":7,"on":true,"keep":false}"#
        );
        assert_eq!(text(&HostMsg::watch()), r#"{"t":"watch","v":1}"#);
        for m in [
            HostMsg::tap(7, true),
            HostMsg::tap_watched(7),
            HostMsg::watch(),
        ] {
            assert_eq!(HostMsg::parse(&m.to_bytes().unwrap()), Ok(m));
        }
        assert!(HostMsg::parse(br#"{"t":"watch","v":2}"#).is_err());
    }

    fn sources() -> Sources {
        Sources {
            on: true,
            unlocked: vec!["social".into()],
            own: vec!["tv.home.lan".into(), "10.0.0.7".into()],
            learning: Vec::new(),
        }
    }

    #[test]
    fn the_source_policy_goes_both_ways_and_is_checked() {
        type Case<'a> = (&'a str, &'a dyn Fn(&mut Sources));
        for m in [HostMsg::sources(None), HostMsg::sources(Some(sources()))] {
            assert_eq!(HostMsg::parse(&m.to_bytes().unwrap()).unwrap(), m);
        }
        let report = |change: &dyn Fn(&mut Sources)| {
            let mut sources = sources();
            change(&mut sources);
            let msg = ExtMsg::Sources {
                v: 1,
                sources,
                lockable: vec!["obfuscated".into(), "social".into()],
            };
            ExtMsg::parse(&serde_json::to_vec(&msg).unwrap())
        };
        assert!(report(&|_| {}).is_ok());
        assert!(report(&|s| s.own = vec!["a.example".into(); MAX_SOURCE_HOSTS]).is_ok());
        let bad: [Case; 6] = [
            ("a host with a path", &|s| s.own.push("a.example/x".into())),
            ("an upper case host", &|s| {
                s.learning.push("A.example".into());
            }),
            ("an empty host", &|s| s.own.push(String::new())),
            ("too many hosts", &|s| {
                s.own = vec!["a.example".into(); MAX_SOURCE_HOSTS + 1];
            }),
            ("a group with markup", &|s| s.unlocked.push("<i>".into())),
            ("too many groups", &|s| {
                s.unlocked = vec!["a".into(); MAX_SOURCE_GROUPS + 1];
            }),
        ];
        for (what, change) in bad {
            assert!(report(change).is_err(), "{what}");
        }
        // No way to say anything about DRM.
        let drm = r#"{"t":"sources","v":1,"set":{"on":true,"unlocked":[],"own":[],"learning":[],"drm":true}}"#;
        assert!(HostMsg::parse(drm.as_bytes()).is_err());
    }

    #[test]
    fn a_typed_host_is_cleaned_as_the_extension_cleans_it() {
        // The same cases as in extension/scripts/test-source-policy.mjs.
        for (typed, clean) in [
            (" HTTPS://Tv.Home.Lan:8096/web ", Some("tv.home.lan")),
            ("..tv.home.lan.", Some("tv.home.lan")),
            ("10.0.0.7", Some("10.0.0.7")),
            ("a.example?x=1", Some("a.example")),
            ("bad host", None),
            ("a..b", None),
            ("", None),
            ("://a.example", None),
            ("a.example:port", None),
            ("m\u{fc}ller.example", None),
        ] {
            assert_eq!(clean_host(typed).as_deref(), clean, "{typed}");
        }
        assert_eq!(clean_host(&"x".repeat(300)), None);
    }

    #[test]
    fn a_lone_surrogate_escape_is_refused_so_the_extension_must_never_send_one() {
        // JSON.stringify writes a lone surrogate of a page's title as such an
        // escape. It is not valid text, the parser refuses the whole message
        // and the host ends the link (extension/src/native-pairing.js
        // replaces them before sending; its tests pin that side).
        for title in [r"pa\ud83dge", r"\udc00 low", r"cut\ud83d"] {
            let msg = tab("h", None).replace(r"T\u0007itle", title);
            assert!(ExtMsg::parse(msg.as_bytes()).is_err(), "{title}");
        }
        // A complete pair, written as two escapes, is fine.
        let pair = tab("h", None).replace(r"T\u0007itle", r"smile 😀");
        let ExtMsg::Tabs { tabs, .. } = ExtMsg::parse(pair.as_bytes()).unwrap() else {
            panic!("tabs")
        };
        assert_eq!(tabs[0].title, "smile \u{1F600}");
    }

    #[test]
    fn favicons_must_be_small_images_that_match_their_type() {
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";
        assert!(ExtMsg::parse(tab("h", Some(png)).as_bytes()).is_ok());
        for bad in [
            "https://tracker.example/pixel.png",
            "data:text/html;base64,PHNjcmlwdD4=",
            "data:image/svg+xml;base64,PHN2Zz4=",
            "data:image/png;base64,PHNjcmlwdD4=",
            "data:image/png;base64,iVBORw0KGgo<>",
            &format!(
                "data:image/png;base64,iVBORw0KGgo{}",
                "A".repeat(MAX_FAVICON_LEN)
            ),
        ] {
            assert!(
                ExtMsg::parse(tab("h", Some(bad)).as_bytes()).is_err(),
                "{bad:.40}"
            );
        }
    }

    #[test]
    fn credentials_are_checked_and_never_printed() {
        let secret = "0123456789abcdef0123456789abcdef";
        let msg = HostMsg::credentials(17650, secret);
        let text = format!("{msg:?} {msg:#?}");
        assert!(!text.contains(secret), "Debug must hide the token");
        let bytes = msg.to_bytes().unwrap();
        assert_eq!(HostMsg::parse(&bytes).unwrap(), msg);
        for bad in [
            HostMsg::credentials(80, secret),
            HostMsg::credentials(17650, "short"),
            HostMsg::credentials(17650, "--looks-like-a-flag-0123456789"),
            HostMsg::credentials(17650, "has space in it 0123456789"),
        ] {
            let b = serde_json::to_vec(&bad).unwrap();
            assert!(HostMsg::parse(&b).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn host_messages_round_trip_and_refuse_junk() {
        for m in [
            HostMsg::state(Pairing::Pending),
            HostMsg::state(Pairing::Revoked),
            HostMsg::tap(5, true),
            HostMsg::error("origin-not-allowed"),
        ] {
            assert_eq!(HostMsg::parse(&m.to_bytes().unwrap()).unwrap(), m);
        }
        assert!(HostMsg::parse(br#"{"t":"tap","v":1,"tab":-1,"on":true}"#).is_err());
        assert!(HostMsg::parse(br#"{"t":"error","v":1,"code":"Bad Code"}"#).is_err());
        assert!(HostMsg::parse(br#"{"t":"state","v":1,"pairing":"maybe"}"#).is_err());
    }

    #[test]
    fn the_hello_gains_the_origin_on_the_way_to_the_app() {
        let m = ExtMsg::parse(hello().as_bytes())
            .unwrap()
            .into_bridge(ALLOWED_ORIGIN);
        let line = serde_json::to_vec(&m).unwrap();
        let BridgeMsg::Hello { origin, .. } = BridgeMsg::parse(&line).unwrap() else {
            panic!("hello")
        };
        assert_eq!(origin, ALLOWED_ORIGIN);
        // The extension itself may not name an origin.
        let forged = hello().replace("\"v\":1", "\"v\":1,\"origin\":\"x\"");
        assert!(ExtMsg::parse(forged.as_bytes()).is_err());
    }
}
