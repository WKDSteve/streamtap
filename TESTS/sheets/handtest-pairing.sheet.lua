-- Connect browser with the installed app and a real browser profile: the registration writes into the person's
-- browser settings, so a sheet never does it. A person does it; the sheet asks. The host of this build without an app
-- is host-no-app.sheet.lua, the reconnect wait pairing-alarm.sheet.lua.
return {
  id = "streamtap.handtest-pairing",
  feature = "streamtap.pairing",
  title = "streamtap: Connect browser registers Chrome, Edge or Brave once, and a pairing is approved in the app",
  task = "streamtap/abnahme-runde-streamtap-in-der-echten-app-im-browser-und-an",
  engine = "manual",
  steps = {
    { ask = "Connect browser: Register for Chrome (or Edge, Brave) says registered, without copying anything?" },
    { ask = "The extension's popup asks to pair, and the app shows the request with Approve and Deny?" },
    { ask = "After Approve the popup says connected, and the app lists the browser's tabs?" },
    { ask = "Revoke in the app ends the connection, and the popup asks to pair again?" },
  },
}
