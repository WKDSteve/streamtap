-- Mux of a real capture: it needs the segments of a real recording and ffmpeg, which no sheet of this repository has
-- yet. A person does it; the sheet asks. Open result of a muxed capture is open-result.sheet.lua.
return {
  id = "streamtap.handtest-mux",
  feature = "streamtap.mux",
  title = "streamtap: Mux makes one file of a capture with ffmpeg -c copy, also after seeks, and opens it",
  task = "streamtap/abnahme-runde-streamtap-in-der-echten-app-im-browser-und-an",
  engine = "manual",
  steps = {
    { ask = "Mux on a finished capture: it says muxing, then muxed, without re-encoding (fast)?" },
    { ask = "The out.mp4 plays from start to end with picture and sound in sync?" },
    { ask = "A capture with seeks back and forth during the recording muxes into the video in its right order?" },
    { ask = "Mux again on a muxed capture replaces the file, and Open result opens it in the default player?" },
  },
}
