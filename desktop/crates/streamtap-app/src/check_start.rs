//! `streamtap-app --check-start`: would the app start? One line `appkit-check-start/1` (appkit's
//! `appkit_core::check_start`), with no window, no sink started and nothing written.
//!
//! The checks:
//! - **config**: `config.json` in the config folder (`STREAMTAP_APP_DIR` too) reads and is valid; none yet is fine, as
//!   at a first start, which writes it.
//! - **assets**: the page the binary embeds (`index.html` and what it loads first).
//! - **sink**: the program `streamtap-sink` beside the app, where the app looks for it; it is not started.
//! - **webview2**: the `WebView2` runtime the window would need (Windows).
//!
//! A green line proves no render: the window is not made.

use std::ffi::OsString;
use std::path::PathBuf;

use appkit_core::check_start::{Check, Report};

/// The page (`ui/index.html`) and what it loads, in its order: without these the window would be blank. The scripts
/// share their names, so `app.js`, which draws and starts, comes last.
pub(crate) const ASSETS: [&str; 12] = [
    "index.html",
    "palette.css",
    "style.css",
    "i18n.js",
    "base.js",
    "prefs.js",
    "captures.js",
    "settings.js",
    "browser.js",
    "phones.js",
    "confirm.js",
    "app.js",
];

/// The config folder the window would use, found without building the app: `over` (the value of
/// `STREAMTAP_APP_DIR`) when it is set and not empty, else the system's folder for configuration with the app's
/// identifier below it, as Tauri's `app_config_dir` gives it.
pub(crate) fn config_dir(over: Option<OsString>, identifier: &str) -> Option<PathBuf> {
    if let Some(dir) = over.filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    system_config_dir().map(|d| d.join(identifier))
}

/// The system's folder for configuration: `%APPDATA%`, `~/Library/Application Support`, or `$XDG_CONFIG_HOME`
/// (absolute) else `~/.config`.
fn system_config_dir() -> Option<PathBuf> {
    let var = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        var("XDG_CONFIG_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| var("HOME").map(|h| h.join(".config")))
    }
}

/// Whether `config.json` in `dir` reads: there and valid, or not there yet.
pub(crate) fn config_check(dir: Option<PathBuf>) -> Check {
    let Some(dir) = dir else {
        return Check::new("config", false, "no config folder: the system names none");
    };
    let path = dir.join("config.json");
    match crate::config::read(&path) {
        Ok(Some(_)) => Check::new("config", true, path.display().to_string()),
        Ok(None) => Check::new(
            "config",
            true,
            format!(
                "{} is not there yet: the first start writes it",
                path.display()
            ),
        ),
        Err(e) => Check::new("config", false, e),
    }
}

/// The checks, for an app with this identifier whose page has the assets `has` knows.
pub(crate) fn report(identifier: &str, has: impl Fn(&str) -> bool) -> Report {
    Report::new(
        env!("CARGO_PKG_VERSION"),
        vec![
            config_check(config_dir(std::env::var_os(crate::APP_DIR_ENV), identifier)),
            Check::assets("assets", &ASSETS, has),
            Check::program("sink", crate::sink::find_sink().as_deref()),
            Check::webview2(),
        ],
    )
}

/// Answer `--check-start` on the console of the caller; the exit code.
pub(crate) fn run<R: tauri::Runtime>(context: &tauri::Context<R>) -> i32 {
    let assets = context.assets();
    let report = report(&context.config().identifier, |name| {
        assets.get(&name.into()).is_some()
    });
    appkit_core::check_start::answer(&report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_it_asks_for_is_a_file_of_the_page() {
        let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        for name in ASSETS {
            assert!(page.join(name).is_file(), "{name} is not in ui/");
        }
    }

    #[test]
    fn it_asks_for_what_the_page_loads_in_the_same_order() {
        let page = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let index = std::fs::read_to_string(page.join("index.html")).unwrap();
        let loaded: Vec<&str> = index
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                line.strip_prefix("<link rel=\"stylesheet\" href=\"")
                    .or_else(|| line.strip_prefix("<script src=\""))?
                    .split('"')
                    .next()
            })
            .collect();
        assert_eq!(loaded, ASSETS[1..]);
        // A style or script beside them that the page does not load is a forgotten line in index.html.
        let mut files: Vec<String> = std::fs::read_dir(&page)
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|f| f.extension().is_some_and(|e| e == "js" || e == "css"))
            .map(|f| f.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        files.sort();
        let mut known = loaded;
        known.sort_unstable();
        assert_eq!(files, known);
    }

    #[test]
    fn the_folder_of_the_override_wins_and_an_empty_one_does_not() {
        assert_eq!(
            config_dir(Some("x".into()), "io.example"),
            Some(PathBuf::from("x"))
        );
        let system = config_dir(Some(OsString::new()), "io.example");
        assert!(
            system.as_ref().is_none_or(|d| d.ends_with("io.example")),
            "{system:?}"
        );
    }

    #[test]
    fn a_config_that_is_not_there_yet_holds_and_a_broken_one_does_not() {
        let dir =
            std::env::temp_dir().join(format!("streamtap-check-start-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fresh = config_check(Some(dir.clone()));
        assert!(
            fresh.ok && fresh.detail.contains("not there yet"),
            "{fresh:?}"
        );
        assert!(!dir.join("config.json").exists(), "the check wrote nothing");
        std::fs::write(dir.join("config.json"), "{ not json").unwrap();
        let broken = config_check(Some(dir.clone()));
        assert!(
            !broken.ok && broken.detail.contains("not valid"),
            "{broken:?}"
        );
        let none = config_check(None);
        assert!(!none.ok);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_report_names_its_checks_in_order() {
        let r = report("io.example", |_| true);
        let names: Vec<&str> = r.checks.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["config", "assets", "sink", "webview2"]);
        assert_eq!(r.proves, "no window");
        let r = report("io.example", |n| n != "app.js");
        assert_eq!(r.checks[1].detail, "missing: app.js");
        assert!(!r.ok);
    }
}
