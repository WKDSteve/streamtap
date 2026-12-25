# The capture API

How another program on the same computer finds, starts, stops and follows captures: a player, a script, another app.
The desktop app (`streamtap-app`) answers while it runs. This page is all a program needs to know; the example client
([`streamtap-testkit/src/api.rs`](../desktop/crates/streamtap-testkit/src/api.rs)) was written from it alone.

The link between the browser extension and the sink is internal and not part of this.

## Transport

- A TCP socket on `127.0.0.1`. The app listens on the loopback interface only; there is no setting that opens it to
  another computer.
- One JSON object per line, UTF-8, ended by `\n`. A line of a program holds at most 4096 bytes; the app's lines are as
  long as the lists in them.
- The port and a key are in `api.json` in the app's config directory
  (`%APPDATA%\io.github.wkdsteve.streamtap` on Windows): `{"port":52311,"key":"<64 hex digits>"}`. Both are new at
  each start of the app. No file means that the app does not run (or was killed: then nobody proves the key there).
- At most 8 connections at once; one more is closed without a word. At most 3 of them may still be in the handshake
  (it has 5 seconds): a connection that has not proved the key or a token yet is closed at once when 3 others are
  still in it, so a program without the key cannot take the places of paired ones. What stays: someone on this
  computer who connects again and again can keep the handshake window full and so delay a program that connects at
  that moment (it connects again); connections that are already proved are not touched. The key in `api.json` is
  what keeps others out of the app, not this limit.

Why a socket and not a named pipe or a Unix socket: every language has it, it is the same on all systems, and the app
already talks to the extension's host that way. A web page cannot use it: the first line has to be the `hello` below,
and the first line of a browser is an HTTP request. What a pipe would add, that only the same user can connect, comes
from the proof of a key that only this user can read.

## Handshake

Both ends prove that they know a secret, and neither sends it. The secret is the program's token, or, while it has
none, the key of `api.json`.

```json
{"t":"hello","versions":[1],"nonce":"1111111111111111111111111111111111111111111111111111111111111111","client":"9f86d081884c7d659a2feaa0c55ad015"}
```

`nonce` is 32 random bytes in lower-case hex, new for every connection. `client` is the id from the pairing; leave it
out while there is none. The app answers:

```json
{"t":"hello","versions":[1],"version":1,"app":"0.1.0","capabilities":["sessions","control","events","captures","live","watch-only"],"nonce":"2222222222222222222222222222222222222222222222222222222222222222","proof":"<64 hex digits>"}
```

A proof is the HMAC-SHA256, in lower-case hex, with the secret (its text as it stands, not decoded) as the key over
these four lines, joined by `\n` without one at the end:

```text
streamtap-api/1
<role: "app" in the app's proof, "program" in yours>
<nonce of the program>
<nonce of the app>
```

Check the app's proof first. When it does not fit, do not go on: something else listens on that port, or the pairing
was revoked and the app proves the key instead of the token (then pair again). Then send yours, either with the token:

```json
{"t":"auth","proof":"<64 hex digits>"}
```

which is answered with `{"t":"ready"}`, or with the key to be paired. The whole handshake has 5 seconds.

Until the proof the app says nothing but its `hello`. Whatever is wrong (a line it does not know, a wrong proof, an
unknown id) ends the connection without a reason.

## Pairing

```json
{"t":"pair","name":"my player","proof":"<64 hex digits>"}
```

`name` is what the user decides on: 1 to 40 ASCII letters, digits, spaces, `.`, `_` or `-`. The app answers
`{"t":"pending"}` and asks the user under *Connect browser*, where the program is shown with the mark `(API)`. Then
one of these comes, and the connection ends:

| Message | Meaning |
|---|---|
| `{"t":"paired","client":"<32 hex digits>","token":"<64 hex digits>"}` | Keep both where only the user can read them, and connect anew with them. The token is sent this once. |
| `{"t":"denied"}` | The user said no. |
| `{"t":"busy"}` | Another program is asking (this comes instead of `pending`). |
| no message | Nobody answered within 2 minutes. |

Closing the connection takes the question back. A pairing holds until the user revokes it in the same place; open
connections of the program then end within a second. The token never belongs on a command line, in a log or in a URL.

## Versions

