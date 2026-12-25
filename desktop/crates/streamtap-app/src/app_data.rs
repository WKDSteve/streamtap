//! What `streamtap-app uninstall --remove-data` takes away: the files the app itself makes, by name.
//!
//! The settings with the token, the pairings, the paired phones, the files of the browser bridge and
//! of the capture API, the manifests of the browsers' host, and the cache of the `WebView`. Nothing
//! else: the captures (by default the folder `captures` beside these files) and any file the app did
//! not make stay, and so does a folder that still holds something.
//!
//! Before anything goes, [`Folders::check`] refuses a folder that is a link (none is followed) and a
//! streamtap that still runs, also one of a checkout: every copy uses the same folders. The cache goes
//! first all the same: a window that was opened since holds it, and nothing of value is lost then.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use streamtap_host::proto::{BRIDGE_FILE, HOST_NAME};

use crate::api::{API_FILE, SECRET_FILE};
use crate::registration::{manifest_path, Browser};

/// The files of the settings folder; each may also have left a `.json.tmp` of a write cut short.
const FILES: [&str; 6] = [
    "config.json",
    "pairings.json",
    "devices.json",
    BRIDGE_FILE,
    API_FILE,
    SECRET_FILE,
];

/// The cache of the `WebView`, in the folder of the app's local data.
const WEBVIEW: &str = "EBWebView";

/// The two folders of the app's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Folders {
    /// The settings folder (`%APPDATA%\io.github.wkdsteve.streamtap`).
    pub(crate) settings: PathBuf,
    /// The folder of the `WebView` (`%LOCALAPPDATA%\io.github.wkdsteve.streamtap`).
    pub(crate) local: PathBuf,
}

/// What `--data-dir` and `--local-data-dir` say.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Given {
    pub(crate) settings: Option<String>,
    pub(crate) local: Option<String>,
}

impl Folders {
    /// The option, else the variable (`STREAMTAP_DATA_DIR`, `STREAMTAP_LOCAL_DATA_DIR`), else the
    /// app's folder below `roaming` and `local`, the folders of the user.
    pub(crate) fn find(
        given: &Given,
        env: &dyn Fn(&str) -> Option<OsString>,
        roaming: Option<PathBuf>,
        local: Option<PathBuf>,
    ) -> Result<Self, String> {
        let folder = |given: &Option<String>, name: &str, default: Option<PathBuf>| {
            let dir = given
                .clone()
                .or_else(|| {
                    env(name)
                        .filter(|v| !v.is_empty())
                        .map(|v| v.to_string_lossy().into_owned())
                })
                .or_else(|| default.map(|d| d.join(HOST_NAME).to_string_lossy().into_owned()))
                .ok_or_else(|| format!("no folder for {name}: name one"))?;
            crate::install::place(&dir)
        };
        Ok(Self {
            settings: folder(&given.settings, "STREAMTAP_DATA_DIR", roaming)?,
            local: folder(&given.local, "STREAMTAP_LOCAL_DATA_DIR", local)?,
        })
    }

    /// Whether `manifest`, what the key of a browser names, is a file in the settings folder, once
    /// links and `..` are resolved. One that cannot be resolved is not.
    pub(crate) fn holds(&self, manifest: &Path) -> bool {
        match (fs::canonicalize(manifest), fs::canonicalize(&self.settings)) {
            (Ok(file), Ok(dir)) => file != dir && file.starts_with(dir),
            _ => false,
        }
    }

    fn webview(&self) -> PathBuf {
        self.local.join(WEBVIEW)
    }

    fn manifests(&self) -> PathBuf {
        self.settings.join("native-messaging")
    }

