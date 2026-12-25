//! `streamtap-app uninstall` (or `--uninstall`): the app removes the install it is part of, in its
//! own process.
//!
//! This is what the entry in Settings > Apps runs: no PowerShell is started and no console window
//! shows. The work is `appkit-uninstall`'s (the question in a window, the checks, the shortcuts,
//! the files, the entry last); here is what only streamtap has: its programs in `bin\`, the
//! extension folder, and the keys of the browsers that lead to the host of this install.
//!
//! Settings and pairings stay unless `--remove-data` asks for them (`app_data.rs`): only the
//! terminal has it, the entry never does. Captures stay in every case.

use std::path::Path;
use std::process::ExitCode;
use std::sync::OnceLock;

use appkit_core::console;
use appkit_uninstall::{Product, Step};

use crate::app_data::{Folders, Given};
use crate::registration::Browser;

/// streamtap as `install.rs` lays it out (and the programs of the layout before `bin\`).
pub(crate) const PRODUCT: Product = Product {
    name: "streamtap",
    program: "streamtap-app.exe",
    program_dir: "bin",
    link: "streamtap.lnk",
    programs: &[
        "streamtap-app.exe",
        "streamtap-sink.exe",
        "streamtap-host.exe",
    ],
    files: &[
        r"bin\streamtap-app.exe",
        r"bin\streamtap-sink.exe",
        r"bin\streamtap-host.exe",
        "streamtap-app.exe",
        "streamtap-sink.exe",
        "streamtap-host.exe",
        "LICENSE",
        "README.md",
        "VERSION",
    ],
    folders: &["extension"],
    run_value: None,
    env: "STREAMTAP",
    close: "close its window; it stops its sink",
    kept: "your settings, pairings and captures",
    first: Some(forget_browsers),
};

/// The same with `--remove-data`. The data goes before the programs: when a step of it fails, the
/// app is still there to run it again.
const PRODUCT_WITH_DATA: Product = Product {
    kept: "your captures",
    first: Some(remove_data),
    ..PRODUCT
};

/// The folders [`remove_data`] works on: a step of the kit is a plain function and carries nothing.
static DATA: OnceLock<Folders> = OnceLock::new();

/// The options of `appkit-uninstall` that take a value: what follows one is never an option here.
const VALUED: [&str; 3] = ["--start-menu-dir", "--desktop-dir", "--registry-root"];

/// Takes `--remove-data` and its folders out of `args`; `None` without that switch. The rest is
/// for the kit, which refuses what it does not know: also a folder named without the switch.
fn split_data(args: Vec<String>) -> Result<(Option<Given>, Vec<String>), String> {
    let mut wanted = false;
    let mut given = Given::default();
    let mut rest = Vec::new();
    let mut folders = Vec::new();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let slot = match arg.as_str() {
            "--remove-data" => {
                wanted = true;
                continue;
            }
            "--data-dir" => &mut given.settings,
            "--local-data-dir" => &mut given.local,
            _ => {
                let valued = VALUED.contains(&arg.as_str());
                rest.push(arg);
                rest.extend(valued.then(|| args.next()).flatten());
                continue;
            }
        };
        match args.next() {
            Some(value) if !value.is_empty() => *slot = Some(value),
            _ => return Err(format!("{arg} needs a value")),
        }
        folders.push(arg);
    }
    match folders.first() {
        Some(folder) if !wanted => Err(format!("{folder} goes only with --remove-data")),
        _ => Ok((wanted.then_some(given), rest)),
    }
}

/// Runs the removal with the arguments [`asked`] gives.
pub(crate) fn run(args: Vec<String>) -> ExitCode {
    // A release is a window program: without this a terminal would show nothing of it.
    console::attach_parent();
    let folders = split_data(args).and_then(|(given, rest)| {
        let folders = given
            .map(|given| {
                Folders::find(
                    &given,
                    &|name| std::env::var_os(name),
                    dirs::config_dir(),
                    dirs::data_local_dir(),
                )
            })
            .transpose()?;
        Ok((folders, rest))
    });
    match folders {
        Ok((None, rest)) => appkit_uninstall::run(&PRODUCT, rest),
        Ok((Some(folders), rest)) => {
            // The list is for a person or a log; without either, nothing goes unseen.
            let ready = if console::stderr_is_read() {
                folders.check()
            } else {
                Err("--remove-data says first what it removes: run it from a terminal".to_owned())
            };
            if let Err(why) = ready {
                console::report("streamtap-app uninstall", &why);
                return ExitCode::FAILURE;
            }
            eprintln!("--remove-data removes, besides the program:");
            for path in folders.found() {
                eprintln!("  {}", path.display());
            }
            eprintln!("your captures stay");
            DATA.get_or_init(|| folders);
            appkit_uninstall::run(&PRODUCT_WITH_DATA, rest)
        }
        Err(why) => {
            console::report("streamtap-app uninstall", &why);
            ExitCode::from(2)
        }
    }
}

/// The arguments for `appkit_uninstall::run` when the command line asks to uninstall: `uninstall`
/// as the first argument, or `--uninstall` anywhere (what the Settings > Apps entry runs).
pub(crate) fn asked(args: &[String]) -> Option<Vec<String>> {
    if args.first().is_some_and(|a| a == "uninstall") {
        return Some(args[1..].to_vec());
    }
    args.iter()
        .any(|a| a == "--uninstall")
        .then(|| args.to_vec())
}

/// The host a native messaging manifest names; `None` when the file cannot be read.
pub(crate) fn manifest_host(manifest: &Path) -> Option<String> {
    let text = std::fs::read_to_string(manifest).ok()?;
    let value: serde_json::Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    value["path"].as_str().map(str::to_owned)
}