- `versions` in a `hello` are the major versions an end speaks; `version` in the app's is the highest both speak. When
  there is none, the app's `hello` holds only `versions`, and the connection ends.
- Within a version the app only adds: fields, events, error codes, requests with a new name in `capabilities`. So
  **ignore fields and events you do not know**. The app is strict the other way: a request with a field it does not
  know is a `bad-request`.

## Requests

Every request has an `id`, a whole number of the program's choice, which the answer repeats:

```json
{"t":"ping","id":1}
{"t":"result","id":1,"result":{}}
{"t":"error","id":2,"code":"not-found","message":"no such session"}
```

`message` is a sentence for a person and may change; `code` is one of these:

| Code | Meaning |
|---|---|
| `bad-request` | No request of this version (`id` is `null` when it could not be read). |
| `not-found` | No such session or capture (any more). |
| `drm` | The session is DRM-protected. It is never captured, whatever is set. |
| `locked` | The user locked the source group of the session. |
| `not-live` | The capture is over, so it has no live stream (any more). |
| `unsupported` | The live stream cannot carry this capture (see *Live stream*), or the browser's extension is too old to leave a tab only watched. |
| `sink-stopped` | The sink does not run; the user starts it in the app. |
| `failed` | It could not be done; `message` says why. |

### Sessions

A session is a tab of a paired browser that holds a video.

```json
{"t":"sessions","id":3}
{"t":"result","id":3,"result":{"sink_running":true,"sessions":[{"session":"4-17","browser":"chrome","tab":17,"title":"Lecture 3","host":"video.example","active":true,"drm":false,"locked":false,"capturing":true,"watch":"ready","captures":["1766450000_a1b2c3d4"],"codecs":["avc1.64001f","mp4a.40.2"]}]}}
```

- `session` holds as long as it is listed. A browser that connects anew brings new ones.
- `drm`: the page uses encrypted media. Such a session is always `locked` and cannot be started.
- `locked`: nothing of it would be captured, because of `drm` or because of the source policy.
- `watch`: how the tab stands for being only watched (see below). `ready`: it can be; while it is `capturing`, it is
  kept. `only`: it is only watched. `refused`: it was to be, but the sink did not confirm that it keeps nothing, so
  nothing is sent. `null`: the browser's extension is too old for it.
- `codecs` are known once media has arrived, so the list is empty before a capture.
- `captures` are the running captures of the tab. The sink does not know tabs; they are found by site and title, so two
  tabs of the same page can both name both.
- There is no address of the page, only its host: an address can hold secrets of the user.

### Start and stop

```json
{"t":"start","id":4,"session":"4-17"}
{"t":"stop","id":5,"session":"4-17"}
```

An empty `result` means that the browser was asked. That it happened shows in the session (`capturing`) and in the
events. A page that was open before may have to be loaded again until its media can be copied.

### Only watch, keep nothing

```json
{"t":"start","id":10,"session":"4-17","keep":false}
```

With `"keep":false` the tab is only watched: its media is on the disk only for as long as the window of the live stream
reaches back (at most 4 GiB), whether somebody reads or not. The capture ends when the tab is stopped or its page goes,
and then all of it is deleted: at once, or when the last reader has the rest, at the latest a minute after the end.
Deleted means removed, not overwritten. What applies to a capture applies here too: a protected or locked session is refused.

- With `"keep":true` the tab is kept, also when it was only watched so far. Changing it loads the page again, and what
  ran until then ends as it began: what was only watched cannot be kept afterwards.
- Without `keep` a tab that is only watched stays that, and any other is kept.
- An app that does not name `watch-only` in its `capabilities` refuses the field with `bad-request`.

### Captures

