//! "Open in takt": the finished recording in takt, the player of the same family, when it is installed.
//!
//! The contract is `docs/AUFRUF.md` of takt: it is looked for in its own install folder and nowhere else (not on `PATH`,
//! not in the working folder), it counts only with the library that plays files next to it, and it gets the file as an
//! argument of its own, no shell. streamtap never installs it; without it the page says what is missing.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::sink;

/// The folder takt installs itself into, below the local application data of the user.
const FOLDER: &str = "takt/bin";
const PLAYER: &str = "takt-player.exe";
/// Without it takt starts but plays no file; its published build comes without.
const LIBRARY: &str = "libmpv-2.dll";

/// The keys of the reasons the page has words for (`takt.<key>` in ui/i18n.js).
const NO_TAKT: &str = "no-takt";
const NO_LIBRARY: &str = "no-library";
const NOT_STARTED: &str = "not-started";

/// takt on this machine, or the key of what is missing. `local_app_data` is that of the user.
fn find(local_app_data: Option<&Path>) -> Result<PathBuf, &'static str> {
    let folder = local_app_data
        .filter(|dir| dir.is_absolute())
        .ok_or(NO_TAKT)?
        .join(FOLDER);
    let player = folder.join(PLAYER);
    if !player.is_file() {
        return Err(NO_TAKT);
    }
    if !folder.join(LIBRARY).is_file() {
        return Err(NO_LIBRARY);
    }
    Ok(player)
}

/// Opens `file` in takt, in a window of its own; does not wait for it. takt is not tied to this window: it stays open
/// when streamtap closes.
///
/// # Errors
///
/// The key of a reason for the page; nothing was started then.
pub(crate) fn open(file: &Path) -> Result<(), String> {
    open_with(file, dirs::data_local_dir().as_deref(), |mut cmd| {
        cmd.spawn().map(drop)
    })
}

fn open_with(
    file: &Path,
    local_app_data: Option<&Path>,
    start: impl FnOnce(Command) -> std::io::Result<()>,
) -> Result<(), String> {
    let player = find(local_app_data)?;
    // The folder of the captures may be entered as a relative one, and takt has another working folder.
    let file = std::path::absolute(file).map_err(|_| NOT_STARTED)?;
    let mut cmd = sink::command(&player);
    // Behind `--` a name is never read as an option.
    cmd.arg("--")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Its own folder, so that takt does not hold the folder streamtap was started in.
    if let Some(folder) = player.parent() {
        cmd.current_dir(folder);
    }
    start(cmd).map_err(|_| NOT_STARTED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Local application data with the given files in takt's folder.
    fn install(name: &str, files: &[&str]) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("streamtap-takt-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(FOLDER)).unwrap();
        for file in files {
            fs::write(root.join(FOLDER).join(file), b"x").unwrap();
        }
        root
    }

    #[test]
    fn exactly_the_recording_is_opened_in_takt() {
        let root = install("opens", &[PLAYER, LIBRARY]);
        let file = root.join("1_a & calc").join("out.mp4");
        let mut started = Vec::new();
        let opened = open_with(&file, Some(&root), |cmd| {
            started.push((
                PathBuf::from(cmd.get_program()),
                cmd.get_args().map(PathBuf::from).collect::<Vec<_>>(),
            ));
            Ok(())
        });
        assert_eq!(opened, Ok(()));
        assert_eq!(
            started,
            [(root.join(FOLDER).join(PLAYER), vec!["--".into(), file])]
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_relative_folder_of_captures_is_made_absolute() {
        let root = install("relative", &[PLAYER, LIBRARY]);
        let opened = open_with(Path::new("out.mp4"), Some(&root), |cmd| {
            let last = cmd.get_args().last().map(PathBuf::from);
            assert_eq!(last, Some(std::env::current_dir()?.join("out.mp4")));
            Ok(())
        });
        assert_eq!(opened, Ok(()));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn without_a_takt_that_plays_nothing_starts_and_the_reason_is_named() {
        for (name, files, reason) in [
            ("none", &[][..], NO_TAKT),
            ("library-only", &[LIBRARY][..], NO_TAKT),
            ("player-only", &[PLAYER][..], NO_LIBRARY),
        ] {
            let root = install(name, files);
            let opened = open_with(Path::new("out.mp4"), Some(&root), |_| {
                panic!("{name}: nothing may start")
            });
            assert_eq!(opened, Err(reason.to_owned()), "{name}");
            fs::remove_dir_all(&root).unwrap();
        }
        for nowhere in [None, Some(Path::new("relative"))] {
            let opened = open_with(Path::new("out.mp4"), nowhere, |_| panic!("started"));
            assert_eq!(opened, Err(NO_TAKT.to_owned()));
        }
    }

    #[test]
    fn a_start_that_fails_is_said_without_a_path() {
        let root = install("fails", &[PLAYER, LIBRARY]);
        let opened = open_with(Path::new("out.mp4"), Some(&root), |_| {
            Err(std::io::Error::other("C:/secret"))
        });
        assert_eq!(opened, Err(NOT_STARTED.to_owned()));
        fs::remove_dir_all(&root).unwrap();
    }
}
