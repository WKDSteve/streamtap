// tools/sheet-mse.mjs -- the app of the test sheets mse-capture, drm-refused and mse-seq-bframes (.testing.lua): a real
// streamtap-sink and pages with MSE players of the fixtures in TESTS/sheets/fixtures, both on the loopback, in a folder
// of the run.
//
//   node tools/sheet-mse.mjs <run-folder>
//
// Prints the page's address (`http://127.0.0.1:<port>/`) once both are up; ends with its stdin, and takes the sink
// with it. The page is the fixture's own: never a page of somebody else, never real DRM (the rule of streamtap).
//   GET /           the player: one SourceBuffer, vp9-frag.mp4 appended whole (init and media in one append)
//   GET /drm        the same player after it set MediaKeys of ClearKey, the key system every browser has built in: what
//                   the extension must refuse (the fixture itself is not encrypted, no licence server, no CDM)
//   GET /drm-state  what the page /drm got to: "loading", "appended" or "error: ..." (it reports it with a POST)
//   GET /media.mp4  the fixture
//   GET /index      every line of the index.jsonl files of the run's captures, as text
//   GET /seq-va     a player in sequence mode: TESTS/sheets/fixtures/h264-bframes-aac-frag.mp4 (H.264 with B-frames, its
//                   first frame presenting 40 ms after its decode time, and AAC, both in one SourceBuffer, video the
//                   first track) appended one fragment at a time, timestampOffset set to SEQ_SETS before the fragments
//                   named there (values that leave the composition offset out, as players set them)
//   GET /seq-av     the same with aac-h264-bframes-frag.mp4 (the same media, audio the first track)
//   GET /seq-va-truth, /seq-av-truth
//                   what the page noted after each append (JSON, once "appended"): the browser's own timestampOffset
//                   and buffered ranges
//   ?hook           (on /seq-va, /seq-av) the page loads the extension's hook itself (extension/src/hook.js, no
//                   extension) and writes what it tapped as a recording of the extension's file target:
//                   <run>/seq-bframes-va.streamtap and the truth beside it, the fixtures of
//                   desktop/crates/streamtap-sink/tests/fixtures (its README says how they were made)
//   GET /seq-mux    muxes the run's capture of /seq-va with `streamtap-sink mux` and judges the MP4 with ffprobe (JSON, see
//                   `muxVerdict`): the capture's folder holds out.mp4, the sink reported no partial overlap, the
//                   audio PTS rise strictly, the video PTS hold no value twice. Without ffprobe it answers
//                   `{ "verdict": "skip" }`, with the reason.
// /index and /drm-state answer any origin: the sheet drm-refused reads them from the extension's own page.
// The sink listens on the fixed port SINK_PORT with the fixed token SINK_TOKEN: the sheet stores both in the
// extension (as the popup does), and a loopback sink of a test run guards nothing worth a secret.
import { spawn, spawnSync } from 'node:child_process';
import { createServer } from 'node:http';
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const SINK_PORT = 17651;
export const SINK_TOKEN = 'sheet-mse-capture-token';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const run = process.argv[2];
if (!run) {
  console.error('usage: node tools/sheet-mse.mjs <run-folder>');
  process.exit(2);
}
// the newer of the two builds: a release binary left from an older checkout must not win over the fresh debug build
const exe = ['release', 'debug']
  .map((p) => join(root, 'desktop', 'target', p, process.platform === 'win32' ? 'streamtap-sink.exe' : 'streamtap-sink'))
  .filter(existsSync)
  .sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0];
if (!exe) {
  console.error('sheet-mse: streamtap-sink is not built (cargo build -p streamtap-sink in desktop/)');
  process.exit(1);
}
const fixture = readFileSync(join(root, 'TESTS', 'sheets', 'fixtures', 'vp9-frag.mp4'));
const captures = join(run, 'captures');
mkdirSync(captures, { recursive: true });

const CODEC = 'video/mp4; codecs="vp09.00.10.08"';

