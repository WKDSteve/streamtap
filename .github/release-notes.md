streamtap {tag} for Windows. Unsigned, for private machines only: not for a managed work machine.

**This is a zip whose program installs itself, not a setup.exe.**

1. Download `streamtap-<version>-x86_64-pc-windows-msvc.zip` and `SHA256SUMS` in your browser and compare the checksum:
   `(Get-FileHash <zip> -Algorithm SHA256).Hash.ToLower()` must be the hash in that file.
2. Unpack it in Explorer into a new, empty folder, open a normal (not elevated) PowerShell in it and run
   `.\bin\streamtap-app.exe install | Out-Host`.
3. Load the extension: `chrome://extensions`, Developer mode, Load unpacked, `%LOCALAPPDATA%\streamtap\extension`.
4. Open *streamtap* from the Start menu, *Connect browser*, **Register** your browser, **Start** the sink and **Approve** the pairing
   (no prompt after a few seconds: *Reload* the extension's card or press *pair now* in its popup). Then **Capture** a tab, **Mux**, open the result.

Needs **ffmpeg on the PATH** (not in the zip): `scoop install ffmpeg`, before you start the app (restart the app if you install it later).

SmartScreen may stop the first start of an unsigned program ("More info", then "Run anyway").
Update: close the app, run `install` of the new zip as above, *Reload* the extension. Uninstall: *Settings > Apps > streamtap*, then remove the extension's card in the browser.
Details: the `README.md` inside the zip.
