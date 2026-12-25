The rolling build of the newest green commit of `main`, for looking at the state of the work. Not a release, unsigned, replaced after every green CI run.
For private machines only: not for a managed work machine.

The file is `streamtap-windows-x86_64.zip`, a zip whose program installs itself, not a setup.exe. Download it and `SHA256SUMS` in your browser, compare the checksum (`(Get-FileHash <zip> -Algorithm SHA256).Hash.ToLower()`), unpack it in Explorer into a new, empty folder and run in a PowerShell there:
`.\bin\streamtap-app.exe install | Out-Host`. The extension is loaded unpacked from `%LOCALAPPDATA%\streamtap\extension`;
then *Connect browser* in the app: Register, Start the sink, Approve the pairing.
Needs **ffmpeg on the PATH** (`scoop install ffmpeg`; restart the app if you install it later). The version shown in *Settings > Apps* is `<version>+<short commit>`.
Details: the `README.md` inside the zip.
