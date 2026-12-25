# Extension: Spike 1 + 2 – MSE hook logger and segment streamer

Manifest V3 extension that patches the Media Source Extensions prototypes in
the page's main world and, for every `SourceBuffer.appendBuffer()` call,
records which SourceBuffer, MIME type, byte size, container kind, top-level
boxes, `tfdt` start time and duration (spike 1), and streams a copy of the
segment bytes to the local sink over a loopback WebSocket (spike 2, see
[../desktop/README.md](../desktop/README.md)). Without a configured sink the
extension stays in metadata-only mode.

The **service worker owns the socket**, not the content script: the sink
then sees the extension's own origin and compares it exactly, and no page
CSP (`connect-src`) can block it. The manifest's `key` pins the extension id
to `oggpddakdbffbjhkjmcakidgmhpgakia` on every machine, so the origin is
`chrome-extension://oggpddakdbffbjhkjmcakidgmhpgakia`.

## Files

| File | Runs where | Purpose |
|---|---|---|
| `src/hook.js` | page main world, `document_start`, all frames | Patches `MediaSource`, `SourceBuffer`, `URL.createObjectURL`, `Navigator.requestMediaKeySystemAccess`, `HTMLMediaElement.setMediaKeys`; parses fMP4 / WebM headers; posts records (first `tfdt`, exact above 2^53 as a string; duration of the first track; `timestampOffset`; sequence mode; MediaSource id; `initLen` for an init+media append; `initCont` for the rest of a split init) via `window.postMessage`, after the native append succeeded. **Init assembly:** an append that starts an init (`ftyp`/`moov`, EBML/Segment, even cut off) opens it; appends that do not start a new init continue it until its `moov` / `Tracks` is complete, and so does a `moov` after an init that holds only `ftyp`, or a Segment after one that holds only the EBML header. An append of fewer than 8 bytes cannot be told apart: it is held until the next one; when both together start an init they are posted as that one init record, otherwise each on its own. The init part of an init+media append ends at the first media box (`styp`, `sidx`, `emsg`, `prft`, `moof`, `mdat`), but only with a box after it that only a media segment has (`styp`, `emsg`, `prft`, `moof`, `mdat`; an `ftyp moov sidx` init+index range is all init). A record with samples (WebM media, or MP4 bytes that hold a `moof`/`mdat` fourcc or a parsed `tfdt`, also cut off; an init+media append included; an append that holds nothing is not recorded) says whether the player set `timestampOffset` (successfully) since the previous append with samples (`tsoSet`; in sequence mode the browser starts those samples at the offset; an init, or boxes in front of samples such as a `styp`, a short head or a piece cut inside the head boxes, appended without samples in between do not use it up). Then protection and timescale (`mdhd`, WebM `TimecodeScale`, 1 ms when the init has none) are read from its structure; the head of an open init carries no timescale; while it is still open, its bytes (init bytes only, never media) are scanned for the markers. **DRM:** once `setMediaKeys` is called or an `encrypted` event fires, the frame copies nothing any more; a SourceBuffer whose init declares protection or whose media carries `pssh`/`senc` (or only `saiz`/`saio`) is marked for good. Copies only while the content script taps. Reports `msclose` when a MediaSource closes. |
| `src/content.js` | isolated world | Forwards bounded, type-checked copies of the records to the service worker (pages can forge records) and tells the hook whether to tap. Opens one runtime port `vc-sink` per MediaSource (one sink session per video, ended by `msclose`; at most 8 at a time) and posts every segment as a `data:` URL (extension messaging is JSON, it cannot carry an `ArrayBuffer`) in append order. Until it has read whether a sink token is set, appends are held (at most 64 MiB) instead of dropped; a full queue drops media, not small init bytes, and of an init+media append it still sends the init part. Init bytes dropped anyway (full queue, a post that fails, held beyond 64 MiB) are noted at their place in the stream: the kept init is dropped, the service worker gets `lost` with `drop` (it says `initlost`), and that SourceBuffer's media is not sent until its next init. Replays the init in effect (only the init part of an init+media append, with its continuation chunks) on a new port (restarted service worker); an init too large to keep (over 1 MiB, also when its continuation chunks take it there) drops the kept one instead of leaving a stale one, and so does one beyond the 16 kept per MediaSource; for such a SourceBuffer the new port is told first (`lost`), and the service worker says `initlost` and takes nothing of it until its next init. |
| `src/background.js` | service worker | Per-tab registry (in memory, bounded in entries and string sizes, frame URLs from the browser), badge with the number of SourceBuffers that received media (the rest of a split init counts with its init, not as media). SourceBuffer ids count per frame, so a `changetype` renames only the sending frame's SourceBuffer. Red badge when DRM was seen. Loads `sink-link.js`. |
| `src/sink-link.js` | service worker | One WebSocket to `ws://127.0.0.1:<port>/` per port: `hello` with the token and the frame URL from the browser (not from the page), then one binary message per segment, header fields whitelisted. Every socket, the first one included, first sends the init segments in effect at that point of the stream (the init part only, with continuation chunks), because the sink starts a new capture directory. Queues at most 64 MiB per link and 128 MiB in all while connecting; at most 128 MiB of received payloads wait for decoding in the whole worker; on an open socket media is dropped beyond 64 MiB unsent; small init bytes may go to twice the decoding, the open-socket and the connecting-queue limits, and of an init+media append dropped on an open socket or while connecting the init part (at most 1 MiB) still goes out or is queued and is kept, so that rendition's next media is not lost. When init bytes are dropped anyway (here, also when too much waits for decoding, or in the content script, which says `lost` with `drop`), that SourceBuffer takes nothing until its next init (its media would be filed under the previous one), its kept init is not replayed, and the sink gets an `initlost` event (mux names the SourceBuffer): on an open socket at once, past the limit; while connecting behind what is already queued of that SourceBuffer, which still goes out under its own init; with nothing of it in flight (no socket yet, retry window) on the next socket. Only init bytes this worker decoded and then dropped with nothing of that SourceBuffer in flight are the init in effect: they are kept for the next socket instead. Kept init bytes are bounded worker-wide (64 MiB, parked links included); when full, the largest init of the frame that keeps the most bytes within the tab that keeps the most is dropped first, the keeping tab and frame counted with the init they are about to keep (never that init itself), so one page forging inits loses its own and cannot keep another tab's current init out, nor an ad frame the player frame's; a link whose init was dropped or not kept that way, or was too large to keep (over 1 MiB), tells the sink `initlost` on its next socket, drops what it had queued for that SourceBuffer up to the next queued init, and takes everything from that init on. A link whose port has gone keeps no new init; what it posted is still handled like before once decoded, and a socket that was still connecting or that such a late item starts (after the retry window) first replays the inits kept so far, then sends its queue and closes; those inits are dropped once no socket of the link is being set up. A link takes segments and `lost` messages of at most 32 SourceBuffer ids (as many as the registry keeps per MediaSource); those of further ids are dropped and counted, so forged ids cannot make it keep or announce (`initlost`) more. Backoff resets only after a socket stayed open 5 s (a wrong token is not hammered). A tab that is only watched says `keep: false` in its `hello`, on every new socket, and sends nothing else before the sink answered `{"t":"hello","keep":false}` (10 s): a sink that does not know the word would keep everything. Without the answer, or with a file or the tailnet as the target, nothing of the video is sent, it is not asked again until the video starts anew, and the popup and the app say so. How a video began is how it ends: a later choice counts from the reload on. At most 16 tapping links per worker: a port beyond that is parked without a socket (it keeps its init bytes, drops media) and admitted on a later segment once a slot frees up. Answers the popup's link status. |
| `src/native-pairing.js` | service worker | Pairing with the desktop app over native messaging (`connectNative` to `io.github.wkdsteve.streamtap`, started by the app's *Connect browser*): says hello with a random per-profile instance id, stores the port and token the app sends **after you approved there** exactly like the popup does (plus `sinkPaired: true`, `tapMode: "selected"`), reports the tabs that hold a MediaSource (title cleaned and cut, host only, favicon as a small PNG data URL from the browser's `_favicon` service, DRM flag, whether tapped, whether visible) and switches capture per tab when the app asks (the tab is reloaded once when switched on, so the capture sees the init segment). A tap with `keep: false` chooses the tab to be only watched; that is remembered in session storage, also after the choice ended, until the tab closes or is chosen to be kept, so a late segment is not kept either. The app has to ask (`watch`) before the tab list says of a tab `ready`, `only` or `refused`: an app that does not know the field would refuse the list. Every message from the host is checked field by field; credentials are accepted only in the approved state; a denial or revocation pauses asking for ten minutes (the popup's *pair now* overrides), a revocation removes credentials the pairing gave (a token typed into the popup stays). Reconnects back off from 5 s to 5 min. The token is never logged and never in the status the popup reads. |
| `src/tailnet-target.js` | service worker / background page | The target **the sink on the PC over the tailnet** (`sinkTarget: "tailnet"`): pairing with a one-time code (an ECDSA P-256 key pair, the private key non-extractable, kept in IndexedDB with the PC's name, the device id and the sink's id), and a socket for `sink-link.js` that counts as open only once the sink took the device's login (`login`, the sink's challenge with its id, `auth` with the signature, `ok`). `wss://<paired PC>/` only. Every wait ends after 15 s; what the sink says is parsed only up to 1 KiB; a stored pairing of another form reads as *not paired*. Keeps the state for the popup and stops trying after *revoked*, *another sink* and *another version*. See [the target's section](#target-the-sink-on-the-pc-over-the-tailnet-tailscale-or-headscale). |
| `src/fmp4-mux.js` | background page (Firefox) | The muxer of the target **a video on this device**: the messages of a recording made into one fragmented MP4 without re-encoding (ftyp, one `moov` with the tracks of every SourceBuffer renumbered, one `trex` each, then their `moof`+`mdat` pairs in decode order, numbered anew). Assembles inits cut over appends and media cut over appends, keeps a fragment appended again after a seek once, drops one that overlaps, reports gaps (over 50 ms or 1 % of a fragment) with their length. Refuses, with the reason, WebM, a quality switch (a second, different init), sequence mode, a changed `timestampOffset`, protection, a lost init and absolute data offsets: then the recording is saved instead, for `streamtap-sink replay` on the PC. |
| `src/file-target.js` | background page (Firefox) | The target **file on the device** (`sinkTarget: "file"`): a link of `sink-link.js` gets a recorder in place of its WebSocket, which keeps exactly the messages the link would send to the sink (hello, the inits in effect, segments, `initlost` and other events) as one recording per MediaSource, each message with its 32-bit little-endian length behind the line `STREAMTAP-RECORDING/1`. When the link closes (the video or tab ends, or *save the recording now* in the popup) it is saved through the downloads API as `streamtap-<time>-<host>.streamtap`, without a dialog and never over an existing file; a recording without media is not saved. All open recordings hold at most 512 MiB together; beyond that media is dropped, a `recordfull` event is noted once and the popup says so. Needs a background page (a blob URL) and the `downloads` permission: the Firefox build has both, a Chrome service worker does not (there the target is not offered). |
| `src/source-policy.js` | service worker | The source policy, **on unless `sourcePolicy` is `"off"`** in `chrome.storage.local`, in the Chrome and the Firefox build alike. When on, the hosts of the tab's top document and of the asking frame (from the browser, not the page) are sorted into groups: *released* (own hosts, free licences, ARD, ZDF/3sat/KiKA, learning platforms the user entered) is tapped; *locked* (YouTube and similarly obfuscated services, social media) copies nothing until the user unlocks that group (`sourceUnlocked`); *unknown* is tapped, with a hint to check the site's terms. One locked URL locks the frame, so a locked player embedded in another site is locked too, and a locked host stays locked when the user lists it as own. The content script asks before it taps (also when the app switches a tab on) and taps nothing without an answer. DRM is no group: the hook refuses EME in any case. |
| `popup/` | action popup | A start page and three settings pages, in English and German: see [The popup](#the-popup). `popup.html` (the pages), `popup.css`, `popup.js`, `i18n.js` (every text, in both languages). |

## Source policy

By default the extension only taps sources whose capture is allowed, on the desktop and on the phone; groups that are
not allowed are built in but locked until you unlock them. Settings in `chrome.storage.local`, all optional:

| Key | Value | Meaning |
|---|---|---|
| `sourcePolicy` | `"off"` | turns the policy off (every site without DRM is tapped); anything else keeps it on |
| `sourceUnlocked` | `["obfuscated", "social"]` | locked groups the user unlocked on purpose (only these two exist) |
| `sourceOwnHosts` | `["tv.home.lan"]` | own servers, released; a host covers its subdomains |
| `sourceLearningHosts` | `["lms.uni.example"]` | learning platforms whose terms allow downloads, released |

The list of groups and the reasons for it (a judgement, not legal advice) are kept outside this repository with the
project's planning notes. Never DRM: there is no setting for it.

The popup's start page shows how the policy judges the current tab (by the URL the browser reported for it); its
*Sources* page sets all of the above: the policy itself, one switch per locked group, and the own and learning hosts
(one per line). Open tabs follow a change at once. The desktop app shows and changes the same settings (*Settings*,
*Sources*) for a paired browser that is connected; a set with one invalid field is refused whole. Its tab list says how
the policy judges each tab, and a locked tab is not switched on.

## The popup

The popup opens on a start page that says what is, in three sentences: this tab (how many tracks were seen, or that
it uses DRM and is not captured), how the source policy judges it, and the target with its state. Below them is the
one action that matters while capturing on a phone (**save the recording now**, only while a recording runs), an
opened pairing link if there is one, and one entry per settings page. The registry of the tab (every MediaSource and
SourceBuffer, *clear tab state*) is folded away under *Details of this tab*.

| page | what is on it |
|---|---|
| *Target* | Where the capture goes: the sink on the PC, the sink over the tailnet, a file or a video on this device. Below the choice only what belongs to the chosen target: for the sink the pairing with the app (*pair now*), the link's state, and port and token by hand (folded away; saving them taps every tab as before); for the tailnet its state and the pairing; for a file or a video what is being recorded and what was saved. A target this browser cannot offer is greyed out, and a line says so. |
| *Sources* | The source policy, see above. |
| *About* | The version, and what is and is not captured. |

Every settings page has the same *Back* in the same place. The pages are one document; `location.hash` names the page
(`#target`, `#sources`, `#about`), so the browser's own back key, the only one on a phone, leaves a settings page
too.

The language follows the browser: German for `de*`, English otherwise (like the desktop app; there is no switch).
All texts are in `popup/i18n.js`, one table per language, no build step and no dependency. The reason a wanted video
became a recording comes from the background as a code and is said in the popup's language.

On a phone the popup uses the full width, larger text and touch targets of 48 px; it follows the system's dark mode.
`node scripts/test-popup.mjs` drives it in a fake DOM built from `popup.html` (the pages, the block per target, both
tables with the same keys and placeholders, every key used and none left over); `tools/page-check.mjs` opens it in a
real Chrome with a stand-in for `chrome.*` (every page on a PC and on a phone, light and dark, axe, touch targets,
no sideways scrolling; `--shots <folder>` writes a picture of each).

## Target: a file on the device (Firefox for Android)

On a phone there is no sink to send to. On the popup's *Target* page choose **a file on this device**, then reload the
video page and play it. The recording is saved when the video or the tab is closed, or at once with **save the
recording now** (the next part of the video goes into a new file that starts with the init in effect, so each file
stands on its own). On the PC:

```
streamtap-sink replay streamtap-20261113-184514-www.ardmediathek.de.streamtap --out captures
streamtap-sink mux captures/<dir>
```

`replay` feeds the recording through the sink's own code (DRM refusal, init assembly, duplicates), so the capture
directory is the one a live connection would have written; `mux` then says where the video has gaps (a seek, media
dropped because the phone's memory was full, a lost init).

**A video on this device** makes the MP4 on the phone, without the PC (`src/fmp4-mux.js`): when the recording is
saved it is muxed into `streamtap-<time>-<host>.mp4`, and the popup says what it holds (gaps with their length,
repeated parts kept once). It takes the common case, an MP4 source (ARD, ZDF) with one quality per track; for a
capture it cannot make (WebM, a quality switch mid-video, sequence mode, a moved timeline) it saves the recording
instead and says why, so nothing is lost: on the PC `replay` and `mux` handle those.

## Load it (Chrome / Edge / Brave)

1. Open `chrome://extensions`, enable **Developer mode**.
2. **Load unpacked** → select this `extension/` folder.
3. Open a page with a video (e.g. ARD Mediathek), play it.
4. Open DevTools → Console, filter `vc-hook`. Each append logs one line:

   ```
   [vc-hook] #1 seq 12 t=120.0s +10s 1071790 B mp4 [moof mdat] video/mp4; codecs="avc1.64001f"
   ```

5. Click the extension icon for the per-tab summary (SourceBuffers, init /
   media segment counts, bytes, covered time range).
6. To capture, either pair with the desktop app (below) or: start
   `streamtap-sink serve --token-stdin` with the token on stdin (or
   `--token <secret>`, visible to other processes; see `../desktop/README.md`), enter
   port and token in the popup (*Target*, the sink on the PC, *Port and token by hand*), **save**, reload the video
   page. The popup's start page shows connected / sent / dropped.
   After the video ended (or you close the tab) run
   `streamtap-sink mux captures/<dir>` and open the MP4 in mpv.

## Pair with the desktop app (no copy and paste)

1. Build and start the app (`..\scripts\build.ps1`), press **Connect browser**, **Register**
   for your browser (Chrome, Edge or Brave; per user, no admin) and **Start** the sink.
2. **Reload the extension** on `chrome://extensions` (0.3 adds the `nativeMessaging` and
   `favicon` permissions, a later version `alarms`, which has no warning and lets a reconnect wait of minutes
   survive the service worker being ended; Chrome asks again or disables the extension until you accept).
3. The app shows *"<browser> (profile …) wants to pair"*: **Approve**. The extension stores
   port and token itself; the popup's *Target* page shows `App pairing: paired`.
4. The app lists the tabs that hold a video; **Capture** one. That tab is reloaded once and
   from then on tapped; the other tabs are not (mode `selected`). **Stop** ends it.
   The choice belongs to the site the tab showed (scheme, host, port): when the tab's top document
   is on another origin later (every frame of the tab is judged by it), the choice ends and the app shows the tab as not captured.

Notes: a browser paired this way taps only the tabs you chose; entering port and token in the
popup (**save**) returns to the old behaviour (every tab). In private windows nothing is captured
either way, also with a file or the tailnet as the target; the popup says so there. Tabs are listed from what the
content scripts report (`sender.tab`), so the extension needs no `tabs` permission and no
access to all sites for this; for the same reason there are **no page previews** (a screenshot
needs `activeTab` on a click or host access to all sites), only the favicon (permission
`favicon`) and the title. Tabs of private windows (where you allowed the extension there) are
left out: the app sees neither title, host nor favicon of them. An open native port keeps the service worker alive while the app
runs. The pairing needs Chrome, Edge or Brave; the Firefox build (below) does not pair.

After editing a file, hit the reload icon on `chrome://extensions` and reload
the page.

Updating from 0.1 (before the `key`): the id changes, so Chrome treats it as
a new extension. Remove the old entry, load the folder again and enter port
and token again (the settings belong to the old id). Reload the tabs that
were open: the old build's content scripts keep knocking with the page
origin until then (the sink logs them as `origin rejected: https://…`).

## Target: the sink on the PC over the tailnet (Tailscale or Headscale)

With the phone and the PC in one tailnet, the add-on sends straight to the sink on the PC, as on the desktop: no
file to carry over. On the PC the sink runs with `--tailnet <pc name>` behind `tailscale serve` (see
[desktop/README.md](../desktop/README.md), *Phones over the tailnet*; what Headscale needs for it is said there).
On the phone the Tailscale app must be connected.

Pair once:

1. On the PC: `streamtap-sink devices pair` shows a QR code, good for one minute and one use.
2. Scan it with the phone's camera and open the link in the Firefox that has the add-on. The page says to open the
   add-on; its popup (menu, *Extensions*, streamtap) names the PC and offers **pair with this PC**. Or type the PC's
   name and the code (or paste the whole link) on the popup's *Target* page (choose *the sink on the PC over the
   tailnet*) and tap **pair this device**.
3. The target switches to *the sink on the PC over the tailnet*. Reload the video page and play.

What is on the phone: one key pair made at pairing. The private key is a WebCrypto key that cannot be exported (the
add-on can sign with it, nothing can read it out); it lies in the add-on's IndexedDB with the PC's name, the device
id and the id of the sink. No token, no password. **forget this pairing** (two taps) deletes it; revoke the device
on the PC as well (`streamtap-sink devices revoke <id>`).

The add-on connects to `wss://<the paired PC>/` and nowhere else on this target, and signs only for the sink it was
paired with: when another sink answers on that name (a newly set up PC), nothing is sent and the popup asks for a
new pairing. The popup's line under the target always says what is: *not paired*, *connecting*, *connected*, *the
PC does not answer* (PC off, sink not running with `--tailnet`, `tailscale serve` off, phone not in the tailnet),
*revoked on the PC*, *another sink answers*, *another version*. While the PC does not answer, segments are dropped
and counted (the *dropped* number in the popup), never kept without a bound; the add-on tries again with the next
segments. After *revoked* or *another sink* it does not try again until you pair anew; a capture that is
running then logs in with the new key at once, without waiting for the rest of its pause between attempts (up to
10 s).

A pairing link counts only when it was opened as a page of its own over `https` on a plain host name; the add-on
takes the host from the browser, shows it, and does nothing until you tap. Check the name in the popup: it must be
your PC.

Chrome ≥ 116 (an open WebSocket keeps the service worker alive).

## Firefox for Android (in progress)

`node extension/scripts/build-firefox.mjs` builds the Firefox variant from the same sources into `extension/dist/`
(ignored by git): `dist/firefox/` and `dist/streamtap-firefox-<version>.xpi`. The manifest is derived from
`manifest.json`: an event page (`background.scripts`) instead of the service worker, the add-on id
`streamtap@wkdsteve.github.io`, Firefox 128 or later (content scripts in the MAIN world), and none of the Chrome-only
parts (`key`, `nativeMessaging`, `favicon`). `src/flavor-firefox.js` keeps the [source policy](#source-policy)
on by default and leaves the pairing with the desktop app off (Firefox for Android has no native messaging).
`node extension/scripts/test-firefox.mjs` checks the build; `npx web-ext@8.3.0 lint --source-dir extension/dist/firefox`
reports no errors or warnings.

What works: the hook, the per-tab registry and badge, DRM detection, the source policy, and two targets, chosen in
the popup: [a file on the device](#target-a-file-on-the-device-firefox-for-android) and
[the sink on the PC over the tailnet](#target-the-sink-on-the-pc-over-the-tailnet-tailscale-or-headscale). Neither has
been tried on a real phone yet.

Install it on your own phone, for yourself only (no store, no listing):

- **Unsigned, Firefox Nightly:** `about:config` → `xpinstall.signatures.required` = `false`; then, in Nightly's
  settings, *About Firefox Nightly*, tap the logo five times to unlock the debug menu, and *Install add-on from file*
  with the `.xpi`. Release and Beta builds of Firefox refuse unsigned add-ons.
- **Temporary, over USB:** turn on USB debugging on the phone and *Remote debugging via USB* in Firefox, then
  `npx web-ext@8.3.0 run -t firefox-android --adb-device <id> --source-dir extension/dist/firefox`. It is gone after
  Firefox restarts.
- **Signed (optional):** upload the `.xpi` to addons.mozilla.org as *unlisted* (on your own account, never listed);
  the signed file installs in any Firefox.

After installing, allow the add-on access to all sites in its permissions (Firefox asks per site otherwise, and the
source policy does not tap a sub-frame whose page it cannot see).

In the Chrome build the service worker and the pairing stay as above; the source policy is on there too.

## What a successful run looks like

- Two SourceBuffers per MediaSource on DASH / most HLS-via-hls.js sites: one
  `video/mp4`, one `audio/mp4` (or `video/webm` + `audio/webm` on WebM players).
- First append per SourceBuffer is the init segment (`[ftyp moov]`, `INIT`),
  followed by media segments (`[moof mdat]`) with monotonically increasing
  `t=` values and a stable duration (typically 2–10 s).
- A seek shows up as a jump in `t=`; `remove` events show the player evicting
  old ranges (ignored for capture purposes).
- `DRM (not captured): com.widevine.alpha` means the site asked for EME; the
  badge turns red. `setMediaKeys` or `encrypted event` means EME is in use in
  that frame: from then on nothing in the frame is copied. `encrypted media
  in SourceBuffer #N` means the segments themselves carry protection markers:
  those are never copied or sent, and the sink refuses protected init and
  media segments as a second line. A site that only probes EME but plays
  clear media without MediaKeys is still captured. The capture concept stops
  at DRM by design.
- Without a sink token in the popup nothing is sent: the content script
  drops what it held once it has read the setting and switches the hook to
  metadata only.
- Test the hook without a browser: `node scripts/test-hook.mjs`.
- Test what the content script sends a new port (restarted service worker)
  and after a dropped init, and the registry's counts:
  `node scripts/test-content.mjs`.
- Test the pairing module (fake native port, storage and timers) and the
  per-tab tapping gate of the content script: `node scripts/test-pairing.mjs`.
- Test the sink link's lost-init and drain paths with a fake WebSocket (no
  sink needed): `node ../desktop/scripts/test-sink-link.mjs` without
  arguments.
- Check that no feature of Baseline 2023 that Chrome got only in 117-120
  (nesting, `URL.canParse`, `subgrid`, ...) and no common feature newer than
  Chrome 116 / Firefox 128 (`Object.groupBy`, `light-dark()`, ...) is used
  without feature detection or a shipped polyfill, so Chrome 116 keeps working:
  `node scripts/test-baseline.mjs`. All such newer features are listed in
  `scripts/baseline-newer.json`; `gen-baseline-newer.mjs` rewrites it from the
  `web-features` package.

## Result of the first live run (2026-10-30)

Injected into a running ARD Mediathek page (hls.js → fMP4), 7 s after a seek:

- 68 appends on two SourceBuffers, strictly alternating video / audio.
- Video: ~0.5–1.7 MB per segment, 500 samples each, `tfdt` delta 900 000 →
  timescale 90 000 → exact 10 s segments at 50 fps.
- Audio: ~168 KB per segment, 468/469 samples, `tfdt` delta ≈ 480 000 →
  48 kHz → 10 s segments.
- The seek showed as a 120 s jump in both tracks, consistent with
  `video.buffered`.
- `startSec` / `durationSec` were `null` because the init segment (and thus the
  `mdhd` timescale) was appended before the hook was injected. With the
  extension installed (hook runs at `document_start`) the init segment is seen
  and the values are filled in. The "pre-hook" path registers such
  SourceBuffers lazily so late injection still works.

## Spike 2 result (2026-10-31)

- Sink and wire format verified end to end with `desktop/scripts/test-sink.mjs`
  (fragmented test MP4 → sink → `mux` → ffprobe OK).
- **Real Chrome, ARD Mediathek:** one session, about 10.5 minutes of video
  with several forward seeks and one 408 s backward seek. `mux` produced an
  MP4 with H.264 1280×720 and AAC 48 kHz, 630 s; a full decode
  (`ffmpeg -f null`) reports no errors.
- The console showed one `WebSocket connection … failed` right after page
  load; the reconnect succeeded and all segments arrived. No CSP message on
  this site. Since then the socket lives in the service worker (decided
  2026-10-31), so a page `connect-src` no longer matters.
- **Service-worker path, real Chrome, 2026-10-31:** the sink accepted the
  extension origin and wrote one session (47 segments, audio + video with a
  quality switch after the start, URL taken from `port.sender.url`); `mux`
  gave H.264 1280×720 + AAC, 156 s, full decode without errors. At the same
  time it rejected `https://www.ardmediathek.de` and
  `https://www.paramountplus.com` with 403: content scripts of the removed
  0.1 build keep running in tabs that were open before (orphaned scripts can
  still open sockets) until those tabs are reloaded.
- Two things the real run taught the mux (see `../desktop/README.md`):
  hls.js starts at a low quality and switches after the first segment (new
  init segment → new part), and after seeks segments arrive out of order.
- The popup builds its view from elements and `textContent`, never from markup: any
  page script can forge the hook's `postMessage` records.
  `node scripts/test-popup.mjs` checks it with a fake DOM. A value put into a translated text is put in once and
  as text: one that looks like a placeholder is not filled in again.

## Known limitations of the spike

- Timescale is taken from the first `mdhd` in the init segment; muxed
  multi-track init segments would take the first track's timescale.
- MPEG-TS segments are detected (`ts`) but not parsed; hls.js transmuxes them to
  fMP4 before `appendBuffer`, so this rarely matters in practice.
- The service worker state is in memory only; a suspended worker forgets the
  registry (the badge resets). Fine for a spike, not for the real thing.
- `sender.tab.url` in the registry is only available where the content script
  has host access; it is informational only.

- Any page script can post records that look like the hook's. They only
  reach this page's own capture and the popup (escaped); they gain nothing,
  but a capture of a hostile page can contain junk.
