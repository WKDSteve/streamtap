//! `streamtap-app install-files`: the file part of the install, in the app's own process.
//!
//! This is step 1 of replacing `scripts/install.ps1` (which needs `-ExecutionPolicy Bypass` and an
//! unblocked zip, `NREL-19`) by `streamtap-app install` / `uninstall`: the part that decides
//! whether a folder is a release, whether the target may be written, and that puts the files in
//! place all-or-nothing. The Start menu entry, the Settings > Apps entry and the `install`
//! subcommand that calls all of it come in the next steps (task
//! `streamtap/install-und-uninstall-als-app-unterbefehle`); until then `install.ps1` stays the
//! installer and this subcommand only copies files.
//!
//! The rules are `install.ps1`'s: nothing is written before the payload is checked; every file is
//! copied to `<name>.new` first and swapped in only when all copies worked; a swap that fails puts
//! every file back, so the install is never a mix of versions.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// The programs of a release, each `bin\<name>.exe`.
pub(crate) const PROGRAMS: [&str; 3] = ["streamtap-app", "streamtap-sink", "streamtap-host"];

/// What a payload may hold at its top: anything else is a folder that is not a release.
const TOP_LEVEL: [&str; 8] = [
    "bin",
    "extension",
    "install.ps1",
    "uninstall-entry.ps1",
    "uninstall.ps1",
    "LICENSE",
    "README.md",
    "VERSION",
];

/// Files of the payload that are not installed: the installer itself and the text of the entry it writes.
const NOT_INSTALLED: [&str; 2] = ["install.ps1", "uninstall-entry.ps1"];

/// A checked release folder.
#[derive(Debug)]
pub(crate) struct Payload {
    root: PathBuf,
    pub(crate) version: String,
    /// Paths relative to `root`, with `/` as separator, that are copied.
    files: Vec<String>,
}

