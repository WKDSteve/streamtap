// The UI only talks to the app's own Tauri commands (see capabilities/main.json).
// Every string from disk or from the page (titles, URLs, MIME types) is set with
// textContent, never as HTML. UI texts come from I18N (i18n.js); error texts of the
// commands stay as the app sends them (English).

"use strict";

const render = (snap) => {
  const sig = JSON.stringify([snap, state.settings, state.tokenShown, state.busy, I18N.lang, state.phones, state.held]);
  if (sig === state.signature) return;
  state.signature = sig;
  const focusId = document.activeElement?.dataset?.fid;
  renderHeader(snap);
  renderNotices(snap);
  renderEmpty(snap);
  renderList(snap);
  renderSettings(snap);
  renderLog(snap);
  renderPairing(snap);
  renderBrowser(snap);
  renderSources(snap);
  renderPhones(snap);
  if (focusId) document.querySelector(`[data-fid="${CSS.escape(focusId)}"]`)?.focus();
};

const refresh = async () => {
  try {
    if (!state.settings) {
      state.settings = await invoke("get_settings");
      takePrefs(state.settings);
      applyPrefs();
    }
    state.snap = await invoke("snapshot");
    // Drawn first: asking the sink about the phones may take a while when it does not answer.
    render(state.snap);
    await tickHeld();
    await tickPhones();
    render(state.snap);
  } catch (e) {
    $("sink-text").textContent = t("appError", { error: e });
  }
};

$("sink-toggle").addEventListener("click", async () => {
  state.busy = true;
  const running = state.snap?.sink.state === "running";
  await run(running ? t("stop") : t("start"), () => invoke(running ? "stop_sink" : "start_sink"));
  state.busy = false;
  await refresh();
});

let polling = false;
const tick = async () => {
  if (polling) return;
  polling = true;
  await refresh();
  polling = false;
};

// The sink pushes nothing to the page (no Tauri event is emitted yet), so the snapshot is polled. It is polled
// only while the window is visible: a minimised or hidden window runs no timer, and showing it again asks at once.
let pollTimer = 0;
const startPolling = () => {
  if (!pollTimer) pollTimer = setInterval(tick, POLL_MS);
};
const stopPolling = () => {
  clearInterval(pollTimer);
  pollTimer = 0;
};
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden") {
    stopPolling();
  } else {
    tick();
    startPolling();
  }
});

// Until the stored preferences arrive, the page follows the webview's language.
applyPrefs();
tick();
if (document.visibilityState !== "hidden") startPolling();
