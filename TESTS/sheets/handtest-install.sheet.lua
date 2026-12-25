-- Install and uninstall from the release zip: never from a sheet or an agent session (an MSIX-packaged session would
-- install into its own copy of AppData). A person does it; the sheet asks.
return {
  id = "streamtap.handtest-install",
  feature = "streamtap.install",
  title = "streamtap: install from the release zip for the user, start it from the Start menu, uninstall",
  task = "streamtap/abnahme-runde-streamtap-in-der-echten-app-im-browser-und-an",
  engine = "manual",
  steps = {
    { ask = "`bin\\streamtap-app.exe install` of the unpacked release zip installs for this user only, without asking for admin rights?" },
    { ask = "The Start menu has a streamtap entry, and it starts the app?" },
    { ask = "The app finds its sink beside it (no 'sink not found' warning) and Start runs it?" },
    { ask = "Uninstall removes the program and the Start menu entry, and leaves the captures folder alone?" },
  },
}
