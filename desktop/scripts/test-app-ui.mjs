// Checks the desktop app's UI without a webview: the i18n tables (same keys and
// placeholders in English and German, t() and the language choice), that every key
// index.html and its scripts use exists, and that both themes in style.css keep readable
// contrast (WCAG ratios) for every text and control colour pair the UI uses. Then
// the scripts run against a fake DOM and fake commands (the revoke flow, the source policy, the config warning, the phones panel).
//
//   node desktop/scripts/test-app-ui.mjs

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const ui = join(dirname(fileURLToPath(import.meta.url)), "..", "crates", "streamtap-app", "ui");
const read = (name) => readFileSync(join(ui, name), "utf8");

let failures = 0;
const check = (ok, what) => {
  if (!ok) {
    failures++;
    console.error(`FAIL ${what}`);
  }
};

// ---- i18n ---------------------------------------------------------------

const I18N = vm.runInNewContext(`${read("i18n.js")}\nI18N;`, {});
const { en, de } = I18N.tables;
const placeholders = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join(",");

for (const key of Object.keys(en)) {
  check(key in de, `German table lacks ${key}`);
  check(typeof en[key] === "string" && en[key].length > 0, `English ${key} is empty`);
  if (key in de) {
    check(typeof de[key] === "string" && de[key].length > 0, `German ${key} is empty`);
    check(placeholders(en[key]) === placeholders(de[key]), `placeholders of ${key} differ: ${placeholders(en[key])} / ${placeholders(de[key])}`);
  }
}
for (const key of Object.keys(de)) check(key in en, `English table lacks ${key}`);
check(Object.values(de).join("").includes("ü") && Object.values(de).join("").includes("ß"), "German texts carry their umlauts");

check(I18N.resolve("system", "de-AT") === "de", "system + de-AT is German");
check(I18N.resolve("system", "DE") === "de", "system + DE is German");
check(I18N.resolve("system", "en-US") === "en", "system + en-US is English");
check(I18N.resolve("system", "fr-FR") === "en", "system + another language is English");
check(I18N.resolve("system", undefined) === "en", "system without a language is English");
check(I18N.resolve("de", "en-US") === "de", "an explicit choice wins");
check(I18N.resolve("en", "de-DE") === "en", "an explicit choice wins");
check(I18N.resolve("xx", "de-DE") === "de", "an unknown choice behaves like system");

I18N.setLanguage("de");
check(I18N.lang === "de", "setLanguage(de)");
check(I18N.t("sinkRunning", { port: 17650 }) === "Sink: läuft auf 127.0.0.1:17650", "t() fills a placeholder");
check(I18N.t("noSuchKey") === "noSuchKey", "an unknown key shows itself");
check(I18N.t("muxFailed", {}) === "Muxen fehlgeschlagen: {meaning}", "a missing parameter stays visible");
check(I18N.t("muxFailed", { meaning: "$& {x}" }) === "Muxen fehlgeschlagen: $& {x}", "parameters are inserted literally");
I18N.setLanguage("fr");
check(I18N.lang === "en", "an unknown language falls back to English");

