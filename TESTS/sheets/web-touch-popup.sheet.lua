-- The extension's popup (extension/popup/popup.html, with the stand-in for chrome.*, .testing.lua) on a phone's touch
-- screen, 360 px wide: Chromium with `touch = true` answers `(pointer: coarse)`, and then every touch target of each
-- page is 48 px or more, every visible field's text is 16 px or more (iOS Safari and Firefox zoom into a smaller one)
-- and the name and the commands (`streamtap-sink replay`) are marked translate="no". tools/page-check.mjs asks the same
-- in the CI job `page`; here it hangs on the phone Abnahme. Only the thumb, the keyboard, the back gesture and Firefox
-- for Android itself stay with a person.
--   testing sheets step web-touch-popup --headed
return {
  id = "streamtap.web-touch-popup",
  feature = "streamtap.web-touch",
  title = "streamtap: the popup on a touch screen: targets 48 px, fields 16 px, commands not translated",
  task = "streamtap/abnahme-runde-streamtap-am-echten-handy",
  engine = "browser",
  app = "popup",
  touch = true,
  sizes = { { cols = 360, rows = 740 } },
  steps = {
    { open = "${link}", note = "the popup with the stand-in for chrome.*" },
    {
      wait = "document.getElementById('target-line').textContent !== ''",
      timeout = 15000,
      note = "the stand-in's state is drawn",
    },
    { expect = "matchMedia('(pointer: coarse)').matches", note = "the page runs on a touch screen" },
    {
      expect = "document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary').length >= 3",
      note = "the measures see controls, not an empty page",
    },
    {
      expect = "document.querySelectorAll('details').forEach((d) => { d.open = true; }) || true",
      note = "the folds are part of the page",
    },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (start page)",
      unit = "px",
      min = 47.5,
    },
    {
      measure = "Math.min(16, ...[...document.querySelectorAll('input:not([type=checkbox]):not([type=radio]), select')]"
        .. ".filter((n) => n.getClientRects().length > 0).map((n) => parseFloat(getComputedStyle(n).fontSize)))",
      name = "smallest field text (start page)",
      unit = "px",
      min = 16,
    },
    { open = "${link}#target", note = "target page" },
    { wait = "location.hash === '#target'", timeout = 5000 },
    { wait = "document.getElementById('target-line').textContent !== ''", timeout = 15000 },
    {
      expect = "document.querySelectorAll('details').forEach((d) => { d.open = true; }) || true",
      note = "the folds are part of the page",
    },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (target page)",
      unit = "px",
      min = 47.5,
    },
    {
      measure = "Math.min(16, ...[...document.querySelectorAll('input:not([type=checkbox]):not([type=radio]), select')]"
        .. ".filter((n) => n.getClientRects().length > 0).map((n) => parseFloat(getComputedStyle(n).fontSize)))",
      name = "smallest field text (target page)",
      unit = "px",
      min = 16,
    },
    { open = "${link}#sources", note = "sources page" },
    { wait = "location.hash === '#sources'", timeout = 5000 },
    { wait = "document.getElementById('target-line').textContent !== ''", timeout = 15000 },
    {
      expect = "document.querySelectorAll('details').forEach((d) => { d.open = true; }) || true",
      note = "the folds are part of the page",
    },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (sources page)",
      unit = "px",
      min = 47.5,
    },
    {
      measure = "Math.min(16, ...[...document.querySelectorAll('input:not([type=checkbox]):not([type=radio]), select')]"
        .. ".filter((n) => n.getClientRects().length > 0).map((n) => parseFloat(getComputedStyle(n).fontSize)))",
      name = "smallest field text (sources page)",
      unit = "px",
      min = 16,
    },
    { open = "${link}#about", note = "about page" },
    { wait = "location.hash === '#about'", timeout = 5000 },
    { wait = "document.getElementById('target-line').textContent !== ''", timeout = 15000 },
    {
      expect = "document.querySelectorAll('details').forEach((d) => { d.open = true; }) || true",
      note = "the folds are part of the page",
    },
    {
      measure = "Math.min(...[...document.querySelectorAll('button, nav a, input[type=text], input[type=number], input[type=password], label.choice, summary')].filter((n) => n.getClientRects().length > 0)"
        .. ".map((n) => { const r = n.getBoundingClientRect(); return Math.min(r.width, r.height); }))",
      name = "smallest touch target (about page)",
      unit = "px",
      min = 47.5,
    },
    {
      measure = "Math.min(16, ...[...document.querySelectorAll('input:not([type=checkbox]):not([type=radio]), select')]"
        .. ".filter((n) => n.getClientRects().length > 0).map((n) => parseFloat(getComputedStyle(n).fontSize)))",
      name = "smallest field text (about page)",
      unit = "px",
      min = 16,
    },
    {
      expect = "[...document.querySelectorAll('code')].every((c) => c.closest('[translate=no]'))"
        .. " && document.querySelector('h1').translate === false",
      note = "code and the name are not translated",
    },
  },
  judge = { "the popup reads well at 360 px wide" },
  manual = {
    "on a real phone (Firefox for Android) the keyboard leaves the fields in view and a thumb hits the targets",
  },
}