// The player; with `drm` it first sets MediaKeys of ClearKey on the video (as a page with DRM does before it appends),
// and reports each state to the server, so a sheet in another tab can wait for it.
const page = (drm) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>streamtap MSE fixture${drm ? ' with EME' : ''}</title></head>
<body>
<video id="v" muted width="160" height="120"></video>
<p id="state">loading</p>
<script>
  const state = (t) => {
    document.getElementById('state').textContent = t;
    ${drm ? "fetch('/drm-state', { method: 'POST', body: t });" : ''}
  };
  const v = document.getElementById('v');
  const play = () => {
    const ms = new MediaSource();
    v.src = URL.createObjectURL(ms);
    ms.addEventListener('sourceopen', async () => {
      try {
        const sb = ms.addSourceBuffer('${CODEC}');
        const bytes = await (await fetch('/media.mp4')).arrayBuffer();
        sb.addEventListener('updateend', () => { ms.endOfStream(); state('appended'); }, { once: true });
        sb.appendBuffer(bytes);
      } catch (e) {
        state('error: ' + e.message);
      }
    }, { once: true });
  };
  ${
    drm
      ? `navigator.requestMediaKeySystemAccess('org.w3.clearkey', [{ initDataTypes: ['cenc', 'keyids'], videoCapabilities: [{ contentType: '${CODEC}' }] }])
    .then((access) => access.createMediaKeys())
    .then((keys) => v.setMediaKeys(keys))
    .then(play, (e) => state('error: ' + e.message));`
      : 'play();'
  }
</script>
</body></html>
`;
let drmState = 'loading';

// The pages of the sequence-mode player: page name -> its fixture, its MIME type, and the name of what `?hook` writes.
const SEQ = {
  'seq-va': { file: 'h264-bframes-aac-frag.mp4', name: 'seq-bframes-va', codec: 'video/mp4; codecs="avc1.4d400b, mp4a.40.2"' },
  'seq-av': { file: 'aac-h264-bframes-frag.mp4', name: 'seq-bframes-av', codec: 'video/mp4; codecs="mp4a.40.2, avc1.4d400b"' },
};
const seqFixtures = Object.fromEntries(
  Object.entries(SEQ).map(([page, f]) => [page, readFileSync(join(root, 'TESTS', 'sheets', 'fixtures', f.file))]),
);
const seqTruth = Object.fromEntries(Object.keys(SEQ).map((page) => [page, null]));
// fragment index -> the timestampOffset (s) the player sets before appending it
const SEQ_SETS = { 0: 10, 2: 12 };

// The sequence-mode player. Each append waits for the one before (updateend), as a player must.
const seqPage = (name, hook) => `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>streamtap MSE fixture, sequence mode</title>
${hook ? '<script src="/hook.js"></script>' : ''}</head>
<body>
<video id="v" muted width="160" height="90"></video>
<p id="state">loading</p>
<script>
  const state = (t) => { document.getElementById('state').textContent = t; };
  const tapped = [];
  window.addEventListener('message', (e) => {
    if (e.source === window && e.data && e.data.__vc === 1 && e.data.type === 'append') tapped.push(e.data);
  });
  // top-level boxes: the init is all before the first moof, each fragment a moof with what follows up to the next one
  const split = (u8) => {
    const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
    const starts = [];
    let end = 0;
    for (let i = 0; i + 8 <= u8.length; ) {
      const size = dv.getUint32(i);
      const type = String.fromCharCode(...u8.subarray(i + 4, i + 8));
      if (size < 8) break;
      if (type === 'moof') starts.push(i);
      if (type === 'moof' || type === 'mdat') end = i + size;
      i += size;
    }
    const frags = starts.map((s, k) => u8.subarray(s, k + 1 < starts.length ? starts[k + 1] : end));
    return { init: u8.subarray(0, starts[0]), frags };
  };
  const b64 = (buf) => {
    const u8 = new Uint8Array(buf);
    let s = '';
    for (let i = 0; i < u8.length; i += 0x8000) s += String.fromCharCode(...u8.subarray(i, i + 0x8000));
    return btoa(s);
  };
  const v = document.getElementById('v');
  const ms = new MediaSource();
  v.src = URL.createObjectURL(ms);
  ms.addEventListener('sourceopen', async () => {
    try {
      const sb = ms.addSourceBuffer('${SEQ[name].codec}');
      sb.mode = 'sequence';
      const append = (bytes) => new Promise((done, fail) => {
        sb.addEventListener('updateend', done, { once: true });
        sb.addEventListener('error', () => fail(new Error('append failed')), { once: true });
        sb.appendBuffer(bytes);
      });
      const ranges = () => Array.from({ length: sb.buffered.length }, (_, i) => [sb.buffered.start(i), sb.buffered.end(i)]);
      const { init, frags } = split(new Uint8Array(await (await fetch('/${name}.mp4')).arrayBuffer()));
      await append(init);
      const sets = ${JSON.stringify(SEQ_SETS)};
      const truth = [];
      for (const [i, frag] of frags.entries()) {
        if (sets[i] !== undefined) sb.timestampOffset = sets[i];
        await append(frag);
        truth.push({ fragment: i, set: sets[i] ?? null, tsoAfter: sb.timestampOffset, buffered: ranges() });
      }
      ms.endOfStream();
      const body = { truth, tapped: ${hook} ? tapped.map(({ payload, ...rec }) => ({ ...rec, payload: payload ? b64(payload) : null })) : [] };
      await fetch('/${name}-truth', { method: 'POST', body: JSON.stringify(body) });
      state('appended');
    } catch (e) {
      state('error: ' + e.message);
    }
  }, { once: true });
