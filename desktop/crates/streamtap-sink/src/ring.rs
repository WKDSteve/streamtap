//! A capture that is only watched: its media lies on the disk for as long as the window of the live stream is, and
//! nothing of it is left afterwards.
//!
//! It has a folder of its own, `<out>/live/<name>`. The media goes into many small files instead of one per part, and a
//! file goes as soon as nobody can watch anything in it any more ([`Ring::release`]). The system deletes a file when
//! the sink is gone, however it ended: on Windows it is opened with "delete on close", elsewhere it loses its name
//! right after it was made. What a sink that was killed leaves behind (`session.json` with the title and the address,
//! and the index) the next one clears away ([`sweep`]).
//!
//! Deleted means deleted, not overwritten.

use super::*;

/// The folder in the folder of the captures.
pub(crate) const LIVE_DIR: &str = "live";
/// How the names of its folders end, so that no other capture is called the same.
pub(crate) const LIVE_SUFFIX: &str = "-watch";
/// Held open and locked by the sink for as long as the folder is in use.
const LOCK_FILE: &str = "lock";
/// Most a capture that is only watched holds, whatever its window is.
const MOST: u64 = 4 * 1024 * 1024 * 1024;
/// A file is full at this size, or after a time ([`seal_after`]).
const FILE_BYTES: u64 = 32 * 1024 * 1024;
/// Pieces of inits, of all tracks: a page can send them one byte at a time.
const MAX_INIT_SPANS: usize = 10_000;
/// Most of a `session.json` that is read when clearing up: address and title come in a header of up to 64 KiB.
const MAX_META: u64 = 256 * 1024;

/// The first bytes that are still needed, or the end of what was read, per (`SourceBuffer`, part).
pub(crate) type Places = HashMap<(u32, u32), u64>;

/// Some bytes of a part, and where they lie.
struct Span {
    sb: u32,
    part: u32,
    from: u64,
    len: u64,
    file: Arc<File>,
    at: u64,
}

impl Span {
    fn end(&self) -> u64 {
        self.from + self.len
    }

    fn holds(&self, sb: u32, part: u32, offset: u64) -> bool {
        self.sb == sb && self.part == part && self.from <= offset && offset < self.end()
    }
}

/// A file with media.
struct Chunk {
    span: Span,
    began: Instant,
    written: Instant,
    /// Nothing more goes into it.
    full: bool,
}

#[derive(Default)]
struct Held {
    /// In the order they were begun.
    chunks: VecDeque<Chunk>,
    /// The inits stay to the end: a player goes back to a quality without sending its init again.
    inits: Vec<Span>,
    /// What the capture is charged with now.
    used: u64,
    files: u64,
}

/// The media of a capture that is only watched.
pub(crate) struct Ring {
    held: Mutex<Held>,
    budget: Arc<Budget>,
    pub(crate) most: u64,
    pub(crate) file_bytes: u64,
    pub(crate) seal_after: Duration,
    /// Files went before the window let go of them.
    pub(crate) lost: AtomicBool,
    /// Last: the folder can only go when the files are closed.
    folder: Folder,
}

impl Drop for Ring {
    fn drop(&mut self) {
        let held = self.held.get_mut().unwrap_or_else(PoisonError::into_inner);
        self.budget.give_back(held.used);
    }
}

/// How long a file takes media: a fortieth of the window, at least half a minute. So the files stay few, and what lies
/// on the disk beyond the window is little.
fn seal_after(window: Duration) -> Duration {
    (window / 40).max(Duration::from_secs(30))
}

