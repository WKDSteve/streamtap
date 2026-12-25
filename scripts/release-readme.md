# streamtap: install from this zip

This is the Windows release of streamtap. It is a zip whose program installs itself, not a
setup.exe. It is not signed (see "SmartScreen" below), and it is meant for private machines, not for a managed
workstation.

## What you need

- Windows 10 or 11 (64 bit) with the WebView2 runtime (part of Windows 11 and of current Windows 10).
- **ffmpeg on the PATH**, for muxing the captures. It is not in this zip. Install it with
  `scoop install ffmpeg`, or put `ffmpeg.exe` (and `ffprobe.exe`) in a folder on your PATH, and do it
  before you start the app: the app looks on the PATH it was started with, so if you install ffmpeg
  later, close the app and start it again. Until then it shows "ffmpeg not found".
- Chrome, Edge or Brave for the extension.

## Check the download

In a PowerShell in the folder you downloaded the zip and `SHA256SUMS` to; `$f` is the name of the zip:

```powershell
$f = 'streamtap-windows-x86_64.zip'; if ((Get-Content .\SHA256SUMS) -match "^$((Get-FileHash .\$f).Hash)\s+\*?$f$") { 'checksum ok' } else { 'checksum WRONG: delete the file' }
```

## Install

Unpack the zip in Explorer into a **new, empty folder** (the installer stops when it finds files in it
that a release does not have). Close streamtap if it runs. Then, in a normal (not elevated) PowerShell in
that folder:

```powershell
.\bin\streamtap-app.exe install | Out-Host
```

(`| Out-Host` only makes PowerShell wait: streamtap is a window program. `--desktop-shortcut` before it
adds a shortcut on the desktop.)

It installs for the current user, without administrator rights:

| What | Where |
|---|---|
| `streamtap-app.exe`, `streamtap-sink.exe`, `streamtap-host.exe` | `%LOCALAPPDATA%\streamtap\bin` |
| the browser extension | `%LOCALAPPDATA%\streamtap\extension` |
| `LICENSE`, `README.md`, `VERSION` | `%LOCALAPPDATA%\streamtap` |
| Start menu entry *streamtap*, entry in *Settings > Apps* | your Start menu, your registry |

Your settings, token, pairings and captures (`%APPDATA%\io.github.wkdsteve.streamtap`) are never
touched. Installing again replaces the files (close the app first; it refuses while a program runs).
It also refuses a folder (`--install-dir`) that holds files of somebody else's and no streamtap install.
The `uninstall.ps1` an earlier release put into the install folder goes; one you changed stays and is named.

## SmartScreen

Nothing here is code-signed. A zip you downloaded in a browser carries a Mark-of-the-Web, and so do the
files you unpack from it with Explorer and the installed programs. Windows can therefore stop the first
start of streamtap ("Windows protected your PC": *More info*, then *Run anyway*). Leave the mark where it
is: it is what Windows checks. The checksum tells you the zip is the release's; it is no signature.

## Load the extension and capture (once per browser)

Chrome does not install extensions from outside its store, so you load it unpacked:

1. Open `chrome://extensions` (Edge: `edge://extensions`).
2. Turn on *Developer mode*.
3. *Load unpacked*, and pick `%LOCALAPPDATA%\streamtap\extension`.
4. Open *streamtap* from the Start menu, press *Connect browser*, then **Register** for your
   browser (Chrome, Edge or Brave; once per browser), and press **Start** in the header to start the
   sink. A capture needs a running sink.
5. The app shows "<browser> wants to pair": **Approve** it. If nothing is asked within a few seconds
   (the extension tried before you registered and waits a while before it tries again), press
   *Reload* on the extension's card at `chrome://extensions`, or *pair now* in the extension's popup.
6. Open a page with a video. The app lists the tab under *Tabs with video*: press **Capture** (the tab is
   reloaded once), then play the video. The capture appears in the list; press **Mux** when it is done, then open the
   result.

After an update, press *Reload* on the extension's card at `chrome://extensions`. Installing a new
version does not remove the extension from your browser.

## Uninstall

*Settings > Apps > streamtap*: the app removes its own install. It asks first, in a window; no PowerShell
and no console window opens. From a terminal it is the same command, and only there it can take your
settings too:

```powershell
& "$env:LOCALAPPDATA\streamtap\bin\streamtap-app.exe" uninstall | Out-Host
& "$env:LOCALAPPDATA\streamtap\bin\streamtap-app.exe" uninstall --remove-data | Out-Host   # also settings, token, pairings
```

Close streamtap first. `--remove-data` lists what it is going to remove, before it asks: only files the
app made itself. Decide then: once streamtap is removed, its settings can only be deleted by hand
(`%APPDATA%\io.github.wkdsteve.streamtap`; your captures are in there too, unless you chose another folder).

Windows does not let a running program delete its own file, so the uninstall moves `streamtap-app.exe`
into your folder for temporary files (`%TEMP%\streamtap-app-removed-<number>.exe`) and leaves it there.
Nothing starts it; delete it when you like.

Captures are never removed. The extension stays in your browser as a card that points at a folder
that is gone: remove it at `chrome://extensions` (*Remove*).
