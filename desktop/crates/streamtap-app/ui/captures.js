// The header, the notices and the list of captures.

"use strict";

const renderHeader = (snap) => {
  const s = snap.sink;
  const dot = $("sink-dot");
  dot.className = `dot dot-${s.state}`;
  let text = t("sinkStopped");
  if (s.state === "running") text = t("sinkRunning", { port: state.settings?.port ?? "" });
  if (s.state === "crashed") text = s.exit_code != null ? t("sinkCrashedCode", { code: s.exit_code }) : t("sinkCrashed");
  $("sink-text").textContent = text;
  const btn = $("sink-toggle");
  btn.textContent = s.state === "running" ? t("stop") : t("start");
  btn.disabled = state.busy || (s.state !== "running" && !snap.sink_path);
  btn.classList.toggle("danger", s.state === "running");
  btn.classList.toggle("primary", s.state !== "running");
};

// An error text from the app (config.rs) ends without a full stop; a text that follows it as the next sentence
// needs one, or the two run together.
const asSentence = (text) => {
  const s = String(text).trimEnd();
  return /[.!?:;]$/.test(s) ? s : `${s}.`;
};

// `rich`: the texts are ours and may mark a command with backticks (I18N.fill); a text from the sink never is.
const notice = (kind, title, body, pre, rich = false) =>
  el("div", { class: `notice ${kind}` }, el("strong", { [rich ? "rich" : "text"]: title }), body ? el("span", { [rich ? "rich" : "text"]: body }) : null, pre ? el("pre", { text: pre }) : null);

const renderNotices = (snap) => {
  const box = $("notices");
  box.replaceChildren();
  const s = snap.sink;
  if (snap.config_error) {
    box.append(notice("error", t("noticeConfigTitle"), t("noticeConfigBody", { error: asSentence(snap.config_error) })));
  }
  if (!snap.sink_path) {
    box.append(notice("error", t("noSinkTitle"), t("noSinkBody"), null, true));
  }
  if (s.state === "crashed") {
    box.append(notice("error", t("crashedTitle"), t("crashedBody"), snap.log.slice(-8).join("\n")));
  }
  if (!snap.ffmpeg) {
    box.append(notice("warn", t("noFfmpegTitle"), t("noFfmpegBody"), null, true));
  }
  if (snap.captures_error) box.append(notice("error", t("capturesErrorTitle"), snap.captures_error));
};

const renderEmpty = (snap) => {
  const box = $("empty");
  box.replaceChildren();
  if (snap.captures.length) {
    box.hidden = true;
    return;
  }
  box.hidden = false;
  const port = state.settings?.port ?? 17650;
  if (snap.sink.state !== "running") {
    box.append(
      el("strong", { text: t("emptyStoppedTitle") }),
      el("span", { text: t("emptyStoppedBody", { start: t("start") }) }),
    );
    return;
  }
  box.append(
    el("strong", { text: t("emptyWaitingTitle") }),
    el("ol", {},
      el("li", { text: t("emptyStep1", { port }) }),
      el("li", { text: t("emptyStep2") }),
      el("li", { text: t("emptyStep3") }),
    ),
  );
};

const badge = (text, cls) => el("span", { class: `badge ${cls}`, text });

// The app sends a stable reason key with every failed mux; its English meaning is
// the fallback for a key this UI does not know.
const muxMeaning = (job) => {
  const key = `reason.${job.reason}`;
  return job.reason && key in I18N.tables.en ? t(key) : job.meaning;
};

const muxBox = (job) => {
  if (!job) return null;
  if (job.state === "running") return el("div", { class: "mux", role: "status", rich: t("muxRunningText") });
  if (job.state === "ok") return el("div", { class: "mux", role: "status", text: t("muxOkText") });
  const meaning = muxMeaning(job);
  const text = job.code == null ? t("muxFailed", { meaning }) : t("muxFailedCode", { code: job.code, meaning });
  return el("div", { class: "mux failed", role: "alert" }, el("strong", { rich: text }), job.stderr_tail ? el("pre", { text: job.stderr_tail }) : null);
};

// What the captures hold that are only watched. The sink knows it; asked only while there is one.
const tickHeld = async () => {
  if (!state.snap.captures.some((c) => !c.kept)) {
    state.held = {};
    return;
  }
  try {
    const held = await invoke("watched");
    state.held = Object.fromEntries(held.map((h) => [h.capture, h]));
  } catch (e) {
    // the sink is busy or gone: the card then says nothing about it
    state.held = {};
  }
};