impl Ring {
    /// Media in `folder`, which goes with it. `used` was charged already.
    pub(crate) fn new(folder: Folder, budget: &Arc<Budget>, used: u64, window: Duration) -> Self {
        Self {
            held: Mutex::new(Held {
                used,
                ..Held::default()
            }),
            budget: Arc::clone(budget),
            most: MOST.min(budget.per_session),
            file_bytes: FILE_BYTES,
            seal_after: seal_after(window),
            lost: AtomicBool::new(false),
            folder,
        }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Bytes it takes now.
    pub(crate) fn used(&self) -> u64 {
        self.held().used
    }

    /// How many files with media there are.
    #[cfg(test)]
    pub(crate) fn files(&self) -> usize {
        self.held().chunks.len()
    }

    /// Charges `cost` bytes; when they do not fit, the oldest media goes, even if somebody could still watch it.
    fn charge_held(&self, held: &mut Held, cost: u64) -> bool {
        loop {
            if held.used.saturating_add(cost) <= self.most && self.budget.charge(cost) {
                held.used += cost;
                return true;
            }
            let Some(oldest) = held.chunks.pop_front() else {
                return false;
            };
            self.lost.store(true, Ordering::SeqCst);
            self.let_go(held, &oldest);
        }
    }

    fn let_go(&self, held: &mut Held, chunk: &Chunk) {
        let cost = chunk.span.len + PART_FILE_COST;
        held.used -= cost;
        self.budget.give_back(cost);
    }

    /// Charges what is not media: lines of the index, the session file.
    pub(crate) fn charge(&self, cost: u64) -> bool {
        self.charge_held(&mut self.held(), cost)
    }

    /// Writes `bytes` to the place `offset` of a part, which is where the part ends. `false` when there is no room for
    /// them, even without all the older media.
    pub(crate) fn write(
        &self,
        (sb, part): (u32, u32),
        offset: u64,
        bytes: &[u8],
        is_init: bool,
    ) -> io::Result<bool> {
        let mut held = self.held();
        let len = bytes.len() as u64;
        if is_init {
            return self.write_init(&mut held, (sb, part), offset, bytes);
        }
        for chunk in held.chunks.iter_mut().filter(|c| c.span.sb == sb) {
            let old = chunk.began.elapsed() >= self.seal_after;
            chunk.full |= chunk.span.part != part || chunk.span.end() != offset || old;
        }
        if !self.charge_held(&mut held, len) {
            return Ok(false);
        }
        // Looked for only now: making room can have taken it.
        let open = held.chunks.iter().rposition(|c| c.span.sb == sb && !c.full);
        let open = if let Some(open) = open {
            open
        } else {
            if !self.charge_held(&mut held, PART_FILE_COST) {
                held.used -= len;
                self.budget.give_back(len);
                return Ok(false);
            }
            let now = Instant::now();
            let file = match self.new_file(&mut held) {
                Ok(file) => file,
                Err(e) => {
                    held.used -= len + PART_FILE_COST;
                    self.budget.give_back(len + PART_FILE_COST);
                    return Err(e);
                }
            };
            held.chunks.push_back(Chunk {
                span: Span {
                    sb,
                    part,
                    from: offset,
                    len: 0,
                    file,
                    at: 0,
                },
                began: now,
                written: now,
                full: false,
            });
            held.chunks.len() - 1
        };
        let chunk = &mut held.chunks[open];
        let written = write_at(&chunk.span.file, bytes, chunk.span.len);
        // Counted also when it failed: that ends the capture, and the sum stays right.
        chunk.span.len += len;
        chunk.full = chunk.span.len >= self.file_bytes;
        chunk.written = Instant::now();
        written.map(|()| true)
    }

    fn write_init(
        &self,
        held: &mut Held,
        (sb, part): (u32, u32),
        offset: u64,
        bytes: &[u8],
    ) -> io::Result<bool> {
        let len = bytes.len() as u64;
        if !self.charge_held(held, len) {
            return Ok(false);
        }
        let last = held
            .inits
            .last()
            .map(|s| (Arc::clone(&s.file), s.at + s.len));
        let (file, at) = match last {
            Some(last) => last,
            None => (self.new_file(held)?, 0),
        };
        write_at(&file, bytes, at)?;
        if let Some(last) = held.inits.last_mut() {
            if (last.sb, last.part, last.end()) == (sb, part, offset) {
                last.len += len;
                return Ok(true);
            }
        }
        if held.inits.len() >= MAX_INIT_SPANS {
            return Err(io::Error::other("too many pieces of inits"));
        }
        held.inits.push(Span {
            sb,
            part,
            from: offset,
            len,
            file,
            at,
        });
        Ok(true)
    }

    fn new_file(&self, held: &mut Held) -> io::Result<Arc<File>> {
        let path = self.folder.path.join(format!("m{}.bin", held.files));
        held.files += 1;
        vanishing(&path).map(Arc::new)
    }

    /// `len` bytes of a part. Readers and the writer share a file, but nobody its position: everyone says where.
    pub(crate) fn read(&self, sb: u32, part: u32, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        if len > MAX_MESSAGE {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut bytes = vec![0; len];
        let mut done = 0;
        while done < len {
            let at = offset + done as u64;
            // Only the look is under the lock: a slow disk does not keep the capture waiting.
            let (file, from, most) = {
                let held = self.held();
                let media = held.chunks.iter().map(|c| &c.span);
                let span = media
                    .chain(&held.inits)
                    .find(|s| s.holds(sb, part, at))
                    .ok_or(io::ErrorKind::NotFound)?;
                let inside = at - span.from;
                (Arc::clone(&span.file), span.at + inside, span.len - inside)
            };
            let now = usize::try_from(most).unwrap_or(usize::MAX).min(len - done);
            read_at(&file, &mut bytes[done..done + now], from)?;
            done += now;
        }
        Ok(bytes)
    }

    /// Whether the media that begins at `offset` is still there.
    pub(crate) fn has(&self, sb: u32, part: u32, offset: u64) -> bool {
        let held = self.held();
        held.chunks.iter().any(|c| c.span.holds(sb, part, offset))
    }

    /// Lets go of the files nobody needs: all in them was `read` by the follower, and what it still `keeps` of the
    /// part lies behind them. The file that is written to stays, unless nothing came for a while.
    pub(crate) fn release(&self, keeps: &Places, read: &Places) {
        let mut held = self.held();
        for chunk in std::mem::take(&mut held.chunks) {
            let place = (chunk.span.sb, chunk.span.part);
            let end = chunk.span.end();
            let done = chunk.full || chunk.written.elapsed() >= self.seal_after;
            if done
                && read.get(&place).is_some_and(|read| end <= *read)
                && keeps.get(&place).is_none_or(|keep| end <= *keep)
            {
                self.let_go(&mut held, &chunk);
            } else {
                held.chunks.push_back(chunk);
            }
        }
    }
}

/// Makes a file that is gone when it is closed, also when the process is killed.
#[cfg(windows)]
fn vanishing(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
}

/// Makes a file that is gone when it is closed, also when the process is killed: its name goes right away.
#[cfg(not(windows))]
fn vanishing(path: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)?;
    fs::remove_file(path)?;
    Ok(file)
}

#[cfg(windows)]
fn read_some(file: &File, bytes: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, bytes, at)
}

