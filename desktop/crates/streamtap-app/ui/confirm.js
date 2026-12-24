// The confirm dialog and what it asks.

"use strict";

// What the confirm dialog asks about: { heading, ok, text(), action() } (its texts
// are redone on a language change).
let pendingConfirm = null;

const fillConfirm = () => {
  if (!pendingConfirm) return;
  $("confirm-h").textContent = t(pendingConfirm.heading);
  $("confirm-ok").textContent = t(pendingConfirm.ok);
  $("confirm-text").textContent = pendingConfirm.text();
};

const ask = (question) => {
  pendingConfirm = question;
  fillConfirm();
  $("confirm").showModal();
  $("confirm-cancel").focus();
};

const askDelete = (c) =>
  ask({
    heading: "deleteCaptureQ",
    ok: "delete",
    text: () => t("confirmText", { title: c.title || c.id, size: fmtBytes(c.bytes), id: c.id }),
    action: () => run(t("delete"), () => invoke("delete_capture", { id: c.id })),
  });

// Revoking also gives the sink a new token (pushed to the other paired browsers)
// and restarts a running sink, which ends its captures in progress. The settings
// are read again afterwards, also when the revoke reports an error (the token may
// have changed before the sink failed to start again): Show and Copy must give the
// new token, which a browser set up by hand needs. A program of the API never had
// the token: only its pairing and its connections end.
const askRevoke = (a) =>
  ask({
    heading: "revokeQ",
    ok: "revoke",
    text: () =>
      isProgram(a) ? t("revokeProgramText", { name: profileLabel(a) }) : `${t("revokeText", { name: profileLabel(a) })}${state.snap?.sink.state === "running" ? ` ${t("revokeRunning")}` : ""}`,
    action: () =>
      run(t("revoke"), async () => {
        try {
          await invoke("browser_revoke", { instance: a.instance });
        } finally {
          state.settings = await invoke("get_settings");
        }
      }),
  });

// Revoking a phone touches nothing else: no new token, no restart.
const askRevokePhone = (phone) =>
  ask({
    heading: "revokePhoneQ",
    ok: "revoke",
    text: () => t("revokePhoneText", { name: phone.name || phone.id.slice(0, 8) }),
    action: () =>
      run(t("revoke"), async () => {
        try {
          await invoke("phone_revoke", { id: phone.id });
          toast(t("phoneRevoked"));
        } finally {
          await loadPhones();
        }
      }),
  });

$("confirm").addEventListener("close", () => {
  const question = pendingConfirm;
  pendingConfirm = null;
  if ($("confirm").returnValue === "ok" && question) question.action();
});
