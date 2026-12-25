//! `streamtap-app install`: the app puts its own release in place, in its own process.
//!
//! The counterpart of `streamtap-app --uninstall` (`uninstall.rs`): the release zip holds no script, which
//! would need `-ExecutionPolicy Bypass` and an unblocked zip (`NREL-19`).
//! The work is `appkit-install`'s: the payload is checked before anything is written, the files go
//! in place all-or-nothing, then the Start menu shortcut, the optional desktop shortcut and the
//! Settings > Apps entry are made; a step that fails takes the earlier ones back. Here is what
//! only streamtap has: the layout of its release, where the places come from (the options and the
//! `STREAMTAP_*` variables), a stricter look at the target folder, the refusals of an elevated
//! session and of running programs, the `uninstall.ps1` an earlier release left (`old_script.rs`),
//! and what is said at the end (the extension, no ffmpeg, a browser that starts the host of another
//! copy).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use appkit_core::console;
use appkit_install::{Places, Product};

/// The programs of a release, each in `bin\`.
pub(crate) const PROGRAMS: [&str; 3] = [
    "streamtap-app.exe",
    "streamtap-sink.exe",
    "streamtap-host.exe",
];

/// streamtap as the release zip holds it.
pub(crate) const PRODUCT: Product = Product {
    name: "streamtap",
    display_name: "streamtap",
    publisher: "WKDSteve",
    description: "streamtap: capture the videos of your browser tabs",
    link: "streamtap.lnk",
    program: "streamtap-app.exe",
    program_dir: "bin",
    programs: &PROGRAMS,
    top_level: &["bin", "extension", "LICENSE", "README.md", "VERSION"],
    not_installed: &[],
    required: &["extension/manifest.json"],
    swept_dirs: &["extension"],
    // The programs of the layout before `bin\`.
    legacy: &[
        "streamtap-app.exe",
        "streamtap-sink.exe",
        "streamtap-host.exe",
    ],
};

/// The folders of the current user, where an option or a variable does not name another.
#[derive(Debug, Default)]
struct Defaults {
    local_app_data: Option<PathBuf>,
    start_menu: Option<PathBuf>,
    desktop: Option<PathBuf>,
}

fn system_defaults() -> Defaults {
    Defaults {
        local_app_data: dirs::data_local_dir(),
        start_menu: dirs::config_dir().map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs")),
        desktop: dirs::desktop_dir(),
    }
}

#[derive(Debug, Default)]
struct Options {
    payload: Option<String>,
    install: Option<String>,
    start_menu: Option<String>,
    desktop: Option<String>,
    desktop_shortcut: bool,
    registry_root: Option<String>,
    allow_elevated: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options::default();
    let mut args = args;
    while let Some(arg) = args.next() {
        let slot = match arg.as_str() {
            "--payload" => &mut options.payload,
            "--install-dir" => &mut options.install,
            "--start-menu-dir" => &mut options.start_menu,
            "--desktop-dir" => &mut options.desktop,
            "--registry-root" => &mut options.registry_root,
            "--desktop-shortcut" => {
                options.desktop_shortcut = true;
                continue;
            }
            "--allow-elevated" => {
                options.allow_elevated = true;
                continue;
            }
            other => return Err(format!("unknown argument '{other}'")),
        };
        match args.next() {
            Some(value) if !value.is_empty() => *slot = Some(value),
            _ => return Err(format!("{arg} needs a value")),
        }
    }
    Ok(options)
}

/// An absolute folder that is not a drive root, without a trailing separator.
pub(crate) fn place(dir: &str) -> Result<PathBuf, String> {
    let path = Path::new(dir);
    if dir.contains('"') || !path.is_absolute() {
        return Err(format!("not an absolute path: '{dir}'"));
    }
    let whole = std::path::absolute(path).map_err(|e| format!("not a path: '{dir}': {e}"))?;
    if whole.parent().is_none() {
        return Err(format!("a drive root is no place for this: '{dir}'"));
    }
    Ok(whole.components().collect())
}

