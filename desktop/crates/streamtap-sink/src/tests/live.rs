//! The live stream over its socket: a capture is written, a program reads.

use super::*;
use crate::stream::{Refused, MAX_READERS};

const WINDOW: Duration = Duration::from_mins(10);

/// An answer as it comes in.
struct Http {
    stream: io::BufReader<TcpStream>,
    status: u16,
    head: String,
}

impl Http {
    fn send(port: u16, request: &str) -> Self {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let limit = Some(Duration::from_secs(20));
        stream.set_read_timeout(limit).expect("timeout");
        stream.write_all(request.as_bytes()).expect("ask");
        let mut stream = io::BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert!(stream.read_line(&mut head).expect("a head") > 0, "{head}");
        }
        let status = head.split(' ').nth(1).and_then(|s| s.parse().ok());
        Self {
            stream,
            status: status.expect("a status"),
            head,
        }
    }

    fn get(port: u16, target: &str, token: &str) -> Self {
        Self::send(
            port,
            &format!(
                "GET /live/{target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\r\n"
            ),
        )
    }

    /// The next chunk: empty at the end that was said, `None` when the connection ended without it.
    fn chunk(&mut self) -> Option<Vec<u8>> {
        let mut size = String::new();
        if self.stream.read_line(&mut size).ok()? == 0 {
            return None;
        }
        let size = usize::from_str_radix(size.trim_end(), 16).expect("a size");
        let mut bytes = vec![0; size + 2];
        self.stream.read_exact(&mut bytes).ok()?;
        bytes.truncate(size);
        Some(bytes)
    }

    /// `n` chunks.
    fn chunks(&mut self, n: usize) -> Vec<Vec<u8>> {
        (0..n).map(|_| self.chunk().expect("a chunk")).collect()
    }

    /// Nothing comes for a moment, no end either: the answer is still open.
    fn is_silent(&mut self) -> bool {
        let wait =
            |stream: &TcpStream, ms| stream.set_read_timeout(Some(Duration::from_millis(ms)));
        wait(self.stream.get_ref(), 300).expect("timeout");
        let got = self.stream.fill_buf().map(<[u8]>::len);
        wait(self.stream.get_ref(), 20_000).expect("timeout");
        got.is_err_and(|e| {
            matches!(
                e.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            )
        })
    }

    /// All up to the end that was said.
    fn rest(&mut self) -> Vec<Vec<u8>> {
        std::iter::from_fn(|| Some(self.chunk().expect("the end is said")))
            .take_while(|c| !c.is_empty())
            .collect()
    }
}

/// A capture that is written while it is watched.
struct Watched {
    s: TestSession,
    live: Arc<Live>,
    name: String,
}

