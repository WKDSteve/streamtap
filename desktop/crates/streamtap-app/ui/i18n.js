// UI strings in English and German. No dependency, no build step: the page uses the
// global I18N. Static text in index.html carries data-i18n="key" (textContent) or
// data-i18n-aria-label / data-i18n-title (attributes); applyStatic() fills them.
// Error texts from the Rust commands and page-provided strings (titles, URLs) are
// shown as they come.

"use strict";

const I18N = (() => {
  // Each text as [English, German].
  const texts = {
    skip: ["Skip to captures", "Zu den Aufnahmen springen"],
    sinkLoading: ["Sink: loading", "Sink: wird geladen"],
    sinkStopped: ["Sink: stopped", "Sink: gestoppt"],
    sinkRunning: ["Sink: running on 127.0.0.1:{port}", "Sink: läuft auf 127.0.0.1:{port}"],
    sinkCrashed: ["Sink: crashed", "Sink: abgestürzt"],
    sinkCrashedCode: ["Sink: crashed (exit {code})", "Sink: abgestürzt (Exit-Code {code})"],
    start: ["Start", "Starten"],
    stop: ["Stop", "Stoppen"],
    connectBrowser: ["Connect browser", "Browser verbinden"],
    settings: ["Settings", "Einstellungen"],
    appError: ["App error: {error}", "App-Fehler: {error}"],

    browserIntro1: ["Register the connector for a browser once. After that the streamtap extension pairs itself with this app (you approve it here) and receives port and token without copy and paste. Chrome, Edge and Brave; reload the extension on ",
      "Registriere den Connector einmal pro Browser. Danach koppelt sich die streamtap-Erweiterung selbst mit dieser App (du bestätigst das hier) und erhält Port und Token ohne Kopieren und Einfügen. Chrome, Edge und Brave; lade die Erweiterung nach einem Update unter "],
    browserIntro2: [" after updating it. The extension popup stays available as a manual fallback.",
      " neu. Das Popup der Erweiterung bleibt als manueller Ausweg verfügbar."],
    pairedBrowsers: ["Paired browsers", "Gekoppelte Browser"],
    tabsWithVideo: ["Tabs with video", "Tabs mit Video"],

    settingsLock: ["Stop the sink to change port, captures folder or token.",
      "Stoppe den Sink, um Port, Aufnahmeordner oder Token zu ändern."],
    port: ["Port", "Port"],
    capturesFolder: ["Captures folder", "Aufnahmeordner"],
    token: ["Token", "Token"],
    show: ["Show", "Anzeigen"],
    hide: ["Hide", "Verbergen"],
    copy: ["Copy", "Kopieren"],
    newToken: ["New token", "Neuer Token"],
    tokenHint: ["A browser paired through Connect browser gets port and token by itself. Otherwise paste them into the streamtap extension popup, then reload the video page.",
      "Ein über „Browser verbinden“ gekoppelter Browser erhält Port und Token von selbst. Sonst füge beide im Popup der streamtap-Erweiterung ein und lade danach die Seite mit dem Video neu."],
    save: ["Save", "Speichern"],
    appearance: ["Appearance", "Darstellung"],
    language: ["Language", "Sprache"],
    theme: ["Theme", "Farbschema"],
    optSystem: ["System", "System"],
    themeLight: ["Light", "Hell"],
    themeDark: ["Dark", "Dunkel"],
    prefsHint: ["Applies at once, also while the sink runs.", "Gilt sofort, auch während der Sink läuft."],
    sinkProgram: ["Sink program", "Sink-Programm"],
    notFoundOnPath: ["not found on PATH", "nicht im PATH gefunden"],
    notFound: ["not found", "nicht gefunden"],

    captures: ["Captures", "Aufnahmen"],
    sinkOutput: ["Sink output", "Sink-Ausgabe"],
    noOutput: ["(no output yet)", "(noch keine Ausgabe)"],
    deleteCaptureQ: ["Delete capture?", "Aufnahme löschen?"],
    cancel: ["Cancel", "Abbrechen"],
    delete: ["Delete", "Löschen"],
    confirmText: ["\"{title}\" ({size}) and its folder {id} will be removed from disk. This cannot be undone.",
      "„{title}“ ({size}) und der Ordner {id} werden von der Festplatte gelöscht. Das lässt sich nicht rückgängig machen."],

    noticeConfigTitle: ["The saved settings could not be used.",
      "Die gespeicherten Einstellungen konnten nicht verwendet werden."],
    noticeConfigBody: ["{error} Defaults are active; saving settings replaces the file.",
      "{error} Es gelten die Standardwerte; Speichern der Einstellungen ersetzt die Datei."],
    configAccessTitle: ["Other accounts can read config.json.", "Andere Konten können config.json lesen."],
    configAccessBody: ["{groups} may read the file that holds the sink token. Remove them under Properties > Security of the file (or of its folder), then restart the app.",
      "{groups} dürfen die Datei mit dem Sink-Token lesen. Entferne sie unter Eigenschaften > Sicherheit der Datei (oder ihres Ordners) und starte die App neu."],
    configAccessUnknownTitle: ["Access to config.json was not checked.",
      "Der Zugriff auf config.json wurde nicht geprüft."],
    configAccessUnknownBody: ["The app could not check who may read the file that holds the sink token: {error}",
      "Die App konnte nicht prüfen, wer die Datei mit dem Sink-Token lesen darf: {error}"],
    groupEveryone: ["Everyone", "Jeder"],
    groupUsers: ["Users", "Benutzer"],
    groupAuthenticatedUsers: ["Authenticated Users", "Authentifizierte Benutzer"],
    groupInteractive: ["Interactive", "Interaktiv"],
    groupLocal: ["Local", "Lokal"],
    groupGuests: ["Guests", "Gäste"],
    groupDomainUsers: ["Domain Users", "Domänen-Benutzer"],
    groupAllAppPackages: ["All Application Packages", "Alle Anwendungspakete"],
    noSinkTitle: ["`streamtap-sink` was not found.", "`streamtap-sink` wurde nicht gefunden."],
    noSinkBody: ["It must sit next to this app (or in desktop/target/release while developing). Build it with `scripts/build.ps1`.",
      "Es muss neben dieser App liegen (bei der Entwicklung auch in desktop/target/release). Baue es mit `scripts/build.ps1`."],
    crashedTitle: ["The sink stopped by itself.", "Der Sink hat sich von selbst beendet."],
    crashedBody: ["Often the port is already in use: change it in Settings, or close the other program. Last output:",
      "Oft ist der Port schon belegt: Ändere ihn in den Einstellungen oder schließe das andere Programm. Letzte Ausgabe:"],
    noFfmpegTitle: ["`ffmpeg` was not found on `PATH`.", "`ffmpeg` wurde im `PATH` nicht gefunden."],
    noFfmpegBody: ["Capturing works, but muxing a capture into an MP4 needs `ffmpeg`. Install it and restart this app.",
      "Aufnehmen funktioniert, aber zum Muxen einer Aufnahme in eine MP4 wird `ffmpeg` gebraucht. Installiere es und starte diese App neu."],
    capturesErrorTitle: ["Cannot list captures.", "Die Aufnahmen können nicht aufgelistet werden."],

    emptyStoppedTitle: ["The sink is not running.", "Der Sink läuft nicht."],
    emptyStoppedBody: ["The extension cannot deliver anything while it is stopped. Press {start} in the header.",
      "Solange er gestoppt ist, kann die Erweiterung nichts liefern. Drücke oben auf „{start}“."],
    emptyWaitingTitle: ["No captures yet. The sink is waiting for the extension.",
      "Noch keine Aufnahmen. Der Sink wartet auf die Erweiterung."],
    emptyStep1: ["Open Settings, copy the token, and paste it with port {port} into the streamtap extension popup (Save).",
      "Öffne die Einstellungen, kopiere den Token und füge ihn mit Port {port} im Popup der streamtap-Erweiterung ein (Save)."],
    emptyStep2: ["Reload the page with the video and start playing it.",
      "Lade die Seite mit dem Video neu und starte die Wiedergabe."],
    emptyStep3: ["The capture appears here within a few seconds. DRM-protected streams are refused on purpose.",
      "Die Aufnahme erscheint hier nach wenigen Sekunden. DRM-geschützte Streams werden absichtlich abgelehnt."],

    muxRunningText: ["Muxing with `ffmpeg`, no re-encoding. This can take a while for long videos.",
      "Muxen mit `ffmpeg`, ohne Neukodierung. Bei langen Videos kann das eine Weile dauern."],
    muxOkText: ["Mux finished. The result is out.mp4 in the capture folder.",
      "Muxen fertig. Das Ergebnis ist out.mp4 im Ordner der Aufnahme."],
    muxFailed: ["Mux failed: {meaning}", "Muxen fehlgeschlagen: {meaning}"],
    muxFailedCode: ["Mux failed (exit {code}): {meaning}", "Muxen fehlgeschlagen (Exit-Code {code}): {meaning}"],
    "reason.exit-1": ["a file or socket operation failed", "eine Datei- oder Socket-Operation ist fehlgeschlagen"],
    "reason.exit-2": ["usage error (the app passed bad arguments)",
      "Aufruffehler (die App hat falsche Argumente übergeben)"],
    "reason.exit-3": ["the capture holds nothing to mux", "die Aufnahme enthält nichts zum Muxen"],
    "reason.exit-4": ["`ffmpeg` is missing or cannot be started; install `ffmpeg` and put it on `PATH`",
      "`ffmpeg` fehlt oder lässt sich nicht starten; installiere `ffmpeg` und nimm es in den `PATH` auf"],
    "reason.exit-5": ["a tool timed out or wrote too much output",
      "ein Werkzeug hat das Zeitlimit überschritten oder zu viel ausgegeben"],
    "reason.exit-6": ["`ffmpeg` failed", "`ffmpeg` ist fehlgeschlagen"],
    "reason.exit-unexpected": ["unexpected exit code", "unerwarteter Exit-Code"],
    "reason.signal": ["the sink was stopped by a signal", "der Sink wurde durch ein Signal beendet"],
    "reason.spawn": ["the sink could not be started", "der Sink konnte nicht gestartet werden"],
    "reason.aborted": ["the mux was aborted because the app exited",
      "das Muxen wurde abgebrochen, weil die App beendet wurde"],
    "reason.wait": ["waiting for the sink failed", "das Warten auf den Sink ist fehlgeschlagen"],

    untitledPage: ["(untitled page)", "(Seite ohne Titel)"],
    unknownHost: ["unknown host", "unbekannter Host"],
    unknownTime: ["unknown time", "unbekannte Zeit"],
    badgeLive: ["live", "live"],
    badgeDone: ["done", "fertig"],
    badgeDrmRefused: ["DRM refused", "DRM abgelehnt"],
    badgeMuxed: ["muxed", "gemuxt"],
    badgeDrm: ["DRM", "DRM"],
    badgeCapturing: ["capturing", "nimmt auf"],
    badgeWatched: ["only watched", "nur mitgesehen"],
    watchOnly: ["Watch only", "Nur mitsehen"],
    watchedNote: ["Nothing of it is kept: only what the live stream can still go back to is on the disk, and at the end that is deleted too (removed, not overwritten).",
      "Nichts davon wird behalten: Auf der Platte liegt nur, wohin der Live-Stream noch zurückgehen kann, und am Ende wird auch das gelöscht (entfernt, nicht überschrieben)."],
    watchedHeld: ["On the disk now: {size}, the last {d}", "Jetzt auf der Platte: {size}, die letzten {d}"],
    watchRefused: ["Nothing is sent: the sink did not confirm that it keeps nothing. Stop it here, and update streamtap or set the extension to the sink on this PC.",
      "Es wird nichts gesendet: Der Sink hat nicht bestätigt, dass er nichts behält. Stoppe es hier und aktualisiere streamtap oder stelle die Erweiterung auf den Sink auf diesem PC."],
    colKind: ["kind", "Art"],
    colType: ["type", "Typ"],
    colSegments: ["segments", "Segmente"],
    colSize: ["size", "Größe"],
    mux: ["Mux", "Muxen"],
    muxing: ["Muxing...", "Muxen läuft..."],
    muxAgain: ["Mux again", "Erneut muxen"],
    waitUntilDone: ["Wait until the capture is done", "Warte, bis die Aufnahme fertig ist"],
    nothingToMux: ["Nothing to mux yet", "Noch nichts zum Muxen"],
    openResult: ["Open result", "Ergebnis öffnen"],
    openInTakt: ["Open in takt", "Öffnen in takt"],
    "takt.no-takt": ["takt is not installed for this user. Open result uses the default player.",
      "takt ist für diesen Benutzer nicht installiert. „Ergebnis öffnen“ nimmt den Standard-Player."],
    "takt.no-library": ["takt is installed but cannot play files: libmpv-2.dll is missing in its folder.",
      "takt ist installiert, kann aber keine Dateien abspielen: In seinem Ordner fehlt libmpv-2.dll."],
    "takt.not-started": ["takt could not be started.", "takt ließ sich nicht starten."],
    openFolder: ["Open folder", "Ordner öffnen"],
    duration: ["Duration {d}", "Dauer {d}"],
    segmentsOne: ["{n} segment", "{n} Segment"],
    segmentsMany: ["{n} segments", "{n} Segmente"],
    sourceBuffersOne: ["{n} SourceBuffer", "{n} SourceBuffer"],
    sourceBuffersMany: ["{n} SourceBuffers", "{n} SourceBuffer"],
    result: ["Result {size}", "Ergebnis {size}"],
    sourceBuffers: ["SourceBuffers", "SourceBuffer"],

    browserFallback: ["Browser", "Browser"],
    regRegistered: ["registered", "registriert"],
    regNotRegistered: ["not registered", "nicht registriert"],
    regStale: ["registered for another location", "für einen anderen Speicherort registriert"],
    regUnknown: ["unknown", "unbekannt"],
    regError: ["error: {error}", "Fehler: {error}"],
    remove: ["Remove", "Entfernen"],
    register: ["Register", "Registrieren"],
    registerAgain: ["Register again", "Erneut registrieren"],
    hostMissing: ["streamtap-host was not found next to the app", "streamtap-host wurde neben der App nicht gefunden"],
    hostMissingNote: ["streamtap-host was not found next to the app (build it with `scripts/build.ps1`).",
      "streamtap-host wurde neben der App nicht gefunden (baue es mit `scripts/build.ps1`)."],
    containerTitle: ["No browser will find this app.", "Kein Browser wird diese App finden."],
    containerBody: ["It was started from inside another app ({package}), and Windows keeps the registration made here to that app. Close streamtap and start it from the Start menu or Explorer, then register the browser there.",
      "Sie wurde aus einer anderen App heraus gestartet ({package}), und Windows hält die Registrierung von hier in dieser App fest. Beende streamtap, starte es über das Startmenü oder den Explorer und registriere den Browser dort."],
    browserProfile: ["{browser} (profile {profile})", "{browser} (Profil {profile})"],
    programLabel: ["{browser}, id {profile}", "{browser}, ID {profile}"],
    connected: ["connected", "verbunden"],
    notConnected: ["not connected", "nicht verbunden"],
    revoke: ["Revoke", "Widerrufen"],
    revokeQ: ["Revoke pairing?", "Kopplung widerrufen?"],
    revokeText: ["{name} loses its pairing. The sink gets a new token at the same time, so the revoked browser is cut off at once; the other paired browsers receive the new token automatically. A browser you set up by hand in the extension popup needs the new token there.",
      "{name} verliert seine Kopplung. Der Sink bekommt zugleich einen neuen Token, damit der widerrufene Browser sofort ausgesperrt ist; die anderen gekoppelten Browser erhalten den neuen Token automatisch. Ein Browser, den du von Hand im Popup der Erweiterung eingerichtet hast, braucht dort den neuen Token."],
    revokeProgramText: ["{name} loses its pairing and its open connections end at once. It can then no longer start or stop captures, nor see tabs and captures. The sink's token and the paired browsers stay as they are, and captures in progress go on, also those this program started.",
      "{name} verliert seine Kopplung, und seine offenen Verbindungen enden sofort. Es kann dann keine Aufnahmen mehr starten oder stoppen und sieht weder Tabs noch Aufnahmen. Der Token des Sinks und die gekoppelten Browser bleiben, wie sie sind, und laufende Aufnahmen gehen weiter, auch solche, die dieses Programm gestartet hat."],
    revokeRunning: ["The sink is running and is restarted with the new token: captures in progress end.",
      "Der Sink läuft und wird mit dem neuen Token neu gestartet: laufende Aufnahmen enden."],
    noPaired: ["No browser is paired yet.", "Noch ist kein Browser gekoppelt."],
    tabsHintCapture: ["Capture and Watch only reload the tab once so that streamtap sees the start of the stream. No previews of the page are taken (that would need access to all sites); icon and title come from the tab.",
      "„Aufnehmen“ und „Nur mitsehen“ laden den Tab einmal neu, damit streamtap den Anfang des Streams sieht. Es werden keine Vorschaubilder der Seite erstellt (das bräuchte Zugriff auf alle Websites); Symbol und Titel stammen vom Tab."],
    tabsHintStart: ["Start the sink (header) before you switch a tab to capture.",
      "Starte den Sink (oben), bevor du einen Tab auf Aufnahme schaltest."],
    tabsHintNone: ["A paired and connected browser lists the tabs that hold a video here.",
      "Ein gekoppelter und verbundener Browser listet hier die Tabs mit Video auf."],
    untitled: ["(untitled)", "(ohne Titel)"],
    visibleTab: ["{host} - visible tab", "{host} - sichtbarer Tab"],
    capture: ["Capture", "Aufnehmen"],
    drmTabTitle: ["DRM-protected: streamtap leaves it alone", "DRM-geschützt: streamtap lässt diesen Tab in Ruhe"],
    noTabs: ["No tab with a video yet. Open a page and start playing.",
      "Noch kein Tab mit Video. Öffne eine Seite und starte die Wiedergabe."],
    pairPrompt: ["{browser} (profile {profile}) wants to pair with streamtap.",
      "{browser} (Profil {profile}) möchte sich mit streamtap koppeln."],
    pairProgramPrompt: ["The program {browser} wants to pair with streamtap.",
      "Das Programm {browser} möchte sich mit streamtap koppeln."],
    pairProgramBody: ["If you started this just now, approve it: the program can then start and stop captures of your video tabs, also stop those you started yourself. It sees the titles and hosts of these tabs, and the titles, hosts and folders of all captures. The pairing gives it neither the sink's token nor a way to change settings or delete captures. Otherwise deny.",
      "Wenn du das gerade selbst ausgelöst hast, lass es zu: Das Programm kann dann Aufnahmen deiner Video-Tabs starten und stoppen, auch solche stoppen, die du selbst gestartet hast. Es sieht Titel und Hosts dieser Tabs sowie Titel, Hosts und Ordner aller Aufnahmen. Den Token des Sinks erhält es durch die Kopplung nicht, und es kann darüber weder Einstellungen ändern noch Aufnahmen löschen. Andernfalls lehne ab."],
    pairBody: ["If you started this just now, approve it: the extension then receives the sink's port and token and can list your video tabs. Otherwise deny.",
      "Wenn du das gerade selbst ausgelöst hast, lass es zu: Die Erweiterung erhält dann Port und Token des Sinks und kann deine Video-Tabs auflisten. Andernfalls lehne ab."],
    approve: ["Approve", "Zulassen"],
    deny: ["Deny", "Ablehnen"],

    saveSettings: ["Save settings", "Einstellungen speichern"],
    settingsSaved: ["Settings saved", "Einstellungen gespeichert"],
    tokenCopied: ["Token copied", "Token kopiert"],
    copyFailed: ["Copy failed: press Show, then Ctrl+C", "Kopieren fehlgeschlagen: Drücke „Anzeigen“, dann Strg+C"],
    newTokenCreated: ["New token created. Update it in the extension popup too.",
      "Neuer Token erstellt. Trage ihn auch im Popup der Erweiterung ein."],
    saveAppearance: ["Save appearance", "Darstellung speichern"],

    sources: ["Sources", "Quellen"],
    srcHint: ["What this browser may capture. Unlock a group only where you may. DRM is never captured.",
      "Was dieser Browser mitschneiden darf. Entsperre nur, was dir erlaubt ist. DRM wird nie mitgeschnitten."],
    srcNone: ["Shown while a browser with the current extension is connected.",
      "Sichtbar, solange ein Browser mit aktueller Erweiterung verbunden ist."],
    srcOn: ["Only allowed sources", "Nur erlaubte Quellen"],
    srcUnlock: ["Unlock", "Entsperren"],
    srcOwn: ["Own servers, one per line", "Eigene Server, einer je Zeile"],
    srcLearning: ["Learning platforms that allow downloads, one per line",
      "Lernplattformen, die Downloads erlauben, eine je Zeile"],
    "src.own": ["own server", "eigener Server"],
    "src.free": ["free licence", "freie Lizenz"],
    "src.learning": ["learning platform", "Lernplattform"],
    "src.obfuscated": ["YouTube and alike", "YouTube und ähnliche"],
    "src.social": ["social media", "soziale Medien"],
    "src.off": ["source policy off", "Quellen-Richtlinie aus"],
    "src.released": ["released", "freigegeben"],
    "src.unlocked": ["unlocked by you", "von dir entsperrt"],
    "src.unknown": ["not listed: check its terms", "nicht gelistet: Bedingungen prüfen"],
    "src.partly": ["partly locked", "teilweise gesperrt"],
    "src.locked": ["locked: nothing is copied (Settings, Sources)",
      "gesperrt: nichts wird kopiert (Einstellungen, Quellen)"],

    phones: ["Phones", "Handys"],
    phonesIntro: ["The streamtap add-on on your own phone can send to this sink through your tailnet. The sink stays on this PC's loopback address; Tailscale Serve gives it a name and a certificate inside the tailnet. Each phone is paired once, gets a key of its own and can be revoked alone.",
      "Das streamtap-Add-on auf deinem eigenen Handy kann über dein Tailnet an diesen Sink senden. Der Sink bleibt auf der Loopback-Adresse dieses PCs; Tailscale Serve gibt ihm im Tailnet einen Namen und ein Zertifikat. Jedes Handy wird einmal gekoppelt, bekommt einen eigenen Schlüssel und lässt sich einzeln widerrufen."],
    tailnetName: ["Name of this PC in the tailnet", "Name dieses PCs im Tailnet"],
    tailnetLock: ["Stop the sink to change the name.", "Stoppe den Sink, um den Namen zu ändern."],
    tailnetHint: ["As the tailnet shows it, for example pc.example.ts.net (with Headscale: pc and your base domain): lower case, no https://, no port. Empty: phones are off.",
      "So wie ihn das Tailnet zeigt, zum Beispiel pc.example.ts.net (mit Headscale: pc und deine Basis-Domain): klein geschrieben, ohne https://, ohne Port. Leer: Handys sind aus."],
    saveTailnet: ["Save the tailnet name", "Tailnet-Namen speichern"],
    tailnetSaved: ["Tailnet name saved. Start the sink again to use it.",
      "Tailnet-Name gespeichert. Starte den Sink neu, damit er gilt."],
    tailnetCleared: ["Phones are off.", "Handys sind aus."],
    serveHeading: ["Forward it with Tailscale Serve", "Mit Tailscale Serve weiterleiten"],
    // The command stands in an element of its own (translate="no"), so the text is cut around it.
    serveHint1: ["Run this once in a terminal on this PC; the app never starts Tailscale itself. Never use ",
      "Führe das einmal in einem Terminal auf diesem PC aus; die App startet Tailscale nie selbst. Nimm dafür nie "],
    serveHint2: [" for it: that is the public internet. A Headscale that hands out no certificate cannot do this.",
      ": das ist das öffentliche Internet. Ein Headscale, das kein Zertifikat ausgibt, kann das nicht."],
    commandCopied: ["Command copied", "Befehl kopiert"],
    pairPhone: ["Pair a phone", "Handy koppeln"],
    showPairingCode: ["Show pairing code", "Kopplungscode anzeigen"],
    newPairingCode: ["New pairing code", "Neuer Kopplungscode"],
    phonesNoName: ["Enter the name of this PC in the tailnet above and save it. Until then no phone gets in.",
      "Trage oben den Namen dieses PCs im Tailnet ein und speichere ihn. Bis dahin kommt kein Handy hinein."],
    phonesStopped: ["Start the sink (header) to pair a phone and to see the paired ones.",
      "Starte den Sink (Kopfzeile), um ein Handy zu koppeln und die gekoppelten zu sehen."],
    phonesReady: ["Phones reach this sink as https://{name}, once Tailscale Serve forwards it.",
      "Handys erreichen diesen Sink als https://{name}, sobald Tailscale Serve ihn weiterleitet."],
    phonesError: ["The sink could not be asked: {error}", "Der Sink ließ sich nicht fragen: {error}"],
    pairingSteps: ["Scan the code with the phone's camera and open the link in the browser that has the streamtap add-on, then confirm in the add-on's popup. Or type the PC and the code into the popup (Target).",
      "Scanne den Code mit der Kamera des Handys und öffne den Link in dem Browser, der das streamtap-Add-on hat; bestätige dann im Popup des Add-ons. Oder tippe PC und Code ins Popup (Target)."],
    pairingPc: ["PC", "PC"],
    pairingCode: ["Code", "Code"],
    pairingLink: ["Link", "Link"],
    pairingValid: ["Valid until", "Gültig bis"],
    pairingUntil: ["{time} (one minute, one phone)", "{time} (eine Minute, ein Handy)"],
    pairingExpired: ["The pairing code has run out. Show a new one.",
      "Der Kopplungscode ist abgelaufen. Zeige einen neuen an."],
    hideCode: ["Hide the code", "Code ausblenden"],
    qrLabel: ["QR code of the pairing link", "QR-Code des Kopplungslinks"],
    phonePaired: ["Phone paired: {name}", "Handy gekoppelt: {name}"],
    pairedPhones: ["Paired phones", "Gekoppelte Handys"],
    refresh: ["Refresh", "Aktualisieren"],
    noPhones: ["No phone is paired yet.", "Noch kein Handy gekoppelt."],
    phonesUnknown: ["The paired phones are shown while the sink runs.",
      "Die gekoppelten Handys werden angezeigt, solange der Sink läuft."],
    phoneMeta: ["paired {paired} · last used {used}", "gekoppelt {paired} · zuletzt genutzt {used}"],
    phoneNever: ["never", "nie"],
    phoneOpen: ["connected", "verbunden"],
    phoneUnnamed: ["(no name)", "(ohne Namen)"],
    revokePhoneQ: ["Revoke this phone?", "Dieses Handy widerrufen?"],
    revokePhoneText: ["{name} loses its pairing and its open connections end at once. The other phones, the browsers and the token stay as they are. Also remove a lost phone from your tailnet.",
      "{name} verliert seine Kopplung, und seine offenen Verbindungen enden sofort. Die anderen Handys, die Browser und der Token bleiben, wie sie sind. Entferne ein verlorenes Handy auch aus deinem Tailnet."],
    phoneRevoked: ["Phone revoked", "Handy widerrufen"],
  };

  const table = (i) => Object.fromEntries(Object.entries(texts).map(([key, pair]) => [key, pair[i]]));
  const tables = { en: table(0), de: table(1) };
  let lang = "en";

  // "system" follows the webview's language: German for de*, else English.
  const resolve = (pref, navLang) => {
    if (pref === "de" || pref === "en") return pref;
    return String(navLang || "").toLowerCase().startsWith("de") ? "de" : "en";
  };

  // A missing key falls back to English, then to the key itself (never empty).
  const t = (key, params) => {
    const text = tables[lang][key] ?? tables.en[key] ?? key;
    if (!params) return text;
    return text.replace(/\{(\w+)\}/g, (m, name) => (name in params ? String(params[name]) : m));
  };

  const applyStatic = (root) => {
    for (const node of root.querySelectorAll("[data-i18n]")) node.textContent = t(node.dataset.i18n);
    for (const node of root.querySelectorAll("[data-i18n-aria-label]")) node.setAttribute("aria-label", t(node.dataset.i18nAriaLabel));
    for (const node of root.querySelectorAll("[data-i18n-title]")) node.setAttribute("title", t(node.dataset.i18nTitle));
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