/// The key below `HKEY_CURRENT_USER` that `root` names (`HKCU:\Software`, as PowerShell writes it).
fn registry_root(root: &str) -> Result<String, String> {
    let root = root.trim_end_matches('\\');
    [r"HKCU:\", r"Registry::HKEY_CURRENT_USER\"]
        .iter()
        .find_map(|hive| {
            let head = root.get(..hive.len())?;
            head.eq_ignore_ascii_case(hive).then(|| &root[hive.len()..])
        })
        .filter(|key| !key.is_empty() && !key.contains('"'))
        .map(str::to_owned)
        .ok_or_else(|| format!("not a key below HKCU: '{root}'"))
}

fn same(a: &Path, b: &Path) -> bool {
    let fold = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    fold(a) == fold(b)
}

/// Where the install goes: the option, else the `STREAMTAP_*` variable, else the user's folder.
fn places(
    options: &Options,
    env: &dyn Fn(&str) -> Option<OsString>,
    defaults: &Defaults,
) -> Result<Places, String> {
    let setting = |given: &Option<String>, name: &str| {
        given.clone().or_else(|| {
            env(name)
                .filter(|v| !v.is_empty())
                .map(|v| v.to_string_lossy().into_owned())
        })
    };
    let folder = |given: &Option<String>, name: &str, default: Option<PathBuf>| {
        let dir = setting(given, name)
            .or_else(|| default.map(|d| d.to_string_lossy().into_owned()))
            .ok_or_else(|| format!("no folder for {name}: name one"))?;
        place(&dir)
    };
    let install = folder(
        &options.install,
        "STREAMTAP_INSTALL_DIR",
        defaults
            .local_app_data
            .as_ref()
            .map(|d| d.join("streamtap")),
    )?;
    let start_menu = folder(
        &options.start_menu,
        "STREAMTAP_START_MENU_DIR",
        defaults.start_menu.clone(),
    )?;
    let desktop = if options.desktop_shortcut {
        Some(folder(
            &options.desktop,
            "STREAMTAP_DESKTOP_DIR",
            defaults.desktop.clone(),
        )?)
    } else {
        None
    };
    let software = match setting(&options.registry_root, "STREAMTAP_REGISTRY_ROOT") {
        Some(root) => registry_root(&root)?,
        None => "Software".to_owned(),
    };
    let own =
        |dir: &Path, default: &Option<PathBuf>| default.as_deref().is_some_and(|d| same(dir, d));
    Ok(Places {
        own_start_menu: own(&start_menu, &defaults.start_menu),
        own_desktop: desktop
            .as_deref()
            .is_some_and(|d| own(d, &defaults.desktop)),
        install,
        start_menu,
        desktop,
        software,
    })
}

/// Whether `dir` holds a streamtap install: a program of ours (also an `.new`/`.old` left by a cut
/// short install), in `bin\` or in the layout before it, or the `VERSION` and `uninstall.ps1` of an
/// earlier release.
fn is_installation(dir: &Path) -> bool {
    let program = PROGRAMS.iter().any(|name| {
        ["", ".new", ".old"].iter().any(|suffix| {
            let file = format!("{name}{suffix}");
            dir.join("bin").join(&file).is_file() || dir.join(&file).is_file()
        })
    });
    program || (dir.join("uninstall.ps1").is_file() && dir.join("VERSION").is_file())
}

/// Whether there is a file anywhere below `dir` (empty folders do not count; unreadable ones do).
fn holds_any_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return true;
    };
    entries.into_iter().any(|entry| {
        entry.map_or(true, |e| {
            !e.file_type().is_ok_and(|t| t.is_dir()) || holds_any_file(&e.path())
        })
    })
}

/// `appkit-install` takes a lone `VERSION` file for an install and would sweep the `extension`
/// folder beside it; a folder that holds something else than a streamtap install is refused here.
fn check_target(dir: &Path) -> Result<(), String> {
    if dir.is_dir() && !is_installation(dir) && holds_any_file(dir) {
        return Err(format!(
            "{} holds files but no streamtap install: nothing was installed; use an empty folder (--install-dir) or none",
            dir.display()
        ));
    }
    Ok(())
}

