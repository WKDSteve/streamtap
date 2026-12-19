-- The extension in Chromium (testing.nvim loads extension/ unpacked) against a real sink, with a player in sequence
-- mode (app "mse", tools/sheet-mse.mjs, page /seq-va): audio and video with B-frames in one SourceBuffer, one append
-- per fragment, timestampOffset set by the player before fragments 0 and 2 (values that leave the composition offset
-- out). The mux lays such appends out by the offset the browser had after each of them (seq_layout), which the hook
-- reads at the next append: the sink must have that offset in every index row, as the page saw it in the browser
-- (/seq-va-truth). The mux of such a capture is checked on a recording of the same page
-- (desktop/crates/streamtap-sink/tests/fixtures, test sequence_mode_follows_the_offset_the_browser_reported); the last
-- step muxes this run's own capture and reads the MP4 with ffprobe (monotone audio PTS, no repeated video PTS, no
-- partial overlap kept), which needs ffmpeg on the PATH (the job extension-sheet installs it). Like
-- mse-capture it needs Playwright's full Chromium: CI runs it in the job `extension-sheet` on a hosted Linux VM.
--   testing sheets run --sheet mse-seq-bframes
local ROWS = "fetch('/index').then((r) => r.text())"
  .. ".then((t) => t.split(String.fromCharCode(10)).filter(Boolean).map((l) => JSON.parse(l))"
  .. ".filter((row) => !row.is_init && row.seq_mode))"

return {
  id = "streamtap.mse-seq-bframes",
  feature = "streamtap.mux",
  title = "streamtap: in sequence mode the sink keeps the timestampOffset the browser set itself",
  task = "streamtap/mux-ueberlappung-wenn-der-gesetzte-timestampoffset-nicht-zum",
  engine = "browser",
  app = "mse",
  extension = "extension",
  sizes = { { cols = 800, rows = 600 } },
  steps = {
    {
      open = "chrome-extension://oggpddakdbffbjhkjmcakidgmhpgakia/popup/popup.html",
      note = "the popup: the extension is loaded",
    },
    {
      expect = "chrome.storage.local.set({ sinkPort: 17651, sinkToken: 'sheet-mse-capture-token', sinkPaired: false,"
        .. " tapMode: 'all' }).then(() => true)",
      note = "port and token of the run's sink, as the popup's save stores them",
    },
    { open = "${link}seq-va", note = "the player in sequence mode" },
    {
      wait = "document.getElementById('state').textContent === 'appended'",
      timeout = 15000,
      note = "it appended the five fragments",
    },
    {
      wait = ROWS .. ".then((rows) => rows.length === 5)",
      timeout = 30000,
      note = "the sink wrote a row for each of them",
    },
    {
      expect = ROWS
        .. ".then((rows) => rows[0].tso_set && rows[0].tso === 10 && rows[2].tso_set && rows[2].tso === 12"
        .. " && !rows[1].tso_set && !rows[3].tso_set && !rows[4].tso_set)",
      note = "the rows after a set offset say so, with the offset the player set",
    },
    {
      expect = "Promise.all(["
        .. ROWS
        .. ", fetch('/seq-va-truth').then((r) => r.json())])"
        .. ".then(([rows, truth]) => [1, 3, 4].every((i) => Math.abs(rows[i].tso - truth[i - 1].tsoAfter) < 1e-9)"
        .. " && truth[2].tsoAfter !== 12)",
      note = "the others carry the offset the browser had after the append before, not the one the player set",
    },
    {
      -- tools/sheet-mse.mjs muxes the run's capture (streamtap-sink mux) and reads the MP4 with ffprobe. Without
      -- ffprobe the step fails with "n/a ..." (a browser step has no skip of its own): CI installs ffmpeg for it.
      expect = "fetch('/seq-mux').then((r) => r.json()).then((v) => {"
        .. " if (v.verdict === 'skip') throw new Error('n/a  ' + v.why);"
        .. " if (v.verdict !== 'green') throw new Error(JSON.stringify(v.checks ?? v.why));"
        .. " return true; })",
      note = "the muxed capture: no partial overlap kept, audio PTS strictly rising, no video PTS twice (ffprobe)",
    },
  },
}