    /// What has to hold before anything is removed: none of the folders is a link, and neither the
    /// app nor its sink runs, from whatever folder.
    ///
    /// # Errors
    /// What stands in the way; nothing was removed.
    pub(crate) fn check(&self) -> Result<(), String> {
        let folders = [
            &self.settings,
            &self.local,
            &self.manifests(),
            &self.webview(),
        ];
        for dir in folders {
            if fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
                return Err(format!(
                    "{} is a link, which is not followed: nothing was removed (take it away yourself, or leave out --remove-data)",
                    dir.display()
                ));
            }
        }
        for (file, who) in PORTS {
            let file = self.settings.join(file);
            if let Some(port) = port_in(&file).filter(|port| answers(*port)) {
                return Err(format!(
                    "{who} still runs (port {port} of {} answers): nothing was removed; close every streamtap, also one of a checkout, then run this again",
                    file.display()
                ));
            }
        }
        Ok(())
    }

    /// What is there to remove: the cache, then the files.
    pub(crate) fn found(&self) -> Vec<PathBuf> {
        let names = FILES.iter().map(|name| self.settings.join(name));
        let files = names
            .chain(Browser::ALL.map(|b| manifest_path(&self.settings, b)))
            .flat_map(|file| [file.with_extension("json.tmp"), file])
            // A folder of such a name is not the app's.
            .filter(|file| fs::symlink_metadata(file).is_ok_and(|meta| !meta.is_dir()));
        let webview = Some(self.webview()).filter(|dir| dir.is_dir());
        webview.into_iter().chain(files).collect()
    }

    /// Removes the cache of the `WebView`.
    pub(crate) fn remove_webview(&self, said: &mut Vec<String>) -> Result<(), String> {
        let dir = self.webview();
        if !dir.is_dir() {
            return Ok(());
        }
        fs::remove_dir_all(&dir).map_err(|e| {
            format!(
                "{} (does a streamtap still run? close every copy, also one of a checkout); no settings were removed",
                cannot(&dir, &e)
            )
        })?;
        said.push(dir.display().to_string());
        Ok(())
    }

    /// Removes the files of the settings folder, then the folders that are empty after it. Returns
    /// what is said when the settings folder stays.
    pub(crate) fn remove_files(&self, said: &mut Vec<String>) -> Result<Option<String>, String> {
        let webview = self.webview();
        for file in self.found().into_iter().filter(|file| *file != webview) {
            fs::remove_file(&file).map_err(|e| cannot(&file, &e))?;
            said.push(file.display().to_string());
        }
        for dir in [&self.manifests(), &self.settings, &self.local] {
            // Only an empty folder goes; one that is in use or holds something stays.
            let _ = fs::remove_dir(dir);
        }
        Ok(self.settings.is_dir().then(|| {
            format!(
                "kept {} (what is in it is not the app's settings: your captures, say)",
                self.settings.display()
            )
        }))
    }
}

/// The files that name a port of a running streamtap, and whose it is.
const PORTS: [(&str, &str); 3] = [
    (BRIDGE_FILE, "the app"),
    (API_FILE, "the app"),
    ("config.json", "the sink"),
];

fn port_in(file: &Path) -> Option<u16> {
    let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    u16::try_from(value["port"].as_u64()?).ok()
}

/// Whether something listens on `port` of this computer.
fn answers(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &([127, 0, 0, 1], port).into(),
        std::time::Duration::from_secs(1),
    )
    .is_ok()
}

