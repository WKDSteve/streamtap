-- .testing.lua -- what the test sheets of this repository run against (testing.nvim, docs/SHEETS.md there). The sheets
-- in TESTS/sheets only name an app; how it starts is here, under testing.nvim's trust gate. streamtap has no Lua spec.

---The real app (its window, by the names a screen reader hears), against a folder of the run: STREAMTAP_APP_DIR holds
---its settings and the one capture `prepare` (tools/sheet-captures.mjs) writes there, WEBVIEW2_USER_DATA_FOLDER the
---page's storage. Nothing of the person's settings, captures or browser registration is read or written.
---@param prepare string[]
---@param with_sink boolean|nil also build streamtap-sink, which the app looks for beside it
---@return table
local function captures(prepare, with_sink)
  local build = { "cargo", "build", "--manifest-path", "desktop/Cargo.toml", "-p", "streamtap-app" }
  if with_sink then
    build[#build + 1] = "-p"
    build[#build + 1] = "streamtap-sink"
  end
  build[#build + 1] = "--locked"
  return {
    build = build,
    prepare = prepare,
    -- Explorer keeps the window of "Open folder" after the run removes the folder: closed here, and only that one
    cleanup = {
      "powershell",
      "-NoProfile",
      "-NonInteractive",
      "-File",
      "tools/sheet-close-folders.ps1",
      "-Under",
      "${temp}",
    },
    run = { "desktop/target/debug/streamtap-app.exe" },
    -- `testing check-start`: the same program asked without a window (appkit-check-start/1: config, the embedded page,
    -- the sink beside it, WebView2), with this env, so its config is the run's. No render is proven; the sheet is the
    -- real start.
    check_start = { exe = "desktop/target/debug/streamtap-app.exe", args = { "--check-start" } },
    env = {
      STREAMTAP_APP_DIR = "${temp}/app",
      WEBVIEW2_USER_DATA_FOLDER = "${temp}/webview",
    },
    window = "streamtap",
  }
end

-- `ci`: the pipeline of `testing ci` / `testing ci commit` (testing.nvim docs/CI.md, "Native apps") as process steps,
-- so a commit is checked in a worktree of its own and never in the checkout other sessions work in. streamtap has no
-- Lua spec, so `--quick` has no spec selection to make: `quick` is the cheap part that reaches every diff (format, the
-- repository's own checks and the Node tests of the extension, as the jobs hygiene and extension of the CI), `full`
-- adds clippy and the Rust tests (job rust). `browser` is the page check of the job page (Chrome, axe): not in `full`,
-- it needs the Chrome of the machine; run it by name (`--profile=browser`). A worktree has no `desktop/target/`: start
-- the run with CARGO_TARGET_DIR set to the target of the main checkout (cargo locks it). cargo and node live on
-- Windows, not in WSL2: start a quick run with `--no-wsl`.

-- On Windows pnpm is a shell script libuv cannot spawn, so the step starts the pnpm.cmd shim; elsewhere it is `pnpm`.
local pnpm = package.config:sub(1, 1) == "\\" and "pnpm.cmd" or "pnpm"
local manifest = { "--manifest-path", "desktop/Cargo.toml" }

---A cargo command on the workspace in desktop/.
---@param sub string
---@param ... string
---@return string[]
local function cargo(sub, ...)
  return { "cargo", sub, manifest[1], manifest[2], ... }
end

-- the Node tests of the extension job, one step each
local node_tests = {
  "extension/scripts/test-hook.mjs",
  "extension/scripts/test-content.mjs",
  "extension/scripts/test-pairing.mjs",
  "extension/scripts/test-source-policy.mjs",
  "extension/scripts/test-firefox.mjs",
  "extension/scripts/test-file-target.mjs",
  "extension/scripts/test-fmp4-mux.mjs",
  "extension/scripts/test-baseline.mjs",
  "extension/scripts/test-timers.mjs",
  "desktop/scripts/test-check-recording.mjs",
  "extension/scripts/test-tailnet.mjs",
  "extension/scripts/test-watch.mjs",
  "extension/scripts/test-popup.mjs",
  "desktop/scripts/test-sink-link.mjs",
  "desktop/scripts/test-app-ui.mjs",
}

local steps = {
  fmt = { run = cargo("fmt", "--all", "--check") },
  ["tools-test"] = { run = { "python", "-m", "unittest", "discover", "tools" }, timeout = "5m" },
  ["control-chars"] = { run = { "python", "tools/check-control-chars.py" }, timeout = "2m" },
  ["process-starts"] = { run = { "python", "tools/check-process-starts.py" }, timeout = "2m" },
  ["color-literals"] = {
    run = {
      "python",
      "tools/check-color-literals.py",
      "--root",
      "desktop/crates/streamtap-app/ui",
      "--tokens",
      "desktop/crates/streamtap-app/ui/palette.css",
    },
    timeout = "2m",
  },
  ["check-size"] = { run = { "python", "tools/check-size.py" }, timeout = "2m" },
  -- PSScriptAnalyzer as in the CI (one script, one version). It takes seconds, so quick runs it only when a .ps1 was
  -- changed. Without the module it skips itself; nothing is installed here.
  ["lint-ps1-changed"] = {
    run = { "scripts/lint-ps1.ps1", "-Changed" },
    when = { os = { "windows" } },
    skip_exit = 3,
    timeout = "3m",
  },
  ["lint-ps1"] = {
    run = { "scripts/lint-ps1.ps1" },
    when = { os = { "windows" } },
    skip_exit = 3,
    timeout = "3m",
  },
  clippy = {
    run = cargo("clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"),
    timeout = "40m",
  },
  test = { run = cargo("test", "--workspace", "--locked"), timeout = "40m" },
  ["page-install"] = {
    run = { pnpm, "--dir", "tools/page-check", "install", "--frozen-lockfile", "--prefer-offline" },
    timeout = "10m",
  },
  ["page-lint-css"] = { run = { pnpm, "--dir", "tools/page-check", "lint:css" }, timeout = "5m" },
  ["page-lint-legacy"] = { run = { pnpm, "--dir", "tools/page-check", "lint:legacy" }, timeout = "5m" },
  ["page-check"] = { run = { "node", "tools/page-check.mjs", "tools/page-check/node_modules" }, timeout = "10m" },
  -- the sheets of the job page, by name: the extension sheets need Playwright's full Chromium (job extension-sheet),
  -- host-no-app registers a native messaging host, and the desktop sheets need a window
  sheets = {
    preset = "sheets",
    args = {
      "--sheet",
      "button-looks",
      "--sheet",
      "ffmpeg-missing",
      "--sheet",
      "web-touch",
      "--sheet",
      "web-touch-popup",
      "--strict",
    },
  },
}
local quick =
  { "fmt", "tools-test", "control-chars", "process-starts", "color-literals", "check-size", "lint-ps1-changed" }
for _, file in ipairs(node_tests) do
  local name = "node-" .. file:match("([^/]+)%.mjs$")
  steps[name] = { run = { "node", file }, timeout = "5m" }
  quick[#quick + 1] = name
end

return {
  ci = {
    default = "full",
    profiles = {
      quick = quick,
      full = { "quick", "lint-ps1", "clippy", "test" },
      browser = { "page-install", "page-lint-css", "page-lint-legacy", "page-check", "sheets" },
    },
    steps = steps,
  },
  sheets = {
    -- the Chrome of the machine, like tools/page-check.mjs; playwright-core comes at a fixed version from that folder
    -- (pnpm --dir tools/page-check install --frozen-lockfile)
    browser = { playwright_dir = "tools/page-check", channel = "chrome" },
    apps = {
      -- The app's page with the stand-in for the Tauri bridge (tools/bridge-stub.mjs), as tools/page-check.mjs sees it:
      -- a copy of index.html in a folder of the run, no app, no sink, nothing of the person's settings.
      ["page"] = {
        run = { "node", "tools/sheet-page.mjs", "${temp}" },
        ready = { stdout = "^file:", as = "link" },
      },
      -- The extension's popup with the stand-in for chrome.* (tools/chrome-stub.mjs), as tools/page-check.mjs sees it, the
      -- stored target the sink over the tailnet (web-touch-popup).
      ["popup"] = {
        run = { "node", "tools/sheet-popup.mjs", "${temp}", "tailnet" },
        ready = { stdout = "^file:", as = "link" },
      },
      -- The same page as the app shows it without ffmpeg on the PATH (ffmpeg-missing).
      ["page-no-ffmpeg"] = {
        run = { "node", "tools/sheet-page.mjs", "${temp}", "--no-ffmpeg" },
        ready = { stdout = "^file:", as = "link" },
      },
      -- A real streamtap-sink and a page with an MSE player of the repository's own fixture (tools/sheet-mse.mjs), for
      -- the sheets that load the extension (mse-capture, drm-refused, mse-seq-bframes). The sink listens on 17651 with the fixed token
      -- of the sheets; its captures go to the folder of the run.
      ["mse"] = {
        build = { "cargo", "build", "--manifest-path", "desktop/Cargo.toml", "-p", "streamtap-sink", "--locked" },
        run = { "node", "tools/sheet-mse.mjs", "${temp}" },
        ready = { stdout = "^http://127%.0%.0%.1:%d+/$", as = "link" },
      },
      -- The same sink and page, and the native messaging host of this build for the sheets that register it for one run
      -- (testing.nvim's native_host): host-no-app.
      ["mse-host"] = {
        build = {
          "cargo",
          "build",
          "--manifest-path",
          "desktop/Cargo.toml",
          "-p",
          "streamtap-sink",
          "-p",
          "streamtap-host",
          "--locked",
        },
        run = { "node", "tools/sheet-mse.mjs", "${temp}" },
        ready = { stdout = "^http://127%.0%.0%.1:%d+/$", as = "link" },
      },
      -- The app with a capture whose result is a few bytes (open-folder). It needs a sheet-driver of appkit from
      -- 2026-11-12 or later (a look into the window of another program).
      ["captures"] = captures({ "node", "tools/sheet-captures.mjs", "${temp}/app" }),
      -- The same with a real video of a minute as the result (ffmpeg on the PATH), for "Open result" (open-result): its
      -- player is closed by the sheet's `close` step, a sheet-driver of appkit from 2026-11-16 or later.
      ["captures-video"] = captures({ "node", "tools/sheet-captures.mjs", "${temp}/app", "--video" }),
      -- The same app with streamtap-sink built beside it, so Start runs a real sink of this build on the port of the
      -- run's config (17651), never the person's (sink).
      ["captures-sink"] = captures({ "node", "tools/sheet-captures.mjs", "${temp}/app" }, true),
    },
  },
}
