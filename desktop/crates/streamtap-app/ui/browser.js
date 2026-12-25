// The browser link: pairing, the paired browsers and programs, the source policy.

"use strict";

const BROWSER_NAMES = { chrome: "Chrome", edge: "Edge", brave: "Brave" };
// The app puts the mark behind the name of a program of the API; a browser can only be one of a few fixed words.
const isProgram = (c) => c.browser.endsWith("(API)");
const browserName = (id) => BROWSER_NAMES[id] ?? (isProgram({ browser: id }) ? id : t("browserFallback"));
const REG_KEYS = { registered: "regRegistered", "not-registered": "regNotRegistered", stale: "regStale" };
const profileLabel = (c) => t(isProgram(c) ? "programLabel" : "browserProfile", { browser: browserName(c.browser), profile: c.profile });

// Page-controlled strings (titles, hosts) arrive cleaned and bounded from the app and
// are set with textContent only. A favicon is shown only when it is an image data URL.
const faviconImg = (url) =>
  typeof url === "string" && /^data:image\/(png|jpeg|gif|webp|x-icon);base64,/.test(url)
    ? el("img", { class: "fav", src: url, alt: "", width: "16", height: "16" })
    : el("span", { class: "fav", "aria-hidden": "true" });

const renderPairing = (snap) => {
  const box = $("pairing");
  box.replaceChildren();
  for (const c of snap.browser.link.connections.filter((x) => !x.approved)) {
    // A program of the API gets other rights than the extension: the user has to read what they agree to.
    const program = isProgram(c);
    box.append(
      el("div", { class: "notice warn", role: "alert" },
        el("strong", { text: t(program ? "pairProgramPrompt" : "pairPrompt", { browser: browserName(c.browser), profile: c.profile }) }),
        el("span", { text: t(program ? "pairProgramBody" : "pairBody") }),
        el("div", { class: "row" },
          el("button", { type: "button", class: "primary", "data-fid": `pair:${c.id}:yes`, text: t("approve"), onclick: () => run(t("approve"), () => invoke("browser_decide", { conn: c.id, approve: true })) }),
          el("button", { type: "button", "data-fid": `pair:${c.id}:no`, text: t("deny"), onclick: () => run(t("deny"), () => invoke("browser_decide", { conn: c.id, approve: false })) }),
        )),
    );
  }
};

// ARD and ZDF are their own name.
const srcName = (g) => (`src.${g}` in I18N.tables.en ? t(`src.${g}`) : g.toUpperCase());
const srcLine = ({ group, state }) => `${group ? `${srcName(group)} - ` : ""}${t(`src.${state}`)}`;

// What happens with a chosen tab. Nothing of a locked one is copied, nor of one the sink made no promise for.
const tabBadge = (tab) => {
  if (!tab.tapping || tab.source?.state === "locked" || tab.watch === "refused") return null;
  return tab.watch === "only" ? badge(t("badgeWatched"), "watched") : badge(t("badgeCapturing"), "live");
};

// The source policy lives in the extension: one set per browser that told it.
const renderSources = (snap) => {
  const conns = snap.browser.link.connections.filter((c) => c.sources);
  $("src-form").hidden = !conns.length;
  $("src-hint").textContent = t(conns.length ? "srcHint" : "srcNone");
  if (!conns.length) return;
  const conn = conns.find((c) => c.id === state.srcConn) ?? conns[0];
  // What was typed was meant for a browser that is gone.
  if (conn.id !== state.srcConn) state.dirty.delete("sources");
  state.srcConn = conn.id;
  $("src-browser").replaceChildren(...conns.map((c) => el("option", { value: c.id, text: profileLabel(c), selected: c === conn })));
  if (state.dirty.has("sources")) return;
  const s = conn.sources;
  $("src-on").checked = s.on;
  for (const k of ["own", "learning"]) $(`src-${k}`).value = s[k].join("\n");
  $("src-groups").replaceChildren(...s.lockable.map((g) => {
    const box = el("input", { type: "checkbox", "data-fid": `src:${g}` });
    box.value = g;
    box.checked = s.unlocked.includes(g);
    return el("label", { class: "check" }, box, srcName(g));
  }));
};

