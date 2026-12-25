// The popup's texts in English and German. No dependency, no build step: popup.js uses the global I18N. Static text in
// popup.html carries data-i18n="key" (textContent) or data-i18n-placeholder (the attribute); applyStatic() fills them.
// The language follows the browser, like the desktop app: German for de*, else English.
// A value put into a text ({name}) is never read as a template again and always ends up as text, never as markup.

"use strict";

const I18N = (() => {
  const en = {
    // pages and navigation
    navTarget: "Target",
    navSources: "Sources",
    navAbout: "About",
    back: "Back",
    navHintTarget: "where the capture goes, pairing",
    navHintSources: "which sites are captured",
    navHintAbout: "version, what is captured",

    // this tab
    loading: "loading…",
    tabNone: "No video seen in this tab yet. Play a video, then reopen.",
    tabSummary: "This tab: {buffers} track(s), {bytes} seen",
    tabNoSource: "This tab: a player was seen, no video yet",
    tabDrm: "This tab uses DRM: it is not captured.",
    tabPrivate: "Private window: streamtap captures nothing here.",
    tabDetails: "Details of this tab",
    clear: "clear tab state",
    drmLine: "DRM (not captured): {keys}",
    noMediaSource: "No MediaSource created yet.",
    eventsLine: "{events} events · {frames} frame(s)",
    msTitle: "MediaSource #{id}",
    msEnded: "MediaSource #{id} · ended",
    wasMime: "was: {mimes}",
    thMime: "mime",
    thKind: "kind",
    thInit: "init",
    thMedia: "media",
    thBytes: "bytes",
    thRange: "range",

    // sources
    sourceUnavailable: "Source: unavailable",
    sourceNoPage: "Source: no page seen in this tab yet",
    sourceLine: "Source: {what}",
    sourceLineGroups: "Source: {groups} · {what}",
    groupOwn: "own server",
    groupFree: "free licence",
    groupArd: "ARD",
    groupZdf: "ZDF / 3sat / KiKA",
    groupLearning: "learning platform",
    groupObfuscated: "obfuscated service",
    groupSocial: "social media",
    stateOff: "source policy off: every site without DRM is captured",
    stateReleased: "released: captured",
    stateUnlocked: "unlocked by you: captured",
    stateLocked: "locked: nothing is copied (unlock under Sources)",
    stateUnknown: "not in the list: captured, check the site's terms",
    policyOn: "only allowed sources (source policy)",
    unlockObfuscated: "unlock: obfuscated services (YouTube and alike)",
    unlockSocial: "unlock: social media",
    unlockHint: "Unlock a group only where capturing it is allowed for you. DRM is never captured.",
    ownHosts: "own servers (one host per line)",
    learningHosts: "learning platforms that allow downloads (one host per line)",
    policySave: "save sources",
    policySaved: "saved; open tabs follow at once",

    // target
    targetLegend: "Where the capture goes",
    targetSink: "the sink on the PC",
    targetSinkHint: "this browser runs on the PC; the app pairs it, or port and token by hand",
    targetFile: "a file on this device",
    // The command stands in an element of its own (translate="no"), so the text is cut around it.
    targetFileHint1: "a recording; on the PC: ",
    targetFileHint2: ", then mux",
    targetTailnet: "the sink on the PC over the tailnet",
    targetTailnetHint: "Tailscale or Headscale; this device paired with the PC",
    targetVideo: "a video on this device",
    targetVideoHint: "an MP4 made here, without the PC; a capture it cannot make is saved as a recording, with the reason",
    targetSaved: "saved; reload the video page",
    homeSink: "Target: the sink on the PC · {state}",
    homeFile: "Target: a file on this device · {state}",
    homeVideo: "Target: a video on this device · {state}",

    // the sink on the PC
    pairLine: "App pairing: {how}",
    pairUnavailable: "unavailable",
    pairUnsupported: "not available in this browser",
    pairHostUnavailable: "the connector is not registered, or the app is not running (Connect browser in the app)",
    pairHostUnavailableDetail: "the connector is not registered, or the app is not running (Connect browser in the app) - browser says: {detail}",
    pairNotConnected: "not connected",
    pairApproved: "paired",
    pairApprovedTabs: "paired, {tabs} tab(s) captured",
    pairPending: "waiting for your approval in the app",
    pairDenied: "denied in the app",
    pairRevoked: "revoked in the app",
    pairAppNotRunning: "the app is not running",
    pairConnecting: "connecting",
    pairNow: "pair now",
    sinkManual: "Port and token by hand (a paired app fills this in)",
    port: "port",
    token: "token",
    save: "save",
    portInvalid: "port: a whole number from 1 to 65535",
    sinkSaved: "saved; reload the page to reconnect",
    linkNone: "no segments tapped in this tab yet",
    linkWatched: "only watched, nothing is kept · {state}",
    linkRefused: "Not sent: this tab is only to be watched, and the program behind the target did not confirm that it keeps nothing.",
    linkState: "{connected} · {sent} msgs / {bytes} sent · {dropped} dropped",
    linkConnected: "connected",
    linkNotConnected: "not connected",
    linkLine: "Sink: {state}",

    // a file or a video on this device
    fileUnavailable: "a file or a video on this device: not available in this browser",
    fileRecording: "recording: {media} media segments, {bytes}",
    fileRecordingFull: "recording: {media} media segments, {bytes} · memory full: newer media is not kept (said in the file)",
    fileNothing: "recording: nothing in this tab yet (play the video; reload it after switching the target)",
    fileSave: "save the recording now",
    notSaved: "not saved ({error})",
    notSavedName: "not saved ({error}): {name}",
    errorBlob: "the browser could not hold the file",
    errorDownload: "the download failed",
    savedVideo: "saved video: {name}, {bytes}",
    savedVideoNotes: "saved video: {name}, {bytes} ({notes})",
    savedRecording: "saved recording: {name}, {bytes}",
    savedRecordingNotes: "saved recording: {name}, {bytes} ({notes})",
    savedFallback: "{line} - no video: {why}; on the PC: `streamtap-sink replay`, then mux",
    noteFull: "memory was full",
    noteGaps: "{gaps} gap(s), {seconds} s missing",
    noteDupes: "{n} repeated part(s) kept once",
    noteOverlaps: "{n} overlapping part(s) dropped",
    noteCut: "{n} cut part(s) lost",
    muxWebm: "the source is WebM",
    muxSwitch: "the quality changed during the video (a second init)",
    muxSeqmode: "the player appends in sequence mode",
    muxTso: "the player moved the timeline (timestampOffset changed)",
    muxDrm: "the stream is protected (DRM)",
    muxInitlost: "an init segment was lost while recording",
    muxAbsolute: "a fragment has absolute data offsets",
    muxTracks: "too many tracks",
    muxStructure: "the bytes are no fragmented MP4 this can read",
    muxEmpty: "there is no media",
    muxFailed: "the video could not be made",

    // the sink on the PC over the tailnet
    tnUnavailable: "Over the tailnet: not available in this browser",
    tnNotPaired: "Over the tailnet: not paired. On the PC: streamtap-sink devices pair, then scan its QR code with this phone or type the code below.",
    tnConnected: "Over the tailnet: connected to {pc} (device {id})",
    tnConnecting: "Over the tailnet: connecting to {pc}…",
    tnUnreachable: "Over the tailnet: {pc} does not answer, nothing is sent. Is the PC on, the sink running with `--tailnet`, `tailscale serve` on, and this phone in the tailnet?",
    tnLost: "Over the tailnet: the connection to {pc} ended; the next segment tries again",
    tnRevoked: "Over the tailnet: {pc} no longer knows this device (revoked there): nothing is sent and its key was deleted here. Pair again.",
    tnHubChanged: "Over the tailnet: another sink answers as {pc} than the one this device was paired with; nothing was sent to it. Pair again if that is your PC.",
    tnVersion: "Over the tailnet: the sink on {pc} speaks another version. Update the add-on or the sink.",
    tnRefused: "Over the tailnet: {pc} refused the login; the next segment tries again",
    tnIdle: "Over the tailnet: paired with {pc} (device {id}); nothing sent yet",
    tnOffer: "A pairing link of {pc} was opened in this browser.",
    tnOfferPair: "pair with this PC",
    tnHost: "PC in the tailnet",
    tnCode: "pairing code (or the whole link)",
    tnName: "name of this device",
    tnNamePlaceholder: "phone",
    tnPair: "pair this device",
    tnForget: "forget this pairing",
    tnForgetArmed: "tap again to forget (then revoke it on the PC too)",
    tnForgotten: "forgotten on this device; on the PC: streamtap-sink devices revoke <id>",
    tnForgetFailed: "could not forget the pairing",
    tnPairing: "pairing…",
    tnPaired: "paired with {pc}; the target is now the sink over the tailnet (reload the video page)",
    tnPairFailed: "pairing failed",
    pairErrHost: "not a name in the tailnet (like pc.example.ts.net, no port)",
    pairErrCode: "the code is wrong, was used, or is older than a minute: make a new one on the PC",
    pairErrUnreachable: "the PC does not answer: is the sink running with `--tailnet`, `tailscale serve` on, and this phone in the tailnet?",
    pairErrBusy: "too many pairing attempts: wait a minute",
    pairErrFull: "the PC has its 16 devices: revoke one there first",
    pairErrKnown: "this key is already paired there",
    pairErrName: "the PC did not take this device name",
    pairErrVersion: "the sink on the PC speaks another version: update the add-on or the sink",
    pairErrStorage: "this browser could not keep the key (private window?)",
    pairErrUnsupported: "pairing is not available in this browser",

    // about
    aboutVersion: "streamtap {version}",
    aboutWhat: "Copies the segments a video player appends (Media Source Extensions) to the target you chose. The video is not re-encoded.",
    aboutDrm: "A stream with DRM is detected and left alone: nothing of it is copied.",
    aboutPolicy: "Which sites are captured is yours to set under Sources. Capture only what you may.",
    aboutLanguage: "The language follows the browser (German or English).",
  };

  const de = {
    navTarget: "Ziel",
    navSources: "Quellen",
    navAbout: "Über",
    back: "Zurück",
    navHintTarget: "wohin der Mitschnitt geht, Kopplung",
    navHintSources: "welche Seiten mitgeschnitten werden",
    navHintAbout: "Version, was mitgeschnitten wird",

    loading: "lädt…",
    tabNone: "In diesem Tab wurde noch kein Video gesehen. Spiele ein Video ab und öffne das hier erneut.",
    tabSummary: "Dieser Tab: {buffers} Spur(en), {bytes} gesehen",
    tabNoSource: "Dieser Tab: ein Player wurde gesehen, noch kein Video",
    tabDrm: "Dieser Tab nutzt DRM: er wird nicht mitgeschnitten.",
    tabPrivate: "Privates Fenster: Hier schneidet streamtap nichts mit.",
    tabDetails: "Einzelheiten zu diesem Tab",
    clear: "Zustand des Tabs leeren",
    drmLine: "DRM (nicht mitgeschnitten): {keys}",
    noMediaSource: "Noch keine MediaSource angelegt.",
    eventsLine: "{events} Ereignisse · {frames} Frame(s)",
    msTitle: "MediaSource #{id}",
    msEnded: "MediaSource #{id} · beendet",
    wasMime: "vorher: {mimes}",
    thMime: "MIME",
    thKind: "Art",
    thInit: "Init",
    thMedia: "Media",
    thBytes: "Bytes",
    thRange: "Bereich",

    sourceUnavailable: "Quelle: nicht verfügbar",
    sourceNoPage: "Quelle: in diesem Tab wurde noch keine Seite gesehen",
    sourceLine: "Quelle: {what}",
    sourceLineGroups: "Quelle: {groups} · {what}",
    groupOwn: "eigener Server",
    groupFree: "freie Lizenz",
    groupArd: "ARD",
    groupZdf: "ZDF / 3sat / KiKA",
    groupLearning: "Lernplattform",
    groupObfuscated: "verschleiernder Dienst",
    groupSocial: "soziale Medien",
    stateOff: "Quellen-Richtlinie aus: jede Seite ohne DRM wird mitgeschnitten",
    stateReleased: "freigegeben: wird mitgeschnitten",
    stateUnlocked: "von dir entsperrt: wird mitgeschnitten",
    stateLocked: "gesperrt: nichts wird kopiert (entsperren unter Quellen)",
    stateUnknown: "nicht in der Liste: wird mitgeschnitten, prüfe die Bedingungen der Seite",
    policyOn: "nur erlaubte Quellen (Quellen-Richtlinie)",
    unlockObfuscated: "entsperren: verschleiernde Dienste (YouTube und ähnliche)",
    unlockSocial: "entsperren: soziale Medien",
    unlockHint: "Entsperre eine Gruppe nur, wo dir das Mitschneiden erlaubt ist. DRM wird nie mitgeschnitten.",
    ownHosts: "eigene Server (ein Host je Zeile)",
    learningHosts: "Lernplattformen, die Downloads erlauben (ein Host je Zeile)",
    policySave: "Quellen speichern",
    policySaved: "gespeichert; offene Tabs folgen sofort",

    targetLegend: "Wohin der Mitschnitt geht",
    targetSink: "die Senke am PC",
    targetSinkHint: "dieser Browser läuft am PC; die App koppelt ihn, oder Port und Token von Hand",
    targetFile: "eine Datei auf diesem Gerät",
    targetFileHint1: "eine Aufnahme; am PC: ",
    targetFileHint2: ", dann mux",
    targetTailnet: "die Senke am PC über das Tailnet",
    targetTailnetHint: "Tailscale oder Headscale; dieses Gerät ist mit dem PC gekoppelt",
    targetVideo: "ein Video auf diesem Gerät",
    targetVideoHint: "ein MP4, das hier entsteht, ohne den PC; was sich so nicht bauen lässt, wird als Aufnahme gespeichert, mit dem Grund",
    targetSaved: "gespeichert; lade die Videoseite neu",
    homeSink: "Ziel: die Senke am PC · {state}",
    homeFile: "Ziel: eine Datei auf diesem Gerät · {state}",
    homeVideo: "Ziel: ein Video auf diesem Gerät · {state}",

    pairLine: "Kopplung mit der App: {how}",
    pairUnavailable: "nicht verfügbar",
    pairUnsupported: "in diesem Browser nicht verfügbar",
    pairHostUnavailable: "der Connector ist nicht registriert, oder die App läuft nicht (in der App: Browser verbinden)",
    pairHostUnavailableDetail: "der Connector ist nicht registriert, oder die App läuft nicht (in der App: Browser verbinden) - der Browser sagt: {detail}",
    pairNotConnected: "nicht verbunden",
    pairApproved: "gekoppelt",
    pairApprovedTabs: "gekoppelt, {tabs} Tab(s) werden mitgeschnitten",
    pairPending: "wartet auf deine Zustimmung in der App",
    pairDenied: "in der App abgelehnt",
    pairRevoked: "in der App widerrufen",
    pairAppNotRunning: "die App läuft nicht",
    pairConnecting: "verbindet",
    pairNow: "jetzt koppeln",
    sinkManual: "Port und Token von Hand (eine gekoppelte App trägt sie ein)",
    port: "Port",
    token: "Token",
    save: "speichern",
    portInvalid: "Port: eine ganze Zahl von 1 bis 65535",
    sinkSaved: "gespeichert; lade die Seite neu, damit sie sich neu verbindet",
    linkNone: "in diesem Tab wurden noch keine Segmente abgegriffen",
    linkWatched: "nur mitgesehen, nichts wird behalten · {state}",
    linkRefused: "Nicht gesendet: Dieser Tab soll nur mitgesehen werden, und das Programm hinter dem Ziel hat nicht bestätigt, dass es nichts behält.",
    linkState: "{connected} · {sent} Nachrichten / {bytes} gesendet · {dropped} verworfen",
    linkConnected: "verbunden",
    linkNotConnected: "nicht verbunden",
    linkLine: "Senke: {state}",

    fileUnavailable: "eine Datei oder ein Video auf diesem Gerät: in diesem Browser nicht verfügbar",
    fileRecording: "Aufnahme: {media} Media-Segmente, {bytes}",
    fileRecordingFull: "Aufnahme: {media} Media-Segmente, {bytes} · Speicher voll: neuere Media-Segmente werden nicht behalten (steht in der Datei)",
    fileNothing: "Aufnahme: in diesem Tab noch nichts (spiele das Video ab; lade es nach einem Wechsel des Ziels neu)",
    fileSave: "Aufnahme jetzt speichern",
    notSaved: "nicht gespeichert ({error})",
    notSavedName: "nicht gespeichert ({error}): {name}",
    errorBlob: "der Browser konnte die Datei nicht halten",
    errorDownload: "der Download ist fehlgeschlagen",
    savedVideo: "Video gespeichert: {name}, {bytes}",
    savedVideoNotes: "Video gespeichert: {name}, {bytes} ({notes})",
    savedRecording: "Aufnahme gespeichert: {name}, {bytes}",
    savedRecordingNotes: "Aufnahme gespeichert: {name}, {bytes} ({notes})",
    savedFallback: "{line} - kein Video: {why}; am PC: `streamtap-sink replay`, dann mux",
    noteFull: "der Speicher war voll",
    noteGaps: "{gaps} Lücke(n), {seconds} s fehlen",
    noteDupes: "{n} wiederholte(r) Teil(e) einmal behalten",
    noteOverlaps: "{n} überlappende(r) Teil(e) verworfen",
    noteCut: "{n} abgeschnittene(r) Teil(e) verloren",
    muxWebm: "die Quelle ist WebM",
    muxSwitch: "die Qualität hat während des Videos gewechselt (ein zweites Init)",
    muxSeqmode: "der Player hängt im Sequence-Modus an",
    muxTso: "der Player hat die Zeitachse verschoben (timestampOffset geändert)",
    muxDrm: "der Stream ist geschützt (DRM)",
    muxInitlost: "ein Init-Segment ging bei der Aufnahme verloren",
    muxAbsolute: "ein Fragment hat absolute Daten-Offsets",
    muxTracks: "zu viele Spuren",
    muxStructure: "die Bytes sind kein fragmentiertes MP4, das sich hier lesen lässt",
    muxEmpty: "es gibt keine Media-Segmente",
    muxFailed: "das Video ließ sich nicht bauen",

    tnUnavailable: "Über das Tailnet: in diesem Browser nicht verfügbar",
    tnNotPaired: "Über das Tailnet: nicht gekoppelt. Am PC: streamtap-sink devices pair, dann den QR-Code mit diesem Handy scannen oder den Code unten eintippen.",
    tnConnected: "Über das Tailnet: verbunden mit {pc} (Gerät {id})",
    tnConnecting: "Über das Tailnet: verbindet mit {pc}…",
    tnUnreachable: "Über das Tailnet: {pc} antwortet nicht, nichts wird gesendet. Ist der PC an, läuft die Senke mit `--tailnet`, ist `tailscale serve` an, und ist dieses Handy im Tailnet?",
    tnLost: "Über das Tailnet: die Verbindung zu {pc} ist beendet; das nächste Segment versucht es erneut",
    tnRevoked: "Über das Tailnet: {pc} kennt dieses Gerät nicht mehr (dort widerrufen): nichts wird gesendet, und sein Schlüssel wurde hier gelöscht. Kopple erneut.",
    tnHubChanged: "Über das Tailnet: als {pc} antwortet eine andere Senke als die, mit der dieses Gerät gekoppelt wurde; an sie wurde nichts gesendet. Kopple erneut, wenn das dein PC ist.",
    tnVersion: "Über das Tailnet: die Senke auf {pc} spricht eine andere Version. Aktualisiere das Add-on oder die Senke.",
    tnRefused: "Über das Tailnet: {pc} hat die Anmeldung abgelehnt; das nächste Segment versucht es erneut",
    tnIdle: "Über das Tailnet: gekoppelt mit {pc} (Gerät {id}); noch nichts gesendet",
    tnOffer: "In diesem Browser wurde ein Kopplungs-Link von {pc} geöffnet.",
    tnOfferPair: "mit diesem PC koppeln",
    tnHost: "PC im Tailnet",
    tnCode: "Kopplungs-Code (oder der ganze Link)",
    tnName: "Name dieses Geräts",
    tnNamePlaceholder: "Handy",
    tnPair: "dieses Gerät koppeln",
    tnForget: "diese Kopplung vergessen",
    tnForgetArmed: "zum Vergessen noch einmal tippen (dann auch am PC widerrufen)",
    tnForgotten: "auf diesem Gerät vergessen; am PC: streamtap-sink devices revoke <id>",
    tnForgetFailed: "die Kopplung ließ sich nicht vergessen",
    tnPairing: "koppelt…",
    tnPaired: "gekoppelt mit {pc}; das Ziel ist jetzt die Senke über das Tailnet (lade die Videoseite neu)",
    tnPairFailed: "die Kopplung ist fehlgeschlagen",
    pairErrHost: "kein Name im Tailnet (wie pc.example.ts.net, ohne Port)",
    pairErrCode: "der Code ist falsch, wurde benutzt oder ist älter als eine Minute: erzeuge am PC einen neuen",
    pairErrUnreachable: "der PC antwortet nicht: läuft die Senke mit `--tailnet`, ist `tailscale serve` an, und ist dieses Handy im Tailnet?",
    pairErrBusy: "zu viele Kopplungsversuche: warte eine Minute",
    pairErrFull: "der PC hat seine 16 Geräte: widerrufe dort zuerst eines",
    pairErrKnown: "dieser Schlüssel ist dort schon gekoppelt",
    pairErrName: "der PC hat diesen Gerätenamen nicht angenommen",
    pairErrVersion: "die Senke am PC spricht eine andere Version: aktualisiere das Add-on oder die Senke",
    pairErrStorage: "dieser Browser konnte den Schlüssel nicht behalten (privates Fenster?)",
    pairErrUnsupported: "die Kopplung ist in diesem Browser nicht verfügbar",

    aboutVersion: "streamtap {version}",
    aboutWhat: "Kopiert die Segmente, die ein Videoplayer anhängt (Media Source Extensions), an das gewählte Ziel. Das Video wird nicht neu kodiert.",
    aboutDrm: "Ein Stream mit DRM wird erkannt und in Ruhe gelassen: nichts davon wird kopiert.",
    aboutPolicy: "Welche Seiten mitgeschnitten werden, legst du unter Quellen fest. Schneide nur mit, was du darfst.",
    aboutLanguage: "Die Sprache folgt dem Browser (Deutsch oder Englisch).",
  };

  const tables = { en, de };

  // German for de*, else English.
  const resolve = (navLang) => (String(navLang || "").toLowerCase().startsWith("de") ? "de" : "en");
  let lang = resolve(typeof navigator === "object" && navigator ? navigator.language : "");

  // A missing key falls back to English, then to the key itself (never empty). One pass over the template: a value
  // that looks like a placeholder is not filled in again.
  const t = (key, params) => {
    const text = (Object.hasOwn(tables[lang], key) && tables[lang][key]) || (Object.hasOwn(en, key) && en[key]) || String(key);
    if (!params) return text;
    return text.replace(/\{(\w+)\}/g, (m, name) => (Object.hasOwn(params, name) ? String(params[name]) : m));
  };

  const applyStatic = (root) => {
    for (const node of root.querySelectorAll("[data-i18n]")) node.textContent = t(node.dataset.i18n);
    for (const node of root.querySelectorAll("[data-i18n-placeholder]")) node.setAttribute("placeholder", t(node.dataset.i18nPlaceholder));
  };


  // A text may mark a command or a program with backticks (`ffmpeg`): it is shown in an element of its own that the
  // browser's page translation leaves alone (<code translate="no">). Only a node that is filled with this
  // reads the marks; t() gives the text as it is. An odd number of backticks (a value that has one) is no mark: the
  // text is put in plain, without them. Nothing is parsed as markup.
  const fill = (node, text) => {
    const parts = String(text).split("`");
    if (parts.length === 1) {
      node.textContent = text;
    } else if (parts.length % 2 === 0) {
      node.textContent = parts.join("");
    } else {
      node.replaceChildren(
        ...parts.map((part, i) => {
          if (i % 2 === 0) return part;
          const code = document.createElement("code");
          code.setAttribute("translate", "no");
          code.textContent = part;
          return code;
        }).filter((x) => x !== "")
      );
    }
  };

  return {
    t,
    fill,
    resolve,
    applyStatic,
    tables,
    get lang() {
      return lang;
    },
    setLanguage(code) {
      lang = code === "de" ? "de" : "en";
    },
  };
})();