/// Installs the release in `payload_dir` into `places`, all or nothing. Returns the lines to print.
fn install_with(
    payload_dir: &Path,
    places: &Places,
    system: &mut dyn appkit_install::System,
) -> Result<Vec<String>, String> {
    let payload = appkit_install::read_payload(&PRODUCT, payload_dir)?;
    check_target(&places.install)?;
    let mut said = appkit_install::install(&PRODUCT, &payload, places, system)?.said;
    let script = crate::old_script::remove(&places.install);
    for file in script.removed {
        said.push(format!(
            "removed {file} (the program removes itself: Settings > Apps)"
        ));
    }
    said.extend(script.kept);
    said.push("your settings, pairings and captures were not touched".to_owned());
    said.push(format!(
        "next: load the extension in the browser (chrome://extensions, Developer mode, Load unpacked) from {}, then open streamtap from the Start menu and use Connect browser",
        places.install.join("extension").display()
    ));
    Ok(said)
}

/// The programs of an install in `dir` (in `bin\` or in the layout before it) that Windows holds
/// open: a running program cannot be opened for writing (a sharing violation). Swapping files under
/// it would leave a mix of versions.
fn running_from(dir: &Path) -> Vec<String> {
    let busy = |path: &Path| {
        /// `ERROR_SHARING_VIOLATION`.
        const SHARING_VIOLATION: i32 = 32;
        cfg!(windows)
            && fs::OpenOptions::new()
                .write(true)
                .open(path)
                .is_err_and(|e| e.raw_os_error() == Some(SHARING_VIOLATION))
    };
    PROGRAMS
        .iter()
        .filter(|name| busy(&dir.join("bin").join(name)) || busy(&dir.join(name)))
        .map(|name| (*name).to_owned())
        .collect()
}

/// Whether this process has the rights of an administrator: only then (and as the system) is the
/// hive of `LOCAL SERVICE` readable. Nothing is written, and no `unsafe` token call is needed.
#[cfg(windows)]
fn elevated() -> bool {
    use winreg::enums::HKEY_USERS;
    winreg::RegKey::predef(HKEY_USERS)
        .open_subkey("S-1-5-19")
        .is_ok()
}

/// The install with what comes before it: an elevated session (unless allowed) and running programs
/// are refused before anything is read or written.
fn install_checked(
    payload_dir: &Path,
    places: &Places,
    system: &mut dyn appkit_install::System,
    elevated: bool,
    allow_elevated: bool,
) -> Result<Vec<String>, String> {
    if elevated && !allow_elevated {
        return Err(
            "do not run this elevated: it installs for one user (--allow-elevated for a build machine)"
                .to_owned(),
        );
    }
    let running = running_from(&places.install);
    if !running.is_empty() {
        return Err(format!(
            "running from {}: {}; close the app (it stops its sink), then run this again",
            places.install.display(),
            running.join(", ")
        ));
    }
    install_with(payload_dir, places, system)
}

/// Whether `name` is a file in one of the folders of `path` (the value of `PATH`).
#[cfg(windows)]
fn on_path(path: Option<&OsString>, name: &str) -> bool {
    path.is_some_and(|p| std::env::split_paths(p).any(|dir| dir.join(name).is_file()))
}

/// Whether `path` lies below `dir`; letter case does not count.
#[cfg(windows)]
fn under(path: &Path, dir: &Path) -> bool {
    let fold = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    fold(path).starts_with(&format!("{}\\", fold(dir).trim_end_matches('\\')))
}

/// The browsers whose registration starts a host outside `bin`, one line each. Read only: the app
/// owns the registration. `read` answers the default value of a key below `HKEY_CURRENT_USER`.
#[cfg(windows)]
fn foreign_hosts(software: &str, bin: &Path, read: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    crate::registration::Browser::ALL
        .iter()
        .filter_map(|browser| {
            let key = format!("{software}\\{}", browser.key_below_software());
            let manifest = read(&key)?;
            let name = browser.title();
            match crate::uninstall::manifest_host(Path::new(&manifest)) {
                Some(host) if under(Path::new(&host), bin) => None,
                Some(host) => Some(format!("  {name}: starts {host}")),
                None => Some(format!(
                    "  {name}: its manifest ({manifest}) cannot be read"
                )),
            }
        })
        .collect()
}

#[cfg(windows)]
fn read_registry(key: &str) -> Option<String> {
    use winreg::enums::HKEY_CURRENT_USER;
    winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(key)
        .ok()?
        .get_value("")
        .ok()
}

