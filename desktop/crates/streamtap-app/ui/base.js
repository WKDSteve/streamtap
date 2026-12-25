// What every part of the page uses: the call to the app, the state, building nodes, numbers and dates, saving a form.

"use strict";

const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
const $ = (id) => document.getElementById(id);
const t = I18N.t;

// The sink pushes nothing to the page (no Tauri event is emitted yet), so the page asks: 2 s keeps a running capture's
// size and segment count current without a visible lag, and the poll costs one local call (it stops while the window is
// hidden, see startPolling).
const POLL_MS = 2000;
const LANGUAGES = ["system", "de", "en"];
const THEMES = ["system", "light", "dark"];

const state = {
  snap: null,
  settings: null,
  tokenShown: false,
  settingsOpen: false,
  browserOpen: false,
  phonesOpen: false,
  // The phones panel: the paired phones (null: not known), the pairing code on show, why the sink could not be asked.
  phones: { list: null, pairing: null, expired: false, error: "", ticks: 0 },
  // What the captures hold on the disk that are only watched, by id.
  held: {},
  signature: "",
  // Fields the user typed into and has not saved: a redraw must not write the stored value over them.
  dirty: new Set(),
  busy: false,
  // Language and theme as stored ("system" follows the webview / the OS).
  prefs: { language: "system", theme: "system" },
};

const el = (tag, props = {}, ...children) => {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(props)) {
    if (k === "class") node.className = v;
    else if (k === "text") node.textContent = v;
    else if (k === "rich") I18N.fill(node, v);
    else if (k.startsWith("on")) node.addEventListener(k.slice(2), v);
    else if (v === true) node.setAttribute(k, "");
    else if (v !== false && v != null) node.setAttribute(k, v);
  }
  for (const c of children) if (c != null) node.append(c);
  return node;
};

const fmtNumber = (v, digits) => v.toLocaleString(I18N.lang, { minimumFractionDigits: digits, maximumFractionDigits: digits });

const fmtBytes = (n) => {
  if (!n) return "0 B";
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let i = 0;
  let v = n;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${i === 0 ? v : fmtNumber(v, v < 10 ? 2 : 1)} ${units[i]}`;
};

// A duration is written by the browser in the page's language (Intl.DurationFormat: Baseline 2025, so only where it
// exists), else by hand in the same shape: h:mm:ss, mm:ss under an hour.
const fmtDuration = (ms) => {
  const s = Math.floor(ms / 1000);
  const parts = { hours: Math.floor(s / 3600), minutes: Math.floor((s % 3600) / 60), seconds: s % 60 };
  if (typeof Intl.DurationFormat === "function") {
    try {
      return new Intl.DurationFormat(I18N.lang, { style: "digital", hoursDisplay: "auto" }).format(parts);
    } catch {
      // A language the browser does not know for it: the hand-made form below.
    }
  }
  const p = (x) => String(x).padStart(2, "0");
  return parts.hours ? `${parts.hours}:${p(parts.minutes)}:${p(parts.seconds)}` : `${p(parts.minutes)}:${p(parts.seconds)}`;
};

const fmtDate = (secs) => (secs ? new Date(secs * 1000).toLocaleString(I18N.lang) : t("unknownTime"));

let toastTimer = 0;
const toast = (msg) => {
  const box = $("toast");
  box.textContent = msg;
  box.hidden = false;
  clearTimeout(toastTimer);
  // UI delay: the message stays readable for 5 s, then goes away by itself (a new toast restarts the time).
  toastTimer = setTimeout(() => (box.hidden = true), 5000);
};

const run = async (label, fn) => {
  try {
    await fn();
  } catch (e) {
    toast(`${label}: ${e}`);
  }
  await refresh();
};

// A save of a form: the button waits for the answer (no second save while one is out), an error stands in the
// form where it stays (not in a toast that goes after 5 s), the field it names is marked and takes the focus. A refused
// setting arrives as { field, message }; the field is one of the form's, or absent: an error that names none marks none.
const describing = (id, bad, error = "") => [id === "tailnet" ? "tailnet-hint" : "", bad ? error : ""].filter(Boolean).join(" ");
const setDescribed = (id, ids) => (ids ? $(id).setAttribute("aria-describedby", ids) : $(id).removeAttribute("aria-describedby"));
const saving = async (form, button, error, label, fields, fn) => {
  $(error).hidden = true;
  $(error).textContent = "";
  for (const id of fields) {
    $(id).setAttribute("aria-invalid", "false");
    // The words describe a field only while it is invalid (a described-by text is read out whatever it says).
    setDescribed(id, describing(id, false));
  }
  $(button).disabled = true;
  $(form).setAttribute("aria-busy", "true");
  try {
    await fn();
  } catch (e) {
    const words = `${label}: ${e?.message ?? e}`;
    $(error).textContent = words;
    $(error).hidden = false;
    const bad = fields.filter((id) => id === e?.field);
    for (const id of bad) {
      $(id).setAttribute("aria-invalid", "true");
      setDescribed(id, describing(id, true, error));
    }
    if (bad.length) $(bad[0]).focus();
  }
  $(form).setAttribute("aria-busy", "false");
  // The sink running locks the button (renderSettings; not the sources); the redraw below may not run when nothing else changed.
  $(button).disabled = button !== "src-save" && state.snap?.sink.state === "running";
  await refresh();
};