</script>
</body></html>
`;

// A recording of the extension's file target (extension/src/file-target.js; streamtap-sink replay reads it): the magic
// line, then per message a u32 LE length and the message as the sink takes it, a hello first. Each tapped append goes
// through the header the content script and the service worker make of it (content.js segmentHeader, sink-link.js
// sinkSegmentHeader).
function recording(page, tapped) {
  const u32 = (n) => {
    const b = Buffer.alloc(4);
    b.writeUInt32LE(n);
    return b;
  };
  const message = (header, payload) => {
    const h = Buffer.from(JSON.stringify(header));
    const body = Buffer.concat([u32(h.length), h, payload ?? Buffer.alloc(0)]);
    return Buffer.concat([u32(body.length), body]);
  };
  const parts = [Buffer.from('STREAMTAP-RECORDING/1\n')];
  parts.push(
    message({ type: 'hello', session: SEQ[page].name, url: `http://127.0.0.1/${page}`, title: 'streamtap MSE fixture, sequence mode' }),
  );
  for (const m of tapped) {
    const header = {
      type: 'segment',
      sb: m.sbId,
      seq: m.seq,
      ms: m.msId ?? null,
      mime: m.mime,
      isInit: m.isInit === true,
      initCont: m.initCont === true && m.isInit !== true,
      kind: m.kind,
      tfdt: m.tfdt ?? null,
      track: m.track ?? null,
      timescale: m.timescale ?? null,
      dur: m.dur ?? null,
      tso: m.tso ?? null,
      seqMode: m.seqMode === true,
      tsoSet: m.tsoSet === true,
    };
    parts.push(message(header, m.payload ? Buffer.from(m.payload, 'base64') : null));
  }
  return Buffer.concat(parts);
}

function indexLines() {
  const lines = [];
  for (const dir of readdirSync(captures, { withFileTypes: true })) {
    const file = join(captures, dir.name, 'index.jsonl');
    if (dir.isDirectory() && existsSync(file)) lines.push(readFileSync(file, 'utf8').trim());
  }
  return lines.filter(Boolean).join('\n');
}

// The verdict on the mux of the capture of /seq-va: `streamtap-sink mux` on the one session folder of the run, without
// `--out`: the app takes a capture as muxed when its folder holds the file `out.mp4` (paths.rs), the name the sink
// gives the result by itself. Then ffprobe on the MP4 (the packets' pts_time, in the order of the file). A B-frame
// video has PTS out of order in the decoding order, so only a repeated value is wrong there; audio has none out of
// order. `checks` names each rule.
function muxVerdict() {
  const have = (tool) => {
    const r = spawnSync(tool, ['-version'], { encoding: 'utf8' });
    return !r.error && r.status === 0;
  };
  if (!have('ffprobe')) return { verdict: 'skip', why: 'ffprobe is not on the PATH' };
  const sessions = readdirSync(captures, { withFileTypes: true }).filter(
    (d) => d.isDirectory() && existsSync(join(captures, d.name, 'index.jsonl')),
  );
  if (sessions.length !== 1) return { verdict: 'red', why: `${sessions.length} captures in the run, not one` };
  const session = join(captures, sessions[0].name);
  const out = join(session, 'out.mp4');
  const muxed = spawnSync(exe, ['mux', session, '--verbose'], {
    encoding: 'utf8',
    timeout: 120000,
  });
  const checks = [{ ok: muxed.status === 0, what: `the mux ended with exit ${muxed.status}` }];
  const size = statSync(out, { throwIfNoEntry: false })?.size ?? 0;
  checks.push({ ok: size > 0, what: `out.mp4 in the capture's folder has ${size} bytes` });
  const partial = [...(muxed.stderr ?? '').matchAll(/(\d+) partial overlap\(s\) kept/g)].reduce((n, m) => n + Number(m[1]), 0);
  checks.push({ ok: partial === 0, what: `the sink kept ${partial} partial overlap(s)` });
  const times = (select) => {
    const r = spawnSync('ffprobe', ['-v', 'error', '-select_streams', select, '-show_entries', 'packet=pts_time', '-of', 'csv=p=0', out], {
      encoding: 'utf8',
      timeout: 60000,
    });
    return r.status === 0 ? r.stdout.split(/\r?\n/).map(Number.parseFloat).filter(Number.isFinite) : null;
  };
  const audio = times('a:0');
  const video = times('v:0');
  checks.push({ ok: !!audio && audio.length > 1, what: `ffprobe reads ${audio?.length ?? 0} audio packets` });
  checks.push({ ok: !!video && video.length > 1, what: `ffprobe reads ${video?.length ?? 0} video packets` });
  if (audio && audio.length > 1) {
    checks.push({ ok: audio.every((t, i) => i === 0 || t > audio[i - 1]), what: 'the audio PTS rise strictly' });
  }
  if (video && video.length > 1) {
    checks.push({ ok: new Set(video).size === video.length, what: 'the video PTS hold no value twice' });
  }
  return { verdict: checks.every((c) => c.ok) ? 'green' : 'red', checks };
}