/// What is said after an install: what is missing, and what still points elsewhere.
#[cfg(windows)]
fn notes(
    places: &Places,
    path: Option<&OsString>,
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut notes = Vec::new();
    if !on_path(path, "ffmpeg.exe") {
        notes.push(
            "ffmpeg was not found on the PATH: muxing needs it (scoop install ffmpeg, or put ffmpeg.exe on the PATH)"
                .to_owned(),
        );
    }
    let others = foreign_hosts(&places.software, &places.install.join("bin"), read);
    if !others.is_empty() {
        notes.push("these browsers still start the host of another copy of streamtap:".to_owned());
        notes.extend(others);
        notes.push(
            "open streamtap from the Start menu, Connect browser, and press \"Register again\" for each"
                .to_owned(),
        );
    }
    notes
}

#[cfg(windows)]
fn install_native(
    payload_dir: &Path,
    places: &Places,
    allow_elevated: bool,
) -> Result<Vec<String>, String> {
    let mut lines = install_checked(
        payload_dir,
        places,
        &mut appkit_install::Native,
        elevated(),
        allow_elevated,
    )?;
    lines.extend(notes(
        places,
        std::env::var_os("PATH").as_ref(),
        &read_registry,
    ));
    Ok(lines)
}

#[cfg(not(windows))]
fn install_native(
    _payload_dir: &Path,
    _places: &Places,
    _allow_elevated: bool,
) -> Result<Vec<String>, String> {
    Err("install is for Windows".to_owned())
}

fn usage(why: &str) -> ExitCode {
    console::report("streamtap-app install", why);
    eprintln!(
        "usage: streamtap-app install [--payload <folder>] [--install-dir <folder>] [--start-menu-dir <folder>]\n\
         \x20                        [--desktop-shortcut] [--desktop-dir <folder>] [--allow-elevated] [--registry-root HKCU:\\<key>]"
    );
    ExitCode::from(2)
}