fn cannot(path: &Path, why: &io::Error) -> String {
    format!("cannot remove {}: {why}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "streamtap-app-data-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn put(&self, rel: &str) {
            let path = self.0.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, rel).unwrap();
        }

        fn folders(&self) -> Folders {
            Folders {
                settings: self.0.join("roaming"),
                local: self.0.join("local"),
            }
        }

        /// Every file below the folder, `/`-separated and sorted.
        fn files(&self) -> Vec<String> {
            fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        walk(base, &path, out);
                    } else {
                        let rel = path.strip_prefix(base).unwrap();
                        out.push(rel.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.0, &self.0, &mut out);
            out.sort();
            out
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Everything the app writes, as its sources and `uninstall.ps1 -RemoveData` name it.
    const OWN: [&str; 11] = [
        "roaming/config.json",
        "roaming/config.json.tmp",
        "roaming/pairings.json",
        "roaming/bridge.json",
        "roaming/api.json",
        "roaming/api-secret.json",
        "roaming/api-secret.json.tmp",
        "roaming/devices.json",
        "roaming/native-messaging/chrome.json",
        "roaming/native-messaging/edge.json.tmp",
        "roaming/native-messaging/brave.json",
    ];

    #[test]
    fn the_apps_own_files_go_and_the_empty_folders_with_them() {
        let root = Scratch::new();
        for file in OWN {
            root.put(file);
        }
        root.put("local/EBWebView/Default/Cache/data_0");
        let folders = root.folders();
        let mut said = Vec::new();
        folders.remove_webview(&mut said).unwrap();
        assert_eq!(folders.remove_files(&mut said), Ok(None));
        assert_eq!(root.files(), Vec::<String>::new());
        assert!(!folders.settings.exists() && !folders.local.exists());
        assert_eq!(said.len(), OWN.len() + 1, "{said:?}");
    }

    #[test]
    fn captures_and_files_of_others_stay() {
        let root = Scratch::new();
        for file in OWN {
            root.put(file);
        }
        let theirs = [
            "local/other/cache",
            "roaming/captures/2026-12-25/config.json",
            "roaming/captures/2026-12-25/video.ts",
            "roaming/config.json.bak",
            "roaming/native-messaging/firefox.json",
            "roaming/notes.txt",
        ];
        for file in theirs {
            root.put(file);
        }
        root.put("local/EBWebView/x");
        let folders = root.folders();
        let mut said = Vec::new();
        folders.remove_webview(&mut said).unwrap();
        let note = folders.remove_files(&mut said).unwrap().unwrap();
        assert!(note.starts_with("kept "), "{note}");
        assert_eq!(root.files(), theirs);
    }

    #[test]
    fn a_folder_with_the_name_of_a_file_is_not_the_apps() {
        let root = Scratch::new();
        root.put("roaming/config.json/video.ts");
        let mut said = Vec::new();
        root.folders().remove_files(&mut said).unwrap();
        assert_eq!(root.files(), ["roaming/config.json/video.ts"]);
        assert_eq!(said, Vec::<String>::new());
    }

    #[test]
    fn with_no_data_there_is_nothing_to_do() {
        let root = Scratch::new();
        let mut said = Vec::new();
        root.folders().remove_webview(&mut said).unwrap();
        assert_eq!(root.folders().remove_files(&mut said), Ok(None));
        assert_eq!(said, Vec::<String>::new());
    }

    #[test]
    fn a_file_that_is_read_only_goes_too() {
        let root = Scratch::new();
        root.put("roaming/config.json");
        let file = root.0.join("roaming/config.json");
        let mut rights = fs::metadata(&file).unwrap().permissions();
        rights.set_readonly(true);
        fs::set_permissions(&file, rights).unwrap();
        root.folders().remove_files(&mut Vec::new()).unwrap();
        assert!(!file.exists());
    }

    /// What a streamtap that still runs does to its cache.
    #[cfg(windows)]
    #[test]
    fn a_cache_in_use_ends_the_removal() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = Scratch::new();
        root.put("local/EBWebView/lock");
        root.put("roaming/config.json");
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(root.0.join("local/EBWebView/lock"))
            .unwrap();
        let mut said = Vec::new();
        let why = root.folders().remove_webview(&mut said).unwrap_err();
        assert!(why.contains("close every copy"), "{why}");
        assert_eq!(said, Vec::<String>::new());
        drop(held);
    }

    /// `false` when this account may not make links.
    fn link(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link).is_ok();
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(target, link).is_ok();
    }

    #[test]
    fn a_folder_that_is_a_link_ends_it_before_anything_goes() {
        for place in [
            "roaming",
            "local",
            "roaming/native-messaging",
            "local/EBWebView",
        ] {
            let root = Scratch::new();
            root.put("elsewhere/chrome.json");
            let at = root.0.join(place);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            if !link(&root.0.join("elsewhere"), &at) {
                println!("n/a  this account may not make symbolic links");
                return;
            }
            let why = root.folders().check().unwrap_err();
            assert!(why.contains("is a link"), "{place}: {why}");
        }
    }

    #[test]
    fn a_streamtap_that_runs_ends_it_before_anything_goes() {
        for (file, who) in [
            ("bridge.json", "the app"),
            ("api.json", "the app"),
            ("config.json", "the sink"),
        ] {
            let root = Scratch::new();
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            root.put(&format!("roaming/{file}"));
            let text = serde_json::json!({ "port": port }).to_string();
            fs::write(root.0.join("roaming").join(file), text).unwrap();
            let why = root.folders().check().unwrap_err();
            assert!(why.starts_with(who) && why.contains(file), "{why}");
            drop(listener);
            assert_eq!(root.folders().check(), Ok(()), "{file}");
        }
    }

    #[test]
    fn what_goes_is_known_before() {
        let root = Scratch::new();
        for file in OWN {
            root.put(file);
        }
        root.put("local/EBWebView/x");
        root.put("roaming/captures/video.ts");
        let folders = root.folders();
        let found: Vec<String> = folders
            .found()
            .iter()
            .map(|p| p.display().to_string())
            .collect();
        assert_eq!(found.len(), OWN.len() + 1, "{found:?}");
        let mut said = Vec::new();
        folders.remove_webview(&mut said).unwrap();
        folders.remove_files(&mut said).unwrap();
        assert_eq!(said, found);
    }

    #[test]
    fn a_manifest_counts_only_when_it_lies_in_the_settings_folder() {
        let root = Scratch::new();
        root.put("roaming/native-messaging/chrome.json");
        root.put("roaming-other/chrome.json");
        let folders = root.folders();
        assert!(folders.holds(&manifest_path(&folders.settings, Browser::Chrome)));
        assert!(!folders.holds(&manifest_path(&folders.settings, Browser::Edge)));
        assert!(!folders.holds(&folders.settings));
        assert!(!folders.holds(&root.0.join("roaming-other/chrome.json")));
        assert!(!folders.holds(&folders.settings.join("../roaming-other/chrome.json")));
        assert!(!folders.holds(Path::new("")));
        if link(&root.0.join("roaming-other"), &folders.settings.join("out")) {
            assert!(!folders.holds(&folders.settings.join("out/chrome.json")));
        }
    }

    #[test]
    fn an_option_wins_over_the_variable_and_the_variable_over_the_folders_of_the_user() {
        let root = Scratch::new();
        let dir = |name: &str| root.0.join(name);
        let user = || (Some(dir("Roaming")), Some(dir("Local")));
        let find = |given: &Given, env: &dyn Fn(&str) -> Option<OsString>| {
            let (roaming, local) = user();
            Folders::find(given, env, roaming, local)
        };
        let folders = find(&Given::default(), &|_| Some(OsString::new())).unwrap();
        assert_eq!(folders.settings, dir("Roaming").join(HOST_NAME));
        assert_eq!(folders.local, dir("Local").join(HOST_NAME));

        let env = |name: &str| match name {
            "STREAMTAP_DATA_DIR" => Some(dir("env").into_os_string()),
            "STREAMTAP_LOCAL_DATA_DIR" => Some(dir("env-local").into_os_string()),
            _ => None,
        };
        let given = Given {
            settings: Some(dir("given").to_string_lossy().into_owned()),
            local: None,
        };
        let folders = find(&given, &env).unwrap();
        assert_eq!(folders.settings, dir("given"));
        assert_eq!(folders.local, dir("env-local"));

        let relative = Given {
            settings: Some("data".to_owned()),
            local: None,
        };
        assert!(find(&relative, &env).is_err());
        assert!(Folders::find(&Given::default(), &|_| None, None, None).is_err());
    }

    /// The app gets its folders from Tauri, which names them after the identifier.
    #[test]
    fn the_folders_carry_the_identifier_of_the_app() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["identifier"], HOST_NAME);
    }
}
