# desktop: streamtap-sink (spike 2)

A small Rust binary that receives the segments the extension taps, writes them
to disk and remuxes them with ffmpeg. It is the seed of the later desktop app;
for now it is a CLI with two subcommands.

## Build

```
..\scripts\build.ps1        # or: cargo build --release --locked
cargo test --release         # unit tests of dedupe, ordering, limits, DRM refusal
```

On Linux without the GTK development packages (a cloud session) the app crate does not build
(`gdk-sys`), so `cargo test --workspace` is not meant for there. The others have no such
dependency: `cargo test -p streamtap-core -p streamtap-sink -p streamtap-host`. The CI runs the whole
workspace.

### Crates

| Crate | What it is |
| --- | --- |
| `streamtap-core` | What streamtap decides, without I/O: the wire format (`wire`), what the bytes are (`fmp4`: container, init, encryption, the boxes the mux rewrites), has a segment been written before (`dedupe`), which `MediaSource` and which part is muxed (`parts`), what fills it after a change of quality (`splice`), offsets, sequence-mode layout, order, coverage and gaps (`timeline`). It opens no file, socket or process, reads no clock and prints nothing; `tests/no_io.rs` reads its sources and holds that. |
| `streamtap-testkit` | Fixtures made in memory for the tests of the core and the sink: MP4 boxes, a `moof` with a `tfdt`, inits, segment headers, index rows. |
| `streamtap-sink` | The I/O around the core: the WebSocket server, the capture directory (`session.json` is written to a temporary file and renamed), the budgets, ffmpeg and ffprobe, and every message on the terminal. |
| `streamtap-app`, `streamtap-host` | The desktop app and the native messaging host (below). |

A rule that needs no disk goes into the core with a test in `crates/streamtap-core/tests/`; the sink keeps
what reads, writes, waits or prints. `cargo test -p streamtap-core` runs in well under a second.

`scripts/build.ps1` (repo root) is what the nvim-config's `:MyNative build`
runs: it refuses while a sink from this checkout is running (the exe is
locked) and gives the exe the current time after a successful build, so a
no-op build counts as current. `scripts/build-install.ps1` builds the same way and
installs for the current user (see Install in the app section below).

Workspace lints: `unsafe_code = "forbid"`, clippy `all` as `deny`, `pedantic`
as `warn` (clean, tests included), rustfmt with Unix newlines.

## Run

```
target/release/streamtap-sink serve (--token-stdin | --token <secret>)
    [--port 17650] [--out captures]
    [--allow-origin chrome-extension://oggpddakdbffbjhkjmcakidgmhpgakia]
    [--max-session-gib 16] [--max-total-gib 64]
    [--hello-timeout-secs 10] [--idle-timeout-secs 3600] [--max-connections 16]
    [--live-minutes 10]
    [--tailnet <pc.example.ts.net> [--devices <devices.json>] [--tailnet-session-hours 12]]
target/release/streamtap-sink devices [pair | revoke <id>] (--token-stdin | --token <secret>) [--port 17650] [--json]
```

```
# by hand, without the token on the command line (PowerShell):
'<secret>' | target/release/streamtap-sink serve --token-stdin
```