#[cfg(not(windows))]
fn read_some(file: &File, bytes: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, bytes, at)
}

#[cfg(windows)]
fn write_some(file: &File, bytes: &[u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_write(file, bytes, at)
}

#[cfg(not(windows))]
fn write_some(file: &File, bytes: &[u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::write_at(file, bytes, at)
}

fn read_at(file: &File, mut bytes: &mut [u8], mut at: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        match read_some(file, bytes, at) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                bytes = &mut bytes[n..];
                at += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn write_at(file: &File, mut bytes: &[u8], mut at: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        match write_some(file, bytes, at) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                bytes = &bytes[n..];
                at += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The folder of a capture that is only watched, locked for as long as this is there; then it goes.
pub(crate) struct Folder {
    path: PathBuf,
    lock: Option<File>,
}

impl Folder {
    /// Takes the new, empty folder `path`.
    pub(crate) fn take(path: &Path) -> io::Result<Self> {
        let lock = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path.join(LOCK_FILE))?;
        lock.try_lock()?;
        Ok(Self {
            path: path.to_owned(),
            lock: Some(lock),
        })
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(e) = clear(&self.path, self.lock.take()) {
            eprintln!(
                "{}: not cleared away: {e}; the next start tries again",
                self.path.display()
            );
        }
    }
}

/// Whether `path` is a folder itself, not a link to one (a junction is one too).
fn is_folder(path: &Path) -> io::Result<bool> {
    let kind = fs::symlink_metadata(path)?.file_type();
    Ok(kind.is_dir() && !kind.is_symlink())
}

/// `<out>/live`, made when it is missing.
pub(crate) fn live_dir(out: &Path) -> io::Result<PathBuf> {
    let dir = out.join(LIVE_DIR);
    match fs::create_dir(&dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    if is_folder(&dir)? {
        Ok(dir)
    } else {
        Err(io::Error::other("the folder live is a link or a file"))
    }
}

/// A file this program makes in such a folder.
fn is_ours(name: &str) -> bool {
    let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    matches!(
        name,
        LOCK_FILE | "session.json" | "session.json.tmp" | "index.jsonl" | "events.jsonl"
    ) || name
        .strip_prefix('m')
        .and_then(|n| n.strip_suffix(".bin"))
        .is_some_and(number)
}

/// Deletes the folder `dir` of a capture that was only watched: its files by their names, then the empty folder. With
/// anything else in it nothing is deleted. `lock` is closed on the way.
fn clear(dir: &Path, lock: Option<File>) -> io::Result<()> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(is_ours) && entry.file_type()?.is_file();
        if !ours {
            let name = printable(&name.to_string_lossy(), 80);
            return Err(io::Error::other(format!("{name} in it is not from here")));
        }
        if name != LOCK_FILE {
            files.push(entry.path());
        }
    }
    // What says that the folder may be deleted goes last: after a failure the next start still knows it.
    files.sort_by_key(|path| path.ends_with("session.json"));
    let gone = |path: &Path| match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    };
    for file in files {
        gone(&file)?;
    }
    drop(lock);
    gone(&dir.join(LOCK_FILE))?;
    fs::remove_dir(dir)
}

/// Why a folder in `live` was left alone.
#[derive(Debug, PartialEq, Eq)]
enum Left {
    /// A sink that runs uses it.
    Busy,
    /// It does not look like one of a capture that was only watched, or could not be deleted.
    Unsure(String),
}

/// Clears away what a killed sink left in `<out>/live`, and says what it left alone. Only folders that lie there
/// themselves, are no links, say that nothing of them is kept, and whose sink does not run any more.
pub(crate) fn sweep(out: &Path) {
    let live = out.join(LIVE_DIR);
    match is_folder(&live) {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("{}: a link or a file, left alone", live.display());
            return;
        }
        Err(_) => return,
    }
    let Ok(entries) = fs::read_dir(&live) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        match sweep_one(&path) {
            // Not to stdout: the first line there says where the sink listens.
            Ok(()) => eprintln!("{}: cleared away", path.display()),
            Err(Left::Busy) => {}
            Err(Left::Unsure(why)) => eprintln!("{}: left alone: {why}", path.display()),
        }
    }
    // Only when nothing is left in it.
    let _ = fs::remove_dir(&live);
}