/// The first step with `--remove-data`: the cache (which a running copy holds, so it ends here
/// with nothing lost), the keys of the browsers, then the files.
fn remove_data(step: &mut Step<'_>) -> Result<(), String> {
    let folders = DATA.get().ok_or("the folders of the data are not known")?;
    // Again: the question may have waited a while.
    folders.check()?;
    let mut said = Vec::new();
    let done = folders
        .remove_webview(&mut said)
        .and_then(|()| forget(step, Some(folders)))
        .and_then(|()| folders.remove_files(&mut said));
    for what in said {
        step.removed(what);
    }
    if let Some(note) = done? {
        step.kept(note);
    }
    Ok(())
}

fn forget_browsers(step: &mut Step<'_>) -> Result<(), String> {
    forget(step, None)
}

/// Removes the key of each browser whose manifest names a host inside this install, with the
/// manifest; the registration of another copy (a checkout) stays, and is named. One whose manifest
/// goes with `data` goes too, whatever host it names: it would lead nowhere. The `uninstall.ps1` of
/// an earlier release goes here as well: whether it is one is a question the kit does not ask.
fn forget(step: &mut Step<'_>, data: Option<&Folders>) -> Result<(), String> {
    let script = crate::old_script::remove(step.install());
    for file in script.removed {
        step.removed(file);
    }
    for line in script.kept {
        step.kept(line);
    }
    for browser in Browser::ALL {
        let key = browser.key_below_software();
        let Some(manifest) = step.registry_text(&key, "") else {
            continue;
        };
        let name = browser.title();
        let manifest = Path::new(&manifest);
        if data.is_some_and(|folders| folders.holds(manifest)) {
            step.remove_registry_key(&key)?;
            step.removed(format!("the {name} registration"));
            continue;
        }
        match manifest_host(manifest) {
            Some(host) if step.inside(Path::new(&host)) => {
                step.remove_registry_key(&key)?;
                if manifest.is_file() {
                    step.remove_file(manifest)?;
                }
                step.removed(format!("the {name} registration"));
            }
            Some(host) => step.kept(format!(
                "kept the {name} registration (it starts {host}, not this install)"
            )),
            None => step.kept(format!(
                "kept the {name} registration (its manifest {} cannot be read)",
                manifest.display()
            )),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_product_fits_together() {
        assert_eq!(PRODUCT.check(), Ok(()));
        assert_eq!(PRODUCT_WITH_DATA.check(), Ok(()));
    }

    fn split(list: &[&str]) -> Result<(Option<Given>, Vec<String>), String> {
        split_data(list.iter().map(|s| (*s).to_owned()).collect())
    }

    #[test]
    fn data_goes_only_when_the_switch_asks_for_it() {
        let entry = [
            "--uninstall",
            "--start-menu-dir",
            r"C:\menu",
            "--registry-root",
            r"HKCU:\Software\x",
        ];
        let (given, rest) = split(&entry).unwrap();
        assert_eq!(given, None);
        assert_eq!(rest, entry);

        let (given, rest) = split(&["--yes", "--remove-data", "--data-dir", r"C:\data"]).unwrap();
        assert_eq!(given.unwrap().settings.as_deref(), Some(r"C:\data"));
        assert_eq!(rest, ["--yes"]);
        assert_eq!(
            split(&["--remove-data"]).unwrap(),
            (Some(Given::default()), Vec::new())
        );
    }

    #[test]
    fn the_value_of_another_option_is_not_the_switch() {
        for option in VALUED {
            let (given, rest) = split(&[option, "--remove-data"]).unwrap();
            assert_eq!(given, None, "{option}");
            assert_eq!(rest, [option, "--remove-data"]);
        }
    }

    #[test]
    fn a_folder_of_the_data_needs_a_value_and_the_switch() {
        for option in ["--data-dir", "--local-data-dir"] {
            let why = split(&["--remove-data", option]).unwrap_err();
            assert!(why.contains("needs a value"), "{why}");
            let why = split(&[option, r"C:\data"]).unwrap_err();
            assert!(why.contains("only with --remove-data"), "{why}");
        }
    }

    #[test]
    fn uninstall_is_asked_for_as_a_subcommand_or_as_the_flag() {
        let asked =
            |list: &[&str]| super::asked(&list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>());
        assert_eq!(
            asked(&["uninstall", "--yes"]),
            Some(vec!["--yes".to_owned()])
        );
        assert_eq!(asked(&["uninstall"]), Some(Vec::new()));
        assert_eq!(
            asked(&["--uninstall", "--yes"]),
            Some(vec!["--uninstall".to_owned(), "--yes".to_owned()])
        );
        assert_eq!(asked(&["install"]), None);
        assert_eq!(asked(&["--yes", "uninstall"]), None);
    }

    #[test]
    fn the_host_of_a_manifest_is_read_as_the_app_writes_it() {
        let dir = std::env::temp_dir().join(format!(
            "streamtap-uninstall-manifest-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("chrome.json");
        let host = Path::new(r"C:\Apps\streamtap\bin\streamtap-host.exe");
        std::fs::write(&file, crate::registration::manifest_json(host).unwrap()).unwrap();
        assert_eq!(manifest_host(&file).as_deref(), host.to_str());
        // With the mark some editors put before the text.
        std::fs::write(&file, format!("\u{feff}{}", r#"{"path": "C:\\x.exe"}"#)).unwrap();
        assert_eq!(manifest_host(&file).as_deref(), Some(r"C:\x.exe"));
        std::fs::write(&file, "not json").unwrap();
        assert_eq!(manifest_host(&file), None);
        assert_eq!(manifest_host(&dir.join("missing.json")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