const html = read("index.html");
// A panel that starts hidden is filled by applyStatic(); a copy of a text in the markup would only be shipped twice.
{
  const panels = [...html.matchAll(/<section id="([\w-]+)"[^>]*\bhidden>([\s\S]*?)<\/section>/g)];
  check(panels.map((p) => p[1]).join() === "browser,phones,settings", `the panels that start hidden: ${panels.map((p) => p[1])}`);
  for (const [, id, body] of panels) {
    for (const m of body.matchAll(/data-i18n="([^"]+)"[^>]*>([^<]+)</g)) check(false, `${id} carries a copy of the text ${m[1]}`);
  }
}
for (const m of html.matchAll(/data-i18n(?:-aria-label|-title)?="([^"]+)"/g)) check(m[1] in en, `index.html uses unknown key ${m[1]}`);
// Names and commands are not translated by the browser: the brand and every command carry translate="no", and
// no static text holds a command (it stands in an element of its own).
{
  const COMMAND = /tailscale (?:serve|funnel)|chrome:\/\/|ffmpeg|--tailnet/;
  const codes = [...html.matchAll(/<code\b[^>]*>/g)];
  const inCommand = [...new Set([...html.matchAll(/data-i18n="(\w+)"/g)].map((m) => m[1]))].filter((k) => COMMAND.test(en[k] ?? "") || COMMAND.test(de[k] ?? ""));
  check(/<h1 translate="no">/.test(html), 'the name streamtap in index.html is translate="no"');
  check(codes.length >= 3 && codes.every((m) => /\btranslate="no"/.test(m[0])), 'every command in index.html is translate="no"');
  check(/<dt translate="no">ffmpeg<\/dt>/.test(html), 'the program name ffmpeg in index.html is translate="no"');
  check(inCommand.length === 0, `no static text holds a command (${inCommand.join(", ")})`);
}
// A command is marked with backticks (I18N.fill makes <code translate="no"> of it): in pairs, alike in both languages,
// and never in a text of the page's own markup (data-i18n sets it plainly).
{
  const marks = (s) => (s.match(/`/g) || []).length;
  const odd = Object.keys(en).filter((k) => marks(en[k]) % 2 || marks(de[k] ?? "") % 2 || marks(en[k]) !== marks(de[k] ?? ""));
  check(odd.length === 0, `the backticks of a text come in pairs, alike in both languages (${odd.join(", ")})`);
  const inMarkup = [...html.matchAll(/data-i18n(?:-aria-label|-title)?="([^"]+)"/g)].map((m) => m[1]).filter((k) => marks(en[k] ?? ""));
  check(inMarkup.length === 0, `no static text carries a mark (${inMarkup.join(", ")})`);
  check(Object.keys(en).filter((k) => marks(en[k])).length >= 7, "the texts with a command carry marks");
  // fill(): the commands become elements, a value with a single backtick stays plain text.
  const made = [];
  const node = { textContent: "", replaceChildren: (...c) => made.push(...c) };
  const dom = { createElement: () => ({ attrs: {}, setAttribute(k, v) { this.attrs[k] = v; }, textContent: "" }) };
  const { fill } = vm.runInNewContext(`${read("i18n.js")}\nI18N;`, { document: dom });
  fill(node, "Install `ffmpeg` now");
  check(made.length === 3 && made[0] === "Install " && made[1].textContent === "ffmpeg" && made[1].attrs.translate === "no" && made[2] === " now", "fill: a mark becomes an element with translate=no");
  fill(node, "a `b");
  check(node.textContent === "a b" && made.length === 3, "fill: a single backtick is no mark and is dropped");
  fill(node, "plain");
  check(node.textContent === "plain", "fill: a text without marks is set as it is");
}
// Text size is in rem, so the user's font size preference reaches it; a field with a folder or a name has no autocorrect.
check(!/font(?:-size)?:\s*\d+(?:\.\d+)?px/.test(read("style.css")), "style.css sets no font size in px");
check(["dir", "tailnet"].every((id) => new RegExp(`id="${id}"[^>]*autocorrect="off"`).test(html)), "the folder and tailnet fields have autocorrect off");
// The scripts of the page in the order index.html loads them; `app` is the text of all but the string tables.
const scripts = [...html.matchAll(/<script src="([^"]+)"/g)].map((m) => m[1]);
check(scripts[0] === "i18n.js" && scripts.at(-1) === "app.js", "index.html loads i18n.js first and app.js last");
const app = scripts.slice(1).map(read).join("\n");
for (const name of scripts.slice(1)) check(/^"use strict";$/m.test(read(name)), `${name} is in strict mode`);
for (const m of app.matchAll(/\bt\(\s*"([^"]+)"/g)) check(m[1] in en, `the page uses unknown key ${m[1]}`);
// The confirm dialog's heading and button keys (ask({ heading: "...", ok: "..." })).
const askKeys = [...app.matchAll(/\b(?:heading|ok):\s*"([^"]+)"/g)];
check(askKeys.length >= 4, "confirm dialog keys found");
for (const m of askKeys) check(m[1] in en, `the page uses unknown key ${m[1]}`);
for (const m of app.matchAll(/\?\s*"(\w+)"\s*:\s*"(\w+)"\s*,\s*\{/g)) {
  check(m[1] in en && m[2] in en, `the page uses unknown key ${m[1]} or ${m[2]}`);
}
const regKeys = app.match(/const REG_KEYS = \{([^}]*)\}/);
check(regKeys, "REG_KEYS found");
if (regKeys) for (const m of regKeys[1].matchAll(/:\s*"(\w+)"/g)) check(m[1] in en, `REG_KEYS uses unknown key ${m[1]}`);
const groupKeys = app.match(/const GROUP_KEYS = \{([^}]*)\}/);
check(groupKeys, "GROUP_KEYS found");
if (groupKeys) {
  const ids = [...groupKeys[1].matchAll(/"?([\w-]+)"?:\s*"(\w+)"/g)];
  check(
    ids.map((m) => m[1]).sort().join(",") === "all-app-packages,authenticated-users,domain-users,everyone,guests,interactive,local,users",
    "GROUP_KEYS covers the eight broad groups the app reports"
  );
  for (const m of ids) check(m[2] in en, `GROUP_KEYS uses unknown key ${m[2]}`);
}
for (const reason of ["exit-1", "exit-2", "exit-3", "exit-4", "exit-5", "exit-6", "exit-unexpected", "signal", "spawn", "aborted", "wait"]) {
  check(`reason.${reason}` in en, `no text for the mux reason ${reason}`);
}

// ---- themes -------------------------------------------------------------

// The colours come from palette.css (generated from the icon by the app icons tool): every token is
// light-dark(<light>, <dark>). style.css writes no colour of its own; it only derives the tinted notice
// surfaces with color-mix() in srgb, which the test computes the same way.
const palette = read("palette.css");
const css = read("style.css");
const light = {};
const dark = {};
for (const m of palette.matchAll(/--([\w-]+):\s*light-dark\(\s*(#[0-9a-fA-F]{6})\s*,\s*(#[0-9a-fA-F]{6})\s*\)/g)) {
  light[m[1]] = m[2].toLowerCase();
  dark[m[1]] = m[3].toLowerCase();
}
for (const name of ["bg", "surface", "text", "muted", "line", "accent", "accent-text", "tertiary", "focus", "ok", "warn", "bad"]) {
  check(name in light, `palette.css has --${name}`);
}
check(/GENERATED/.test(palette), "palette.css is the generated file");
check(
  html.indexOf('href="palette.css"') >= 0 && html.indexOf('href="palette.css"') < html.indexOf('href="style.css"'),
  "index.html loads palette.css before style.css"
);
// A motion beside the text that never ends cannot be paused: every animation runs a few times and stops, 5 s at most.
for (const [, shorthand] of css.matchAll(/animation:([^;}]*)/g)) {
  const words = shorthand.trim().split(/\s+/);
  const seconds = Number(words.find((w) => /^\d+(?:\.\d+)?s$/.test(w))?.slice(0, -1));
  const count = words.includes("infinite") ? Infinity : Number(words.find((w) => /^\d+$/.test(w)) ?? 1);
  check(seconds * count <= 5, `style.css: the animation "${shorthand.trim()}" ends by itself within 5 s`);
}
check(!/#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|oklab|lab|lch|hwb|color)\(/i.test(css.replace(/\/\*[\s\S]*?\*\//g, "")), "style.css writes no colour literal");
const ownTokens = [...css.matchAll(/^\s*--([\w-]+):/gm)].map((m) => m[1]).sort().join(",");
check(ownTokens === "err-bg,info-bg,warn-bg", `style.css defines only the notice surfaces (${ownTokens})`);
for (const gone of ["--border", "--danger"]) check(!css.includes(`var(${gone})`), `style.css no longer uses ${gone}`);

const mixes = [...css.matchAll(/--([\w-]+):\s*color-mix\(in srgb, var\(--([\w-]+)\) (\d+)%, var\(--([\w-]+)\)\)/g)];
check(mixes.length === 3, "three notice surfaces are mixed");
const mix = (a, b, p) => {
  const ch = (h, i) => parseInt(h.slice(i, i + 2), 16);
  return "#" + [1, 3, 5].map((i) => Math.round(ch(a, i) * p + ch(b, i) * (1 - p)).toString(16).padStart(2, "0")).join("");
};
for (const theme of [light, dark]) {
  for (const [, name, a, pct, b] of mixes) theme[name] = mix(theme[a], theme[b], Number(pct) / 100);
}
const darkMedia = dark;
// streamtap's accent is a red near --bad: an info notice and the muxed badge take the tertiary colour, so that
// nothing but an error looks like one.
check(/--info-bg: color-mix\(in srgb, var\(--tertiary\)/.test(css), "the info notice is not mixed from the red accent");
check(/\.badge\.muxed \{ color: var\(--tertiary\)/.test(css), "the muxed badge is not red");

const lum = (hex) => {
  const c = [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255).map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
};
const ratio = (a, b) => {
  const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

// [foreground, background, minimum, where]. 4.5 for text, 3 for large text,
// borders of controls and the status dot.
const pairs = [
  ["text", "bg", 4.5, "body text"],
  ["text", "surface", 4.5, "panels, cards, buttons, dialog"],
  ["muted", "surface", 4.5, "hints, meta, facts"],
  ["muted", "bg", 4.5, "empty state"],
  ["text", "info-bg", 4.5, "info notice, mux running"],
  ["text", "warn-bg", 4.5, "warning notice, pairing prompt"],
  ["text", "err-bg", 4.5, "error notice, mux failed"],
  ["accent-text", "accent", 4.5, "primary buttons"],
  ["bad", "surface", 4.5, "danger buttons, DRM badges"],
  ["ok", "surface", 4.5, "live badge, connected"],
  ["tertiary", "surface", 4.5, "muxed badge"],
  ["secondary", "surface", 4.5, "badge of what is only watched"],
  ["bg", "text", 4.5, "toast"],
  ["text", "bg", 4.5, "inputs, selects, sink log"],
  ["focus", "surface", 3, "focus ring"],
  ["accent", "surface", 3, "hovered button border (buttons sit on the bar, panels and cards)"],
  ["focus", "bg", 3, "focus ring"],
  ["muted", "surface", 3, "stopped dot"],
];
for (const [name, theme] of [["light", light], ["dark", darkMedia]]) {
  for (const [fg, bg, min, where] of pairs) {
    const r = ratio(theme[fg] ?? "#000000", theme[bg] ?? "#000000");
    check(r >= min, `${name}: ${fg} on ${bg} (${where}) has ${r.toFixed(2)}, needs ${min}`);
  }
}

// ---- the page against a fake DOM and fake commands ------------------------

// Just enough DOM for the scripts: elements by id (made on first use), created elements,
// listeners that the test fires by hand. Nothing is laid out or rendered.
class FakeEl {
  constructor(id = "") {
    this.id = id;
    this.textContent = "";
    this.value = "";
    this.hidden = false;
    this.disabled = false;
    this.type = "";
    this.className = "";
    this.returnValue = "";
    this.scrollTop = 0;
    this.clientHeight = 0;
    this.scrollHeight = 0;
    this.dataset = {};
    this.children = [];
    this.attrs = {};
    this.listeners = {};
    this.classList = { toggle() {}, add() {}, remove() {} };
  }
  addEventListener(type, fn) {
    (this.listeners[type] ??= []).push(fn);
  }
  fire(type, target) {
    for (const fn of this.listeners[type] ?? []) fn({ preventDefault() {}, target });
  }
  setAttribute(k, v) {
    this.attrs[k] = String(v);
  }
  removeAttribute(k) {
    delete this.attrs[k];
  }
  append(...c) {
    this.children.push(...c);
  }
  replaceChildren(...c) {
    this.children = c;
  }
  querySelectorAll() {
    return [];
  }
  showModal() {
    this.open = true;
  }
  focus() {
    this.focused = true;
  }
  select() {}
}

const SETTINGS = { port: 17650, token: "old-token", captures_dir: "C:/c", language: "en", theme: "system" };
const SNAPSHOT = {
  sink: { state: "stopped" },
  sink_path: "C:/sink.exe",
  ffmpeg: "C:/ffmpeg.exe",
  config_error: null,
  captures: [],
  captures_error: null,
  mux: {},
  log: [],
  browser: {
    host_path: "C:/host.exe",
    bridge_error: null,
    registrations: [],
    link: { connections: [], approvals: [{ instance: "p-1", browser: "chrome", profile: "Default", connected: true }], store_error: null },
  },
};

// Loads the scripts with `commands` as the app's Tauri commands; returns the element
// lookup, what was copied to the clipboard and a way to run code inside the page.
const loadApp = (commands, visibility = "visible") => {
  const intervals = new Map(); // id -> { fn, ms, live }
  let nextInterval = 0;
  const pageListeners = {};
  const doc = { visibilityState: visibility };
  const els = new Map();
  const byId = (id) => {
    if (!els.has(id)) els.set(id, new FakeEl(id));
    return els.get(id);
  };
  const copied = [];
  const context = vm.createContext({
    console,
    window: {
      addEventListener() {},
      __TAURI__: {
        core: {
          invoke: async (cmd, args) => {
            if (!(cmd in commands)) throw new Error(`unexpected command ${cmd}`);
            return structuredClone(await commands[cmd](args));
          },
        },
      },
    },
    document: Object.assign(doc, {
      addEventListener: (type, fn) => (pageListeners[type] ??= []).push(fn),
      documentElement: new FakeEl("html"),
      activeElement: null,
      getElementById: byId,
      createElement: () => new FakeEl(),
      createElementNS: () => new FakeEl(),
      querySelectorAll: () => [],
      querySelector: () => null,
    }),
    navigator: { language: "en-US", clipboard: { writeText: async (text) => void copied.push(text) } },
    CSS: { escape: (s) => s },
    setInterval: (fn, ms) => {
      intervals.set(++nextInterval, { fn, ms, live: true });
      return nextInterval;
    },
    clearInterval: (id) => {
      if (intervals.has(id)) intervals.get(id).live = false;
    },
    setTimeout: () => 0,
    clearTimeout: () => {},
  });
  for (const name of scripts) vm.runInContext(read(name), context, { filename: name });
  return {
    byId,
    copied,
    // Timers the page has running, and the window going hidden or visible.
    livePolls: () => [...intervals.values()].filter((i) => i.live),
    setVisibility: (state) => {
      doc.visibilityState = state;
      for (const fn of pageListeners.visibilitychange ?? []) fn({});
    },
    page: (code) => vm.runInContext(code, context) };
};

const settle = async () => {
  for (let i = 0; i < 20; i++) await new Promise((r) => setImmediate(r));
};

// The snapshot is polled only while the window is visible; showing it again asks at once.
{
  let snapshots = 0;
  const app = loadApp({ get_settings: () => SETTINGS, snapshot: () => (snapshots++, SNAPSHOT) });
  await settle();
  const first = snapshots;
  check(app.livePolls().length === 1 && app.livePolls()[0].ms === 2000, "polling: one timer of 2 s while the window is visible");
  app.setVisibility("hidden");
  check(app.livePolls().length === 0, "polling: a hidden window runs no timer");
  app.setVisibility("hidden");
  check(app.livePolls().length === 0, "polling: hidden twice runs none either");
  app.setVisibility("visible");
  await settle();
  check(snapshots > first, "polling: a window that is shown again asks at once");
  check(app.livePolls().length === 1, `polling: and one timer runs again, not ${app.livePolls().length}`);
  app.setVisibility("visible");
  check(app.livePolls().length === 1, "polling: shown twice still runs one timer");
  // A window that starts hidden does not poll until it is shown.
  const hidden = loadApp({ get_settings: () => SETTINGS, snapshot: () => SNAPSHOT }, "hidden");
  await settle();
  check(hidden.livePolls().length === 0, "polling: a window that starts hidden runs no timer");
  hidden.setVisibility("visible");
  check(hidden.livePolls().length === 1, "polling: and starts it when it is shown");
}

// After a revoke the token field and Copy give the new token, also when the revoke
// reports an error after the token changed (the sink did not start again).
for (const failAfterRotation of [false, true]) {
  const backend = { ...SETTINGS };
  const app = loadApp({
    get_settings: () => backend,
    snapshot: () => SNAPSHOT,
    browser_revoke: ({ instance }) => {
      check(instance === "p-1", "browser_revoke gets the instance");
      backend.token = "new-token";
      if (failAfterRotation) throw "revoked and the token changed, but the sink did not start again";
      return null;
    },
  });
  await settle();
  const what = failAfterRotation ? "revoke that fails after the rotation" : "revoke";
  check(app.byId("token").value === "old-token", `${what}: the token field shows the token first`);
  app.page(`askRevoke(${JSON.stringify(SNAPSHOT.browser.link.approvals[0])})`);
  const dialog = app.byId("confirm");
  check(dialog.open === true, `${what}: the revoke asks first`);
  dialog.returnValue = "ok";
  dialog.fire("close");
  await settle();
  check(app.byId("token").value === "new-token", `${what}: the token field shows the new token, not ${app.byId("token").value}`);
  app.byId("token-copy").fire("click");
  await settle();
  check(app.copied.at(-1) === "new-token", `${what}: Copy gives the new token, not ${app.copied.at(-1)}`);
}

const allText = (node) => [node.textContent, ...(node.children ?? []).map(allText)].join(" ");

// Pairing and revoking say what this kind of peer may do and what happens: a browser's extension gets port and token,
// a program of the API starts and stops captures and never had the token.
for (const [language, words] of [
  ["en", {
    browser: { ask: ["extension", "port and token"], not: ["start and stop captures"], revoke: ["new token", "captures in progress end"], revokeNot: ["go on"] },
    program: { ask: ["program", "start and stop captures", "titles", "hosts", "folders"], not: ["extension", "port and token"], revoke: ["stay as they are", "captures in progress go on"], revokeNot: ["new token", "captures in progress end"] },
  }],
  ["de", {
    browser: { ask: ["Erweiterung", "Port und Token"], not: ["starten und stoppen"], revoke: ["neuen Token", "laufende Aufnahmen enden"], revokeNot: ["gehen weiter"] },
    program: { ask: ["Programm", "starten und stoppen", "Titel", "Hosts", "Ordner"], not: ["Erweiterung", "Port und Token"], revoke: ["bleiben, wie sie sind", "laufende Aufnahmen gehen weiter"], revokeNot: ["neuen Token", "laufende Aufnahmen enden"] },
  }],
]) {
  for (const [kind, browser, name] of [["browser", "chrome", "Chrome"], ["program", "my player (API)", "my player (API)"]]) {
    const what = `${language}, ${kind}`;
    const want = words[kind];
    const snap = structuredClone(SNAPSHOT);
    snap.sink.state = "running";
    snap.browser.link.connections = [{ id: 7, approved: false, browser, profile: "ab12cd34", tabs: [], sources: null }];
    snap.browser.link.approvals = [{ instance: "x-1", profile: "ab12cd34", browser, approved_at: 1, connected: true }];
    const app = loadApp({ get_settings: () => ({ ...SETTINGS, language }), snapshot: () => snap, phone_devices: () => [] });
    await settle();
    const question = allText(app.byId("pairing"));
    for (const w of [name, ...want.ask]) check(question.includes(w), `pairing (${what}) says "${w}": ${question}`);
    for (const w of want.not) check(!question.includes(w), `pairing (${what}) does not say "${w}": ${question}`);
    app.page(`askRevoke(${JSON.stringify(snap.browser.link.approvals[0])})`);
    const text = app.byId("confirm-text").textContent;
    for (const w of [name, "ab12cd34", ...want.revoke]) check(text.includes(w), `revoking (${what}) says "${w}": ${text}`);
    for (const w of want.revokeNot) check(!text.includes(w), `revoking (${what}) does not say "${w}": ${text}`);
  }
}

// The source policy of a paired browser: every group and state has its words, a locked tab says so and cannot be
// captured, and the settings show and change what the extension holds.
{
  const policy = readFileSync(join(ui, "..", "..", "..", "..", "extension", "src", "source-policy.js"), "utf8");
  const groups = [...policy.matchAll(/^  (\w+): \{$|^  (\w+): \{ state:/gm)].map((m) => m[1] ?? m[2]);
  check(groups.includes("social") && groups.includes("ard"), `the groups of the extension are found (${groups})`);
  for (const g of groups) if (g !== "ard" && g !== "zdf") check(`src.${g}` in en, `no words for the source group ${g}`);
  for (const s of ["off", "released", "unlocked", "unknown", "locked", "partly"]) check(`src.${s}` in en, `no words for the source state ${s}`);

  const all = (node) => [node, ...(node?.children ?? []).flatMap(all)];
  const tab = (id, state, more = {}) => ({ id, title: `t${id}`, host: "h", favicon: null, drm: false, tapping: false, active: false, source: { group: "social", state }, ...more });
  const conn = (id, sources, tabs = []) => ({ id, approved: true, browser: "chrome", profile: `p${id}`, tabs, sources });
  const held = { on: true, unlocked: [], own: ["tv.lan"], learning: [], lockable: ["obfuscated", "social"] };
  const snap = structuredClone(SNAPSHOT);
  snap.sink.state = "running";
  snap.browser.link.connections = [conn(3, held, [tab(1, "locked"), tab(2, "partly"), tab(4, "locked", { tapping: true }), { ...tab(5, ""), source: null }]), conn(4, { ...held, own: ["nas.lan"] })];
  const sent = [];
  let refuse = "";
  const app = loadApp({
    get_settings: () => SETTINGS,
    snapshot: () => snap,
    phone_devices: () => [],
    browser_sources: ({ conn: id, sources }) => {
      if (refuse) throw refuse;
      sent.push([id, sources]);
      Object.assign(snap.browser.link.connections.find((c) => c.id === id).sources, sources, { own: ["tv.lan", "new.lan"] });
      return null;
    },
  });
  await settle();
  const nodes = all(app.byId("tabs"));
  const button = (id) => nodes.find((n) => n.attrs?.["data-fid"] === `tab:3:${id}`);
  check("disabled" in button(1).attrs && !("disabled" in button(2).attrs) && !("disabled" in button(5).attrs), "a locked tab cannot be captured, a partly locked one and one without a verdict can");
  check(!("disabled" in button(4).attrs) && button(4).textContent === "Stop", "a chosen tab that got locked can be stopped");
  check(nodes.filter((n) => n.textContent === "social media - locked: nothing is copied (Settings, Sources)").length === 2, "a locked tab names its group and what that means");
  check(!nodes.some((n) => n.textContent === "capturing"), "a chosen tab that is locked is not shown as capturing");

  const own = app.byId("src-own");
  const boxes = () => app.byId("src-groups").children.map((l) => l.children[0]);
  check(app.byId("src-form").hidden === false && own.value === "tv.lan" && app.byId("src-on").checked === true && boxes().length === 2, "the settings show the policy of the first browser");
  own.value = "tv.lan\nbad host";
  boxes()[1].checked = true;
  app.byId("src-form").fire("input", own);
  app.page('state.signature = ""; render(state.snap)');
  check(own.value === "tv.lan\nbad host" && boxes()[1].checked === true, "a redraw leaves what is typed alone");
  refuse = '"bad host" is no host name';
  app.byId("src-form").fire("submit");
  await settle();
  check(app.byId("src-error").hidden === false && app.byId("src-error").textContent.includes("bad host") && own.value.includes("bad host"), "a refused save says why and keeps what is typed");
  check(app.byId("src-save").disabled === false, "the running sink does not lock the sources");
  refuse = "";
  app.byId("src-form").fire("submit");
  await settle();
  check(JSON.stringify(sent) === '[[3,{"on":true,"unlocked":["social"],"own":["tv.lan","bad host"],"learning":[""]}]]', `the change goes to the shown browser (${JSON.stringify(sent)})`);
  check(own.value === "tv.lan\nnew.lan" && app.byId("src-error").hidden === true, "after the save the fields show what the browser holds");
  app.byId("src-browser").value = "4";
  app.byId("src-form").fire("input", app.byId("src-browser"));
  check(own.value === "nas.lan", "another browser shows its own policy");
  snap.browser.link.connections = [];
  await app.page("refresh()");
  check(app.byId("src-form").hidden === true && app.byId("src-hint").textContent === en.srcNone, "without a connected browser there is only a hint");
}

// "Open in takt" stands beside "Open result": only with a result, for exactly this capture, and the page says what is
// missing in its own words. Another reason is shown as it came.
{
  const all = (node) => [node, ...(node?.children ?? []).flatMap(all)];
  const capture = (id, muxed) => ({ id, title: id, url: "https://h/", host: "h", started: 1766450000, duration_ms: 5000, bytes: 9e9, segments: 5, inits: 1, bad_lines: 0, source_buffers: [], live: false, kept: true, drm: false, muxed, result_bytes: 1 });
  const snap = structuredClone(SNAPSHOT);
  snap.captures = [capture("1_done", true), capture("2_raw", false)];
  const opened = [];
  let answer = null;
  const app = loadApp({
    get_settings: () => SETTINGS,
    snapshot: () => snap,
    phone_devices: () => [],
    open_in_takt: (args) => {
      opened.push(args);
      if (answer) throw answer;
    },
  });
  await settle();
  const button = (id) => all(app.byId("list")).find((n) => n.attrs?.["data-fid"] === `${id}:takt`);
  check(button("1_done").textContent === en.openInTakt && !("disabled" in button("1_done").attrs), "takt: offered for a capture with a result");
  check("disabled" in button("2_raw").attrs, "takt: a capture without a result cannot be opened");
  button("1_done").fire("click");
  await settle();
  check(JSON.stringify(opened) === '[{"id":"1_done"}]', `takt: exactly this capture is opened (${JSON.stringify(opened)})`);
  check(!app.byId("toast").textContent, "takt: nothing is said when it opened");
  for (const [said, words] of [["no-takt", en["takt.no-takt"]], ["no-library", en["takt.no-library"]], ["not-started", en["takt.not-started"]], ["capture not found", "capture not found"]]) {
    answer = said;
    button("1_done").fire("click");
    await settle();
    check(app.byId("toast").textContent === `${en.openInTakt}: ${words}`, `takt: ${said} is said (${app.byId("toast").textContent})`);
  }
}

// Only watching: offered where the extension can do it, shown for as long as it runs, and never with what a kept
// capture offers. Without the promise of the sink the page says that nothing is sent.
{
  const all = (node) => [node, ...(node?.children ?? []).flatMap(all)];
  const tab = (id, more) => ({ id, title: `t${id}`, host: "h", favicon: null, drm: false, tapping: false, active: false, source: null, watch: null, ...more });
  const capture = (id, kept) => ({ id, title: id, url: "https://h/", host: "h", started: 1766450000, duration_ms: 5000, bytes: 9e9, segments: 5, inits: 1, bad_lines: 0, source_buffers: [], live: true, kept, drm: false, muxed: false, result_bytes: 0 });
  const snap = structuredClone(SNAPSHOT);
  snap.sink.state = "running";
  const tabs = [
    tab(1, {}), tab(2, { watch: "ready" }), tab(3, { watch: "ready", drm: true }), tab(4, { watch: "ready", source: { group: "social", state: "locked" } }),
    tab(5, { watch: "only", tapping: true }), tab(6, { watch: "refused", tapping: true }), tab(7, { watch: "ready", tapping: true }),
  ];
  snap.browser.link.connections = [{ id: 3, approved: true, browser: "chrome", profile: "p3", tabs, sources: null }];
  snap.captures = [capture("1_kept", true)];
  const taps = [];
  let asked = 0;
  let broken = false;
  const app = loadApp({
    get_settings: () => SETTINGS,
    snapshot: () => snap,
    phone_devices: () => [],
    browser_tap: (args) => void taps.push(args),
    watched: () => {
      asked++;
      if (broken) throw "the sink did not answer in time";
      return [{ capture: "2_a-watch", bytes: 3 * 1024 ** 3, seconds: 540 }];
    },
  });
  await settle();
  const button = (fid) => all(app.byId("tabs")).find((n) => n.attrs?.["data-fid"] === fid);
  const row = (id) => all(app.byId("tabs")).find((n) => n.className === "tabrow" && all(n).includes(button(`tab:3:${id}`)));
  const says = (id, key) => allText(row(id)).includes(en[key]);
  check([1, 5, 6, 7].every((id) => !button(`watch:3:${id}`)), "only watching is not offered by an old extension nor for a chosen tab");
  check(!("disabled" in button("watch:3:2").attrs) && [3, 4].every((id) => "disabled" in button(`watch:3:${id}`).attrs), "a protected or locked tab cannot be watched either");
  button("watch:3:2").fire("click");
  button("tab:3:2").fire("click");
  button("tab:3:5").fire("click");
  await settle();
  check(JSON.stringify(taps) === '[{"conn":3,"tab":2,"on":true,"keep":false},{"conn":3,"tab":2,"on":true,"keep":true},{"conn":3,"tab":5,"on":false,"keep":true}]', `each button says what it is for (${JSON.stringify(taps)})`);
  check(says(5, "badgeWatched") && !says(5, "badgeCapturing"), "a tab that is only watched says so");
  check(says(6, "watchRefused") && !says(6, "badgeWatched") && !says(6, "badgeCapturing"), "without the promise nothing is said to run");
  check(says(7, "badgeCapturing") && !says(7, "badgeWatched"), "a kept one is captured");
  check(asked === 0, "the sink is not asked while nothing is only watched");

  snap.captures = [capture("2_a-watch", false), capture("1_kept", true)];
  await app.page("refresh()");
  const [watched, kept] = app.byId("list").children;
  const text = allText(watched);
  check(asked === 1 && text.includes("3.00 GiB") && text.includes("9:00") && !text.includes("8.38"), `the card says what is on the disk now (${text})`);
  check(text.includes(en.badgeWatched) && text.includes(en.watchedNote), "and that nothing is kept");
  check(!all(watched).some((n) => n.attrs?.["data-fid"]) && all(kept).filter((n) => n.attrs?.["data-fid"]).length === 5, "it has no buttons, a kept one has all of them");
  broken = true;
  await app.page("refresh()");
  check(app.byId("list").children.length === 2 && !allText(app.byId("list").children[0]).includes("GiB"), "a sink that does not answer only leaves the numbers out");
}

// The settings panel warns when broad groups may read config.json (SRV-14), with the
// group names translated, and says when the check itself failed. No warning otherwise.
const texts = (node) => (node?.children ?? []).map((c) => c.textContent);
for (const [language, access, want] of [
  ["en", { state: "exposed", groups: ["everyone", "authenticated-users"] }, ["Other accounts can read config.json.", "Everyone, Authenticated Users may read"]],
  ["de", { state: "exposed", groups: ["users"] }, ["Andere Konten können config.json lesen.", "Benutzer dürfen"]],
  ["en", { state: "unknown", error: "access denied" }, ["Access to config.json was not checked.", "access denied"]],
  ["en", null, null],
]) {
  const app = loadApp({ get_settings: () => ({ ...SETTINGS, language }), snapshot: () => ({ ...SNAPSHOT, config_access: access }) });
  await settle();
  const box = app.byId("config-access");
  const what = `config access ${JSON.stringify(access)} (${language})`;
  if (!want) {
    check(box.children.length === 0, `${what}: no warning`);
    continue;
  }
  check(box.children.length === 1, `${what}: one warning, not ${box.children.length}`);
  const [title, body] = texts(box.children[0]);
  check(title === want[0], `${what}: title ${title}`);
  check(typeof body === "string" && body.includes(want[1]), `${what}: body ${body}`);
}

// Started inside a packaged app, the browser panel says that no browser will find it and how to start it instead; the
// package's name is text. A normal start, and an older answer without the field, show nothing.
for (const [language, container, want] of [
  ["en", "Claude_pzs8sxrjxfjjc", ["No browser will find this app.", "start it from the Start menu or Explorer"]],
  ["de", "<img src=x>", ["Kein Browser wird diese App finden.", "starte es über das Startmenü oder den Explorer"]],
  ["en", null, null],
  ["en", undefined, null],
]) {
  const app = loadApp({ get_settings: () => ({ ...SETTINGS, language }), snapshot: () => ({ ...SNAPSHOT, browser: { ...SNAPSHOT.browser, container } }) });
  await settle();
  const box = app.byId("browser-container");
  const what = `container ${JSON.stringify(container)} (${language})`;
  if (!want) {
    check(box.children.length === 0, `${what}: no warning`);
    continue;
  }
  check(box.children.length === 1, `${what}: one warning, not ${box.children.length}`);
  const [title, body] = texts(box.children[0]);
  check(title === want[0], `${what}: title ${title}`);
  check(typeof body === "string" && body.includes(want[1]) && body.includes(`(${container})`), `${what}: body ${body}`);
}

// The notice about an unreadable config.json ends the error text with a full stop before the next sentence:
// config.rs gives one without, and one that already ends with a stop gets no second one.
for (const [language, error, want] of [
  ["en", "C:\\x\\config.json is not valid: expected value at line 1 column 1", "line 1 column 1. Defaults are active;"],
  ["de", "cannot read C:\\x\\config.json: access denied", "access denied. Es gelten die Standardwerte;"],
  ["en", "cannot open config.json.", "config.json. Defaults are active;"],
]) {
  const app = loadApp({ get_settings: () => ({ ...SETTINGS, language }), snapshot: () => ({ ...SNAPSHOT, config_error: error }) });
  await settle();
  const banner = app.byId("notices").children[0]; // the config notice comes first
  const body = banner ? texts(banner)[1] : undefined;
  check(typeof body === "string" && body.includes(want), `config notice (${language}) "${error}": body ${body}`);
}

// ---- the phones panel -------------------------------------------------------

// The QR code keeps its two fixed colours in both themes, far apart.
{
  const fixed = Object.fromEntries([...palette.matchAll(/--(accent-\d+):\s*(#[0-9a-fA-F]{6});/g)].map((m) => [m[1], m[2]]));
  check(/\.qr-light \{ fill: var\(--accent-50\); \}/.test(css) && /\.qr-dark \{ fill: var\(--accent-900\); \}/.test(css), "the QR code takes the palette's fixed accent steps");
  check(fixed["accent-50"] && fixed["accent-900"] && ratio(fixed["accent-900"], fixed["accent-50"]) >= 7, "the QR code's dark on its light has 7 or more");
}

const EVIL = `<img src=x onerror=alert(1)>`;
const PHONE = { id: "ab".repeat(16), name: EVIL, paired: 1700000000, last_used: null, open: 1 };
const PAIRING = { tailnet: "pc.example.ts.net", link: "https://pc.example.ts.net/#streamtap-pair=1&code=" + "0f".repeat(16), code: "0f".repeat(16), ttl: 60, qr: ["101", "010", "111"] };

// Without a tailnet name, and with the sink stopped: said, and nothing is asked of the sink.
for (const [tailnet, running, want] of [
  ["", true, "Enter the name of this PC in the tailnet above"],
  ["pc.example.ts.net", false, "Start the sink (header) to pair a phone"],
]) {
  const asked = [];
  const app = loadApp({
    get_settings: () => ({ ...SETTINGS, tailnet }),
    snapshot: () => ({ ...SNAPSHOT, sink: { state: running ? "running" : "stopped" } }),
    phone_devices: () => (asked.push("devices"), []),
  });
  await settle();
  app.byId("phones-toggle").fire("click");
  await settle();
  const what = `phones (${tailnet || "no name"}, ${running ? "running" : "stopped"})`;
  check(app.byId("phones-state").textContent.startsWith(want), `${what}: ${app.byId("phones-state").textContent}`);
  check(app.byId("phone-pair").disabled === true && app.byId("phones-refresh").disabled === true, `${what}: pairing and refresh are off`);
  check(asked.length === 0, `${what}: the sink is not asked`);
  check(app.byId("serve-box").hidden === !tailnet, `${what}: the Serve command shows only with a name`);
  check(app.byId("tailnet").disabled === running, `${what}: the name can only change while the sink is stopped`);
  if (tailnet) check(app.byId("serve-cmd").textContent === "tailscale serve --bg 17650", `${what}: the command carries the port`);
}

// The whole flow while the sink runs.
{
  const backend = { list: [], pairs: 0, revoked: [], saved: [] };
  const app = loadApp({
    get_settings: () => ({ ...SETTINGS, tailnet: "pc.example.ts.net" }),
    snapshot: () => ({ ...SNAPSHOT, sink: { state: "running" } }),
    phone_devices: () => backend.list,
    phone_pair: () => (backend.pairs++, PAIRING),
    phone_revoke: ({ id }) => {
      backend.revoked.push(id);
      backend.list = backend.list.filter((p) => p.id !== id);
      return null;
    },
    save_settings: (args) => (backend.saved.push(args), { ...SETTINGS, tailnet: args.tailnet }),
  });
  await settle();
  app.byId("phones-toggle").fire("click");
  await settle();
  check(app.byId("phones-state").textContent === "Phones reach this sink as https://pc.example.ts.net, once Tailscale Serve forwards it.", "phones: the ready line names the address");
  check(allText(app.byId("phones-list")).includes("No phone is paired yet."), "phones: an empty list says so");
  check(app.byId("pairing-box").hidden === true, "phones: no code before it is asked for");

  app.byId("phone-pair").fire("click");
  await settle();
  check(backend.pairs === 1 && app.byId("pairing-box").hidden === false, "phones: the pairing code is shown");
  const qr = app.byId("pairing-qr").children[0];
  check(qr?.attrs.role === "img" && qr.attrs["aria-label"] === "QR code of the pairing link", "phones: the QR code is an image with a name");
  check(qr?.attrs.viewBox === "0 0 11 11", "phones: the QR code has its quiet zone of four modules");
  check(qr?.children[1]?.attrs.d === "M4 4h1v1h-1zM6 4h1v1h-1zM5 5h1v1h-1zM4 6h1v1h-1zM5 6h1v1h-1zM6 6h1v1h-1z", `phones: the QR code draws the dark modules (${qr?.children[1]?.attrs.d})`);
  check(app.byId("pairing-code").textContent === PAIRING.code && app.byId("pairing-link").textContent === PAIRING.link && app.byId("pairing-pc").textContent === "pc.example.ts.net", "phones: the code, the link and the PC are on the page as text");

  // The phone pairs: at the next poll it is in the list, the code leaves the page.
  backend.list = [PHONE];
  await app.page("tick()");
  await settle();
  check(app.byId("pairing-box").hidden === true && app.byId("pairing-code").textContent === "" && app.byId("pairing-qr").children.length === 0, "phones: a used code leaves the page");
  check(app.byId("toast").textContent.startsWith("Phone paired:"), "phones: the new phone is announced");
  const row = app.byId("phones-list").children[0];
  check(row.children[0].textContent === EVIL, "phones: a phone's name is text, whatever it holds");
  check(allText(row).includes("connected") && allText(row).includes("last used never"), "phones: the row says connected and never used");

  // A code that runs out leaves the page and is said.
  app.byId("phone-pair").fire("click");
  await settle();
  check(app.byId("pairing-box").hidden === false, "phones: a second code is shown");
  app.page("state.phones.pairing.until = Date.now() - 1");
  await app.page("tick()");
  await settle();
  check(app.byId("pairing-box").hidden === true && app.byId("pairing-link").textContent === "", "phones: a code past its minute leaves the page");
  check(app.byId("phones-state").textContent === "The pairing code has run out. Show a new one.", "phones: the expiry is said");

  // Closing the panel drops a code on show.
  app.byId("phone-pair").fire("click");
  await settle();
  app.byId("phones-toggle").fire("click");
  await settle();
  check(app.page("state.phones.pairing") === null, "phones: closing the panel drops the code");
  app.byId("phones-toggle").fire("click");
  await settle();

  // Revoking asks first, names the phone, and touches only that phone.
  row.children.at(-1).fire("click");
  const dialog = app.byId("confirm");
  check(dialog.open === true && app.byId("confirm-text").textContent.includes(EVIL), "phones: the revoke asks first and names the phone");
  check(backend.revoked.length === 0, "phones: nothing is revoked before the answer");
  dialog.returnValue = "ok";
  dialog.fire("close");
  await settle();
  check(backend.revoked.join() === PHONE.id, "phones: the revoke carries the phone's id");
  check(allText(app.byId("phones-list")).includes("No phone is paired yet."), "phones: the list is read again after the revoke");

  // Saving the settings form keeps the tailnet name.
  app.byId("port").value = "17651";
  app.byId("dir").value = "C:/c";
  app.byId("settings-form").fire("submit");
  await settle();
  check(backend.saved.at(-1)?.tailnet === "pc.example.ts.net" && backend.saved.at(-1)?.port === 17651, "phones: saving port and folder keeps the tailnet name");
}

// A duration is written by Intl.DurationFormat in the page's language where the browser has it, by hand where not.
{
  const app = loadApp({ get_settings: () => SETTINGS, snapshot: () => SNAPSHOT });
  await settle();
  const real = app.page("typeof Intl.DurationFormat") === "function";
  if (real) {
    check(app.page("fmtDuration(3723000)") === "1:02:03" && app.page("fmtDuration(307000)") === "05:07", "duration: the browser's own format reads h:mm:ss and mm:ss");
    app.page("globalThis.seen = []; Intl.DurationFormat = class { constructor(lang, opts) { seen.push(lang, opts.style); } format(parts) { return `via Intl ${parts.minutes}`; } }");
    check(app.page("fmtDuration(307000)") === "via Intl 5" && app.page("seen.join()") === "en,digital", "duration: the page's language goes to Intl.DurationFormat");
  }
  app.page("delete Intl.DurationFormat");
  check(app.page("fmtDuration(3723000)") === "1:02:03" && app.page("fmtDuration(307000)") === "05:07" && app.page("fmtDuration(0)") === "00:00", "duration: without Intl.DurationFormat the hand-made form says the same");
}

// A refused save marks the field the sink names, never one picked by the words of the sentence.
{
  let refusal;
  const app = loadApp({
    get_settings: () => SETTINGS,
    snapshot: () => SNAPSHOT,
    save_settings: () => {
      throw refusal;
    },
  });
  await settle();
  // The sentence is about a port in the folder's name: only the field of the answer counts.
  refusal = { field: "dir", message: "the port of the captures folder is odd" };
  app.byId("settings-form").fire("submit");
  await settle();
  check(app.byId("settings-error").hidden === false && app.byId("settings-error").textContent.endsWith("the port of the captures folder is odd"), "form: the sentence of the answer stands in the form");
  check(app.byId("dir").attrs["aria-invalid"] === "true" && app.byId("dir").focused === true, "form: the field of the answer is marked and takes the focus");
  check(app.byId("port").attrs["aria-invalid"] === "false" && !app.byId("port").focused, "form: a word in the sentence marks no other field");
  refusal = "stop the sink first";
  app.byId("settings-form").fire("submit");
  await settle();
  check(app.byId("settings-error").textContent.endsWith("stop the sink first") && app.byId("dir").attrs["aria-invalid"] === "false" && app.byId("port").attrs["aria-invalid"] === "false", "form: an error without a field marks none, and the marks of the last try are gone");
  refusal = { field: "tailnet", message: "no name" };
  app.byId("tailnet-form").fire("submit");
  await settle();
  check(app.byId("tailnet").attrs["aria-invalid"] === "true" && app.byId("tailnet-error").textContent.endsWith("no name"), "form: the tailnet form marks its field by the field of the answer");
}

// The name is saved as the sink takes it, with port and folder as they are.
{
  const saved = [];
  const app = loadApp({
    get_settings: () => ({ ...SETTINGS, tailnet: "" }),
    snapshot: () => SNAPSHOT,
    save_settings: (args) => (saved.push(args), { ...SETTINGS, tailnet: args.tailnet }),
  });
  await settle();
  app.byId("tailnet").value = "  HTTPS://PC.Example.ts.net/ ";
  app.byId("tailnet-form").fire("submit");
  await settle();
  check(JSON.stringify(saved[0]) === JSON.stringify({ port: 17650, capturesDir: "C:/c", tailnet: "pc.example.ts.net" }), `phones: the name is saved cleaned (${JSON.stringify(saved[0])})`);
  check(app.byId("toast").textContent.startsWith("Tailnet name saved"), "phones: saving the name is confirmed");
  check(app.byId("serve-box").hidden === false, "phones: the Serve command appears with the name");
}

// A sink that cannot be asked is said in the panel, not only in a toast.
{
  const app = loadApp({
    get_settings: () => ({ ...SETTINGS, tailnet: "pc.example.ts.net", language: "de" }),
    snapshot: () => ({ ...SNAPSHOT, sink: { state: "running" } }),
    phone_devices: () => {
      throw "the sink did not answer in time";
    },
    phone_pair: () => {
      throw "the sink did not answer in time";
    },
  });
  await settle();
  app.byId("phones-toggle").fire("click");
  await settle();
  const line = app.byId("phones-state");
  check(line.textContent === "Der Sink ließ sich nicht fragen: the sink did not answer in time" && line.className === "hint bad", `phones: an error is said in the panel (${line.textContent})`);
  check(allText(app.byId("phones-list")).includes("solange der Sink läuft"), "phones: an unknown list is not shown as an empty one");
  app.byId("phone-pair").fire("click");
  await settle();
  check(app.byId("pairing-box").hidden === true && line.className === "hint bad", "phones: a failed pairing shows no code");
}

if (failures) {
  console.error(`${failures} check(s) failed`);
  process.exit(1);
}
console.log("app UI: i18n tables, keys, theme contrast, the revoke flow and the config access warning ok");