// A capture that is only watched: there is nothing to mux, open or delete, it goes by itself.
const watchedCard = (c) => {
  const held = state.held[c.id];
  return el("li", { class: "card", "data-id": c.id },
    el("h3", { text: c.title || t("untitledPage") }),
    el("div", { class: "sub", text: `${c.host || t("unknownHost")} - ${fmtDate(c.started)}`, title: c.url }),
    el("div", { class: "badges" }, badge(t("badgeLive"), "live"), badge(t("badgeWatched"), "watched")),
    held ? el("div", { class: "meta" }, el("span", { text: t("watchedHeld", { size: fmtBytes(held.bytes), d: fmtDuration(held.seconds * 1000) }) })) : null,
    el("p", { class: "hint", text: t("watchedNote") }),
  );
};

// takt is asked for when it is wanted: it may have been installed since. The app names what is missing with a key.
const openInTakt = async (id) => {
  try {
    await invoke("open_in_takt", { id });
  } catch (e) {
    const key = `takt.${e}`;
    throw key in I18N.tables.en ? t(key) : e;
  }
};

const card = (c, job, detailsOpen) => {
  if (!c.kept) return watchedCard(c);
  const title = c.title || t("untitledPage");
  const badges = el("div", { class: "badges" });
  badges.append(badge(c.live ? t("badgeLive") : t("badgeDone"), c.live ? "live" : "done"));
  if (c.drm) badges.append(badge(t("badgeDrmRefused"), "drm"));
  if (c.muxed) badges.append(badge(t("badgeMuxed"), "muxed"));
  const muxRunning = job?.state === "running";

  const sbTable = el("table", {},
    el("thead", {}, el("tr", {}, ...["#", t("colKind"), t("colType"), t("colSegments"), t("colSize")].map((h) => el("th", { text: h })))),
    el("tbody", {}, ...c.source_buffers.map((s) => el("tr", {},
      el("td", { text: String(s.sb) }), el("td", { text: s.kind || "-" }), el("td", { text: s.mime || "-" }),
      el("td", { text: String(s.segments) }), el("td", { text: fmtBytes(s.bytes) })))),
  );

  const btn = (label, fid, onclick, extra = {}) => el("button", { type: "button", "data-fid": `${c.id}:${fid}`, onclick, ...extra, text: label });
  const actions = el("div", { class: "actions" },
    btn(muxRunning ? t("muxing") : c.muxed ? t("muxAgain") : t("mux"), "mux", () => run(t("mux"), () => invoke("mux_capture", { id: c.id })),
      { disabled: muxRunning || c.live || !c.segments, title: c.live ? t("waitUntilDone") : !c.segments ? t("nothingToMux") : "" }),
    btn(t("openResult"), "open", () => run(t("openResult"), () => invoke("open_result", { id: c.id })), { disabled: !c.muxed }),
    btn(t("openInTakt"), "takt", () => run(t("openInTakt"), () => openInTakt(c.id)), { disabled: !c.muxed }),
    btn(t("openFolder"), "folder", () => run(t("openFolder"), () => invoke("open_folder", { id: c.id }))),
    btn(t("delete"), "delete", () => askDelete(c), { class: "danger", disabled: muxRunning || c.live }),
  );

  const sbCount = c.source_buffers.length;
  return el("li", { class: "card", "data-id": c.id },
    el("h3", { text: title }),
    el("div", { class: "sub", text: `${c.host || t("unknownHost")} - ${fmtDate(c.started)}`, title: c.url }),
    badges,
    el("div", { class: "meta" },
      el("span", { text: t("duration", { d: c.duration_ms ? fmtDuration(c.duration_ms) : "-" }) }),
      el("span", { text: fmtBytes(c.bytes) }),
      el("span", { text: t(c.segments === 1 ? "segmentsOne" : "segmentsMany", { n: c.segments }) }),
      el("span", { text: t(sbCount === 1 ? "sourceBuffersOne" : "sourceBuffersMany", { n: sbCount }) }),
      c.muxed ? el("span", { text: t("result", { size: fmtBytes(c.result_bytes) }) }) : null,
    ),
    sbCount ? el("details", { open: detailsOpen }, el("summary", { text: t("sourceBuffers") }), sbTable) : null,
    muxBox(job),
    actions,
  );
};

const renderList = (snap) => {
  const list = $("list");
  // The list is rebuilt on every change (a live capture changes every poll): keep
  // the SourceBuffer tables the user opened.
  const open = new Set([...list.querySelectorAll("li.card details[open]")].map((d) => d.closest("li").dataset.id));
  list.replaceChildren(...snap.captures.map((c) => card(c, snap.mux[c.id], open.has(c.id))));
  $("captures-count").textContent = snap.captures.length ? `(${snap.captures.length})` : "";
};
