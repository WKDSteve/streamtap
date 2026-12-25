//! The `uninstall.ps1` an earlier release left in the install folder. The program removes itself now, so
//! the script goes with the next install and with the uninstall, but only when it is a text a release
//! had: a file of this name that somebody wrote or changed is theirs.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use sha2::{Digest as _, Sha256};

/// The SHA-256 of every `scripts/uninstall.ps1` that was on `main` while the zip carried it (without
/// carriage returns, so a checkout with other line ends counts too), oldest first. No more are added:
/// no release ships the script any longer.
const SHIPPED: [&str; 9] = [
    "8215614428578f096aef27f5422bc41a5cc79a7d1f542c222489a1c31dbc27e9",
    "95866f24e8c3a7644124f35cbb81baced95107594c2ba4314e9b6fd7ac44a198",
    "ac58035058b9b23e496709d72faad97a48f6e1075ba19f79744e523eca67e9a2",
    "fe8dc4b8a5c134ea94bde692271b0069275166f56263e0dcaeb9b7850e37d9fc",
    "6e0a0b6c6e928267ac698f85688f32145e373bef2a643cffc17d4e2d8b177465",
    "a9e9b3c1fa1612e0c1066a85e2147e7358c79635a9423d2715578f4d2ec9c686",
    "344d032ccad2a1ca73adf4836bb4cbec52a780c574a6e09cee2594311e3ee0e4",
    "ea160da0c4ddf14d9e63d09730bbf7e34ac5e2510f549b2fe94aa1506af3709b",
    "c3b3eeb563153f6003ec817b6ac6e606772f43385a5591d3a21f582455a699b9",
];

/// What became of the script.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// The files that went.
    pub(crate) removed: Vec<String>,
    /// Whole lines about files that stay.
    pub(crate) kept: Vec<String>,
}

/// Removes the script, and the `.new` and `.old` of an install that was cut short, from `install`.
pub(crate) fn remove(install: &Path) -> Outcome {
    remove_known(install, &SHIPPED)
}

fn remove_known(install: &Path, known: &[&str]) -> Outcome {
    let mut outcome = Outcome::default();
    for name in ["uninstall.ps1", "uninstall.ps1.new", "uninstall.ps1.old"] {
        let file = install.join(name);
        // No link: what it leads to is not a file of the install.
        if !fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file()) {
            continue;
        }
        let shipped = fs::read(&file).is_ok_and(|text| known.contains(&digest(&text).as_str()));
        let why = if shipped {
            match fs::remove_file(&file) {
                Ok(()) => {
                    outcome.removed.push(file.display().to_string());
                    continue;
                }
                Err(e) => e.to_string(),
            }
        } else {
            "its text is not one a release had; streamtap no longer uses it".to_owned()
        };
        outcome
            .kept
            .push(format!("kept {} ({why})", file.display()));
    }
    outcome
}

fn digest(text: &[u8]) -> String {
    let text: Vec<u8> = text.iter().copied().filter(|b| *b != b'\r').collect();
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(&text) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_script_a_release_had_goes() {
        let dir = std::env::temp_dir().join(format!("streamtap-old-script-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let known = digest(b"line one\nline two\n");
        let known = [known.as_str()];
        assert_eq!(remove_known(&dir, &known), Outcome::default());

        let file = dir.join("uninstall.ps1");
        for text in ["line one\nline two\n", "line one\r\nline two\r\n"] {
            fs::write(&file, text).unwrap();
            fs::write(dir.join("uninstall.ps1.old"), text).unwrap();
            let outcome = remove_known(&dir, &known);
            assert_eq!(outcome.removed.len(), 2, "{outcome:?}");
            assert_eq!(outcome.kept, Vec::<String>::new());
            assert!(!file.exists());
        }

        fs::write(&file, "line one\nmy line\n").unwrap();
        let outcome = remove_known(&dir, &known);
        assert_eq!(outcome.removed, Vec::<String>::new());
        assert!(outcome.kept[0].contains("not one a release had"));
        assert!(file.is_file());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_list_holds_checksums() {
        assert_eq!(
            digest(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        for sum in SHIPPED {
            assert!(
                sum.len() == 64
                    && sum
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "{sum}"
            );
        }
    }
}