/// `1.2.3` or `1.2.3+abcdef0`.
fn is_version(text: &str) -> bool {
    let (core, build) = match text.split_once('+') {
        Some((core, build)) => (core, Some(build)),
        None => (text, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    let number = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    parts.len() == 3
        && parts.iter().all(|p| number(p))
        && build.is_none_or(|b| {
            b.len() == 7
                && b.bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
}

/// Every file below `dir`, relative to `base`, `/`-separated. A link is refused: a release holds none.
fn walk(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
        let path = entry.path();
        let kind = fs::symlink_metadata(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?
            .file_type();
        if kind.is_dir() {
            walk(base, &path, out)?;
        } else if kind.is_file() {
            let rel = path
                .strip_prefix(base)
                .map_err(|e| e.to_string())?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push(rel);
        } else {
            return Err(format!(
                "{} is a link, which a release does not hold",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Checks that `dir` has the shape of the release zip, before anything is written.
pub(crate) fn read_payload(dir: &Path) -> Result<Payload, String> {
    if !dir.is_dir() {
        return Err(format!("no such folder: {}", dir.display()));
    }
    let top = fs::read_dir(dir).map_err(|e| format!("cannot read {}: {e}", dir.display()))?;
    for item in top {
        let name = item.map_err(|e| e.to_string())?.file_name();
        if !TOP_LEVEL.iter().any(|t| name == *t) {
            return Err(format!(
                "{} holds '{}', which a release does not: nothing was installed",
                dir.display(),
                name.to_string_lossy()
            ));
        }
    }
    for name in PROGRAMS {
        if !dir.join("bin").join(format!("{name}.exe")).is_file() {
            return Err(format!(
                "no bin\\{name}.exe in {} (run this from the unpacked release zip)",
                dir.display()
            ));
        }
    }
    let mut all = Vec::new();
    walk(dir, dir, &mut all)?;
    for rel in &all {
        if let Some(extra) = rel.strip_prefix("bin/") {
            let known = PROGRAMS.iter().any(|p| extra == format!("{p}.exe"));
            if !known {
                return Err(format!(
                    "bin\\ holds '{extra}', which a release does not: nothing was installed"
                ));
            }
        }
    }
    for need in ["VERSION", "extension/manifest.json"] {
        if !all.iter().any(|f| f == need) {
            return Err(format!("no {need} in {}", dir.display()));
        }
    }
    let text =
        fs::read_to_string(dir.join("VERSION")).map_err(|e| format!("cannot read VERSION: {e}"))?;
    let version = text.lines().next().unwrap_or("").trim().to_owned();
    if !is_version(&version) {
        return Err(format!(
            "VERSION says '{version}', which is not a version of a release"
        ));
    }
    all.retain(|f| !NOT_INSTALLED.contains(&f.as_str()));
    all.sort();
    Ok(Payload {
        root: dir.to_path_buf(),
        version,
        files: all,
    })
}

/// Whether `dir` holds a streamtap install: a program of ours (also an `.new`/`.old` left by a cut
/// short install), in `bin\` or in the layout before it, or the `VERSION` and `uninstall.ps1` of a release.
fn is_installation(dir: &Path) -> bool {
    for name in PROGRAMS {
        for rel in [format!("bin/{name}.exe"), format!("{name}.exe")] {
            for suffix in ["", ".new", ".old"] {
                if dir.join(format!("{rel}{suffix}")).is_file() {
                    return true;
                }
            }
        }
    }
    dir.join("uninstall.ps1").is_file() && dir.join("VERSION").is_file()
}

fn holds_any_file(dir: &Path) -> bool {
    let mut files = Vec::new();
    walk(dir, dir, &mut files).map_or(true, |()| !files.is_empty())
}

/// The install folder is new, empty or an earlier install of this program: somebody else's files
/// (an `extension` folder of a checkout, a `README.md`) are neither replaced nor swept away.
pub(crate) fn check_install_dir(dir: &Path) -> Result<(), String> {
    if dir.is_dir() && !is_installation(dir) && holds_any_file(dir) {
        return Err(format!(
            "{} holds files but no streamtap install: nothing was installed; use an empty folder (--install-dir) or none",
            dir.display()
        ));
    }
    Ok(())
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn dest_of(install_dir: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(install_dir.to_path_buf(), |p, c| p.join(c))
}

fn copy_all(payload: &Payload, install_dir: &Path) -> Result<(), String> {
    for rel in &payload.files {
        let new = with_suffix(&dest_of(install_dir, rel), ".new");
        if let Some(parent) = new.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        fs::copy(dest_of(&payload.root, rel), &new)
            .map_err(|e| format!("{}: {e}", new.display()))?;
    }
    Ok(())
}

fn drop_new(payload: &Payload, install_dir: &Path) {
    for rel in &payload.files {
        let _ = fs::remove_file(with_suffix(&dest_of(install_dir, rel), ".new"));
    }
}

/// Moves each old file aside to `.old` and its `.new` into place. `rename` is the move (a parameter
/// so a test can make one fail); a failure puts every file swapped so far back.
fn swap_in(
    payload: &Payload,
    install_dir: &Path,
    rename: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    struct Step {
        dest: PathBuf,
        had_old: bool,
        placed: bool,
    }
    let mut done: Vec<Step> = Vec::new();
    let mut failure: Option<String> = None;
    for rel in &payload.files {
        let dest = dest_of(install_dir, rel);
        let had_old = dest.exists();
        let mut step = Step {
            dest: dest.clone(),
            had_old,
            placed: false,
        };
        let moved = (|| {
            if had_old {
                rename(&dest, &with_suffix(&dest, ".old"))?;
            }
            Ok::<(), io::Error>(())
        })();
        if let Err(e) = moved {
            // The old file was not moved aside, so there is nothing of this step to put back.
            step.had_old = false;
            done.push(step);
            failure = Some(format!("{}: {e}", dest.display()));
            break;
        }
        done.push(step);
        let step = done.last_mut().expect("just pushed");
        match rename(&with_suffix(&dest, ".new"), &dest) {
            Ok(()) => step.placed = true,
            Err(e) => {
                failure = Some(format!("{}: {e}", dest.display()));
                break;
            }
        }
    }
    if let Some(why) = failure {
        for step in done.iter().rev() {
            if step.placed {
                let _ = fs::remove_file(&step.dest);
            }
            if step.had_old {
                let _ = fs::rename(with_suffix(&step.dest, ".old"), &step.dest);
            }
        }
        drop_new(payload, install_dir);
        return Err(format!(
            "replacing the files failed, the installed ones were put back: {why}"
        ));
    }
    // An `.old` file still held by someone stays; the uninstall takes it away later.
    for rel in &payload.files {
        let _ = fs::remove_file(with_suffix(&dest_of(install_dir, rel), ".old"));
    }
    Ok(())
}

/// Removes what the earlier version had and this one has not: a file of the extension that went
/// away, and the programs of the layout before `bin\`. Returns what it says about the programs.
fn sweep_old(payload: &Payload, install_dir: &Path) -> Vec<String> {
    let mut said = Vec::new();
    let extension = install_dir.join("extension");
    if extension.is_dir() {
        let mut present = Vec::new();
        if walk(install_dir, &extension, &mut present).is_ok() {
            for rel in present {
                if !payload.files.contains(&rel) {
                    let _ = fs::remove_file(dest_of(install_dir, &rel));
                }
            }
        }
        // Empty folders, deepest first (`remove_dir` refuses a folder that holds something).
        let mut dirs = Vec::new();
        collect_dirs(&extension, &mut dirs);
        dirs.sort_by_key(|d| std::cmp::Reverse(d.as_os_str().len()));
        for dir in dirs {
            let _ = fs::remove_dir(&dir);
        }
    }
    for name in PROGRAMS {
        let legacy = install_dir.join(format!("{name}.exe"));
        if legacy.exists() {
            match fs::remove_file(&legacy) {
                Ok(()) => said.push(format!(
                    "removed {} (the programs live in bin\\ now)",
                    legacy.display()
                )),
                Err(e) => said.push(format!("could not remove {} : {e}", legacy.display())),
            }
        }
    }
    said
}

fn collect_dirs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            collect_dirs(&path, out);
            out.push(path);
        }
    }
}

/// Puts the payload's files into `install_dir`, all or nothing. Returns the lines to print.
pub(crate) fn install_files(payload: &Payload, install_dir: &Path) -> Result<Vec<String>, String> {
    check_install_dir(install_dir)?;
    let mut said = vec![format!(
        "==> copying streamtap {} to {}",
        payload.version,
        install_dir.display()
    )];
    fs::create_dir_all(install_dir).map_err(|e| format!("{}: {e}", install_dir.display()))?;
    if let Err(why) = copy_all(payload, install_dir) {
        drop_new(payload, install_dir);
        return Err(format!(
            "copying the files failed, the installed ones are unchanged: {why}"
        ));
    }
    swap_in(payload, install_dir, &mut |from, to| fs::rename(from, to))?;
    said.extend(sweep_old(payload, install_dir));
    Ok(said)
}

fn usage(why: &str) -> ExitCode {
    eprintln!("streamtap-app install-files: {why}");
    eprintln!("usage: streamtap-app install-files [--payload <folder>] [--install-dir <folder>]");
    ExitCode::from(2)
}

/// `streamtap-app install-files [--payload <folder>] [--install-dir <folder>]`. The payload is the
/// unpacked release (default: the folder above the `bin\` this program runs from); the install
/// folder is `%LOCALAPPDATA%\streamtap` unless given.
pub(crate) fn run(args: impl Iterator<Item = String>) -> ExitCode {
    let mut payload: Option<PathBuf> = None;
    let mut target: Option<PathBuf> = None;
    let mut args = args;
    while let Some(arg) = args.next() {
        let slot = match arg.as_str() {
            "--payload" => &mut payload,
            "--install-dir" => &mut target,
            other => return usage(&format!("unknown argument '{other}'")),
        };
        match args.next() {
            Some(value) if !value.is_empty() => *slot = Some(PathBuf::from(value)),
            _ => return usage(&format!("{arg} needs a folder")),
        }
    }
    if std::env::var_os("CLAUDECODE").is_some() {
        eprintln!(
            "streamtap-app install-files: install in a normal terminal, not in a Claude session (the app redirects AppData and the registry)"
        );
        return ExitCode::FAILURE;
    }
    let payload_dir = payload.or_else(|| {
        std::env::current_exe()
            .ok()?
            .parent()?
            .parent()
            .map(Path::to_path_buf)
    });
    let install_dir = target.or_else(|| {
        std::env::var_os("STREAMTAP_INSTALL_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("streamtap"))
            })
    });
    let (Some(payload_dir), Some(install_dir)) = (payload_dir, install_dir) else {
        return usage("no payload or install folder (--payload, --install-dir)");
    };
    let result = read_payload(&payload_dir).and_then(|p| install_files(&p, &install_dir));
    match result {
        Ok(lines) => {
            for line in lines {
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("streamtap-app install-files: {why}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn scratch(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "streamtap-install-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn put(dir: &Path, rel: &str, text: &str) {
        let path = dest_of(dir, rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// A release folder whose files all say `tag`.
    fn release(tag: &str, version: &str) -> PathBuf {
        let dir = scratch("payload");
        for name in PROGRAMS {
            put(&dir, &format!("bin/{name}.exe"), tag);
        }
        put(&dir, "extension/manifest.json", tag);
        put(&dir, "extension/page.js", tag);
        put(&dir, "VERSION", &format!("{version}\n"));
        put(&dir, "LICENSE", tag);
        put(&dir, "README.md", tag);
        put(&dir, "uninstall.ps1", tag);
        put(&dir, "install.ps1", tag);
        put(&dir, "uninstall-entry.ps1", tag);
        dir
    }

    type Spoil = fn(&Path);

    fn read(dir: &Path, rel: &str) -> String {
        fs::read_to_string(dest_of(dir, rel)).unwrap()
    }

    fn no_new_or_old(dir: &Path) {
        let mut all = Vec::new();
        walk(dir, dir, &mut all).unwrap();
        let left: Vec<_> = all
            .iter()
            .filter(|f| {
                f.rsplit('.')
                    .next()
                    .is_some_and(|e| e == "new" || e == "old")
            })
            .collect();
        assert!(left.is_empty(), "left over: {left:?}");
    }

    #[test]
    fn versions_are_the_ones_of_a_release() {
        assert!(is_version("0.1.0"));
        assert!(is_version("12.30.4+abcdef0"));
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.3+",
            "1.2.3+ABCDEF0",
            "1.2.3+abc",
            "v1.2.3",
            "1.2.3 ",
        ] {
            assert!(!is_version(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_release_is_read_and_the_installer_scripts_are_left_out() {
        let dir = release("a", "1.2.3");
        let payload = read_payload(&dir).unwrap();
        assert_eq!(payload.version, "1.2.3");
        assert!(payload.files.contains(&"bin/streamtap-app.exe".to_owned()));
        assert!(payload.files.contains(&"extension/page.js".to_owned()));
        assert!(!payload
            .files
            .iter()
            .any(|f| f == "install.ps1" || f == "uninstall-entry.ps1"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_folder_that_is_not_a_release_is_refused_before_anything_is_written() {
        let target = scratch("target");
        let cases: [(&str, Spoil); 5] = [
            ("holds 'stray.txt'", |d| put(d, "stray.txt", "x")),
            ("bin\\streamtap-sink.exe", |d| {
                fs::remove_file(d.join("bin/streamtap-sink.exe")).unwrap();
            }),
            ("holds 'other.exe'", |d| put(d, "bin/other.exe", "x")),
            ("no extension/manifest.json", |d| {
                fs::remove_file(d.join("extension/manifest.json")).unwrap();
            }),
            ("not a version", |d| put(d, "VERSION", "latest\n")),
        ];
        for (needle, spoil) in cases {
            let dir = release("a", "1.2.3");
            spoil(&dir);
            let why = read_payload(&dir).unwrap_err();
            assert!(why.contains(needle), "{needle}: {why}");
            fs::remove_dir_all(dir).unwrap();
        }
        // Nothing was installed.
        assert!(fs::read_dir(&target).unwrap().next().is_none());
        assert!(read_payload(&target.join("missing"))
            .unwrap_err()
            .contains("no such folder"));
        fs::remove_dir_all(target).unwrap();
    }

    #[test]
    fn somebody_elses_folder_is_not_installed_into() {
        let target = scratch("foreign");
        put(&target, "extension/notes.txt", "mine");
        let payload = release("new", "1.2.3");
        let why = install_files(&read_payload(&payload).unwrap(), &target).unwrap_err();
        assert!(
            why.contains("holds files but no streamtap install"),
            "{why}"
        );
        assert_eq!(read(&target, "extension/notes.txt"), "mine");
        assert!(!target.join("bin").exists());
        fs::remove_dir_all(target).unwrap();
        fs::remove_dir_all(payload).unwrap();
    }

    #[test]
    fn a_fresh_install_places_the_files_and_not_the_installer_scripts() {
        let target = scratch("fresh");
        let payload = release("new", "1.2.3");
        let said = install_files(&read_payload(&payload).unwrap(), &target).unwrap();
        assert!(said[0].contains("copying streamtap 1.2.3"));
        assert_eq!(read(&target, "bin/streamtap-host.exe"), "new");
        assert_eq!(read(&target, "extension/page.js"), "new");
        assert_eq!(read(&target, "VERSION"), "1.2.3\n");
        assert!(!target.join("install.ps1").exists());
        assert!(!target.join("uninstall-entry.ps1").exists());
        no_new_or_old(&target);
        fs::remove_dir_all(target).unwrap();
        fs::remove_dir_all(payload).unwrap();
    }

    #[test]
    fn an_update_replaces_files_drops_gone_extension_files_and_the_old_layout() {
        let target = scratch("update");
        let old = release("old", "1.0.0");
        install_files(&read_payload(&old).unwrap(), &target).unwrap();
        put(&target, "extension/gone.js", "old");
        put(&target, "extension/sub/gone.js", "old");
        put(&target, "streamtap-app.exe", "legacy");
        let new = release("new", "1.1.0");
        let said = install_files(&read_payload(&new).unwrap(), &target).unwrap();
        assert_eq!(read(&target, "bin/streamtap-app.exe"), "new");
        assert_eq!(read(&target, "VERSION"), "1.1.0\n");
        assert!(!target.join("extension/gone.js").exists());
        assert!(!target.join("extension/sub").exists(), "empty folder stays");
        assert!(!target.join("streamtap-app.exe").exists());
        assert!(said.iter().any(|l| l.contains("the programs live in bin")));
        no_new_or_old(&target);
        for d in [target, old, new] {
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn a_swap_that_fails_leaves_the_old_install_whole() {
        let target = scratch("rollback");
        let old = release("old", "1.0.0");
        install_files(&read_payload(&old).unwrap(), &target).unwrap();
        let new = release("new", "1.1.0");
        let payload = read_payload(&new).unwrap();
        copy_all(&payload, &target).unwrap();
        // The 7th rename (a `.new` going into place, after several files were swapped) fails.
        let mut count = 0;
        let why = swap_in(&payload, &target, &mut |from, to| {
            count += 1;
            if count == 7 {
                Err(io::Error::other("held by a scanner"))
            } else {
                fs::rename(from, to)
            }
        })
        .unwrap_err();
        assert!(
            why.contains("put back") && why.contains("held by a scanner"),
            "{why}"
        );
        for rel in payload.files.iter().filter(|f| *f != "VERSION") {
            assert_eq!(read(&target, rel), "old", "{rel}");
        }
        assert_eq!(read(&target, "VERSION"), "1.0.0\n");
        no_new_or_old(&target);
        for d in [target, old, new] {
            fs::remove_dir_all(d).unwrap();
        }
    }

    #[test]
    fn a_copy_that_fails_leaves_the_old_install_whole_and_no_new_files() {
        let target = scratch("copyfail");
        let old = release("old", "1.0.0");
        install_files(&read_payload(&old).unwrap(), &target).unwrap();
        let new = release("new", "1.1.0");
        let payload = read_payload(&new).unwrap();
        // A file of the payload vanishes between the check and the copy.
        fs::remove_file(new.join("extension/page.js")).unwrap();
        let why = install_files(&payload, &target).unwrap_err();
        assert!(why.contains("the installed ones are unchanged"), "{why}");
        assert_eq!(read(&target, "bin/streamtap-app.exe"), "old");
        assert_eq!(read(&target, "VERSION"), "1.0.0\n");
        no_new_or_old(&target);
        for d in [target, old, new] {
            fs::remove_dir_all(d).unwrap();
        }
    }
}