/// `streamtap-app install`. The payload is the unpacked release (default: the folder above the
/// `bin\` this program runs from).
pub(crate) fn run(args: impl Iterator<Item = String>) -> ExitCode {
    // A release is a window program: without this a terminal would show nothing of it.
    console::attach_parent();
    let options = match parse(args) {
        Ok(options) => options,
        Err(why) => return usage(&why),
    };
    if let Some(why) = appkit_install::session_problem() {
        console::report("streamtap-app install", &why);
        return ExitCode::FAILURE;
    }
    let payload_dir = options.payload.as_ref().map(PathBuf::from).or_else(|| {
        std::env::current_exe()
            .ok()?
            .parent()?
            .parent()
            .map(Path::to_path_buf)
    });
    let Some(payload_dir) = payload_dir else {
        return usage("no payload folder (--payload)");
    };
    let places = match places(&options, &|name| std::env::var_os(name), &system_defaults()) {
        Ok(places) => places,
        Err(why) => return usage(&why),
    };
    match install_native(&payload_dir, &places, options.allow_elevated) {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(why) => {
            console::report("streamtap-app install", &why);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use appkit_install::{Entry, Shortcut, System};
    use std::collections::HashMap;
    use std::io;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A folder of one test, removed with it.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "streamtap-install-{tag}-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn put(&self, rel: &str, text: &str) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Stands in for the system: shortcuts are real files in the test's folder, the Settings > Apps
    /// entry is only remembered. No test writes the registry.
    #[derive(Default)]
    struct StandIn {
        entries: HashMap<String, Entry>,
    }

    impl System for StandIn {
        fn rename(&mut self, from: &Path, to: &Path) -> io::Result<()> {
            fs::rename(from, to)
        }
        fn write_shortcut(&mut self, link: &Path, shortcut: &Shortcut) -> Result<(), String> {
            #[cfg(windows)]
            return appkit_install::Native.write_shortcut(link, shortcut);
            #[cfg(not(windows))]
            fs::write(link, shortcut.target.display().to_string()).map_err(|e| e.to_string())
        }
        fn read_entry(&mut self, key: &str) -> Option<Entry> {
            self.entries.get(key).cloned()
        }
        fn write_entry(&mut self, key: &str, entry: &Entry) -> Result<(), String> {
            self.entries.insert(key.to_owned(), entry.clone());
            Ok(())
        }
        fn remove_entry(&mut self, key: &str) -> Result<(), String> {
            self.entries.remove(key);
            Ok(())
        }
    }

    fn release(version: &str) -> Scratch {
        let dir = Scratch::new("payload");
        for name in PROGRAMS {
            dir.put(&format!("bin/{name}"), "new");
        }
        dir.put("extension/manifest.json", "new");
        dir.put("VERSION", &format!("{version}\n"));
        for name in ["LICENSE", "README.md"] {
            dir.put(name, "new");
        }
        dir
    }

    fn test_places(root: &Path, desktop: bool) -> Places {
        let options = Options {
            install: Some(root.join("app").display().to_string()),
            start_menu: Some(root.join("menu").display().to_string()),
            desktop: Some(root.join("desk").display().to_string()),
            desktop_shortcut: desktop,
            registry_root: Some(r"HKCU:\Software\streamtap-test".to_owned()),
            ..Options::default()
        };
        places(&options, &|_| None, &Defaults::default()).unwrap()
    }

    fn text<'a>(entry: &'a Entry, name: &str) -> &'a str {
        &entry
            .texts
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .1
    }

    #[test]
    fn the_product_fits_together() {
        assert_eq!(PRODUCT.check(), Ok(()));
    }

    #[test]
    fn install_writes_the_shortcuts_and_the_entry_of_settings_apps() {
        let payload = release("1.2.3");
        let root = Scratch::new("places");
        let places = test_places(&root.0, true);
        let mut system = StandIn::default();
        install_with(&payload.0, &places, &mut system).unwrap();

        let app = places.install.join("bin").join("streamtap-app.exe");
        assert!(app.is_file());
        for dir in ["menu", "desk"] {
            let link = root.0.join(dir).join("streamtap.lnk");
            assert!(link.is_file(), "{}", link.display());
            // The shell answers with the long form of a temp folder that is named in 8.3 form.
            #[cfg(windows)]
            assert_eq!(
                fs::canonicalize(appkit_install::shortcut_target(&link).unwrap()).unwrap(),
                fs::canonicalize(&app).unwrap()
            );
        }

        let key = r"Software\streamtap-test\Microsoft\Windows\CurrentVersion\Uninstall\streamtap";
        assert_eq!(system.entries.keys().collect::<Vec<_>>(), [key]);
        let entry = &system.entries[key];
        assert_eq!(text(entry, "DisplayName"), "streamtap");
        assert_eq!(text(entry, "DisplayVersion"), "1.2.3");
        assert_eq!(text(entry, "Publisher"), "WKDSteve");
        assert_eq!(
            text(entry, "InstallLocation"),
            places.install.display().to_string()
        );
        assert_eq!(text(entry, "DisplayIcon"), format!("{},0", app.display()));
        assert_eq!(
            text(entry, "UninstallString"),
            format!(
                "\"{}\" --uninstall --start-menu-dir \"{}\" --desktop-dir \"{}\" --registry-root \"HKCU:\\Software\\streamtap-test\"",
                app.display(),
                root.0.join("menu").display(),
                root.0.join("desk").display()
            )
        );
        let numbers: HashMap<_, _> = entry.numbers.iter().cloned().collect();
        assert_eq!(numbers["NoModify"], 1);
        assert_eq!(numbers["NoRepair"], 1);
        assert!(numbers.contains_key("EstimatedSize"));
    }

    /// The zip of a release before this one, or a file somebody put beside the programs.
    #[test]
    fn a_release_holds_no_script() {
        let payload = release("1.2.3");
        payload.put("install.ps1", "x");
        let root = Scratch::new("places");
        let places = test_places(&root.0, false);
        let why = install_with(&payload.0, &places, &mut StandIn::default()).unwrap_err();
        assert!(why.contains("holds 'install.ps1'"), "{why}");
        assert!(!places.install.exists());
    }

    #[test]
    fn a_script_in_the_install_that_no_release_had_stays_and_is_named() {
        let payload = release("1.2.3");
        let root = Scratch::new("places");
        root.put("app/VERSION", "1.0.0\n");
        root.put("app/uninstall.ps1", "mine");
        let places = test_places(&root.0, false);
        let said = install_with(&payload.0, &places, &mut StandIn::default()).unwrap();
        assert!(places.install.join("uninstall.ps1").is_file());
        assert!(
            said.iter()
                .any(|line| line.starts_with("kept ") && line.contains("uninstall.ps1")),
            "{said:?}"
        );
        assert!(said.iter().any(|line| line.contains("Load unpacked")));
    }

    #[test]
    fn without_the_flag_there_is_no_desktop_shortcut() {
        let payload = release("1.2.3");
        let root = Scratch::new("places");
        let places = test_places(&root.0, false);
        install_with(&payload.0, &places, &mut StandIn::default()).unwrap();
        assert!(root.0.join("menu").join("streamtap.lnk").is_file());
        assert!(!root.0.join("desk").exists());
    }

    #[test]
    fn a_folder_with_only_a_version_file_is_not_installed_into() {
        let payload = release("1.2.3");
        let root = Scratch::new("places");
        root.put("app/VERSION", "1.0.0\n");
        root.put("app/extension/notes.txt", "mine");
        let places = test_places(&root.0, false);
        let mut system = StandIn::default();
        let why = install_with(&payload.0, &places, &mut system).unwrap_err();
        assert!(
            why.contains("holds files but no streamtap install"),
            "{why}"
        );
        assert!(places.install.join("extension/notes.txt").is_file());
        assert!(!places.install.join("bin").exists());
        assert!(system.entries.is_empty());
    }

    #[test]
    fn a_folder_with_only_empty_folders_is_installed_into() {
        let payload = release("1.2.3");
        let root = Scratch::new("places");
        fs::create_dir_all(root.0.join("app/bin")).unwrap();
        let places = test_places(&root.0, false);
        install_with(&payload.0, &places, &mut StandIn::default()).unwrap();
        assert!(places.install.join("bin/streamtap-app.exe").is_file());
    }

    #[test]
    fn the_users_own_folders_are_not_named_in_the_uninstall_command() {
        let root = Scratch::new("defaults");
        let defaults = Defaults {
            local_app_data: Some(root.0.join("local")),
            start_menu: Some(root.0.join("programs")),
            desktop: Some(root.0.join("desktop")),
        };
        let options = Options {
            desktop_shortcut: true,
            ..Options::default()
        };
        let places = places(&options, &|_| None, &defaults).unwrap();
        assert_eq!(places.install, root.0.join("local").join("streamtap"));
        assert_eq!(places.software, "Software");
        assert!(places.own_start_menu && places.own_desktop);
        let command = places.uninstall_command(&PRODUCT).unwrap();
        assert!(command.ends_with("\" --uninstall"), "{command}");
    }

    #[test]
    fn an_option_wins_over_the_variable_and_the_variable_over_the_default() {
        let root = Scratch::new("env");
        let dir = |name: &str| root.0.join(name).display().to_string();
        let env = |name: &str| match name {
            "STREAMTAP_INSTALL_DIR" => Some(OsString::from(dir("env-app"))),
            "STREAMTAP_START_MENU_DIR" => Some(OsString::from(dir("env-menu"))),
            "STREAMTAP_REGISTRY_ROOT" => Some(OsString::from(r"HKCU:\Software\from-env")),
            _ => None,
        };
        let options = Options {
            install: Some(dir("given")),
            ..Options::default()
        };
        let defaults = Defaults {
            local_app_data: Some(root.0.join("local")),
            start_menu: Some(root.0.join("programs")),
            desktop: None,
        };
        let places = places(&options, &env, &defaults).unwrap();
        assert_eq!(places.install, root.0.join("given"));
        assert_eq!(places.start_menu, root.0.join("env-menu"));
        assert_eq!(places.software, r"Software\from-env");
        assert!(!places.own_start_menu);
    }

    #[test]
    fn an_elevated_session_is_refused_before_anything_is_written() {
        let payload = release("1.2.3");
        let root = Scratch::new("places");
        let places = test_places(&root.0, false);
        let mut system = StandIn::default();
        let why = install_checked(&payload.0, &places, &mut system, true, false).unwrap_err();
        assert!(why.contains("do not run this elevated"), "{why}");
        assert!(!places.install.exists());
        assert!(system.entries.is_empty());
        install_checked(&payload.0, &places, &mut system, true, true).unwrap();
        assert!(places.install.join("bin/streamtap-app.exe").is_file());
    }

    #[cfg(windows)]
    #[test]
    fn a_program_held_open_stops_the_install() {
        use std::os::windows::fs::OpenOptionsExt;
        let payload = release("1.2.3");
        let root = Scratch::new("places");
        let places = test_places(&root.0, false);
        for rel in ["app/bin/streamtap-sink.exe", "app/streamtap-host.exe"] {
            root.put(rel, "old");
            // As a running program does: nobody else may write.
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(root.0.join(rel))
                .unwrap();
            let mut system = StandIn::default();
            let why = install_checked(&payload.0, &places, &mut system, false, false).unwrap_err();
            assert!(why.contains("running from"), "{why}");
            assert!(why.contains(rel.rsplit('/').next().unwrap()), "{why}");
            assert_eq!(fs::read_to_string(root.0.join(rel)).unwrap(), "old");
            assert!(system.entries.is_empty());
            drop(held);
        }
        install_checked(&payload.0, &places, &mut StandIn::default(), false, false).unwrap();
    }

    /// The real thing behind the stand-in above: a running image refuses to be opened for writing.
    #[cfg(windows)]
    #[test]
    fn the_running_program_of_this_test_counts_as_running() {
        let exe = std::env::current_exe().unwrap();
        // A hard link needs the same drive as the program: beside it, not in the temp folder.
        let root = Scratch(
            exe.parent()
                .unwrap()
                .join(format!("running-{}", std::process::id())),
        );
        fs::create_dir_all(root.0.join("bin")).unwrap();
        fs::hard_link(&exe, root.0.join("bin/streamtap-app.exe")).unwrap();
        assert_eq!(running_from(&root.0), ["streamtap-app.exe"]);
    }

    /// The hosted Windows runners run elevated, so this is where the probe has to say yes.
    #[cfg(windows)]
    #[test]
    fn the_elevation_probe_sees_the_hosted_runner() {
        if std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted") {
            assert!(elevated());
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_notes_name_missing_ffmpeg_and_hosts_of_another_copy() {
        let root = Scratch::new("notes");
        let places = test_places(&root.0, false);
        let manifest = |name: &str, host: &Path| {
            let text = crate::registration::manifest_json(host).unwrap();
            root.put(name, &text);
            root.0.join(name).display().to_string()
        };
        let ours = places.install.join("BIN").join("streamtap-host.exe");
        let theirs = root.0.join("checkout").join("streamtap-host.exe");
        let chrome = manifest("chrome.json", &ours);
        let edge = manifest("edge.json", &theirs);
        let read = |key: &str| {
            assert!(key.starts_with(r"Software\streamtap-test\"), "{key}");
            if key.contains("Google") {
                Some(chrome.clone())
            } else if key.contains("Edge") {
                Some(edge.clone())
            } else {
                None
            }
        };
        let said = notes(&places, None, &read).join("\n");
        assert!(said.contains("ffmpeg was not found"), "{said}");
        assert!(
            said.contains(&format!("Edge: starts {}", theirs.display())),
            "{said}"
        );
        assert!(
            !said.contains("Chrome") && !said.contains("Brave"),
            "{said}"
        );

        root.put("tools/ffmpeg.exe", "x");
        let path = OsString::from(root.0.join("tools"));
        assert_eq!(notes(&places, Some(&path), &|_| None), Vec::<String>::new());
    }

    #[test]
    fn arguments_that_name_no_place_are_refused() {
        let args = |list: &[&str]| parse(list.iter().map(|s| (*s).to_owned()));
        assert!(args(&["--payload"]).unwrap_err().contains("needs a value"));
        assert!(args(&["--what"]).unwrap_err().contains("unknown argument"));
        assert!(args(&["--desktop-shortcut"]).unwrap().desktop_shortcut);
        assert!(args(&["--allow-elevated"]).unwrap().allow_elevated);
        assert!(place("relative").is_err());
        assert!(registry_root(r"HKLM:\Software").is_err());
        assert!(registry_root("HKCU:\\").is_err());
        assert_eq!(
            registry_root(r"hkcu:\Software\x\").as_deref(),
            Ok(r"Software\x")
        );
    }
}
