-- The app's page as the app shows it without ffmpeg on the PATH (app "page-no-ffmpeg": the stand-in for the Tauri
-- bridge answers ffmpeg = null, as the app does when it finds none): a warning says that muxing needs ffmpeg and that
-- capturing still works, and the facts say "not found on PATH" instead of a path. A mux started anyway fails with the
-- reason of exit 4 of the sink; that is machine-checked in the sink's tests, not here.
--   testing sheets step ffmpeg-missing --headed
return {
  id = "streamtap.ffmpeg-missing",
  feature = "streamtap.ffmpeg-missing",
  title = "streamtap: without ffmpeg on the PATH the page says so and that capturing still works",
  task = "testing.nvim/feature-blaetter-fuer-die-luecken-der-app-kataloge-pult-stre",
  engine = "browser",
  app = "page-no-ffmpeg",
  sizes = { { cols = 1000, rows = 700 } },
  steps = {
    { scheme = "light" },
    { open = "${link}", note = "the page with the stand-in for the bridge, without ffmpeg" },
    { wait = "document.body.innerText.includes('A capture')", timeout = 10000, note = "the stand-in's data is drawn" },
    {
      wait = "document.getElementById('notices').innerText.includes('was not found on')",
      note = "a warning names ffmpeg as not found",
    },
    {
      expect = "document.querySelector('#notices .notice.warn') !== null"
        .. " && document.getElementById('notices').innerText.includes('Capturing works')",
      note = "it is a warning, not an error: capturing still works",
    },
    {
      expect = "document.getElementById('fact-ffmpeg').textContent === 'not found on PATH'",
      note = "the facts say it too",
    },
    { shot = "no-ffmpeg" },
  },
}
