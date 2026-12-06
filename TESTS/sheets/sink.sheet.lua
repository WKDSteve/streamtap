-- Start and Stop of the sink in the real app window (by the names a screen reader hears): the app "captures-sink" of
-- .testing.lua has streamtap-sink of this build beside it and a config of the run on port 17651, so Start runs a real
-- sink of this build, never the person's on 17650. The status line says it runs on that port, and Stop ends it.
-- It needs sheet-driver of appkit ($TESTING_DESKTOP_DRIVER), else it is a skip; not part of the CI (no desktop there).
--   testing sheets run --sheet sink
return {
  id = "streamtap.sink",
  feature = "streamtap.sink",
  title = "streamtap: Start runs the sink on the port of the config, Stop ends it",
  task = "testing.nvim/feature-blaetter-fuer-die-luecken-der-app-kataloge-pult-stre",
  engine = "desktop",
  app = "captures-sink",
  sizes = { { cols = 1000, rows = 700 } },
  steps = {
    { wait = "Sheet capture", timeout = 20000, note = "the app is up with the capture of the run" },
    { wait = { contains = "Sink: stopped" }, note = "the sink is stopped" },
    { click = "Start", note = "start it" },
    { wait = { contains = "Sink: running on 127.0.0.1:17651" }, timeout = 15000, note = "it runs on the run's port" },
    { wait = "Stop", note = "the button is Stop now" },
    { shot = "running" },
    { click = "Stop", note = "stop it" },
    { wait = { contains = "Sink: stopped" }, timeout = 15000, note = "it is stopped again" },
    { wait = "Start", note = "and the button is Start again" },
  },
}