const renderBrowser = (snap) => {
  const b = snap.browser;
  $("browser-container").replaceChildren(...(b.container ? [notice("warn", t("containerTitle"), t("containerBody", { package: b.container }))] : []));
  const reg = $("browser-reg");
  reg.replaceChildren(
    ...b.registrations.map((r) => {
      const registered = r.state === "registered";
      const label = r.error ? t("regError", { error: r.error }) : t(REG_KEYS[r.state] ?? "regUnknown");
      return el("li", { class: "regrow" },
        el("strong", { text: browserName(r.browser) }),
        el("span", { class: registered ? "ok" : "muted", text: label }),
        el("span", { class: "grow" }),
        registered
          ? el("button", { type: "button", "data-fid": `reg:${r.browser}:rm`, text: t("remove"), onclick: () => run(t("remove"), () => invoke("browser_unregister", { browser: r.browser })) })
          : el("button", { type: "button", class: "primary", "data-fid": `reg:${r.browser}:add`, text: r.state === "stale" ? t("registerAgain") : t("register"), disabled: !b.host_path, title: b.host_path ? "" : t("hostMissing"), onclick: () => run(t("register"), () => invoke("browser_register", { browser: r.browser })) }),
      );
    }),
  );
  const note = $("browser-note");
  const notes = [];
  if (!b.host_path) notes.push(t("hostMissingNote"));
  if (b.bridge_error) notes.push(b.bridge_error);
  if (b.link.store_error) notes.push(b.link.store_error);
  note.hidden = !notes.length;
  I18N.fill(note, notes.join(" "));

  const list = $("approvals");
  list.replaceChildren(
    ...(b.link.approvals.length
      ? b.link.approvals.map((a) => el("li", { class: "regrow" },
          el("strong", { text: profileLabel(a) }),
          el("span", { class: a.connected ? "ok" : "muted", text: a.connected ? t("connected") : t("notConnected") }),
          el("span", { class: "grow" }),
          el("button", { type: "button", class: "danger", "data-fid": `rev:${a.instance}`, text: t("revoke"), onclick: () => askRevoke(a) })))
      : [el("li", { class: "muted", text: t("noPaired") })]),
  );

  const running = snap.sink.state === "running";
  const approved = b.link.connections.filter((c) => c.approved);
  $("tabs-hint").textContent = approved.length
    ? running
      ? t("tabsHintCapture")
      : t("tabsHintStart")
    : t("tabsHintNone");
  const box = $("tabs");
  box.replaceChildren(
    ...approved.map((c) =>
      el("div", { class: "browser-tabs" },
        el("h4", { text: profileLabel(c) }),
        c.tabs.length
          ? el("ul", { class: "plain" }, ...c.tabs.map((tab) =>
              el("li", { class: "tabrow" },
                faviconImg(tab.favicon),
                el("span", { class: "tabtext" },
                  el("span", { class: "tabtitle", text: tab.title || tab.host || t("untitled") }),
                  el("span", { class: "muted", text: tab.active ? t("visibleTab", { host: tab.host }) : tab.host }),
                  tab.tapping && tab.watch === "refused" ? el("span", { class: "hint bad", text: t("watchRefused") }) : null,
                  tab.source ? el("span", { class: tab.source.state === "locked" ? "hint bad" : "muted", text: srcLine(tab.source) }) : null),
                tab.drm ? badge(t("badgeDrm"), "drm") : null,
                tabBadge(tab),
                !tab.tapping && tab.watch
                  ? el("button", {
                    type: "button",
                    "data-fid": `watch:${c.id}:${tab.id}`,
                    text: t("watchOnly"),
                    disabled: !running || tab.drm || tab.source?.state === "locked",
                    title: tab.drm ? t("drmTabTitle") : t("watchedNote"),
                    onclick: () => run(t("watchOnly"), () => invoke("browser_tap", { conn: c.id, tab: tab.id, on: true, keep: false })),
                  })
                  : null,
                el("button", {
                  type: "button",
                  class: tab.tapping ? "danger" : "primary",
                  "data-fid": `tab:${c.id}:${tab.id}`,
                  text: tab.tapping ? t("stop") : t("capture"),
                  disabled: !tab.tapping && (!running || tab.drm || tab.source?.state === "locked"),
                  title: tab.drm ? t("drmTabTitle") : "",
                  onclick: () => run(t("capture"), () => invoke("browser_tap", { conn: c.id, tab: tab.id, on: !tab.tapping, keep: true })),
                }))))
          : el("p", { class: "muted", text: t("noTabs") })),
    ),
  );
};

$("browser-toggle").addEventListener("click", () => {
  state.browserOpen = !state.browserOpen;
  $("browser").hidden = !state.browserOpen;
  $("browser-toggle").setAttribute("aria-expanded", String(state.browserOpen));
});

$("src-form").addEventListener("input", (ev) => {
  if (ev.target.id !== "src-browser") return state.dirty.add("sources");
  state.srcConn = Number(ev.target.value);
  state.dirty.delete("sources");
  renderSources(state.snap);
});
$("src-form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  saving("src-form", "src-save", "src-error", t("save"), [], async () => {
    const lines = (id) => $(id).value.split("\n");
    const unlocked = [...$("src-groups").children].map((c) => c.children[0]).filter((c) => c.checked).map((c) => c.value);
    await invoke("browser_sources", { conn: state.srcConn, sources: { on: $("src-on").checked, unlocked, own: lines("src-own"), learning: lines("src-learning") } });
    state.dirty.delete("sources");
    state.signature = "";
    toast(t("settingsSaved"));
  });
});