```json
{"t":"captures","id":6}
{"t":"result","id":6,"result":{"captures":[{"capture":"1766450000_a1b2c3d4","title":"Lecture 3","host":"video.example","started":1766450000,"duration_ms":61000,"bytes":18400000,"live":false,"kept":true,"drm":false,"muxed":true,"source_buffers":[{"source_buffer":1,"container":"mp4","codecs":["avc1.64001f"],"bytes":17000000,"segments":31}]}]}}
{"t":"capture","id":7,"capture":"1766450000_a1b2c3d4"}
{"t":"result","id":7,"result":{"capture":"1766450000_a1b2c3d4","title":"Lecture 3","host":"video.example","started":1766450000,"duration_ms":61000,"bytes":18400000,"live":false,"kept":true,"drm":false,"muxed":true,"complete":true,"folder":"C:\\Users\\me\\captures\\1766450000_a1b2c3d4","result":"C:\\Users\\me\\captures\\1766450000_a1b2c3d4\\out.mp4","source_buffers":[{"source_buffer":1,"media_source":1,"container":"mp4","quality_changes":1,"parts":[{"part":0,"codecs":["avc1.4d401e"],"bytes":1000000,"segments":2,"start_ms":0,"end_ms":4000},{"part":1,"codecs":["avc1.64001f"],"bytes":16000000,"segments":29,"start_ms":4000,"end_ms":65000}],"gaps":[{"start_ms":30000,"end_ms":34000}]}]}}
```

`captures` lists at most the 1000 newest, the newest first. `capture` tells everything about one, running or over:

- `started` is in seconds since 1970, all other times are in milliseconds of the video.
- `live`: it still receives media.
- `kept`: `false` for one that is only watched. It is listed while it runs, its `folder` and `result` are `null`, and
  `bytes`, `parts` and `gaps` tell what came, not what is still there. When it is over it is `not-found`.
- `source_buffers`: the tracks of the player, as a rule one for the picture and one for the sound. `media_source`
  tells apart what the page played one after the other (an advertisement, then the video); it can be `null`.
- `parts`: one per quality. What follows a change of quality is a part of its own; going back continues the old one.
  `start_ms` and `end_ms` are `null` while no segment of it has a time.
- `quality_changes`: how often the quality changed, there and back being two.
- `gaps`: what no part covers between the first and the last media, for example after a jump forward. `null` when the
  segments do not say how long they are.
- `complete`: `false` when the index is so long that only its beginning was read.
- `result`: the finished file, or `null` until the capture was muxed (which the user does in the app).

### Live stream

A running capture can be watched while it is written: picture and sound as one stream, in order. The app hands out an
address and a token, the media comes over HTTP.

```json
{"t":"stream","id":9,"capture":"1766450000_a1b2c3d4"}
{"t":"result","id":9,"result":{"url":"http://127.0.0.1:52400/live/1766450000_a1b2c3d4","token":"<64 hex digits>"}}
```

Errors are `not-found`, `not-live`, `drm`, `locked`, `sink-stopped`, `unsupported` and `failed`. Protected captures
never have a stream. WebM (VP9, Opus in WebM) and players that use the sequence mode are `unsupported` for now; that can
also show later, when the first media has come.

The token opens this one capture. It ends when nobody read with it for a minute, with the capture, and with the pairing.
Locking the source group of the page in the app ends it too, for every program, within about two seconds. It belongs in
the `Authorization` header only: never in the address, on a command line or in a log.

Locking does not end a stream in two cases. When only some frames of a page are locked, the stream runs on, because the
app does not know which frame a capture comes from. And a browser that was set up with a pasted token instead of a
pairing tells the app nothing about its tabs, so the app cannot find the captures of a locked source there.

```text
GET /live/1766450000_a1b2c3d4?back=30 HTTP/1.1
Host: 127.0.0.1:52400
Authorization: Bearer <token>
```

- `back` is how many seconds behind the newest media to begin, a whole number. Without it the stream begins at the newest
  segment a decoder can start with. It goes back at most as far as the window (10 minutes; `live_minutes` in the app's
  `config.json`, 1 to 60) and the current section reach.
- The answer is `200` with `Content-Type: video/mp4`, in chunks (`Transfer-Encoding: chunked`): one fragmented MP4, first
  `ftyp` and `moov` with all tracks, then `moof` and `mdat` for as long as the capture runs. The times are those of the
  video in the page, so the first one is not zero. There are no ranges.
- **An answer is one section.** Times only go forward in it; a jump forward leaves a gap. When the quality changes, when
  the page plays something else (an advertisement) or when the viewer goes back, the answer ends properly (with the last,
  empty chunk). Connect again with the same address and token: the next answer begins with the new `moov`.
- **There is no `503` between two sections.** The answer stays open, without data, until the first segment of the next
  section is there, and only then ends: whoever connects again gets that section at once. A request in such a pause gets
  the old section, and that answer ends in the same way. `no-media` is only for a capture of which nothing can be played
  yet, and comes after up to 10 seconds of waiting.
