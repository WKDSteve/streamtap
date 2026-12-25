#!/usr/bin/env node
// A tab that is only watched (extension/src/native-pairing.js and sink-link.js together, in a vm context): nothing of
// it leaves the browser before the sink said that it keeps nothing. The WebSocket, the app and the storage are fakes.
// Usage: node extension/scripts/test-watch.mjs   (exit 0 when all checks pass)
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";
import vm from "node:vm";

const here = dirname(fileURLToPath(import.meta.url));
const src = (name) => readFileSync(join(here, "..", "src", name), "utf8");
const failures = [];
const check = (ok, what) => {
  console.log(`${ok ? "ok  " : "FAIL"} ${what}`);
  if (!ok) failures.push(what);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (cond) => {
  const deadline = Date.now() + 15_000;
  while (!cond() && Date.now() < deadline) await sleep(5);
  return cond();
};
const TOKEN = "0123456789abcdef0123456789abcdef";
const URL_OF = { 5: "https://video.example/a", 6: "https://other.example/b" };

const world = ({ answer = '{"t":"hello","keep":false}', session = {}, local = {} } = {}) => {
  const w = { answer, sockets: [], reloads: [], sent: [], limits: [], session: { ...session }, local: { ...local } };
  const area = (data) => ({
    // Like the browser: a promise without a callback.
    get: (d, cb) => {
      const out = { ...d };
      for (const k of Object.keys(d)) if (k in data) out[k] = data[k];
      return cb ? void setTimeout(() => cb(out), 0) : Promise.resolve(out);
    },
    set: async (o) => void Object.assign(data, JSON.parse(JSON.stringify(o))),
    remove: async (keys) => void [].concat(keys).forEach((k) => delete data[k]),
  });
  class FakeWebSocket {
    static CONNECTING = 0;
    static OPEN = 1;
    static CLOSING = 2;
    static CLOSED = 3;
    constructor(url) {
      Object.assign(this, { url, readyState: 0, bufferedAmount: 0, got: [], chain: Promise.resolve() });
      w.sockets.push(this);
      setTimeout(() => {
        this.readyState = 1;
        this.onopen();
      }, 0);
    }
    send(blob) {
      this.chain = this.chain.then(async () => {
        const b = Buffer.from(await blob.arrayBuffer());
        const n = b.readUInt32LE(0);
        const header = JSON.parse(b.subarray(4, 4 + n).toString("utf8"));
        this.got.push({ ...header, payload: b.subarray(4 + n).toString("latin1") });
        if (header.type === "hello" && header.keep === false && w.answer !== null) this.say(w.answer);
      });
    }
    say(data) {
      if (this.readyState === 1 && this.onmessage) this.onmessage({ data });
    }
    close() {
      if (this.readyState === 3) return;
      this.readyState = 3;
      setTimeout(() => this.onclose && this.onclose(), 0);
    }
  }
  let connect = null;
  const heard = [];
  const chrome = {
    runtime: {
      lastError: null,
      getURL: (p) => "chrome-extension://x" + p,
      getManifest: () => ({ version: "0.0.0" }),
      onConnect: { addListener: (f) => (connect = f) },
      connectNative: () => ({ onMessage: { addListener: (f) => heard.push(f) }, onDisconnect: { addListener: () => {} }, postMessage: (m) => w.sent.push(m) }),
    },
    storage: { local: area(w.local), session: area(w.session) },
    tabs: { sendMessage: async () => {}, reload: async (id) => void w.reloads.push(id), query: async () => [] },
  };
  // Long waits (the time limit of the answer) pass when a check says so; the list for the app goes out at once.
  const timer = (f, ms) => (ms >= 5000 ? w.limits.push({ f, live: true }) : setTimeout(f, 0));
  const clearTimer = (h) => (typeof h === "number" ? w.limits[h - 1] && (w.limits[h - 1].live = false) : clearTimeout(h));
  w.timeUp = () => {
    for (const l of w.limits.splice(0)) if (l.live) l.f();
  };
  const ctx = vm.createContext({ console, Blob, TextEncoder, DataView, Uint8Array, URL, Date, chrome, fetch, crypto: { randomUUID: () => "11111111-2222-3333-4444-555555555555" }, navigator: {}, btoa, WebSocket: FakeWebSocket, setTimeout: timer, clearTimeout: clearTimer });
  vm.runInContext(src("sink-link.js"), ctx, { filename: "sink-link.js" });
  vm.runInContext(src("native-pairing.js"), ctx, { filename: "native-pairing.js" });
  w.run = (code) => vm.runInContext(code, ctx);
  const media = Object.entries(URL_OF).map(([id, url]) => ({ id: Number(id), url, title: "v", drm: false, frames: [] }));
  ctx.media = media;
  w.run("npInit({ mediaTabs: () => media })");
  w.app = async (m) => {
    await until(() => heard.length > 0);
    heard.at(-1)({ v: 1, ...m });
    await sleep(15);
  };
  w.pair = async () => {
    await w.app({ t: "state", pairing: "approved" });
    await w.app({ t: "credentials", port: 17650, token: TOKEN });
    await w.app({ t: "watch" });
  };
  w.tab = async (id) => {
    await w.run("npScheduleSend(true)");
    await sleep(15);
    return w.sent.filter((m) => m.t === "tabs").at(-1).tabs.find((t) => t.id === id);
  };
  w.port = (tabId) => {
    const p = {};
    connect({
      name: "vc-sink",
      sender: { tab: { id: tabId }, frameId: 0, url: URL_OF[tabId] },
      onMessage: { addListener: (f) => (p.post = f) },
      onDisconnect: { addListener: (f) => (p.gone = f) },
      disconnect: () => {},
    });
    p.post({ t: "hello", session: `s-${tabId}`, title: "t" });
    return p;
  };
  w.types = (n) => w.sockets[n].got.map((g) => (g.type === "segment" ? g.payload : g.type)).join(" ");
  return w;
};
const seg = (label, init = false) => ({
  t: "segment",
  header: { sb: 1, seq: 1, ms: 1, mime: "video/mp4", isInit: init, kind: "mp4", tso: 0 },
  payload: "data:application/octet-stream;base64," + Buffer.from(label, "latin1").toString("base64"),
});

// the list for the app
{
  const w = world();
  await w.app({ t: "state", pairing: "approved" });
  await sleep(15);
  check(!("watch" in (await w.tab(5))), "list: an app that did not ask hears nothing of it (its schema would refuse the list)");
  await w.app({ t: "watch" });
  check((await w.tab(5)).watch === "ready", "list: once it asked, a tab says that it can be only watched");
  await w.app({ t: "tap", tab: 5, on: true, keep: false });
  const tab = await w.tab(5);
  check(tab.watch === "only" && tab.tapping === true && w.reloads.join() === "5", "list: the chosen tab is only watched, and was reloaded once");
  await w.app({ t: "tap", tab: 5, on: true, keep: false });
  check(w.reloads.length === 1, "list: choosing the same again changes nothing");
  await w.app({ t: "tap", tab: 5, on: true });
  check((await w.tab(5)).watch === "ready" && w.reloads.length === 2, "list: chosen to be kept, it starts anew");
  await w.app({ t: "tap", tab: 6, on: true, keep: "no" });
  check((await w.tab(6)).tapping === false, "list: a malformed keep chooses nothing");
}

// the order on the socket
{
  const w = world({ answer: null });
  await w.pair();
  await w.app({ t: "tap", tab: 5, on: true, keep: false });
  const p = w.port(5);
  p.post(seg("I", true));
  p.post(seg("m1"));
  await until(() => w.sockets.length && w.sockets[0].got.length);
  await sleep(50); // a wait for an absence
  check(w.types(0) === "hello" && w.sockets[0].got[0].keep === false && w.sockets[0].got[0].token === TOKEN, "order: before the answer only the hello went out, with keep false");
  w.sockets[0].say('{"t":"hello","keep":false}');
  await until(() => w.sockets[0].got.length === 3);
  check(w.types(0) === "hello I m1", `order: then the media, and no second hello (${w.types(0)})`);
  w.timeUp();
  p.post(seg("m2"));
  await until(() => w.sockets[0].got.length === 4);
  check(w.types(0) === "hello I m1 m2" && w.sockets.length === 1, "order: the time limit of the answer is over with it");
  const s = w.run("sinkLinkStatus(5)");
  check(s.watched === true && s.refused === false && s.connected === true, "order: the popup hears that it is only watched");

  // The connection is lost: the next one asks again, and the inits wait for its answer too.
  w.sockets[0].close();
  await until(() => w.run("[...sinkLinks.get(5).values()][0].ws === null"));
  w.run("[...sinkLinks.get(5).values()][0].nextRetryAt = 0");
  p.post(seg("m3"));
  await until(() => w.sockets.length === 2 && w.sockets[1].got.length);
  await sleep(50);
  check(w.types(1) === "hello" && w.sockets[1].got[0].keep === false, "order: a new connection sends nothing before its own answer");
  w.sockets[1].say('{"t":"hello","keep":false}');
  await until(() => w.sockets[1].got.length === 3);
  check(w.types(1) === "hello I m3", `order: then the init in effect and the media (${w.types(1)})`);
}

// a sink that does not promise it
for (const [name, answer] of [["silent", null], ["keeps", '{"t":"hello","keep":true}'], ["junk", "hello"], ["other", '{"t":"ok"}']]) {
  const w = world({ answer });
  await w.pair();
  await w.app({ t: "tap", tab: 5, on: true, keep: false });
  const p = w.port(5);
  p.post(seg("I", true));
  p.post(seg("m1"));
  await until(() => w.sockets.length && w.sockets[0].got.length);
  await sleep(20);
  if (answer === null) w.timeUp();
  await until(() => w.run("sinkLinkStatus(5)").refused);
  p.post(seg("m2"));
  await sleep(50);
  check(w.types(0) === "hello" && w.sockets.length === 1 && w.sockets[0].readyState === 3, `refused (${name}): no media, the connection is closed, and it is not asked again`);
  check((await w.tab(5)).watch === "refused", `refused (${name}): the app is told`);
}

// targets that keep
for (const local of [{ sinkTarget: "file" }, { sinkTarget: "tailnet" }]) {
  const w = world({ local });
  w.run(`
    var made = 0;
    var fileTargetAvailable = () => true;
    class FileRecorder { constructor() { made++; this.readyState = 0; } }
    class TailnetSocket { constructor() { made++; this.readyState = 0; } }
    var tnSettings = async () => ({ host: "pc" });
  `);
  await w.pair();
  await w.app({ t: "tap", tab: 5, on: true, keep: false });
  const p = w.port(5);
  p.post(seg("I", true));
  await until(() => w.run("sinkLinkStatus(5)").refused);
  check(w.run("made") === 0 && w.sockets.length === 0 && w.run("sinkLinkStatus(5)").refused, `target ${local.sinkTarget}: nothing is made, and it is said`);
}

// what stays only watched
{
  const w = world();
  await w.pair();
  await w.app({ t: "tap", tab: 5, on: true, keep: false });
  await w.app({ t: "tap", tab: 5, on: false });
  const late = w.port(5);
  late.post(seg("I", true));
  await until(() => w.sockets.length && w.sockets[0].got.length === 2);
  check(w.sockets[0].got[0].keep === false, "late: what the page still sends after the choice ended is not kept either");
  const kept = w.port(6);
  kept.post(seg("K", true));
  await until(() => w.sockets.length === 2 && w.sockets[1].got.length === 2);
  check(w.types(1) === "hello K" && !("keep" in w.sockets[1].got[0]), "kept: another tab says nothing of it, as before");

  // The worker was ended and started again.
  const again = world({ session: w.session, local: w.local });
  check((await again.run("npOnlyWatched(5)")) === true, "restart: the choice is still that nothing is kept");
  await again.run("npOnlyWatched(6)");
  again.run("npTabClosed(5)");
  await sleep(10);
  check(again.session.tapWatched.length === 0, "closed: a closed tab leaves nothing behind");
  again.run("np.watched.add(5)");
  again.local.tapMode = "all";
  check((await again.run("npOnlyWatched(5)")) === false, "manual: a manual setup taps every tab and keeps it");
}

if (failures.length) {
  console.error(`\n${failures.length} check(s) failed`);
  process.exit(1);
}
console.log("\nall checks passed");