const sink = spawn(exe, ['serve', '--token-stdin', '--port', String(SINK_PORT), '--out', captures], {
  stdio: ['pipe', 'pipe', 'inherit'],
});
sink.stdin.end(`${SINK_TOKEN}\n`);
sink.on('exit', (code) => {
  console.error(`sheet-mse: the sink ended (exit ${code})`);
  process.exit(1);
});
await new Promise((done) => {
  let seen = '';
  sink.stdout.on('data', (chunk) => {
    seen += chunk;
    if (seen.includes('listening on')) {
      sink.stdout.resume();
      done();
    }
  });
});

// The sequence-mode page `url` names with `suffix` (`/seq-va.mp4`: "seq-va"), or null.
const seqRoute = (url, suffix) =>
  Object.keys(SEQ).find((page) => url === `/${page}${suffix}`) ?? null;

const server = createServer((req, res) => {
  if (req.url === '/' || req.url === '/drm') {
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end(page(req.url === '/drm'));
  } else if (req.url === '/drm-state' && req.method === 'POST') {
    let body = '';
    req.setEncoding('utf8');
    req.on('data', (chunk) => {
      if (body.length < 512) body += chunk;
    });
    req.on('end', () => {
      drmState = body.slice(0, 512);
      res.writeHead(204);
      res.end();
    });
  } else if (req.url === '/drm-state') {
    res.writeHead(200, { 'content-type': 'text/plain; charset=utf-8', 'cache-control': 'no-store', 'access-control-allow-origin': '*' });
    res.end(drmState);
  } else if (seqRoute(req.url, '') || seqRoute(req.url, '?hook')) {
    res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
    res.end(seqPage(seqRoute(req.url, '') ?? seqRoute(req.url, '?hook'), req.url.endsWith('?hook')));
  } else if (seqRoute(req.url, '.mp4')) {
    res.writeHead(200, { 'content-type': 'video/mp4' });
    res.end(seqFixtures[seqRoute(req.url, '.mp4')]);
  } else if (req.url === '/hook.js') {
    res.writeHead(200, { 'content-type': 'text/javascript; charset=utf-8' });
    res.end(readFileSync(join(root, 'extension', 'src', 'hook.js')));
  } else if (seqRoute(req.url, '-truth') && req.method === 'POST') {
    const page = seqRoute(req.url, '-truth');
    const chunks = [];
    let size = 0;
    req.on('data', (chunk) => {
      size += chunk.length;
      if (size <= 1 << 20) chunks.push(chunk);
    });
    req.on('end', () => {
      try {
        const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        seqTruth[page] = body.truth;
        const name = SEQ[page].name;
        writeFileSync(join(run, `${name}.truth.json`), `${JSON.stringify(body.truth, null, 1)}\n`);
        if (body.tapped.length) writeFileSync(join(run, `${name}.streamtap`), recording(page, body.tapped));
        res.writeHead(204);
      } catch {
        res.writeHead(400);
      }
      res.end();
    });
  } else if (req.url === '/seq-mux') {
    res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store', 'access-control-allow-origin': '*' });
    res.end(JSON.stringify(muxVerdict()));
  } else if (seqRoute(req.url, '-truth')) {
    res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store', 'access-control-allow-origin': '*' });
    res.end(JSON.stringify(seqTruth[seqRoute(req.url, '-truth')]));
  } else if (req.url === '/media.mp4') {
    res.writeHead(200, { 'content-type': 'video/mp4' });
    res.end(fixture);
  } else if (req.url === '/index') {
    res.writeHead(200, { 'content-type': 'text/plain; charset=utf-8', 'cache-control': 'no-store', 'access-control-allow-origin': '*' });
    res.end(indexLines());
  } else {
    res.writeHead(404);
    res.end();
  }
});
server.listen(0, '127.0.0.1', () => {
  console.log(`http://127.0.0.1:${server.address().port}/`);
});

// the end of stdin is the end of the run: nothing of it stays behind
process.stdin.resume();
process.stdin.on('end', () => {
  sink.removeAllListeners('exit');
  sink.kill();
  server.close();
  process.exit(0);
});