- It also ends properly when a reader falls so far behind that the window went on without it, and at the end of the
  capture, after everything was sent. A pairing taken back, a source group that the user
  locks, or media that turns out to be protected cuts it.
- Reading slowly or not at all never holds up the capture.

| Status | Meaning |
|---|---|
| `400` | Not a request this page describes. |
| `401` | No token, a wrong one, one that is over, or one of another capture. |
| `403` | A `Host` that is not this computer, or a request of a web page (with `Origin`). |
| `405` | Not `GET`. |
| `409` | `unsupported`, see above. |
| `503` | `busy`: four are reading already. `no-media`: nothing that can be played has come yet. `Retry-After` says when to try again. |

The listener is there only while there is a token, on a port of its own, on `127.0.0.1`; there is no setting that opens it
to another computer or to the phones.

Players take the header from a file or a pipe, so that the token is not in the list of processes. For mpv, a file only you
can read, removed when mpv has started:

```text
http-header-fields="Authorization: Bearer <token>"
```

```sh
mpv --include=<that file> --loop-playlist=inf --ytdl=no "http://127.0.0.1:52400/live/1766450000_a1b2c3d4"
```

`--loop-playlist=inf` connects again when a section ends; mpv stops by itself when the capture is over. It then shows the
picture little more than one segment of the page behind the newest media.

### Events

```json
{"t":"subscribe","id":8}
```

After its `result` the app sends what happens, about twice a second; there is no way to ask for less. Events come
between the answers to other requests. What was there before is no event: subscribe first, then ask for the lists.

```json
{"t":"event","event":"session","change":"new","session":{"session":"4-17","browser":"chrome","tab":17,"title":"Lecture 3","host":"video.example","active":true,"drm":false,"locked":false,"capturing":false,"watch":"ready","captures":[],"codecs":[]}}
{"t":"event","event":"capture-started","capture":{"capture":"1766450000_a1b2c3d4","title":"Lecture 3","host":"video.example","started":1766450000,"duration_ms":0,"bytes":0,"live":true,"kept":true,"drm":false,"muxed":false,"source_buffers":[]}}
{"t":"event","event":"quality","capture":"1766450000_a1b2c3d4","source_buffer":1,"part":1,"codecs":["avc1.64001f"]}
{"t":"event","event":"gap","capture":"1766450000_a1b2c3d4","source_buffer":1,"start_ms":30000,"end_ms":34000}
{"t":"event","event":"capture-ended","capture":{"capture":"1766450000_a1b2c3d4","title":"Lecture 3","host":"video.example","started":1766450000,"duration_ms":61000,"bytes":18400000,"live":false,"kept":true,"drm":false,"muxed":false,"source_buffers":[]}}
```

- `session`: `change` is `new`, `changed` (then with the new state) or `gone`.
- `quality`: from here on media of `part` arrives.
- `gap`: there is nothing between these two moments **yet**. Media that arrives later can still fill it; what is
  missing in the end is in the answer to `capture`.
- While the captures folder cannot be read there are no events of captures, and `captures` answers `failed`. What was
  there before is no event afterwards either, and the same holds when the user chooses another folder.
- `capture-ended`: the connection of the page is over. No other event of this capture follows. One that was only watched
  is gone by then.

At most 32 `quality` and 32 `gap` events per track come at a time; the answer to `capture` has them all.

## What the API does not do

- It hands out media only as the live stream of a running capture. The files of a capture lie in its `folder`; their
  form is not part of this page. One that is only watched has none.
- It cannot change settings, the source policy or the pairing of a browser, start the sink, mux or delete.
- It cannot capture DRM-protected media, and there is no request that asks for it.

## Trust

A program running as the same user can read the files of the app, so the pairing is no wall against malware. It keeps
out other users of the computer and web pages, and it leaves the user the choice which program may start a capture.
A paired program sees the titles and hosts of the tabs that hold a video, the titles of all captures, and the picture and
sound of those that run.

## Checking an implementation

`cargo run -p streamtap-testkit --example capture_client -- <config directory> <file for the pairing>` pairs, prints
the lists and then the events. `check_handshake` and `check_paired` in `streamtap_testkit::api` hold the rules of this
page as code; the tests of the app run them against the real server.