- Binds **127.0.0.1 only**; there is no flag to bind anything else. A phone comes in through Tailscale Serve
  on the same machine (`--tailnet`, see [Phones over the tailnet](#phones-over-the-tailnet-tailscale-or-headscale)).
- The handshake's `Origin` must equal the allowed origin exactly (default:
  the streamtap extension, whose id the manifest `key` fixes). A web page,
  another extension or a client without `Origin` gets `403` before anything
  is written.
- The handshake's `Host` must name this sink: `127.0.0.1`, `localhost` or `[::1]` with the port it is bound
  to (the port may only be missing on port 80, where a client leaves it out). A page whose own host name was
  pointed at `127.0.0.1` (DNS rebinding) names that host and gets `403` too, whatever `Origin` it sends; so
  does a request without `Host`. A client of your own that sets headers by hand sends `Host: 127.0.0.1:<port>`.
- A token is required, from exactly one of two places (both: usage error,
  exit 2):
  - `--token-stdin` (what the app uses): the sink reads the first line of
    its stdin before it binds, at most 4 KiB, with the LF or CRLF and a
    leading UTF-8 BOM removed (Windows PowerShell 5.1 adds one when
    `$OutputEncoding` is UTF-8); a last line without a line break counts when it
    is not empty, a longer line is refused, never cut. Anything after
    the first line is ignored, and stdin is not used again. Every other flag
    is checked first, so a bad flag ends the sink without waiting for stdin.
  - `--token <secret>`, for a quick manual run. **Warning:** a command line is
    readable by every other process of your user (Task Manager, `wmic`,
    `Get-CimInstance Win32_Process`), so the token is not secret from them
    while the sink runs. Prefer `--token-stdin`.

  The token must not be empty or blank (an unset variable in
  `--token "$VAR"`, an empty or closed stdin would let any local process in;
  exit 2), a longer line or one that is not UTF-8 is a usage error as well. The
  extension sends the same value in its first message (`hello`); a wrong token
  closes the socket before anything is written. The sink holds the token in a
  type without `PartialEq` whose `Debug` prints no value and compares it in
  constant time. A flag without a value, or followed by another flag
  (`--token --port 1`), is a usage error (exit 2) before anything is bound.
- Every connection becomes one capture directory
  `captures/<unix-seconds>_<session-prefix>[-n]/` (a suffix when the name is
  taken, e.g. a reconnect within the same second) with `session.json` (page
  URL from the browser, title, plus `state` and `sink_pid`; written atomically,
  see "Connection state" below), `sbN.pM.bin` (one file
  per SourceBuffer `N` and init-segment part `M`) and `index.jsonl` (one line
  per written segment, written in one call: offset, length, MediaSource,
  `tfdt`, the track ID it belongs to, timescale, duration, `timestampOffset`, sequence mode, MIME). The
  extension opens one connection per MediaSource, so one directory is one
  video.
- Limits: 64 KiB JSON header, 64 MiB per message and per WebSocket frame
  (larger close the connection), 32 SourceBuffers per session, 64 part files
  per SourceBuffer, 400 000 media segments per session. Disk: the directory,
  each part file (4 KiB), payload and index lines count against 16 GiB per
  session (`--max-session-gib`) and 64 GiB per sink process
  (`--max-total-gib`); when either is reached the session stops for good
  (logged once). The directory is charged before it is created: once the
  process budget cannot hold another one, a new connection is closed without
  creating anything. Time and number: a connection has 10 s from accept to a
  valid `hello` (one deadline, trickled bytes do not restart it;
  `--hello-timeout-secs`), after it the sink tolerates an hour without a
  message that does work (`--idle-timeout-secs`; a paused video sends nothing
  for minutes, pings do not count), and at most 16 connections are open at
  once, the next one is closed at once (`--max-connections`). At most 4 of
  them wait for their `hello`; one more pushes the oldest waiting one out, so
  silent connections cannot lock out a client that says hello at once. Empty
  payloads are not written. A
  malformed message after `hello` is skipped and logged (a page can forge the
  hook's records); more than 100 close the connection. Before `hello` any bad
  message closes it. Every way a connection ends prints the per-SourceBuffer
  summary. Page strings (URL, MIME) are printed as printable ASCII only.
- **Only watched:** a `hello` with `"keep": false` begins a session of which nothing is kept. The sink answers
  `{"t":"hello","keep":false}` before it takes any media; a sink that does not know the word gives no answer, and the
  client then has to send nothing. Such a session has a folder of its own, `captures/live/<name>-watch/`, and its media
  lies there in files of at most about 32 MB (one segment more), begun anew every 30 s (every fortieth of the window
  when that is longer). A file goes as soon as nothing in it is within `--live-minutes` any more, whether somebody
  watches or not; inits stay to the end. A session holds at most 4 GiB (or `--max-session-gib` when that is less): then
  the oldest media goes early and the window is shorter. The limits of the disk count what it holds now, not what it
  took. At the end the folder goes with its last reader, at the latest a minute after the end. The operating system
  deletes the media also when the sink is killed (Windows: delete on close, elsewhere the files have no name); what is
  left then, `session.json` with the title and the address and the index, goes at the next start or with
  `streamtap-sink sweep --out <captures>`, which the app runs after it ended the sink. That clears only
  folders that lie in `live` themselves, are no links, are named and marked as such a session, hold nothing else and
  are not locked by a running sink; anything else stays and is named in the output. After a power cut on Windows media
  can be left until that start too. Deleted means deleted, not overwritten. A page that goes back sends its media
  again, and it is taken again. The number of sessions of this kind is not limited, that of the connections is.
- **Live stream:** whoever holds the token can ask for the stream of a running capture (a `control` message, which the
  app sends for a paired program; [`docs/API.md`](../docs/API.md), *Live stream*). A second listener then opens on
  `127.0.0.1` with a port of its own and closes with the last token; no flag binds it to anything else, and phones do
  not reach it. It has tokens of its own (one capture each, ended by a minute without a reader, the end of the capture
  or the pairing), takes only `GET` with an `Authorization` header, a `Host` of this computer and no `Origin`, and
  serves at most 4 readers. The stream is made from the files of the capture (`stream.rs`, `follow.rs`; the order and
  the common init in `streamtap-core`), so a slow reader never holds up the capture, and going back `--live-minutes`
  (1 to 60) takes no disk space. What is not written is not in it: protected media never is.
- **DRM:** a segment that carries protection is not written, nor anything
  after it on that SourceBuffer until a complete, clear init segment arrives.
  Init bytes (an init and its continuation chunks) are scanned for `encv`/
  `enca`/`tenc`/`pssh` (MP4) or the `ContentEncodings`, `ContentEncryption`
  and `ContentEncKeyID` IDs together (WebM): each chunk as it comes, and the
  whole init once more when it is decided, so markers split across appends
  count too. That whole-init scan covers what is held of an init, up to
  4 MiB; chunks of a larger init beyond that are scanned one at a time
  (real inits carry their markers in a `moov` or `Tracks` well below that). An init after a refusal that is still incomplete when it is
  decided (media came, or the connection ended) keeps the track refused.
  Media is only read as structure: a top-level `moov` or `pssh`, sample
  encryption (`senc` or PIFF) or auxiliary info (`saiz`/`saio`, CENC
  without `senc`) in a `moof`; random bytes in media never
  count. The extension does not send protected
  segments in the first place; this is the second line.
- **DRM across reconnects:** a reconnect opens a new session that may never
  see the encrypted init again, and WebM media carries no marker of its own.
  The sink process therefore remembers each refused track by the extension's
  session id (one per MediaSource, the same on every socket) and
  SourceBuffer: on the next connection that track stays refused until a
  complete, clear init is decided, which lifts it for later connections too
  (its first chunk alone does not). The list lives in
  memory (at most 4096 tracks, oldest forgotten first); a client that sends
  no session id gets no such memory.

### Dedupe and parts

- An init appended together with media (video.js VHS) is stored as two rows:
  the init part and the media part. The init part ends at the first media box
  (`styp`, `sidx`, `emsg`, `prft`, `moof`, `mdat`; a `sidx` differs per
  segment and must not make every combined append a new init), but only with
  a box after it that only a media segment has (`styp`, `emsg`, `prft`,
  `moof`, `mdat`; also when it is cut off, or the append ends right after
  it): an init+index range of a single-file stream (`ftyp moov sidx`) stays
  one init. The init is
  decided right there, so the media part never counts as its continuation
  (also without a `tfdt`). Boxes in front of the samples appended without
  them (a media part that ends after its `styp`, or an append of complete
  `styp`/`sidx`/`ssix`/`emsg`/`prft` boxes only; at most 64 KiB, and not
  while an init is still incomplete) are not a row of their own: they go in
  front of the next media append of that SourceBuffer, which also takes
  their append's `tsoSet`. Only the append right after them (`seq` + 1)
  takes them; an init or a missing append in between drops them, and next
  to samples that already fill a message (64 MiB) their bytes are left
  out.
- An init is decided once it is complete: its chunks (an init split across
  appends: chunks the extension flags `initCont`, or untimed chunks while the
  init has no complete `moov` / `Tracks` yet) are held, up to 4 MiB with
  512 bytes counted per chunk for its header, until
  the next media, then compared as a whole. After a complete init an untimed
  chunk (a segment cut inside its `moof`) is media. A chunk that no longer
  fits decides the init on what came so far and is written as its init
  bytes; when that init was a duplicate or a switch back, the chunk and the
  untimed chunks after it are dropped instead.
- A repeated, identical init is skipped. A **different** init (codec or
  quality change, `changeType`) starts a new part file `sbN.p(M+1).bin`; a
  switch **back** to an init seen before continues that earlier part. The
  first init when media came before it (the hook attached late) starts a new
  part too: that media stays alone in part 0. Beyond 64 parts a new init's
  media is skipped until a known init comes back (a page can forge inits).
- A media segment whose (`tfdt`, `timestampOffset`, duration, track ID) was already
  written for that part is skipped (players re-fetch ranges after seeks). The
  offset matters: multi-period DASH and HLS discontinuities restart `tfdt` and
  move the timeline with `timestampOffset` instead. In sequence mode
  (`seqMode`) the browser places media itself and a new period may reuse
  `tfdt` values, so the key there is the payload (hash and length): a
  re-append after a seek is dropped, a new period kept.
- The untimed continuation chunks (no `moof`) of a skipped duplicate are
  skipped too, or they would land as orphan bytes.

## Phones over the tailnet (Tailscale or Headscale)

A phone has no sink. With `--tailnet` the sink on the PC also takes captures from the streamtap add-on on your own
phones, through [Tailscale Serve](https://tailscale.com/kb/1312/serve). Nothing about the bind changes: the sink
still listens on `127.0.0.1` only. `tailscale serve` on the same PC ends TLS for the PC's name in your tailnet and
forwards to that port, so only devices of your tailnet get there, and each of them only as a **paired device with a
key of its own** (the shared token opens nothing on this way). Never use `tailscale funnel` for it: that is the
public internet.

```
tailscale serve --bg 17650                                   # https://<pc>.<tailnet>.ts.net -> 127.0.0.1:17650
'<secret>' | streamtap-sink serve --token-stdin --tailnet <pc>.<tailnet>.ts.net
'<secret>' | streamtap-sink devices pair --token-stdin       # a one-time link, as a QR code
'<secret>' | streamtap-sink devices --token-stdin            # the paired phones
'<secret>' | streamtap-sink devices revoke <id> --token-stdin
```

- `--tailnet <name>` is the PC's name exactly as the tailnet has it (`tailscale status`, MagicDNS): lower case, no
  `https://`, no port; another form is a usage error. The sink then prints a second line with the address and the
  number of paired devices.
- **Which connection is which.** A request Tailscale Serve forwarded carries the tailnet name as `Host` and the
  proxy's `X-Forwarded-*` headers. Such a connection is a device's: its `Origin` must be an extension's
  (`moz-extension://…`, `chrome-extension://…`; a web page open on the phone stops at the handshake with `403`),
  and its first message must be `pair` or `login`. A forwarded request for any other host is refused, also when the
  sink runs without `--tailnet`. Everything else is local and works as before (its `Host` a loopback name with
  the sink's port, exact origin, token). With `--tailnet` the sink looks at the first bytes of every connection
  (the pairing page below); that look, the handshake and the first message share the one deadline of
  `--hello-timeout-secs`, so a client that trickles its request head gets no second one.
- **Pairing** (`devices pair`, asked of the running sink over loopback with the token): a code of 128 bit, good for
  60 seconds and one use, shown as `https://<name>/#streamtap-pair=1&code=…` (the code is in the fragment, which a
  browser sends to no server), as a QR code of that link, and as plain text to type. Scan it with the phone's
  camera and open it in the browser that has the add-on: the sink answers that address with a small page without
  scripts, the add-on takes the code out of the address and asks in its popup; or type the PC's name and the code
  into the popup. The phone sends the code with a name and the public half of an ECDSA P-256 key whose private half
  never leaves it (WebCrypto, non-extractable).
- **The list of devices** is `devices.json` in the capture folder (`--devices <file>` puts it elsewhere): ids,
  names, public keys, times and the id of this sink. Nothing in it is secret. At most 16 devices. A list that cannot
  be read stops the start. The list, the code and the check of the signature are
  [appkit](https://github.com/WKDSteve/appkit)'s, as in the other apps of the family.
- **Login.** Every connection of a phone: `login` with its id, the sink answers with a challenge and its own id,
  the phone signs the challenge together with `https://<name>` and its id, and only then says `hello`. A challenge
  is good for one answer and 60 seconds. The phone compares the sink's id with the one of its pairing first: a
  newly set up PC on the same name gets no signature, the popup asks for a new pairing.
- **Revoking** (`devices revoke <id>`) forgets one device and closes its open connections at once; the others are
  untouched. A lost phone: revoke it here, then remove it from the tailnet (Tailscale: the admin console; Headscale:
  `headscale nodes delete`).
- **Limits per connection.** Before the login a phone may send 4 KiB per message and has `--hello-timeout-secs`
  for pairing or login and `hello` together; at most 10 pairing attempts per minute are looked at. After it the
  limits of every connection apply (`--max-session-gib`, `--idle-timeout-secs`, 64 MiB per message), and one
  connection lasts at most `--tailnet-session-hours` (default 12, up to 168); the add-on then logs in again and the
  capture goes on in a new folder.
- **`--json`** (what the desktop app uses): `devices`, `devices pair` and `devices revoke <id>` print the sink's
  answer as one line of JSON in place of the text; a pairing carries `code`, `tailnet`, `ttl`, its `link` and
  `qr`, the modules of the link's QR code as one string of `1` (dark) and `0` per row, without a quiet zone.
- **Whatever is refused is said to the phone** before the close (`refused` with a reason: `code`, `device`,
  `version`, `busy`, `full`, …), so the popup can show what happened instead of a silent failure.

**Tailscale.** Enable HTTPS certificates for the tailnet once (admin console, DNS); the certificate is Let's
Encrypt's for `<pc>.<tailnet>.ts.net`, so the machine name appears in the public certificate transparency log.
`tailscale serve status` shows what is forwarded, `tailscale serve --https=443 off` ends it. Use the tailnet's
access rules to let only your own phones reach the PC on port 443.

**Headscale** (your own coordination server in place of tailscale.com). The sink and the add-on do not care who
coordinates; two things differ:

- The name is `<pc>.<base_domain>` with the `dns.base_domain` of your Headscale configuration (MagicDNS on), not
  `…ts.net`. That is the value of `--tailnet`.
- `tailscale serve` needs a certificate for that name, and the node gets it through the coordination server
  (`tailscale cert`). Headscale 0.29 (stable when this was written, 2026-11) does not hand one out: `tailscale serve`
  works there with `--http` only, which is plain HTTP inside the tunnel. The add-on speaks `wss://` and nothing else
  (no plain text, no own certificate authority to install), so with such a Headscale this target is not available:
  use the target *a file on this device*. Support for `tailscale cert` (Headscale answers the node's DNS challenge
  through a DNS provider for your own domain) is tracked in
  [headscale#1921](https://github.com/juanfont/headscale/issues/1921) and marked done for a later release; on a
  version that has it, `tailscale serve --bg 17650` and everything above work unchanged. Check with
  `tailscale cert <pc>.<base_domain>` on the PC: when that writes a certificate, Serve can.

## Mux

```
target/release/streamtap-sink mux captures/<dir> [--out file.mp4] [--timeout-secs 3600] [--verbose]
target/release/streamtap-sink replay <recording.streamtap> [--out captures]
```

`replay` reads a recording the extension saved on a phone (target *a file on the device*, see the extension's README)
and writes the capture directory a live connection would have written: the same session code, so DRM is refused,
inits are assembled and duplicates dropped here, not on the phone. The hello's token is not checked (the file is the
person's own). A recording cut short keeps what came before its last whole message; one that does not start with
`STREAMTAP-RECORDING/1` and a hello writes nothing. Then `mux` the directory it names.

Runs `ffmpeg -nostats -loglevel error -f mp4 -protocol_whitelist file [-itsoffset <s>] -i <part> … -map 0 -map 1 … -c copy -movflags +faststart`.

- **ffmpeg and ffprobe as children:** started without a shell, with an
  empty environment plus `PATH`, `PATHEXT`, `SystemRoot`, `windir`, `TEMP`,
  `TMP`, `TMPDIR`, `HOME`, `USERPROFILE`, stdin null and no console window.
  One deadline covers exit and pipes: `ffmpeg -version` 20 s, ffprobe 60 s
  per part, the mux `--timeout-secs` (default 3600); then the child is
  killed. stdout is capped at 64 KiB (more kills the child); stderr is read
  to its end and only its last 64 KiB are kept, so a long mux that logs many
  errors is not killed for it; a failure quotes the last 4 KiB of stderr.
  `mux --verbose` runs ffmpeg with `-loglevel warning` instead of `error`, so
  warnings such as "Non-monotonous DTS" appear in the `ffmpeg reported` tail
  (also bounded; the default stays quiet).
  ffmpeg writes to `out.part.mp4` next to the result and the file is renamed
  to `out.mp4` only when ffmpeg succeeded: a killed or failed mux leaves no
  truncated file and an older result in place. ffmpeg logs errors only,
  and what it reports on success is printed after the run.
- **Version and missing tools:** `mux` first runs `ffmpeg -version` and
  prints the version line (`mux: ffmpeg version …`); without ffmpeg it stops
  before any work with "ffmpeg not found on PATH". A missing ffprobe is a
  warning, said once (also when it exists but cannot be started): the parts are then not checked for decodability and
  are aligned by the capture's own timestamps (without B-frame offsets and
  edit lists). ffprobe timing out on a part is a warning for that part; after 3 timeouts in a row the remaining parts are not probed (one more warning).
- **Exit codes:** `0` ok, `1` file or socket error, `2` usage, `3` the capture
  holds nothing to mux, `4` ffmpeg missing or not startable (a missing ffprobe is only a warning), `5` a tool
  timed out or exceeded its output limit, `6` ffmpeg failed (its stderr tail is
  printed).

- **Inputs are checked and forced:** a part must start like its kind (`ftyp`,
  `moov` or `styp` for MP4, the EBML magic for WebM) and ffmpeg gets the
  demuxer explicitly (`-f mp4` / `-f matroska`) with files only. The bytes come
  from the page; probing would follow whatever they claim to be (an MPD or a
  playlist pulls in other files). A part that fails the check, whose MP4 init
  has no complete `moov`, or in which ffprobe finds no audio or video stream,
  is skipped instead of failing the whole mux.
- **Alignment:** ffmpeg moves every input to start at 0. Each input gets
  `-itsoffset` = its first presentation time (from ffprobe, so B-frame
  composition offsets count) minus the earliest one: a video part that
  starts later (after a quality switch) stays in sync with the audio.
- **Which MediaSource:** one MediaSource is one video. A preroll ad, the next
  video of a single-page app or a hover preview add more to the same
  session; `mux` takes the one with the most bytes and names the others.
- **Which part:** per SourceBuffer the best part with an init segment: first
  those whose bytes fit the media time their segments claim (between 100 B/s
  and 100 MB/s; padded or cut-off parts and inflated durations rank last),
  then the most claimed media time (per track, tracks are not added up), then
  the most bytes. Without durations only the bytes count. Adaptive players often start at a low quality and switch after
  the first segment, so part 0 can be a single segment. When that part
  cannot be muxed (its init is cut, it does not start like media, ffprobe
  cannot decode it, or a fallback part cannot be read), the next one in
  that order is used, which is said; at most 3 after the first, since each try
  may cost a sorted copy and an ffprobe run. The init is checked (complete
  `moov`, starts like media) before anything is sorted, and the sorted copy
  of a part that is left out is removed. A fallback part that fails only
  when the parts are laid out again (see below) is replaced by the next
  candidate of its SourceBuffer (within the same limit of 3 fallbacks); only
  when none is left, the SourceBuffer is left out, which is said.
- **Change of quality:** what the chosen part does not have on the timeline of its SourceBuffer is filled from the
  others, in the order above (`splice` in the core, `join.rs`). Each piece is written with its own init
  (`sbN.joinK.bin`), and ffmpeg's concat demuxer (list `sbN.join.ffconcat`) puts them one after the other with
  `-c copy`: no picture is encoded again, and the file changes its size where the player changed it. mpv follows
  that; a player that reads the picture size only once may scale or stop there. Where two pieces overlap the later one
  counts from its start, as in the browser; up to three pictures right before such a cut can be missing. The files of
  the join are removed after the mux. What was filled is said with its times, and so is every range that was captured
  but is not in the result. Not joined, each with its reason: another codec (`changeType`), sound with other channels
  or another sample rate, WebM, several tracks in one SourceBuffer, segments without a time or duration, a piece that
  does not start with a key frame, more than 200 pieces, and everything when ffprobe is missing. A range nobody
  captured stays a gap.
- **Order:** the sink writes in arrival order. Unless the part already is
  init-first and in timeline order, `mux` writes `sbN.pM.sorted.bin`: the
  init rows first (only its first run of them: an init row after media is a
  stray piece of another copy and left out, which is said), then media
  segments by presentation time (`tfdt` plus
  `timestampOffset` in ticks, computed exactly). Segments moved by a
  `timestampOffset` get their `tfdt` rewritten so the timeline stays
  monotonic; in a SourceBuffer with several tracks each `traf` is moved in
  its own track's timescale (from the init's `tkhd`/`mdhd`). With durations
  on all segments, one that earlier ones fully cover (an LL-HLS full segment
  after its parts) is left out, per track (the track ID of the append's first
  `traf` says which; gaps are reported per track too); partial overlaps are kept and counted (frames
  may repeat there). Without durations that check cannot run, which is
  warned. Without a `tfdt` on every media segment (WebM blocks, continuation
  chunks, a segment cut inside its `moof`) the arrival order is kept. Re-fetches
  cannot be told apart there, except a segment cut before its `tfdt` whose head
  holds the `mfhd`: the sequence number makes it the same bytes only when it is
  the same segment, so it is dropped with the pieces that follow it. The lead of
  a sequence-mode append cut inside its `moof` is read across those pieces.
- **Sequence mode:** `mux` places each append where the browser placed it
  (MSE coded frame processing), per SourceBuffer over all its parts in
  arrival order, so an ABR switch and back keeps one timeline. After the
  player set `timestampOffset` (`tsoSet`, a seek or a resync as Shaka does
  it) the append's first presentation time goes to that offset (its `tfdt`
  plus the first sample's composition offset, minus the edit list's
  `media_time`); otherwise it starts at its `tfdt` plus the
  offset in effect, unless that does not continue within 100 ms of where the
  previous append ended (a discontinuity, a new period restarting `tfdt`):
  then right there, as the browser does, and these are counted. Both are
  only a model of the browser: where the next append saw the browser's own
  `timestampOffset` (it rewrites it when it starts a group, and the hook reads
  it at every append), the append lies at its `tfdt` plus that offset. With
  audio and video in one SourceBuffer, Chromium starts the group at the frame
  first in decode order over both tracks, not at the first `trun`: the model
  was off by up to 77 ms there, and the next append overlapped this one. A seek
  without a set offset therefore plays after what came before it, as in the
  browser; a seek with one keeps its place and its gap is reported. A
  re-appended segment the sink did not store again (same bytes) still holds
  its place: the sink writes an index line that points at the stored copy
  (`mark`), so what follows it continues there; the copy itself plays once,
  at its first place. Moved segments get their `tfdt` rewritten. Edit lists
  with an empty first edit and signed composition offsets in version-0
  `trun` boxes are read as the browser reads them. A segment without `tfdt`, duration or
  timescale ends the group (the next one is not checked against it); a part
  with such a segment keeps its arrival order, which is warned. When a frame
  would decode before 0 (B-frames at a set offset, a negative
  `timestampOffset`), every SourceBuffer is moved later by the same amount,
  which is said, so they stay aligned. Only the parts that are muxed count
  for that amount (not one left out for a missing `moov`, bytes that do not
  start like media, one ffprobe cannot decode, or a fallback that cannot be
  read: then the parts are laid out again without it, until the amount
  holds, which is said); a part whose bytes cannot be moved (WebM,
  several tracks without per-track timescales) is aligned as if they had
  been. Index lines of duplicates (`mark`) never count as bytes, also not
  when picking the main MediaSource. The first append keeps its own time (the browser may start
  it at 0; the alignment between SourceBuffers is relative anyway).
- **Gaps:** ranges skipped by a forward seek are reported. With durations on
  every segment they are exact: a start past the end of everything before it
  by more than 50 ms or 1 % of the typical (lower median) segment duration,
  whichever is larger. Without durations a step well above
  the typical step (the lower median) counts, with an approximate length;
  there, gaps that make up most of the steps (a capture sampled by seeking
  again and again) are not found.
- **Lost inits:** when the extension had to drop an init (its queue was
  full), or a new connection cannot replay one (its kept copy was dropped to
  stay within the kept-init budget, where the tab and frame keeping the most
  lose first, or it could not be kept at all), it takes nothing more of that
  SourceBuffer until the next
  init and sends `initlost`; the sink notes it in `events.jsonl` and `mux` says that
  the media of that SourceBuffer between the lost init and its next init is
  not captured.
- A bad `index.jsonl` line (an interrupted sink) is skipped, not fatal.
- A SourceBuffer without any init segment is skipped (capture started after
  the player had appended it; the extension avoids this by running at
  `document_start`, and resends the init in effect, with its continuation
  chunks, on every new connection).

## Wire format

Each WebSocket **binary** message:

```
u32 little-endian header length | JSON header | payload bytes
```

Headers:

| `type` | fields | payload |
|---|---|---|
| `hello` | `token`, `session`, `url`, `title` | none; must be the first message |
| `segment` | `sb`, `seq`, `ms`, `mime`, `isInit`, `initCont`, `kind`, `tfdt` (number, or decimal string above 2^53), `timescale` (u32), `track` (track ID of the first fragment: the track `tfdt` and `dur` belong to; optional, older extensions send none), `dur` (ticks of the first track), `tso` (seconds), `seqMode`, `tsoSet` (`timestampOffset` set since the previous append that carried samples; an init, boxes in front of samples, a short head or a piece cut inside the head boxes, appended without samples do not use it up; the piece with the `moof`/`mdat` takes it) | the segment bytes exactly as passed to `appendBuffer` |
| `event` | `name` (`endofstream`, `changetype`, `initlost`), `sb` | none |
| `pair` | `v` (1), `code`, `name`, `key` (the public key, SEC1 uncompressed, hex) | none; a phone over the tailnet, in place of `hello` |
| `login` | `v` (1), `device` | none; a paired phone, first message |
| `auth` | `signature` (ECDSA P-256 over SHA-256, r and s, hex) of `appkit-device-login/1\nhttps://<name>\n<device>\n<challenge>` | none; then `hello` without a token |
| `control` | `token`, `op` (`pair`, `devices`, `revoke`, `stream`, `stream-end`), `device` (for `stream` the capture), `client` (the paired program, for `stream` and `stream-end`) | none; the sink's own command line and the desktop app, loopback only |

What the sink says (to a phone and to its command line only) are WebSocket **text** messages, JSON:
`paired` (`device`, `hub`), `challenge` (`hub`, `challenge`), `ok`, `refused` (`reason`), each with `v`.
## Test without a browser

`cargo test --release` runs the unit tests (dedupe, split inits, ABR
switch-back, parts, DRM refusal incl. PIFF, split inits and reconnects,
budgets,
ordering, shifting, overlap, input checks, alignment arguments, printable
output).

With `ffmpeg` in PATH, `cargo test -p streamtap-sink lavfi` makes a short
recording with ffmpeg's test sources, appends it to a running sink fragment
by fragment and compares the captured bytes and the pictures of the muxed
file; without `ffmpeg` it says `SKIP`.

`scripts/test-sink.mjs` does the first half by hand and stays for two uses:
a file of your own, also held open (`--hold`) to watch the app show it live,
and `scripts/test-sink-live.mjs`, which the Windows job of the CI runs with a
checked-in recording because it has no `ffmpeg`. It
splits a fragmented MP4 into init + `moof`/`mdat`
segments and streams them like the extension would, including one duplicate
init and one duplicate media segment:

```
ffmpeg -f lavfi -i testsrc2=size=640x360:rate=25 -f lavfi -i sine=frequency=440:sample_rate=48000 \
  -t 6 -c:v libx264 -g 25 -c:a aac -movflags frag_keyframe+empty_moov+default_base_moof \
  -frag_duration 1000000 test-frag.mp4
node scripts/test-sink.mjs test-frag.mp4 --token <secret>
target/release/streamtap-sink mux captures/<dir>
ffprobe captures/<dir>/out.mp4
```

`scripts/test-sink-link.mjs <file> --token <t> --captures <sink --out dir>`
runs the extension's service-worker link (`extension/src/sink-link.js`) in
Node with a mocked `chrome` against a running sink and checks what the sink
wrote: a reconnect (the second directory starts with the replayed init), a
first socket that fails (the dropped init still arrives), a quality switch
during a reconnect (old init before old media, new init before new media),
a split init (both chunks replayed), and the worker-wide link limit (a
parked 17th port connects once a slot frees up).
Without arguments, `node scripts/test-sink-link.mjs` runs only its mock
scenarios against a fake WebSocket (e.g. inits dropped on an open, a
connecting or a failed socket, lost inits, a port that closes while its
socket connects; the full list is in the script's header comment); they
need no sink.
Both clients send the extension origin (`--origin` to change it).
`../extension/scripts/test-hook.mjs` checks the page hook in Node (DRM
marking and EME stop, inits split anywhere incl. WebM Tracks, no false DRM
from mdat bytes, tap switch, `timestampOffset`, first `tfdt`, 64-bit
`tfdt`, sequence mode, rejected appends, WebM TimecodeScale, corrupt WebM).

Result on 2026-10-30: 8 segments written, 2 duplicates dropped, `mux: ok`,
ffprobe reports h264 640×360 + aac 48 kHz, 6.08 s.

First real-browser run (Chrome, ARD Mediathek, 2026-10-31): one session,
H.264 1280×720 + AAC, 630 s after reordering, full decode without errors.

### Would the app start? (`--check-start`)

`streamtap-app --check-start` answers without a window and without starting the sink: one line of JSON
(`appkit-check-start/1` of appkit) with the checks `config` (`config.json` in the config folder, or
`STREAMTAP_APP_DIR`, reads and is valid; none yet is a first start, and nothing is written), `assets` (the page
the binary embeds), `sink` (`streamtap-sink` beside the app, not started) and `webview2`. Exit `0` when all hold,
`1` when one does not, `2` with other arguments. `testing check-start` of testing.nvim asks it this way for the
apps of `.testing.lua`, with their env; a green line proves no render, the sheets start the real window.

## Hardening: done and deferred

Done: loopback bind, exact origin check in the handshake, token before any
write, hard size limits, bounded tracks and bad messages, atomic
`session.json`, unit tests of the storage and mux logic, workspace lints, no
shell for the ffmpeg child, child-process frame for ffmpeg/ffprobe (deadline,
empty environment, byte limits, exit status and stderr checked), error enum
with one exit code per class, a missing ffprobe is reported, LICENSE.
Not yet (spike): `deny.toml` / `cargo audit` in CI, Windows CI runner, security
tests as raw TCP bytes against the running server,
read and handshake timeouts, the core/sink/testkit split, the Tauri
shell and UI. (The token on the command line is gone for the app: it uses
`--token-stdin`; `--token` stays for manual runs, see above.) The security tests, CI and the split come first, before new
features.

# desktop: streamtap-app

A Tauri 2 desktop app (`crates/streamtap-app`) around the sink. The sink stays
a separate process: the app starts and stops it, reads its capture directory
and runs `streamtap-sink mux` on request. The UI is plain static HTML, CSS and
JS in `crates/streamtap-app/ui/` (no npm, no bundler, no network).

```
cargo run -p streamtap-app            # development (needs the sink built: cargo build --workspace)
..\scripts\build.ps1                  # release build of both exes
target\release\streamtap-app.exe
```

The app finds the sink next to its own exe. A debug build (`cargo run`) also
looks in `target/release` and `target/debug` of the cargo target dir; a
release build never runs a program from another directory. Running it needs WebView2 (part of
Windows 11); building it needs nothing extra.

## Install

Two ways to the same install, one installer. `scripts/build-install.ps1` (repo root) builds
with `scripts/build.ps1`, stages the build in the shape of the release zip
(`scripts/package-release.ps1 -NoZip`) and starts `bin\streamtap-app.exe install` in it; the release zip
(see "Release" below) is installed by the same command, run from the unpacked folder.
`scripts/uninstall.ps1` runs the installed program's `--uninstall`. Run them in a normal, not elevated PowerShell, never from
inside an MSIX-packaged app (a Claude session, a terminal it started): the package's container
redirects `%APPDATA%`, `%LOCALAPPDATA%` and `HKCU`, and everything would land only there. They
refuse when `CLAUDECODE` is set and when the session is elevated (`-AllowElevated`, of the program
`--allow-elevated`, for a build machine); `-BuildOnly` builds anywhere.

The program installs itself: `bin\streamtap-app.exe install` from the
unpacked release (`src/install.rs`, appkit's `appkit-install`) puts the same files, the Start menu
shortcut, with `--desktop-shortcut` a desktop one, and the *Settings > Apps* entry in place, all or
nothing. It takes `--payload`, `--install-dir`, `--start-menu-dir`, `--desktop-dir` and
`--registry-root`, and the `STREAMTAP_*` variables named below. It refuses in a
Claude session, in an elevated one (`--allow-elevated` for a build machine) and while a program runs
from the install folder, and it says when ffmpeg is missing or a browser still starts the host of
another copy. `bin\streamtap-app.exe uninstall` is the same as `--uninstall`. A release build is a window
program: PowerShell waits for it only through a pipe (`| Out-Host`).

**`uninstall --remove-data`** (`src/app_data.rs`) also takes the files the app makes, by name, and says first
which. It ends before anything goes while the app or its sink answers on its port (also one of a checkout: every
copy uses the same folders), and when one of the folders is a link, which it does not follow. The data goes before the
programs, so a step that fails leaves the app there to run it again. The *Settings > Apps* entry never has the switch.

| What | Where | `uninstall` |
|---|---|---|
| `streamtap-app.exe`, `streamtap-sink.exe`, `streamtap-host.exe` | `%LOCALAPPDATA%\streamtap\bin` | removed (also from the root, where the earlier layout had them); `bin` only when empty |
| the extension, unpacked (`manifest.json`, `popup\`, `src\`, `icons\`; no tests, no README) | `%LOCALAPPDATA%\streamtap\extension` | removed with everything in it |
| `LICENSE`, `README.md`, `VERSION` | `%LOCALAPPDATA%\streamtap` | removed; the folder only when nothing else is in it |
| `uninstall.ps1` of an earlier release | `%LOCALAPPDATA%\streamtap` | removed (by the next install too) when its text is one a release had (`src/old_script.rs`); else kept and named |
| Start menu entry `streamtap.lnk` | the user's Start menu programs folder | removed when it starts the installed app |
| *Settings > Apps* entry (runs the installed app as `streamtap-app.exe --uninstall`: it removes the install it lies in, in its own process and with a question in a window; no PowerShell, no console window) | `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\streamtap` | removed last, when its `InstallLocation` is this folder |
| browser registrations (`NativeMessagingHosts`) | written by the app, not by the install | removed when the manifest names a host in the install folder; another copy's stays, except with `--remove-data` when its manifest lies in the settings folder |
| settings, token, pairings, host manifests | `%APPDATA%\io.github.wkdsteve.streamtap` | kept; `--remove-data` removes `config.json`, `pairings.json`, `bridge.json`, `api.json`, `api-secret.json`, `devices.json` and `native-messaging\*.json` |
| WebView cache | `%LOCALAPPDATA%\io.github.wkdsteve.streamtap\EBWebView` | kept; `--remove-data` removes it |
| captures (default `captures\` in the settings folder) | wherever you set them | never touched |

The programs live in `bin\` (the layout the hub of the desktop apps looks for); the app finds the sink
and the host next to itself. An install of the earlier layout (programs directly in the install
folder) is moved to `bin\` by the next install, which names a browser that still starts the old host.
The install refuses a folder that is not the shape of a release (a foreign file at its top or in
`bin\`, a missing program, a `VERSION` that is no version) before it writes anything.

Install and uninstall refuse while `streamtap-app`, `-sink` or `-host` runs from the install
folder and name the program (`build.ps1` does the same for the checkout); the files are
first all copied to `.new`, then each old one is renamed to `.old` and its `.new` takes
its place. A copy or a rename that fails puts back what was swapped, so the install is
never a mix of an old and a new program; a file the new release no longer has in `extension\`
is removed after a successful swap; the uninstall also removes `.new` and `.old`
files left behind. There is one *Settings > Apps* entry: an install into another folder
takes it over and names the install that lost it (its files stay). A file the uninstall cannot remove
is an error, and the
*Settings > Apps* entry then stays for the next run. An empty install folder that cannot
go (a terminal whose current folder it is) stays with a note, the entry goes anyway.

**Extension.** Chrome loads it unpacked only (no store): `chrome://extensions`, *Developer mode*,
*Load unpacked*, `%LOCALAPPDATA%\streamtap\extension` (the install ends by naming that folder).
The extension id stays the same (the manifest carries the public key), so the host's
`allowed_origins` fits. After an update press *Reload* on its card.

**ffmpeg** is a prerequisite and not part of the install (`scoop install ffmpeg` or ffmpeg on the
`PATH`); the install says when it finds none, and the app shows "ffmpeg not found".

**Browsers after an install.** The app owns the registration (manifest, key,
rollback; see "Connect browser"), so the install does not write it. A browser
registered from the checkout keeps starting `desktop\target\release\streamtap-host.exe`;
the install lists such browsers. Open the installed app from the Start menu,
*Connect browser*: it shows them as "registered for another location" (a manifest
that names another copy's host counts as stale), and *Register again* points them at
the installed host. (A non-interactive re-register flag in the app was not added: the
browser keeps working with the checkout's host until you press the button, and the
registration code stays in one place.)

A wrong `--install-dir` costs nothing: the install refuses a folder that holds files and no streamtap
install (no streamtap program, no `VERSION` with the `uninstall.ps1` of an earlier release). The uninstall
always takes the folder the program lies in, and refuses one without a `VERSION`.

Places for tests: `--install-dir`, `--start-menu-dir`, `--desktop-dir`, `--registry-root` (the key that stands
for `HKCU\Software`, below which the uninstall entry is written and the browser keys are
read), and with `--remove-data` also `--data-dir`, `--local-data-dir`; each defaults to
`STREAMTAP_INSTALL_DIR`, `STREAMTAP_START_MENU_DIR`, `STREAMTAP_DESKTOP_DIR`, `STREAMTAP_REGISTRY_ROOT`,
`STREAMTAP_DATA_DIR`, `STREAMTAP_LOCAL_DATA_DIR` before the real place.
The app itself takes `STREAMTAP_APP_DIR` (as the host does): its settings, bridge and pairings go there and its data
(the default captures folder) to its `data` folder, instead of `%APPDATA%` and `%LOCALAPPDATA%`; the test sheet
`TESTS/sheets/open-folder.sheet.lua` runs the app that way against a folder of its own.
`build-install.ps1 -BuildDir <dir>` installs prebuilt exes without building;
`streamtap-app.exe install --payload <dir>` installs a staged or unpacked release folder. The tests of the
crate install stand-ins into temp folders and write no registry; the whole way with the real app, a temp
folder and a throw-away registry root is `scripts/test-release.ps1 -AppExe` (CI, job `rust`).

### Release

A release is a **zip whose program installs itself, not a setup.exe** (an unsigned setup is stopped by
SmartScreen like the programs, and the program already does the per-user install). No script is in it: one would need
the execution policy turned off, which an endpoint protection reads as an attack.
`scripts/package-release.ps1` packs `streamtap-<version>-x86_64-pc-windows-msvc.zip` from built
programs (`-BuildDir`, default `desktop\target\release`; it builds nothing unless `-Build`): `bin\` with
the three programs, `extension\`, `LICENSE`, `README.md` (how to
install) and `VERSION`. The zip is reproducible (sorted entries, fixed timestamp): the same programs
give the same bytes when the same PowerShell/.NET packs them (the compressed bytes depend on the
runtime's deflate, so Windows PowerShell 5.1 and PowerShell 7 give different zips with the same
content). A `SHA256SUMS` with one line per zip of that folder is written next to it, and the version
must be the one of `streamtap-app/Cargo.toml`, `tauri.conf.json`, `streamtap-sink` and `streamtap-host`.
The script packs what is in the build folder and does not know whether it is fresh: build first. `-Rolling -Sha <commit>` packs the rolling build: the fixed name
`streamtap-windows-x86_64.zip` and the version label `<version>+<short commit>`.

`.github/workflows/release.yml` (tag `v*`): checks that the tag is the version of `Cargo.toml` and
`tauri.conf.json`, the commit is on `main`, its CI run is green and the release is not published
already; builds; packs; runs `scripts/test-release.ps1` on the zip; and makes a **draft** release
with the zip and `SHA256SUMS` through the publish action of appkit's release-kit. It never publishes;
a person opens the draft, installs from it and publishes it. `.github/workflows/rolling.yml`:
after a green `ci` on `main` the pre-release `latest` gets the zip of that commit (the tip of
`main` only) and `SHA256SUMS`, replaced each time. A newer build cancels an older one, but a running
publish is never cancelled (it would leave `latest` without a file); a publish that waited behind a newer one
publishes nothing when `main` has moved on. Both run on the self-hosted Windows runner
(the author's choice). The kit's own stamped `install.ps1` is not used (it is for a single program
or a setup). streamtap has no appkit crate,
so `tools/check-workflows.py` (CI, job `hygiene`; `--online` asks GitHub whether each action's tag
still names the pinned commit) takes the place of `check-appkit-pin.py`: every action is pinned by
a full commit with its tag in a comment (NREL-03), all of the kit's actions by the same one, every
job on `[self-hosted, windows]`, no pull request trigger, and a release stays a draft (NREL-07).
`scripts/test-release.ps1` (CI, job `scripts`) packs stand-in programs and checks the zip's contents
(no tests, no keys, no README of the extension), checksums, reproducibility, the refusals (wrong
version, rolling without a commit, a key file or a file of an unexpected type in the extension, a
manifest naming a missing file); with `-AppExe` or `-BuildDir` the unpacked zip then installs itself into temp
places, over an older install, and is removed again, with and without the data.

What it does:

- **Header:** sink state (stopped, running, crashed with its exit code), a
  Start/Stop button, and a Settings panel with port, captures folder, the
  token (masked, Show, Copy, New token), whether ffmpeg is on `PATH` and which
  sink exe is used. Paste port and token into the extension popup. Settings
  are locked while the sink runs. They live in `config.json` in the app config
  dir (`%APPDATA%\io.github.wkdsteve.streamtap`); the token is generated on
  first run. A config that does not parse is not overwritten: defaults run and
  the UI says so. When other accounts may read `config.json`, the panel warns
  (see Security).
- **Appearance** (in Settings): language *System* (default; German when the
  webview's language starts with `de`, else English), *Deutsch* or *English*,
  and theme *System* (default; follows the Windows light/dark mode live),
  *Light* or *Dark*. A change applies at once, without a reload and without
  losing open panels, open SourceBuffer tables, the pairing prompt or the delete
  dialog, and also while the sink runs (it is saved by its own command,
  `save_ui_prefs`, which accepts exactly `system`/`de`/`en` and
  `system`/`light`/`dark`). Both are stored as `language` and `theme` in
  `config.json`; a config without them (older app) loads with *System*, an
  unknown value there falls back to *System* without failing the rest of the
  file. While the stored config is unusable (see above) the choice applies to
  the running app only and is not written. All texts of the UI are translated
  (`ui/i18n.js`, both languages side by side per text, no dependency); error
  texts that come from the app's Rust side (failed commands, config, registry
  and bridge errors, the ffmpeg output) stay English, and page titles and URLs
  are shown as the page sent them. Mux failures carry a stable `reason` key next
  to the English `meaning`, so the UI shows the exit code's meaning in the
  chosen language.
- **Captures:** every capture directory in the captures folder (named like the
  sink names them, `<unix seconds>_<session>[-n]`; other folders are ignored),
  newest first, refreshed
  every 2 s: title, page host, start time, duration, size, segments,
  SourceBuffers (kind, MIME, size), and badges: `live` (the connection that
  writes the capture is open; exact, a paused video stays `live`, see
  "Connection state"), `DRM refused` (see below), `muxed` (an
  `out.mp4` exists). `index.jsonl` is read incrementally (only the lines
  appended since the last poll).
- **Per capture:** Mux (runs `streamtap-sink mux <dir>`, shows running, ok or
  failed with the exit code's meaning (0..6, as in the Mux section) and the last
  4 KiB of stderr), Open result (the default player), Open in takt (says what is
  missing when takt is not installed or cannot play files; streamtap installs
  nothing), Open folder, Delete (asks first).
- **Empty and error states** say what to do: sink stopped, waiting for the
  extension (copy the token, set it in the popup), sink missing, ffmpeg
  missing, sink crashed (often the port is taken), captures folder unreadable.
- **DRM badge:** the sink only logs refusals to stderr. The app reads that log
  and writes `app-drm.flag` into the capture, so the badge survives a restart.
  A refusal logged before the app started the sink is not seen.

Security:

- The webview may call the app's own twenty-two commands and nothing else
  (`build.rs` + `capabilities/main.json`; no fs, shell or opener plugin). CSP is
  `default-src 'none'` with scripts, styles and images from the app only and
  IPC as the one connection; the UI sets every disk or page string with
  `textContent`; titles and URLs from the page are also cut to a bounded
  length and stripped of control and bidirectional characters on the Rust side.
- Commands take a capture **id** (the directory name), never a path. An id has
  the sink's shape `<digits>_<[A-Za-z0-9_-]>`, so an ordinary subfolder
  (`src`, `Documents`) of a captures folder that was pointed at the wrong place
  is no capture and cannot be deleted; it is joined to the
  captures folder, must be a real directory (no symlink or junction) and its
  canonical form must lie directly inside the canonical captures folder.
  Delete additionally refuses a live capture or one that is being muxed.
- Children are started without a shell and, on Windows, without a console
  window (`CREATE_NO_WINDOW`). Open result / Open folder start no program on
  Windows: the app asks the shell in its own process, on the window's main
  thread, which has COM and a message loop (`ShellExecuteExW`, a folder through
  `SHOpenFolderAndSelectItems`); on macOS and Linux `open` /
  `xdg-open` gets the path as one argument. Open in takt starts `takt-player.exe` from
  takt's own install folder with the file as one argument. The sink binds
  127.0.0.1 only (its own rule).
- The token is random per install (std `RandomState`, seeded by the OS, mixed
  with time and pid) and is never logged (sink output is scrubbed of it). The
  app starts the sink as `serve --token-stdin --port <p> --out <dir>`, writes
  the token and a line break into the child's stdin and closes it, at every
  start and at the restart after a revoke; nothing token-related is on the
  command line. A sink that cannot take it is ended and the start fails.
- In the app the token (and the browser bridge key) is a `Token` type without
  `PartialEq`, whose `Debug` prints `Token(hidden)`. The app compares neither:
  the sink checks its token itself (in constant time), and the bridge key is
  proved with an HMAC (below). `config.json` keeps the token as a plain string
  under `token`, as before.
- `config.json` gets no ACL of its own: the rights of the user profile on
  `%APPDATA%` (you, SYSTEM, Administrators) are enough. At every start the app
  reads the file's DACL and checks that none of the broad groups *Everyone*
  (`S-1-1-0`), *Users* (`S-1-5-32-545`), *Authenticated Users* (`S-1-5-11`),
  *Interactive* (`S-1-5-4`), *Local* (`S-1-2-0`), *Guests* (`S-1-5-32-546`),
  *Domain Users* of any domain (`S-1-5-21-…-513`; without a domain the
  machine's *None* group, which holds every local account) or *All Application
  Packages* (`S-1-15-2-1`)
  may read it: an allow entry that grants reading the data, changing the DACL
  or taking ownership (the last two let the group grant itself reading;
  generic rights count by what they stand for), unless a deny of exactly that
  right for the group or for Everyone came before it. No DACL and a NULL DACL
  (`D:NO_ACCESS_CONTROL`) both mean everyone; group membership beyond that is
  not resolved, so the check errs on the side of a warning. If one may, the Settings panel shows a warning naming the groups
  (translated) and the app logs it (the sink output panel until the next sink
  start, and stderr); the fix is to remove those entries under *Properties >
  Security* of the file or its folder and restart the app. A DACL that cannot
  be read gives a warning as well. The check uses the `windows-permissions`
  crate (MIT, a safe wrapper), so the workspace stays free of `unsafe`. It has
  been unmaintained since about 2020, stays on purpose and is looked at again by
  2027-05: the check is a warning and no protection, no advisory is known, a
  panic on broken security data is caught (the UI says "not checked"), and the
  alternatives are `unsafe` in this workspace (`windows`) or another unmaintained
  wrapper (`windows-acl`). It is the only reason `winapi` is in the tree.

- **Connection state:** the sink writes `"state":"open"` and its own `sink_pid`
  into `session.json` when a connection starts and rewrites it atomically with
  `"state":"ended"` and `"ended"` (unix seconds) when the connection is over
  (end of stream, closed socket, write error, even a panic: it runs in `Drop`).
  The app lists a capture as `live` only while it is `open`, written by the
  sink process the app runs (`sink_pid`) and that sink is running. A sink that
  was killed hard cannot write the end; its captures stay `open` on disk but
  are not live, because that process is gone. Windows reuses process ids, so a
  capture must also have begun after the app started the sink it belongs to
  (`started` is not older than that start). When the rename that writes the end
  fails (a virus scanner holding the file), it is tried again and then
  replaced in place: not atomic, but the capture is not left `open`. Captures of older sinks have no
  `state`: for those the app keeps the old rule (live = the sink runs and wrote
  into the capture within 10 s). Readers that do not know the fields ignore them.
- **Children die with the app:** on Windows the app puts the sink and every
  mux (with the ffmpeg it starts) into a job object with kill-on-close
  (`win32job` crate, a safe wrapper; this crate stays `unsafe`-free). Windows
  ends them when the app exits, also when the app is killed hard
  (Task Manager, crash). On a normal exit the app stops the sink and aborts
  running muxes: the process tree is killed and the half-written
  `out.part.mp4` is removed (a mux killed by the OS after a hard kill of the
  app cannot clean it up; the next mux overwrites it). If the job cannot be set
  up, the sink log says so (for a mux too, with the capture's id). Other platforms have no such guard (Windows-only
  for now).

## Phones (the sink through the tailnet)

The header's **Phones** panel is the app's side of
[Phones over the tailnet](#phones-over-the-tailnet-tailscale-or-headscale): it starts the sink with `--tailnet`,
shows a phone's pairing code and lists and revokes the paired phones. The sink does the work; the app asks it,
in its own process: a WebSocket to the sink on loopback with the extension's origin and one `control` message with
the token, as `streamtap-sink devices` does (no child process per question). The QR code of the link is made by the
app.

- **Name of this PC in the tailnet** (`tailnet` in `config.json`; absent while empty, the default): a plain host name, lower case,
  no `https://`, no port (`pc.example.ts.net`; with Headscale `pc.<base_domain>`). A pasted address is cut down to
  it; anything else is refused. Like port and folder it can only change while the sink is stopped. With a name
  the app starts the sink with `--tailnet <name> --devices <settings folder>\devices.json`, so the list of paired
  phones lies with the app's settings and not among the captures (`uninstall --remove-data` removes it).
  Without a name nothing changes: no phone gets in. A phone is paired for the name it was paired under: after
  a change of the name the phones pair again.
- **Tailscale Serve is yours to start.** The panel shows the command for the port in use
  (`tailscale serve --bg <port>`) with a Copy button, and says never to use `tailscale funnel`. The app starts no
  program of Tailscale and reads nothing from it; whether Serve runs shows on the phone (its popup says when the PC
  does not answer). What Headscale needs is said in the section linked above.
- **Show pairing code** (while the sink runs): the app runs `streamtap-sink devices pair --json`, which asks the
  running sink over loopback; the token goes to that child's stdin, never into a command line. The panel shows the
  link as a QR code (dark on light in both themes), the PC, the code and the link as text, and until when it is
  good (one minute, one phone). The code leaves the page when a phone paired with it (the panel says which), when
  the minute is over, when you hide it or close the panel, and when the sink stops. It is never copied to the
  clipboard and never written to the log.
- **Paired phones**: name (the phone chose it; shown as text, one line, at most 60 characters), the start of its
  id, whether it is connected now, when it was paired and last used. The list is read when the panel opens, on
  *Refresh*, every two seconds while a code is on show and every ten otherwise; it is only known while the sink
  runs, and the panel says so instead of showing an empty list.
- **Revoke** asks first and then revokes that one phone (`devices revoke <id> --json`): the sink forgets it and
  closes its connections at once. Nothing else changes: no new token, no restart, the other phones and the paired
  browsers stay. (Revoking a *browser* still gives the sink a new token and restarts it; the phones then log in
  again by themselves, their captures in progress continue in a new folder.)
- **When the sink cannot be asked** (it stopped, it does not answer within 15 s, its answer is not what the app
  expects) the panel says why, in place of the hint, and shows no code. What the sink answers is read up to 64 KiB
  and checked field by field (ids, the code, a square QR code of at most 177 modules); the pairing link is put
  together by the app from the checked parts.

The commands behind it are `phone_pair`, `phone_devices` and `phone_revoke`; `save_settings` takes the name.

## Connect browser (native messaging)

Instead of copying port and token into the extension popup, the app pairs with
the extension. Three parts:

- **`streamtap-host`** (`crates/streamtap-host`, its own small crate) is the
  native messaging host the browser starts. It is a separate console program,
  not the app with a flag, on purpose: the browser starts it on every
  `connectNative`, so it must start in milliseconds and without a webview; a
  Windows GUI-subsystem exe (the app) has no reliable stdio for the pipes; and
  it depends on `serde` and, for the bridge's handshake, on `hmac`, `sha2` and
  `getrandom` only. It speaks the browser's framing on stdin and
  stdout (4 byte little-endian length + JSON) and a line protocol over a
  loopback socket to the app. The host knows **no secret of the sink** (only the
  bridge key, see below): it checks the origin
  the browser passes (only `chrome-extension://oggpddakdbffbjhkjmcakidgmhpgakia/`,
  else it answers `origin-not-allowed` and exits), forwards the extension's
  messages and hands the app's answers back. Port and token come only from the
  app, after you approved. (The task text said the host reads them from the app
  config; the app sends them instead, so that the approval is enforced in one
  place, the app, and the host needs no knowledge of the config file.)
- **The bridge** (`hub.rs`): when the app starts it listens on a random
  `127.0.0.1` port and writes `{"port":n,"key":"<64 hex>"}` into `bridge.json` in
  its config dir (`%APPDATA%\io.github.wkdsteve.streamtap`; temporary file and
  rename; removed on exit). The key is new at every app start (the same
  generator as the sink token). A host finds the app there, and **both ends
  prove the key to each other before anything else is said; the key itself
  never crosses the socket** (`streamtap-host/src/auth.rs`):

  ```
  host -> app   streamtap-bridge/2 <host nonce>
  app  -> host  <app nonce> <HMAC-SHA256(key, "streamtap-bridge/2\napp\n<host nonce>\n<app nonce>")>
  host -> app   <HMAC-SHA256(key, "streamtap-bridge/2\nhost\n<host nonce>\n<app nonce>")>
  ```

  Nonces are 32 bytes from the system's random source, new for every
  connection; nonces and proofs are 64 lower-case hex digits, one line each. The
  role is part of what is signed, so neither proof can be sent back as the
  other, and each proof covers the nonce of the end that checks it, so an answer
  recorded earlier proves nothing. Proofs are compared in constant time. The
  host checks the app's proof **before** it sends its own; both ends read at
  most 131 bytes per line and allow 2 s for the whole handshake (a peer that
  trickles in a byte now and then is cut off as well). The app
  closes a connection without the host's proof before it takes one of the 16
  connection slots or can raise a pairing prompt. So only a process that can
  read the app's config directory can talk to the bridge at all, in either
  direction: when the app is gone and `bridge.json` stayed behind (a crash),
  another process that listens on the old port is sent one random nonce and
  nothing else, cannot answer it, and nothing it says reaches the extension.
  Without the file, the app or its proof, the extension is told
  `app-not-running`. Host and app ship together; an older host that still sends
  the key as its first line is turned away (update both).
- **Registration** (`registration.rs`): the *Connect browser* panel registers or
  removes the host for Chrome, Edge or Brave. That writes a manifest
  (`native-messaging/<browser>.json` in the config dir; `name`, `path` of
  `streamtap-host.exe` next to the app, `type: stdio`, `allowed_origins` with
  exactly the extension's origin, no wildcard) and points
  `HKCU\Software\<vendor>\<browser>\NativeMessagingHosts\io.github.wkdsteve.streamtap`
  at it (Chrome `Google\Chrome`, Edge `Microsoft\Edge`, Brave
  `BraveSoftware\Brave-Browser`). Per user, no administrator rights. Remove deletes
  key and manifest. The manifest is written to a temporary file and renamed before
  the key is set; when the key cannot be written, an earlier manifest is put back
  as it was (a working registration stays working). The host path is written in
  plain form (`\\?\C:\...` becomes `C:\...`, `\\?\UNC\server\share\...` becomes
  `\\server\share\...`), so the app may also live on a network share. A key that points elsewhere (an older install) shows as
  "registered for another location" with *Register again*. The registry access is
  the `winreg` crate (MIT, already in the tree through Tauri's build tooling)
  behind a trait: the tests use a fake, and one test uses a throw-away key under
  `HKCU\Software\streamtap-test-<pid>` that it removes, never the browsers' keys.
A key and manifest that are the app's but whose manifest names another host than
the one next to the running app (the checkout's, after an install) count as
"registered for another location" too.
  Start the app from Explorer or the Start menu when you register: an app
  launched by a packaged (MSIX) program, such as a terminal or agent inside
  one, inherits its container, and its HKCU key, manifest and `bridge.json`
  then exist only inside that package (`%LOCALAPPDATA%\Packages\<package>\LocalCache`,
  private registry hive). The app shows "registered", but the browser finds no
  host and never starts it (popup: "the connector is not registered"). The app
  notices such a start (`src/container.rs`: a marker file in `%APPDATA%` that
  turns up in the store of a package) and says so in *Connect browser*, with the
  package's name.

Pairing: the extension connects and says hello (a random instance id it keeps per
browser profile, the browser it believes it is, its version). The app shows
*"Chrome (profile abcd1234) wants to pair"* with Approve and Deny. Only after
Approve it sends `credentials` (port and token) and the extension stores them. An
approval is kept in `pairings.json` (origin + instance, at most 32), so the same
profile pairs without a prompt next time and another profile asks again; the panel
lists the approvals and *Revoke* removes one after a confirmation (the extension is
told, drops the credentials it had been given and stops). Revoking also gives the
sink a **new token** (the same generator as *New token*), saves it and pushes it to
every browser that is still approved and connected; the revoked one was closed first
and gets nothing, so a copy it kept is useless at once. A running sink is restarted
with the new token, which ends captures in progress (the confirmation says so). A
browser set up by hand in the popup needs the new token there; the Settings panel
reads the token again after every revoke (also one that reports an error), so *Show*
and *Copy* give the new one. A new token or port
(Settings) is pushed to paired browsers. The browser name is what the extension reports (Edge and
Chrome are told apart by the browser's brands; Brave usually looks like Chrome); the
profile is the instance id, not the profile's name, which the protocol does not
show. An unknown origin is refused by the host and again by the app. A pairing the
user denies is asked again at the earliest after ten minutes (the extension's
rule) unless the user presses *pair now* in the popup.

Tabs: a paired and connected browser reports the tabs that hold a MediaSource
(title, host, icon, DRM flag, whether it is captured). The panel lists them with
*Capture* / *Stop*. Capture asks the extension to tap exactly that tab and reload it
once (a running stream has already appended its init segment); it needs a running
sink. *Watch only* does the same without keeping anything: the capture is listed while it runs, with what it
has on the disk now, and has nothing to mux, open or delete (see "Only watched" under the sink above). It is
offered when the extension knows it; when the sink does not confirm that it keeps nothing, nothing is sent and the
tab says so. What was only watched cannot be kept afterwards.
A paired browser taps only chosen tabs; a browser set up by hand in the
popup taps every tab as before. No page previews: a screenshot of a tab needs
host access to all sites (or a click on the extension for that tab), which the
extension does not ask for; the icon comes from the browser's favicon service.

Schema and bounds (`proto.rs`, `framing.rs`): every message has `t` and `v: 1`,
unknown fields and types are refused; 512 KiB at most from the extension (16 KiB
to it), 32 tabs, titles cut to 200 characters with control and direction-override
characters removed, hosts only host-name characters, icons only small
`data:image/...;base64,` URLs whose bytes begin like the claimed type. A frame that
declares more than the limit is refused before anything is read. The token is
never printed (the `Token` type's `Debug` hides it; the tests check it).

Tests: schema and framing (unit), the handshake (a proof holds for its key, role
and nonces only; a listener without the key gets one nonce and no line more), the
host against a fake app on a real socket and against a stranger on the old port
of an app that is gone (whatever it answers, also the app's answer from an earlier
connection: no key, no proof and no hello reach it, and its forged credentials do
not reach the extension), the bridge (silent connections, the key itself as the old
protocol sent it, a wrong proof, the app's own proof sent back and a proof of
another connection get no slot and no prompt; a handshake trickled in byte by byte
is cut off after 2 s; a new key per start), the hub (pending gets no credentials,
deny, remember, revoke, tap only for reported tabs, foreign origin, bounds), revoke
with token rotation (the revoked browser gets nothing, the others the new token, the
config is saved, a running real sink is restarted), the registry logic against a
fake (a failed register keeps a working registration; verbatim UNC paths), the
approvals file, and an end-to-end test that starts the real `streamtap-host.exe`
against the real bridge (also with a wrong key in `bridge.json`: that host is told
`app-not-running`, the app shows no prompt).

Limits: a browser or profile is identified by the random id the extension
generated, which the extension itself claims (any process of your user that can
read the app's config directory could claim another; you still approve every new
one, and such a process could read `config.json` anyway). A process that cannot
read `bridge.json` gets no slot and no prompt, and is not taken for the app by a
host; one that only opens connections without sending anything, or only a byte now
and then, holds a thread for 2 s each, not a slot. The handshake does not tell the
two ends which program the other is: a process of your user that reads
`bridge.json` can still play either side (it could read `config.json` as well).
The hand run in a real
Chrome is still to do (see the task); Firefox is out of scope.

Limits: a hard kill of the app leaves a stale `out.part.mp4` in a capture
whose mux was running (harmless, replaced by the next mux).

Checks in CI and locally: the unit tests cover the capture scanner (incremental
index reading, partial lines, replaced files, state flags), id and path
validation (traversal, separators, drive syntax, junction), settings and token,
DRM line parsing, exit-code mapping and the log scrubbing. Two tests start the
real sink: one sends an encrypted init (`encv`/`tenc`/`pssh`) over a
WebSocket and checks that the app's scanner flags the capture `DRM refused`
and that `live` ends with the connection; the other kills an owner process and
checks that its job-tied child is gone. `cargo deny` checks the Windows target
graph only (`targets` in `deny.toml`). `node desktop/scripts/test-app-ui.mjs`
checks the UI without a webview: both language tables have the same keys and
placeholders, every key `index.html` and its scripts use exists, and both themes
in `style.css` keep WCAG contrast (4.5:1 for text, 3:1 for focus ring and
status dot) for every colour pair the UI uses; then it runs the scripts against a
fake DOM and fake commands and checks that after a revoke (also one that fails
after the token changed) the token field and *Copy* give the new token, and
that the Settings panel shows the translated `config.json` access warning (or
none). The access decision is unit-tested on made-up DACLs (profile default,
each broad group with each read right, rights without reading, inherit-only and
audit entries, deny order, denies bit by bit, change-DACL and take-ownership
rights, no DACL); one test reads the real DACL of a temp file and finds
Everyone after `icacls /grant *S-1-1-0:(R)`, another gives a temp file a real
NULL DACL and gets all three groups. The token handover
is covered by the sink's stdin tests (first line, CRLF, BOM, EOF, 4 KiB bound
(also with a BOM, a cut line is refused),
blank, non-UTF-8, read error, `--token` and `--token-stdin` together, no read
of stdin before the other flags are checked) and by the end-to-end tests,
which start the real sink with `--token-stdin` and send it a `hello` with the
token.

Linux and macOS: the project is Windows-only for now and has no Linux CI.
`cargo deny` checks the Windows graph only (`targets` in `deny.toml`);
`cargo audit` scans the whole `Cargo.lock`, the Linux backend of Tauri
included, and needs no ignore. A Linux build needs a decision first.

**Source policy.** *Settings*, *Sources* shows the extension's
[source policy](../extension/README.md#source-policy) for each connected paired
browser: on or off, one switch per locked group, own servers and learning
platforms. The settings stay in the extension, one set per browser profile; the app
asks for them (`sources` with `set: null`) after the approval and sends a changed set
(`set: {on, unlocked, own, learning}`), and the extension answers both, and every
change in its popup, with what it holds. It says nothing about the policy before the
app asked, so an older app is not surprised by a message it would refuse; an older
extension ignores the question, and the panel says so. Hosts are cleaned as in the
popup; a line that is no host name is named and nothing is sent. The hosts of one
change must fit in the 16 KiB the host passes to the extension. The tab list
carries group and state of each tab: the app refuses to capture a locked one, and a
tab that was chosen before its group was locked says that nothing is copied. There is
no field for DRM.
