// The settings with the token, and the log.

"use strict";

// Broad groups that may read config.json, by the stable id the app sends (SRV-14).
const GROUP_KEYS = {
  everyone: "groupEveryone",
  users: "groupUsers",
  "authenticated-users": "groupAuthenticatedUsers",
  interactive: "groupInteractive",
  local: "groupLocal",
  guests: "groupGuests",
  "domain-users": "groupDomainUsers",
  "all-app-packages": "groupAllAppPackages",
};

const renderConfigAccess = (snap) => {
  const box = $("config-access");
  const access = snap.config_access;
  if (!access) {
    box.replaceChildren();
    return;
  }
  if (access.state === "exposed") {
    const groups = (access.groups ?? []).map((g) => (GROUP_KEYS[g] ? t(GROUP_KEYS[g]) : String(g))).join(", ");
    box.replaceChildren(notice("warn", t("configAccessTitle"), t("configAccessBody", { groups })));
  } else {
    box.replaceChildren(notice("warn", t("configAccessUnknownTitle"), t("configAccessUnknownBody", { error: access.error ?? "" })));
  }
};

const renderSettings = (snap) => {
  renderConfigAccess(snap);
  const running = snap.sink.state === "running";
  const s = state.settings;
  $("settings-lock").hidden = !running;
  for (const id of ["port", "dir", "token-new", "settings-save"]) $(id).disabled = running;
  if (s && !state.dirty.has("port")) $("port").value = s.port;
  if (s && !state.dirty.has("dir")) $("dir").value = s.captures_dir;
  if (s) $("token").value = s.token;
  $("token").type = state.tokenShown ? "text" : "password";
  $("token-show").textContent = state.tokenShown ? t("hide") : t("show");
  $("token-show").setAttribute("aria-pressed", String(state.tokenShown));
  $("fact-ffmpeg").textContent = snap.ffmpeg || t("notFoundOnPath");
  $("fact-sink").textContent = snap.sink_path || t("notFound");
};

const renderLog = (snap) => {
  const pre = $("log");
  const atEnd = pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 8;
  pre.textContent = snap.log.length ? snap.log.join("\n") : t("noOutput");
  if (atEnd) pre.scrollTop = pre.scrollHeight;
};

$("settings-toggle").addEventListener("click", () => {
  state.settingsOpen = !state.settingsOpen;
  $("settings").hidden = !state.settingsOpen;
  $("settings-toggle").setAttribute("aria-expanded", String(state.settingsOpen));
  if (state.settingsOpen) $("port").focus();
});

// A field with an edit in it is the user's until it is saved, whether the focus is in it or not.
for (const id of ["port", "dir", "tailnet"]) $(id).addEventListener("input", () => state.dirty.add(id));

$("settings-form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  saving("settings-form", "settings-save", "settings-error", t("saveSettings"), ["port", "dir"], async () => {
    state.settings = await invoke("save_settings", { port: Number($("port").value), capturesDir: $("dir").value, tailnet: state.settings?.tailnet ?? "" });
    state.dirty.delete("port");
    state.dirty.delete("dir");
    toast(t("settingsSaved"));
  });
});

$("token-show").addEventListener("click", () => {
  state.tokenShown = !state.tokenShown;
  if (state.snap) render(state.snap);
});

const copyText = async (text) => {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    // Fall back to selecting the (readonly) field for a manual Ctrl+C.
    const input = $("token");
    const prev = input.type;
    input.type = "text";
    input.select();
    const ok = document.execCommand?.("copy") ?? false;
    input.type = prev;
    return ok;
  }
};

$("token-copy").addEventListener("click", async () => {
  if (!state.settings) return;
  toast((await copyText(state.settings.token)) ? t("tokenCopied") : t("copyFailed"));
});

$("token-new").addEventListener("click", () =>
  run(t("newToken"), async () => {
    state.settings = await invoke("regenerate_token");
    toast(t("newTokenCreated"));
  }),
);