/// `streamtap-sink sweep`: the same without a start.
pub(crate) fn run_sweep(args: &[String]) -> Result<(), SinkError> {
    sweep(Path::new(flag(args, "--out")?.unwrap_or("captures")));
    Ok(())
}

fn sweep_one(dir: &Path) -> Result<(), Left> {
    let unsure = |e: io::Error| Left::Unsure(e.to_string());
    let not = |what: &str| Left::Unsure(what.to_owned());
    if !is_folder(dir).map_err(unsure)? {
        return Err(not("it is no folder"));
    }
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    if !name.ends_with(LIVE_SUFFIX) {
        return Err(not("its name is not from here"));
    }
    // Ended between the making of the folder and that of its files.
    if fs::remove_dir(dir).is_ok() {
        return Ok(());
    }
    let lock = dir.join(LOCK_FILE);
    let is_file = |path: &Path| fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file());
    let lock = if is_file(&lock) {
        let lock = OpenOptions::new().write(true).open(lock).map_err(unsure)?;
        lock.try_lock().map_err(|e| match e {
            fs::TryLockError::WouldBlock => Left::Busy,
            fs::TryLockError::Error(e) => unsure(e),
        })?;
        Some(lock)
    } else {
        None
    };
    let session = dir.join("session.json");
    // Without it there is only the lock in it, or it is somebody else's.
    if fs::symlink_metadata(&session).is_ok() {
        if !is_file(&session) {
            return Err(not("its session.json is no file"));
        }
        let mut text = Vec::new();
        File::open(&session)
            .and_then(|f| f.take(MAX_META).read_to_end(&mut text))
            .map_err(unsure)?;
        let meta: serde_json::Value = serde_json::from_slice(&text).unwrap_or_default();
        if meta["keep"] != serde_json::Value::Bool(false) {
            return Err(not("its session.json does not say that nothing is kept"));
        }
    } else if lock.is_none() {
        return Err(not("it has no session.json"));
    }
    clear(dir, lock).map_err(unsure)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn budget(total: u64) -> Arc<Budget> {
        Arc::new(Budget {
            per_session: total,
            total_max: total,
            total_used: AtomicU64::new(0),
        })
    }

    fn used(budget: &Budget) -> u64 {
        budget.total_used.load(Ordering::Relaxed)
    }

    /// An empty folder for a test, without what an earlier run left.
    fn out(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("streamtap-ring-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a folder");
        dir
    }

    fn folder(out: &Path, name: &str) -> (PathBuf, Folder) {
        let dir = live_dir(out).expect("live").join(name);
        fs::create_dir(&dir).expect("its folder");
        let folder = Folder::take(&dir).expect("the lock");
        (dir, folder)
    }

    fn ring(name: &str, budget: &Arc<Budget>) -> (PathBuf, PathBuf, Ring) {
        let out = out(name);
        let (dir, folder) = folder(&out, "1_a-watch");
        let ring = Ring::new(folder, budget, 0, Duration::from_mins(10));
        (out, dir, ring)
    }

    fn block(n: u8) -> Vec<u8> {
        vec![n; 1000]
    }

    #[test]
    fn a_file_goes_when_all_in_it_was_read_and_nobody_keeps_it() {
        let budget = budget(GIB);
        let (out, _, mut ring) = ring("release", &budget);
        ring.file_bytes = 2000;
        assert!(ring.write((1, 0), 0, b"init", true).expect("write"));
        for n in 0..6 {
            let at = 4 + u64::from(n) * 1000;
            assert!(ring.write((1, 0), at, &block(n), false).expect("write"));
        }
        let full = 6000 + 4 + 3 * PART_FILE_COST;
        assert_eq!(ring.used(), full);
        let at = |offset| Places::from([((1, 0), offset)]);
        // Only read up to the middle of the second file, and nothing kept.
        ring.release(&Places::new(), &at(3004));
        assert_eq!(ring.used(), full - 2000 - PART_FILE_COST);
        assert!(!ring.has(1, 0, 4) && ring.has(1, 0, 2004));
        // All read, but the last segment of the second file is kept.
        ring.release(&at(3004), &at(6004));
        assert!(ring.has(1, 0, 2004));
        ring.release(&at(4004), &at(6004));
        assert!(!ring.has(1, 0, 2004) && ring.has(1, 0, 4004));
        assert_eq!(used(&budget), ring.used());
        // Another part does not keep it, and the init stays.
        ring.release(&Places::from([((1, 1), 0), ((2, 0), 0)]), &at(6004));
        assert_eq!(ring.read(1, 0, 0, 4).expect("the init"), b"init");
        assert!(ring.read(1, 0, 4004, 10).is_err());
        assert_eq!(ring.used(), 4);
        drop(ring);
        assert_eq!(used(&budget), 0);
        assert_eq!(fs::read_dir(out.join(LIVE_DIR)).expect("live").count(), 0);
        fs::remove_dir_all(out).expect("clean");
    }

    /// A file holds one part: where another one goes on at the same place, it gets a file of its own.
    #[test]
    fn a_part_that_goes_on_where_another_one_ended_has_its_own_file() {
        let budget = budget(GIB);
        let (out, _, ring) = ring("parts", &budget);
        for (part, at, n) in [(0, 0, 1), (1, 1000, 2)] {
            assert!(ring.write((1, part), at, &block(n), false).expect("write"));
        }
        assert_eq!(ring.files(), 2);
        assert_eq!(ring.read(1, 1, 1000, 1000).expect("read"), block(2));
        assert!(!ring.has(1, 0, 1000));
        drop(ring);
        fs::remove_dir_all(&out).expect("cleanup");
    }

    #[test]
    fn the_file_that_is_written_to_stays_until_nothing_comes_for_a_while() {
        let budget = budget(GIB);
        let (out, _, mut ring) = ring("open", &budget);
        ring.write((1, 0), 0, &block(1), false).expect("write");
        let read = Places::from([((1, 0), 1000)]);
        ring.release(&Places::new(), &read);
        assert!(ring.has(1, 0, 0));
        // Another quality of the same track closes it, another track does not.
        ring.write((2, 0), 0, &block(1), false).expect("write");
        ring.release(&Places::new(), &read);
        assert!(ring.has(1, 0, 0));
        ring.write((1, 1), 0, &block(1), false).expect("write");
        ring.release(&Places::new(), &read);
        assert!(!ring.has(1, 0, 0) && ring.has(1, 1, 0));
        ring.seal_after = Duration::ZERO;
        ring.release(&Places::new(), &Places::from([((1, 1), 1000)]));
        assert!(!ring.has(1, 1, 0));
        drop(ring);
        fs::remove_dir_all(out).expect("clean");
    }

    #[test]
    fn without_room_the_oldest_goes_first_and_the_capture_goes_on() {
        let shared = budget(GIB);
        let (out, _, mut ring) = ring("room", &shared);
        ring.file_bytes = 1000;
        ring.most = 4 * (1000 + PART_FILE_COST);
        for n in 0..20 {
            let at = u64::from(n) * 1000;
            assert!(ring.write((1, 0), at, &block(n), false).expect("write"));
            assert!(ring.used() <= ring.most);
        }
        assert!(ring.lost.load(Ordering::SeqCst));
        let there: Vec<u64> = (0..20).filter(|n| ring.has(1, 0, n * 1000)).collect();
        assert_eq!(there, [16, 17, 18, 19]);
        assert_eq!(ring.read(1, 0, 19_000, 1000).expect("read"), block(19));
        // What cannot fit at all is refused, and nothing stays charged for it.
        let huge = vec![0; usize::try_from(ring.most).expect("small") + 1];
        assert!(!ring.write((1, 0), 20_000, &huge, false).expect("no error"));
        assert_eq!(ring.used(), 0);
        assert_eq!(used(&shared), 0);
        // The limit of the whole sink works the same way.
        let other = shared.total_max - 2 * (1000 + PART_FILE_COST);
        assert!(shared.charge(other));
        for n in 0..5 {
            let at = 20_000 + u64::from(n) * 1000;
            assert!(ring.write((1, 0), at, &block(n), false).expect("write"));
        }
        assert_eq!(ring.read(1, 0, 24_000, 1000).expect("read"), block(4));
        drop(ring);
        assert_eq!(used(&shared), other);
        fs::remove_dir_all(out).expect("clean");
    }

    /// Readers and the writer use the same files at the same time: nobody moves anybody's place.
    #[test]
    fn reading_while_it_is_written_gives_the_right_bytes() {
        const ROUNDS: u64 = 3000;
        let budget = budget(GIB);
        let (out, _, mut ring) = ring("both", &budget);
        ring.file_bytes = 100_000;
        let value =
            |at: u64| u8::try_from((at.wrapping_mul(2_654_435_761) >> 13) % 251).expect("small");
        let bytes = |from: u64, len: u64| (from..from + len).map(value).collect::<Vec<u8>>();
        let (end, ring) = (AtomicU64::new(0), &ring);
        std::thread::scope(|scope| {
            for reader in 1..4_u64 {
                let end = &end;
                scope.spawn(move || {
                    let mut looks = 0_u64;
                    loop {
                        let there = end.load(Ordering::SeqCst);
                        looks += 1;
                        let len = (looks * reader * 37) % 5000 + 1;
                        if there > len {
                            // Now at the end, where it is written, now anywhere.
                            let back = if looks.is_multiple_of(2) {
                                0
                            } else {
                                looks * 7919
                            };
                            let from = (there - len).saturating_sub(back % there);
                            let got = ring.read(1, 0, from, len).expect("read");
                            assert!(got == bytes(from, len), "{len} bytes at {from}");
                        }
                        if there >= ROUNDS * 700 {
                            break;
                        }
                    }
                    assert!(looks > 50, "it read while it was written");
                });
            }
            for n in 0..ROUNDS {
                let part = bytes(n * 700, 700);
                assert!(ring.write((1, 0), n * 700, &part, false).expect("write"));
                end.store((n + 1) * 700, Ordering::SeqCst);
            }
        });
        fs::remove_dir_all(out.join("live")).ok();
    }

    /// What a killed sink leaves: no media, and a folder nobody holds.
    fn leftover(live: &Path, name: &str, session: &str) -> PathBuf {
        let dir = live.join(name);
        fs::create_dir(&dir).expect("folder");
        for (file, text) in [
            ("lock", ""),
            ("session.json", session),
            ("index.jsonl", "{}"),
        ] {
            fs::write(dir.join(file), text).expect("file");
        }
        dir
    }

    #[test]
    fn only_what_a_dead_sink_left_is_cleared_away() {
        const OURS: &str = r#"{"keep":false}"#;
        let out = out("sweep");
        let live = live_dir(&out).expect("live");
        let gone = leftover(&live, "1_a-watch", OURS);
        fs::write(gone.join("m12.bin"), "after a power cut").expect("file");
        let empty = live.join("2_a-watch");
        fs::create_dir(&empty).expect("folder");
        let half = live.join("3_a-watch");
        fs::create_dir(&half).expect("folder");
        fs::write(half.join("lock"), "").expect("file");
        let long = format!(r#"{{"keep":false,"title":"{}"}}"#, "x".repeat(MAX_HEADER));
        let long = leftover(&live, "12_a-watch", &long);
        // All of these stay, with everything in them.
        let kept = leftover(&live, "4_a-watch", r#"{"keep":true}"#);
        let old = leftover(&live, "5_a-watch", r#"{"url":"u"}"#);
        let named = leftover(&live, "holiday", OURS);
        let more = leftover(&live, "6_a-watch", OURS);
        fs::write(more.join("m1.bin.txt"), "a note").expect("file");
        let deeper = leftover(&live, "7_a-watch", OURS);
        fs::create_dir(deeper.join("m1.bin")).expect("folder");
        let nothing = live.join("8_a-watch");
        fs::create_dir(&nothing).expect("folder");
        fs::write(nothing.join("index.jsonl"), "{}").expect("file");
        let beside = leftover(&out, "9_a-watch", OURS);
        let (busy, running) = folder(&out, "10_a-watch");
        fs::write(busy.join("session.json"), OURS).expect("file");
        fs::write(live.join("11_a-watch"), OURS).expect("file");

        assert_eq!(sweep_one(&busy), Err(Left::Busy), "nothing to complain of");
        sweep(&out);
        for dir in [&gone, &empty, &half, &long] {
            assert!(!dir.exists(), "{}", dir.display());
        }
        let count = |dir: &Path| fs::read_dir(dir).expect("it stays").count();
        for (dir, files) in [
            (&kept, 3),
            (&old, 3),
            (&named, 3),
            (&more, 4),
            (&deeper, 4),
            (&nothing, 1),
            (&beside, 3),
            (&busy, 2),
        ] {
            assert_eq!(count(dir), files, "{}", dir.display());
        }
        assert!(live.join("11_a-watch").exists());
        drop(running);
        assert!(!busy.exists(), "its sink ends in order");
        fs::remove_dir_all(out).expect("clean");
    }

    #[cfg(windows)]
    fn link(target: &Path, at: &Path) -> bool {
        std::os::windows::fs::symlink_dir(target, at).is_ok()
    }

    #[cfg(not(windows))]
    fn link(target: &Path, at: &Path) -> bool {
        std::os::unix::fs::symlink(target, at).is_ok()
    }

    #[test]
    fn a_link_is_never_followed() {
        const OURS: &str = r#"{"keep":false}"#;
        let (out, elsewhere) = (out("links"), out("links-target"));
        let target = leftover(&elsewhere, "1_a-watch", OURS);
        let live = live_dir(&out).expect("live");
        if !link(&target, &live.join("1_a-watch")) {
            streamtap_testkit::say_skipped("a_link_is_never_followed", "no right to make links");
            return;
        }
        sweep(&out);
        assert_eq!(fs::read_dir(&target).expect("it stays").count(), 3);
        // The same with the folder live itself.
        let second = out.join("second");
        fs::create_dir(&second).expect("folder");
        assert!(link(&elsewhere, &second.join(LIVE_DIR)));
        sweep(&second);
        assert_eq!(fs::read_dir(&target).expect("it stays").count(), 3);
        assert!(
            live_dir(&second).is_err(),
            "nothing is written there either"
        );
        fs::remove_dir_all(out).expect("clean");
        fs::remove_dir_all(elsewhere).expect("clean");
    }
}
