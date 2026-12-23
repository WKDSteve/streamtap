-- The app's page (desktop/crates/streamtap-app/ui, with the stand-in for the Tauri bridge, .testing.lua) with a touch
-- screen's media queries (Chromium with `touch = true` answers `(pointer: coarse)`): every control of each page is 24 px
-- or more (the app is a desktop window, so the pointer's rule, not the finger's 48 px of the popup), every field's
-- text (also those in the dialogs that are closed) is 16 px or more, and what a page translator must not touch (the name, `ffmpeg`, the commands such as
-- `tailscale serve`) is marked translate="no". The popup is web-touch-popup.sheet.lua.
--   testing sheets step web-touch --headed
return {
  id = "streamtap.web-touch",
  feature = "streamtap.web-touch",
  title = "streamtap: the app's page on a touch screen: targets 24 px, fields 16 px, commands not translated",
  engine = "browser",
  app = "page",
  touch = true,
  sizes = { { cols = 360, rows = 740 } },
  steps = {
    { open = "${link}", note = "the page with the stand-in for the bridge" },
    { wait = "document.body.innerText.includes('A capture')", timeout = 10000, note = "the stand-in's data is drawn" },
    { expect = "matchMedia('(pointer: coarse)').matches", note = "the page runs on a touch screen" },
    {
      expect = "document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary').length >= 8",
      note = "the measures see the page's controls, not an empty page",
    },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (start page)",
      unit = "px",
      min = 23.5,
    },
    {
      measure = "Math.min(...[...document.querySelectorAll('input, select, textarea')]"
        .. ".map((n) => parseFloat(getComputedStyle(n).fontSize)))",
      name = "smallest field text (all fields)",
      unit = "px",
      min = 16,
    },
    { open = "${link}#target", note = "target page" },
    { wait = "location.hash === '#target'", timeout = 5000 },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (target page)",
      unit = "px",
      min = 23.5,
    },
    { open = "${link}#sources", note = "sources page" },
    { wait = "location.hash === '#sources'", timeout = 5000 },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (sources page)",
      unit = "px",
      min = 23.5,
    },
    { open = "${link}#about", note = "about page" },
    { wait = "location.hash === '#about'", timeout = 5000 },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (about page)",
      unit = "px",
      min = 23.5,
    },
    {
      expect = "[...document.querySelectorAll('code')].every((c) => c.closest('[translate=no]'))"
        .. " && document.querySelector('h1').translate === false"
        .. " && [...document.querySelectorAll('dt')].find((d) => d.textContent === 'ffmpeg').translate === false",
      note = "code, the name and ffmpeg are not translated",
    },
    {
      expect = "document.getElementById('serve-cmd').textContent.includes('tailscale serve')"
        .. " && document.getElementById('serve-cmd').closest('[translate=no]') !== null",
      note = "the tailscale serve command is shown and not translated",
    },
  },
  judge = { "the page reads well at 360 px wide and the controls read as controls" },
  manual = { "on a real phone the fields do not zoom and a thumb hits the controls; Firefox for Android" },
}
