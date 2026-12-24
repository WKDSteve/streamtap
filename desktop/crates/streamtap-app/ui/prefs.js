// Language and theme.

"use strict";

const pick = (value, allowed) => (allowed.includes(value) ? value : "system");

// Applies the stored preferences at once: language of every text, <html lang>,
// data-theme (absent = follow the OS). The DOM is updated in place, so open panels,
// open SourceBuffer tables, the pairing prompt and the tab list stay as they are.
const applyPrefs = () => {
  const root = document.documentElement;
  I18N.setLanguage(I18N.resolve(state.prefs.language, navigator.language));
  root.lang = I18N.lang;
  if (state.prefs.theme === "system") delete root.dataset.theme;
  else root.dataset.theme = state.prefs.theme;
  I18N.applyStatic(document);
  $("pref-language").value = state.prefs.language;
  $("pref-theme").value = state.prefs.theme;
  fillConfirm();
  state.signature = "";
  if (state.snap) render(state.snap);
};

const takePrefs = (settings) => {
  state.prefs = { language: pick(settings?.language, LANGUAGES), theme: pick(settings?.theme, THEMES) };
};

const onPrefChange = () => {
  state.prefs = { language: pick($("pref-language").value, LANGUAGES), theme: pick($("pref-theme").value, THEMES) };
  applyPrefs();
  const { language, theme } = state.prefs;
  invoke("save_ui_prefs", { language, theme })
    .then((s) => {
      if (state.settings) state.settings = { ...state.settings, language: s.language, theme: s.theme };
    })
    .catch((e) => toast(`${t("saveAppearance")}: ${e}`));
};

$("pref-language").addEventListener("change", onPrefChange);
$("pref-theme").addEventListener("change", onPrefChange);
// "System" follows a change of the webview's language without a restart.
window.addEventListener("languagechange", () => {
  if (state.prefs.language === "system") applyPrefs();
});