/// Which fragments of which file, and which `SourceBuffer` they go to.
type Run = (u32, &'static str, std::ops::Range<usize>);

const PICTURE: u32 = 1;
const SOUND: u32 = 2;

impl Watched {
    fn new(name: &str, live: Arc<Live>) -> Self {
        let mut s = session(name);
        let running = live.enter(&s.dir);
        s.live = Some(running);
        let name = s.dir.file_name().expect("a name").to_string_lossy();
        let name = name.into_owned();
        Self { s, live, name }
    }

    fn header(sb: u32, scale: u32, at: Option<usize>) -> SegmentHeader {
        SegmentHeader {
            timescale: Some(scale),
            dur: at.map(|_| u64::from(scale)),
            ..seg(
                sb,
                at.is_none(),
                at.map(|i| i as u64 * u64::from(scale)),
                None,
            )
        }
    }

    fn init(&mut self, sb: u32, file: &str) {
        let (init, _) = fragments(file);
        let scale = *trak_timescales(&init).values().next().expect("one track");
        write(&mut self.s, &Self::header(sb, scale, None), &init);
    }

    /// Each fragment is one second.
    fn media(&mut self, (sb, file, which): Run) {
        let (init, media) = fragments(file);
        let scale = *trak_timescales(&init).values().next().expect("one track");
        for i in which {
            write(&mut self.s, &Self::header(sb, scale, Some(i)), &media[i]);
        }
    }

    /// Both tracks with the same seconds.
    fn both(&mut self, which: std::ops::Range<usize>) {
        self.media((PICTURE, "switch-low.mp4", which.clone()));
        self.media((SOUND, "switch-audio.mp4", which));
    }

    fn begin(&mut self) {
        self.init(PICTURE, "switch-low.mp4");
        self.init(SOUND, "switch-audio.mp4");
    }

    /// The connection of the page is over; the files stay for the test.
    fn end(&mut self) {
        self.s.finish();
        self.s.live = None;
    }

    fn open(&self) -> (u16, String) {
        self.live.open(&self.name, "me").expect("a stream")
    }

    fn watch(&self, query: &str) -> Http {
        let (port, token) = self.open();
        let http = Http::get(port, &format!("{}{query}", self.name), &token);
        assert_eq!(http.status, 200, "{}", http.head);
        http
    }
}

/// Second `i` of the fixtures, which are played over and over: each time further on.
fn again(w: &mut Watched, i: usize) {
    for (sb, file) in [(PICTURE, "switch-low.mp4"), (SOUND, "switch-audio.mp4")] {
        let (init, media) = fragments(file);
        let scale = *trak_timescales(&init).values().next().expect("one track");
        let (round, fragment) = (i / media.len(), i % media.len());
        #[allow(clippy::cast_precision_loss)]
        let h = SegmentHeader {
            tso: Some((round * media.len()) as f64),
            tso_set: true,
            ..Watched::header(sb, scale, Some(fragment))
        };
        write(&mut w.s, &h, &media[fragment]);
    }
}

/// A capture that is only watched, with small files that close at once.
fn only_watched(name: &str, live: &Arc<Live>, budget: &Arc<Budget>) -> (Watched, TestDir) {
    let out = temp_dir(name);
    let opening = Opening {
        watched: Some(live.window()),
        ..opening("test")
    };
    let mut s = Session::open(&out, opening, budget, &refusals())
        .expect("session")
        .expect("within budget");
    let ring = Arc::get_mut(s.ring.as_mut().expect("a ring")).expect("nobody else has it");
    ring.file_bytes = 1;
    let running = live.enter_watched(&s.dir, Arc::clone(s.ring.as_ref().expect("a ring")));
    s.live = Some(running.expect("it is followed"));
    let name = s.dir.file_name().expect("a name").to_string_lossy();
    let name = name.into_owned();
    let w = Watched {
        // The folder goes with the session, not with the test.
        s: TestSession {
            s,
            _dir: temp_dir(&format!("{name}-none")),
        },
        live: Arc::clone(live),
        name,
    };
    (w, out)
}

/// The names in `<out>/live`, and the files in the folders there.
fn on_disk(out: &Path) -> Vec<String> {
    let names = |dir: &Path| -> Vec<PathBuf> {
        fs::read_dir(dir).map_or_else(|_| Vec::new(), |d| d.flatten().map(|e| e.path()).collect())
    };
    let folders = names(&out.join("live"));
    let files = folders.iter().flat_map(|f| names(f));
    let all: Vec<PathBuf> = files.chain(folders.iter().cloned()).collect();
    all.iter()
        .map(|p| {
            p.file_name()
                .expect("a name")
                .to_string_lossy()
                .into_owned()
        })
        .collect()
}

/// Only the window lies on the disk, however long it runs, and whoever watches gets everything in order.
#[test]
fn what_is_only_watched_holds_the_window_and_leaves_nothing() {
    let live = Live::new(Duration::from_secs(10));
    let budget = budget(16 * GIB, 64 * GIB);
    let (mut w, out) = only_watched("watch-window", &live, &budget);
    let meta = fs::read_to_string(w.s.dir.join("session.json")).expect("session.json");
    assert!(meta.contains("\"keep\": false"), "{meta}");
    w.begin();
    let mut reader = None;
    let ring = Arc::clone(w.s.ring.as_ref().expect("a ring"));
    let mut most = 0;
    for i in 0..90 {
        again(&mut w, i);
        if i == 2 {
            let mut http = w.watch("?back=60");
            reader = Some(std::thread::spawn(move || http.rest()));
        }
        std::thread::sleep(Duration::from_millis(40));
        most = most.max(live.watched()[0]["seconds"].as_i64().expect("a number"));
    }
    assert_eq!(most, 10);
    // Two tracks with ten seconds in the window, each second in a file, and what the order still holds.
    until("the old media to go", || ring.files() <= 2 * 12);
    assert!(ring.files() >= 2 * 10, "{}", ring.files());
    let held = &live.watched()[0];
    assert_eq!(held["capture"], w.name);
    assert_eq!(held["bytes"], ring.used());
    assert_eq!(budget.total_used.load(Ordering::SeqCst), ring.used());
    // A reader from now on begins inside the window, with the init that came long ago.
    let mut late = w.watch("?back=600");
    let first = seconds(&late.chunks(2), 1)[0];
    assert!((78..=80).contains(&first), "{first}");
    drop(late);
    w.s.finish();
    let Watched { s, .. } = w;
    let dir = s.dir.clone();
    drop(ring);
    drop(s);
    // The reader gets the rest, all of it was in order, and with the reader the last of it goes.
    let got = reader.expect("a reader").join().expect("the end is said");
    assert_eq!(seconds(&got, 1), (0..90).collect::<Vec<u64>>());
    until("the folder to go", || !dir.exists());
    assert_eq!(on_disk(&out), [""; 0]);
    until("the room to come back", || {
        budget.total_used.load(Ordering::SeqCst) == 0
    });
}

/// Without a reader it runs on and holds no more than that either; a page that goes back gets it again.
#[test]
fn what_is_only_watched_needs_nobody_and_takes_the_same_media_twice() {
    let live = Live::new(Duration::from_secs(5));
    let budget = budget(16 * GIB, 64 * GIB);
    let (mut w, _out) = only_watched("watch-alone", &live, &budget);
    w.begin();
    for i in 0..40 {
        again(&mut w, i);
        std::thread::sleep(Duration::from_millis(40));
    }
    let ring = Arc::clone(w.s.ring.as_ref().expect("a ring"));
    until("the old media to go", || ring.files() <= 2 * 7);
    assert_eq!(live.address(), None, "nobody can read");
    for i in 0..4 {
        again(&mut w, i);
    }
    assert_eq!((w.s.tracks[&1].dupes, w.s.seen_total), (0, 0));
    until("the way back", || {
        let mut http = w.watch("?back=60");
        seconds(&http.chunks(2), 1) == [0]
    });
}

/// With less room than the window needs the window is shorter, and nobody is sent to media that is gone.
#[test]
fn what_is_only_watched_with_little_room_has_a_shorter_window() {
    let live = Live::new(Duration::from_mins(10));
    let sizes = ["switch-low.mp4", "switch-audio.mp4"].map(|f| {
        let (_, media) = fragments(f);
        media.iter().map(Vec::len).max().expect("media") as u64
    });
    // Each second in two files, and room for about six of them.
    let room = 6 * (sizes[0] + sizes[1] + 2 * PART_FILE_COST);
    let (mut w, _out) = only_watched("watch-room", &live, &budget(room, 64 * GIB));
    w.begin();
    for i in 0..30 {
        again(&mut w, i);
        std::thread::sleep(Duration::from_millis(40));
    }
    until("the window to follow", || {
        let mut http = w.watch("?back=600");
        let first = seconds(&http.chunks(2), 1)[0];
        let held = live.watched()[0]["seconds"].as_i64().expect("a number");
        (20..29).contains(&first) && held <= 8
    });
}

/// A format without a live stream is not piled up either, although nobody can watch it.
#[test]
fn what_is_only_watched_lets_go_of_a_format_it_cannot_play() {
    let live = Live::new(Duration::from_secs(5));
    let (mut w, _out) = only_watched("watch-webm", &live, &budget(16 * GIB, 64 * GIB));
    let ring = Arc::clone(w.s.ring.as_ref().expect("a ring"));
    let write = |w: &mut Watched, at: Option<usize>, bytes: &[u8]| {
        let h = SegmentHeader {
            kind: "webm".into(),
            mime: "video/webm".into(),
            ..Watched::header(PICTURE, 1000, at)
        };
        write(&mut w.s, &h, bytes);
    };
    write(&mut w, None, b"\x1a\x45\xdf\xa3\x80");
    for i in 0..40 {
        write(
            &mut w,
            Some(i),
            &[&b"\x1f\x43\xb6\x75\x84"[..], &[0; 4]].concat(),
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(w.s.tracks[&PICTURE].segments, 41, "all of it came");
    until("the old media to go", || ring.files() <= 8);
}

/// The media goes a while after the end, also when somebody would still like to have it.
#[test]
fn a_reader_of_what_is_only_watched_has_a_limit_after_the_end() {
    let mut live = Live::new(WINDOW);
    Arc::get_mut(&mut live).expect("new").after_end = Duration::from_millis(1000);
    let (mut w, out) = only_watched("watch-end", &live, &budget(16 * GIB, 64 * GIB));
    w.init(PICTURE, "switch-low.mp4");
    let (init, media) = fragments("switch-low.mp4");
    let scale = *trak_timescales(&init).values().next().expect("one track");
    let mut big = media[0].clone();
    let (_, s, _) = *boxes_in(&big, 0, big.len()).last().expect("mdat");
    big.resize(s + (8 << 20), 0);
    let len = u32::try_from(big.len() - s + 8).expect("size");
    big[s - 8..s - 4].copy_from_slice(&len.to_be_bytes());
    for i in 0..6 {
        write(&mut w.s, &Watched::header(1, scale, Some(i)), &big);
    }
    let all = 6 * big.len();
    let mut http = w.watch("?back=60");
    drop(w);
    // It reads slowly but steadily and would get everything in the end.
    let (mut some, mut got) = (vec![0; 256 * 1024], 0);
    while let Ok(n @ 1..) = http.stream.read(&mut some) {
        got += n;
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(got < all * 3 / 4, "it is let go, after {got} of {all}");
    until("the folder to go", || on_disk(&out).is_empty());
}

/// The track and the time of each fragment of a chunk, in ticks.
fn times(chunk: &[u8]) -> Vec<(u32, u64)> {
    let mut out = Vec::new();
    for (kind, s, e) in boxes_in(chunk, 0, chunk.len()) {
        assert!(matches!(&kind, b"moof" | b"mdat"), "{kind:?}");
        for (kind, s, e) in boxes_in(chunk, s, e) {
            if &kind != b"traf" {
                continue;
            }
            let boxes = boxes_in(chunk, s, e);
            let at = |kind: &[u8; 4]| boxes.iter().find(|(k, _, _)| k == kind).expect("box").1;
            let track = be_uint(chunk, at(b"tfhd") + 4, 4).expect("track");
            let tfdt = at(b"tfdt");
            let len = if chunk[tfdt] == 1 { 8 } else { 4 };
            let time = be_uint(chunk, tfdt + 4, len).expect("time");
            out.push((u32::try_from(track).expect("track"), time));
        }
    }
    out
}

/// The seconds of a track in the chunks of an answer, `None` for an init.
fn seconds(chunks: &[Vec<u8>], track: u32) -> Vec<u64> {
    let init = &chunks[0];
    assert_eq!(&init[4..8], b"ftyp");
    let scale = u64::from(trak_timescales(init)[&track]);
    let all = chunks[1..].iter().flat_map(|c| times(c));
    all.filter(|(t, _)| *t == track)
        .map(|(_, time)| (time + scale / 2) / scale)
        .collect()
}

/// The answer is cut soon and without its proper end.
fn is_cut(http: &mut Http) {
    let from = Instant::now();
    while let Some(chunk) = http.chunk() {
        assert!(!chunk.is_empty(), "cut, not ended");
    }
    assert!(
        from.elapsed() < Duration::from_secs(15),
        "nothing came, but the connection stayed"
    );
}

fn until(what: &str, mut is: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !is() {
        assert!(Instant::now() < end, "waited in vain for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_program_reads_both_tracks_while_they_are_written() {
    let mut w = Watched::new("live-both", Live::new(WINDOW));
    w.begin();
    w.both(0..2);
    let mut http = w.watch("?back=600");
    assert!(http.head.contains("Content-Type: video/mp4\r\n"));
    let mut got = http.chunks(5);
    assert_eq!(seconds(&got, 1), [0, 1]);
    assert_eq!(seconds(&got, 2), [0, 1]);
    // What comes from now on arrives without a new question.
    w.both(2..4);
    got.extend(http.chunks(4));
    // The end of the capture is the end of the answer, after everything was sent.
    w.both(4..5);
    w.end();
    got.extend(http.rest());
    for track in [1, 2] {
        assert_eq!(seconds(&got, track), [0, 1, 2, 3, 4], "track {track}");
    }
    assert_eq!(w.live.open(&w.name, "me"), Err(Refused::NotLive));
}

/// The end does not wait for a second track, and nothing that still waited for one is lost.
#[test]
fn a_capture_of_one_track_is_sent_to_its_end() {
    let mut w = Watched::new("live-one-track", Live::new(WINDOW));
    w.init(PICTURE, "switch-low.mp4");
    let (port, token) = w.open();
    let target = format!("{}?back=60", w.name);
    let reader = std::thread::spawn(move || Http::get(port, &target, &token).rest());
    until("the reader", || w.live.reading() == 1);
    w.media((PICTURE, "switch-low.mp4", 0..3));
    w.end();
    assert_eq!(
        seconds(&reader.join().expect("a whole answer"), 1),
        [0, 1, 2]
    );
}

#[test]
fn a_reader_begins_at_the_newest_picture_or_further_back() {
    let mut w = Watched::new("live-back", Live::new(WINDOW));
    w.begin();
    w.both(0..6);
    for (query, first) in [("", 5), ("?back=0", 5), ("?back=3", 2), ("?back=4000", 0)] {
        let mut http = w.watch(query);
        let got = http.chunks(2);
        assert_eq!(seconds(&got, 1), [first], "{query}");
    }
}

/// The listener is on loopback, there only while somebody has a token, and a token does not live without a reader.
#[test]
fn the_listener_is_local_and_goes_with_the_last_token() {
    let live = Live::with_unused(WINDOW, Duration::from_millis(400));
    let mut w = Watched::new("live-listener", Arc::clone(&live));
    w.begin();
    w.both(0..1);
    assert_eq!(live.address(), None, "a capture alone opens nothing");
    let (port, token) = w.open();
    let at = live.address().expect("a listener");
    assert_eq!(at.ip(), std::net::Ipv4Addr::LOCALHOST);
    assert_eq!(at.port(), port);
    let mut http = Http::get(port, &w.name, &token);
    http.chunks(2);
    std::thread::sleep(Duration::from_millis(900));
    assert!(live.address().is_some(), "it has a reader");
    drop(http);
    until("the end of the listener", || live.address().is_none());
    assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
    // And it comes back.
    let mut http = w.watch("");
    http.chunks(2);
    w.end();
    until("the end with the capture", || live.address().is_none());
}

#[test]
fn a_token_opens_its_own_capture_only() {
    let live = Live::new(WINDOW);
    let mut one = Watched::new("live-own-1", Arc::clone(&live));
    let mut two = Watched::new("live-own-2", live);
    // Tests write into folders of their own whose captures can have the same name.
    let rename = |w: &mut Watched, name: &str| {
        let dir = w.s.dir.with_file_name(name);
        w.s.live = None;
        fs::create_dir(&dir).expect("dir");
        w.s.live = Some(w.live.enter(&dir));
        w.name = name.to_owned();
    };
    rename(&mut one, "one");
    rename(&mut two, "two");
    let (port, token) = one.open();
    let (_, other) = two.open();
    let last = if token.ends_with('0') { '1' } else { '0' };
    let wrong = format!("{}{last}", &token[..63]);
    for (name, token, status) in [
        ("two", &token, 401),
        ("one", &other, 401),
        ("one", &wrong, 401),
        ("one", &String::new(), 401),
        ("three", &token, 401),
    ] {
        assert_eq!(Http::get(port, name, token).status, status, "{name}");
    }
    let host = format!("Host: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n");
    for (request, status) in [
        (
            format!("GET /live/one HTTP/1.1\r\n{host}Origin: http://a.example\r\n\r\n"),
            403,
        ),
        (
            format!("POST /live/one HTTP/1.1\r\n{host}Content-Length: 3\r\n\r\nabc"),
            405,
        ),
        (format!("GET /live/one?back=x HTTP/1.1\r\n{host}\r\n"), 400),
    ] {
        let http = Http::send(port, &request);
        assert_eq!(http.status, status, "{request}");
        assert!(!http.head.contains("Access-Control"));
    }
}

#[test]
fn four_read_at_once_and_a_place_comes_back() {
    let mut w = Watched::new("live-places", Live::new(WINDOW));
    w.begin();
    w.both(0..1);
    let (port, token) = w.open();
    let mut readers: Vec<Http> = (0..MAX_READERS).map(|_| w.watch("")).collect();
    let more = Http::get(port, &w.name, &token);
    assert_eq!(more.status, 503);
    assert!(more.head.contains("Retry-After"));
    readers.pop();
    until("a free place", || {
        Http::get(port, &w.name, &token).status == 200
    });
}

/// The quality changes: the answer ends where the new init begins, and the next one starts with it.
#[test]
fn a_change_of_the_quality_ends_the_answer() {
    let mut w = Watched::new("live-quality", Live::new(WINDOW));
    w.begin();
    w.both(0..2);
    let (port, token) = w.open();
    let mut http = Http::get(port, &format!("{}?back=60", w.name), &token);
    let mut got = http.chunks(5);
    w.init(PICTURE, "switch-high.mp4");
    w.media((PICTURE, "switch-high.mp4", 2..4));
    w.media((SOUND, "switch-audio.mp4", 2..4));
    got.extend(http.rest());
    assert_eq!(seconds(&got, 1), [0, 1]);
    // The same token: a player connects anew by itself.
    let mut next = Http::get(port, &format!("{}?back=60", w.name), &token);
    let high = next.chunks(5);
    assert_ne!(got[0], high[0], "another init");
    assert_eq!(seconds(&high, 1), [2, 3]);
}

/// Between two sections there is no moment without an answer: the old one goes on until the first segment of the next is
/// there, and who asks meanwhile gets the old one as well.
#[test]
fn between_two_sections_there_is_always_an_answer() {
    let mut w = Watched::new("live-between", Live::new(WINDOW));
    w.begin();
    w.both(0..2);
    let (port, token) = w.open();
    let target = format!("{}?back=60", w.name);
    let mut http = Http::get(port, &target, &token);
    let old = http.chunks(5);
    // The page changes the quality, but nothing of the new one came yet.
    w.init(PICTURE, "switch-high.mp4");
    assert!(http.is_silent(), "the answer stays open");
    let mut meanwhile = Http::get(port, &target, &token);
    assert_eq!(meanwhile.status, 200, "{}", meanwhile.head);
    assert_eq!(meanwhile.chunks(5), old);

    w.media((PICTURE, "switch-high.mp4", 2..3));
    w.media((SOUND, "switch-audio.mp4", 2..3));
    assert_eq!(http.rest().len(), 0, "nothing of the new one in the old");
    // Asked right after the end, without a pause.
    let mut next = Http::get(port, &target, &token);
    assert_eq!(next.status, 200, "{}", next.head);
    let high = next.chunks(2);
    assert_ne!(high[0], old[0], "another init");
    assert_eq!(meanwhile.rest().len(), 0);
}

/// A jump forward is a gap in the time; the answer goes on.
#[test]
fn a_jump_forward_goes_on_and_a_jump_back_begins_anew() {
    let mut w = Watched::new("live-jump", Live::new(WINDOW));
    w.begin();
    w.both(3..4);
    let (port, token) = w.open();
    let target = format!("{}?back=60", w.name);
    let mut http = Http::get(port, &target, &token);
    let mut got = http.chunks(3);
    w.both(6..8);
    got.extend(http.chunks(4));
    assert_eq!(seconds(&got, 1), [3, 6, 7]);
    w.both(0..2);
    assert_eq!(http.rest().len(), 0, "nothing goes back within an answer");
    let mut next = Http::get(port, &target, &token);
    assert_eq!(seconds(&next.chunks(5), 1), [0, 1]);
}

/// Protected media ends the stream at once, and there is no other one.
#[test]
fn protected_media_cuts_the_stream() {
    let mut w = Watched::new("live-drm", Live::new(WINDOW));
    w.begin();
    w.both(0..1);
    let mut http = w.watch("");
    http.chunks(2);
    w.s.refuse_encrypted(SOUND);
    is_cut(&mut http);
    assert_eq!(w.live.open(&w.name, "me"), Err(Refused::Drm));
    until("the end of the listener", || w.live.address().is_none());
}

/// A track refused on an earlier connection says so before any of its media comes.
#[test]
fn a_track_refused_before_a_reconnect_has_no_stream() {
    let known = refusals();
    known.insert("again", 1);
    let mut s = session_with("live-refused", "again", &known);
    let live = Live::new(WINDOW);
    s.live = Some(live.enter(&s.dir));
    let name = s
        .dir
        .file_name()
        .expect("name")
        .to_string_lossy()
        .into_owned();
    assert!(live.open(&name, "me").is_ok());
    write(&mut s, &seg(1, false, Some(0), None), &moof(0));
    assert_eq!(live.open(&name, "me"), Err(Refused::Drm));
}

#[test]
fn webm_and_the_sequence_mode_get_a_clear_answer() {
    for (name, change) in [
        (
            "live-webm",
            (|h| h.kind = "webm".into()) as fn(&mut SegmentHeader),
        ),
        ("live-seq", |h| h.seq_mode = true),
    ] {
        let mut w = Watched::new(name, Live::new(WINDOW));
        let (port, token) = w.open();
        let (_, media) = fragments("switch-low.mp4");
        let mut head = Watched::header(1, 1000, Some(0));
        change(&mut head);
        write(&mut w.s, &head, &media[0]);
        assert_eq!(w.live.open(&w.name, "me"), Err(Refused::Unsupported));
        // Who has a token already is told too, instead of waiting.
        assert_eq!(Http::get(port, &w.name, &token).status, 409, "{name}");
    }
}

#[test]
fn a_program_that_is_revoked_reads_no_more() {
    let mut w = Watched::new("live-revoked", Live::new(WINDOW));
    w.begin();
    w.both(0..1);
    let mut mine = w.watch("");
    let (port, token) = w.live.open(&w.name, "other").expect("a stream");
    let mut other = Http::get(port, &w.name, &token);
    mine.chunks(2);
    other.chunks(2);
    assert_eq!(w.live.revoke("me", ""), 1);
    is_cut(&mut mine);
    w.both(1..3);
    let got = other.chunks(2);
    assert_eq!(times(&got[1])[0].0, 1, "the other program reads on");
}

/// The source of a capture is locked in the app: nobody reads on, also not what is in the window already.
#[test]
fn a_capture_whose_streams_are_ended_is_cut_for_everybody() {
    let mut w = Watched::new("live-locked", Live::new(WINDOW));
    w.begin();
    w.both(0..2);
    let (port, token) = w.live.open(&w.name, "other").expect("a stream");
    let mut mine = w.watch("");
    let mut other = Http::get(port, &w.name, &token);
    mine.chunks(2);
    other.chunks(2);
    assert_eq!(w.live.revoke("", "another capture"), 0);
    assert_eq!(w.live.revoke("", &w.name), 2);
    is_cut(&mut mine);
    is_cut(&mut other);
    let (port, _) = w.open();
    let old = Http::get(port, &format!("{}?back=60", w.name), &token);
    assert_eq!(old.status, 401, "the old token opens nothing");
}

/// A segment can come in several appends, also cut in the middle of a box: it goes out in one piece, or not at all.
#[test]
fn a_segment_that_comes_in_pieces_is_put_together() {
    let mut w = Watched::new("live-pieces", Live::new(WINDOW));
    w.init(PICTURE, "switch-low.mp4");
    let (init, media) = fragments("switch-low.mp4");
    let scale = *trak_timescales(&init).values().next().expect("one track");
    let in_pieces = |w: &mut Watched, i: usize, upto: usize| {
        let bytes = &media[i];
        let end = boxes_in(bytes, 0, bytes.len())[0].2;
        for (n, piece) in [&bytes[..end], &bytes[end..end + 5], &bytes[end + 5..]]
            .iter()
            .enumerate()
            .take(upto)
        {
            let mut head = Watched::header(1, scale, Some(i));
            if n > 0 {
                head.tfdt = None;
                head.dur = None;
            }
            write(&mut w.s, &head, piece);
        }
    };
    in_pieces(&mut w, 0, 3);
    // Cut off by a jump, then the next one.
    in_pieces(&mut w, 1, 2);
    in_pieces(&mut w, 2, 3);
    let mut http = w.watch("?back=60");
    let got = http.chunks(3);
    assert_eq!(seconds(&got, 1), [0, 2]);
    let mdat = |bytes: &[u8]| {
        let (_, s, e) = *boxes_in(bytes, 0, bytes.len()).last().expect("a box");
        bytes[s..e].to_vec()
    };
    assert_eq!(mdat(&got[1]), mdat(&media[0]));
}

/// A reader that stops reading holds up nothing: the capture is written on, and the reader is let go once the window
/// went on without it.
#[test]
fn a_reader_that_does_not_read_never_holds_up_the_capture() {
    let mut w = Watched::new("live-slow", Live::new(Duration::from_secs(20)));
    w.init(PICTURE, "switch-low.mp4");
    let (init, media) = fragments("switch-low.mp4");
    let scale = *trak_timescales(&init).values().next().expect("one track");
    // 4 MiB per second of video: more than the sockets hold.
    let big = {
        let mut bytes = media[0].clone();
        let (_, s, _) = *boxes_in(&bytes, 0, bytes.len()).last().expect("mdat");
        bytes.resize(s + (4 << 20), 0);
        let len = u32::try_from(bytes.len() - s + 8).expect("size");
        bytes[s - 8..s - 4].copy_from_slice(&len.to_be_bytes());
        bytes
    };
    let add = |w: &mut Watched, i: usize| {
        write(&mut w.s, &Watched::header(1, scale, Some(i)), &big);
    };
    add(&mut w, 0);
    let mut http = w.watch("");
    // This one never reads again.
    let frozen = w.watch("");
    for i in 1..60 {
        add(&mut w, i);
    }
    until("the frozen reader to be let go", || w.live.reading() < 2);
    drop(frozen);
    let mut got = 0;
    let end = loop {
        match http.chunk() {
            Some(chunk) if chunk.is_empty() => break true,
            Some(_) => got += 1,
            None => break false,
        }
        if got < 3 {
            std::thread::sleep(Duration::from_millis(600));
        }
    };
    assert!(got < 40, "it did not get all of it: {got}, {end}");
    assert_eq!(index_lines(&w.s.dir), 61, "everything was written");
}

/// ffmpeg as the player: it reads over the socket while the capture is written, and every picture is the one of its
/// source.
#[test]
fn ffmpeg_reads_a_running_capture_over_the_socket() {
    if !have_ffmpeg("ffmpeg_reads_a_running_capture_over_the_socket") {
        return;
    }
    let mut w = Watched::new("live-ffmpeg", Live::new(WINDOW));
    w.begin();
    w.both(0..1);
    let (port, token) = w.open();
    let file = w.s.dir.join("seen.mp4");
    let player = {
        let args: Vec<std::ffi::OsString> = vec![
            "-v".into(),
            "error".into(),
            "-headers".into(),
            format!("Authorization: Bearer {token}\r\n").into(),
            "-i".into(),
            format!("http://127.0.0.1:{port}/live/{}?back=600", w.name).into(),
            "-c".into(),
            "copy".into(),
            file.clone().into_os_string(),
        ];
        std::thread::spawn(move || {
            proc::run(&Spec {
                tool: Tool::Ffmpeg,
                program: Tools::default().program(Tool::Ffmpeg),
                args,
                extra_env: Vec::new(),
                timeout: Duration::from_secs(120),
            })
        })
    };
    for i in 1..5 {
        std::thread::sleep(Duration::from_millis(150));
        w.both(i..i + 1);
    }
    until("the reader", || w.live.reading() == 1);
    w.end();
    player.join().expect("player").expect("ffmpeg");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/switch-low.mp4");
    let source: Vec<_> = pictures(&fixture)
        .into_iter()
        .filter(|(ms, _)| *ms < 5_000)
        .collect();
    let seen = pictures(&file);
    let hashes = |list: &[(i64, String)]| list.iter().map(|p| p.1.clone()).collect::<Vec<_>>();
    assert_eq!(hashes(&seen), hashes(&source));
}
