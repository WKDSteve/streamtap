//! Whether the app runs inside a packaged (MSIX) app's container.
//!
//! Windows keeps what a packaged app and the programs it starts create below `AppData`, and write into `HKCU`, in a
//! private store of that package. A browser outside sees neither the host's registration nor `bridge.json`, while the
//! app itself reads "registered". Nothing in the environment says so: a marker file is written into `%APPDATA%` and
//! looked for in the stores of the packages. The idea is appkit's (`appkit-hub`, `private_storage_of`), whose module is
//! private to its crate; here only the roaming folder itself is asked for, which spares taking paths apart.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The name of the package this program runs in; none outside one, and none when it cannot be told (a missing folder,
/// a marker that cannot be written): a warning needs evidence.
pub(crate) fn package() -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let folder = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    package_in(
        Path::new(&folder("LOCALAPPDATA")?),
        Path::new(&folder("APPDATA")?),
    )
}

/// [`package`] for these two folders. The marker's name is new each time, so one that a killed run left in a store
/// says nothing about this one.
fn package_in(local: &Path, roaming: &Path) -> Option<String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!(".streamtap-probe-{}-{now}", std::process::id());
    probe(local, roaming, &name)
}

/// Writes the marker `name` into `roaming`, looks for it in the stores below `local` and removes it.
fn probe(local: &Path, roaming: &Path, name: &str) -> Option<String> {
    let marker = roaming.join(name);
    std::fs::File::create_new(&marker).ok()?;
    let found = holder(local, name);
    let _ = std::fs::remove_file(&marker);
    found
}

/// The package whose roaming store holds `name`.
fn holder(local: &Path, name: &str) -> Option<String> {
    std::fs::read_dir(local.join("Packages"))
        .ok()?
        .flatten()
        .find(|package| {
            let store = package.path().join("LocalCache").join("Roaming");
            store.join(name).is_file()
        })
        .map(|package| package.file_name().to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Folders {
        base: PathBuf,
        local: PathBuf,
        roaming: PathBuf,
    }

    impl Folders {
        fn new(name: &str) -> Self {
            let base = std::env::temp_dir()
                .join(format!("streamtap-container-{}-{name}", std::process::id()));
            let (local, roaming) = (base.join("Local"), base.join("Roaming"));
            std::fs::create_dir_all(&local).unwrap();
            std::fs::create_dir_all(&roaming).unwrap();
            Self {
                base,
                local,
                roaming,
            }
        }

        /// The store `kind` of `package`, made.
        fn store(&self, package: &str, kind: &str) -> PathBuf {
            let store = self
                .local
                .join("Packages")
                .join(package)
                .join("LocalCache")
                .join(kind);
            std::fs::create_dir_all(&store).unwrap();
            store
        }

        fn left_behind(&self) -> usize {
            std::fs::read_dir(&self.roaming).unwrap().count()
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    #[test]
    fn a_marker_in_the_store_of_a_package_names_it() {
        let f = Folders::new("found");
        f.store("Other_pkg", "Roaming");
        std::fs::write(f.store("Some_pkg", "Roaming").join("marker"), b"").unwrap();
        let found = probe(&f.local, &f.roaming, "marker");
        assert_eq!(found.as_deref(), Some("Some_pkg"));
        assert_eq!(f.left_behind(), 0, "the marker is removed");
    }

    #[test]
    fn a_normal_start_is_no_container() {
        let f = Folders::new("normal");
        assert_eq!(package_in(&f.local, &f.roaming), None, "no packages at all");
        // Packages are installed; one holds a marker of an earlier run, and another kind of store holds this one's.
        let old = f.store("Some_pkg", "Roaming");
        std::fs::write(old.join(".streamtap-probe-1-1"), b"").unwrap();
        std::fs::write(f.store("Other_pkg", "Local").join("marker"), b"").unwrap();
        assert_eq!(package_in(&f.local, &f.roaming), None);
        assert_eq!(probe(&f.local, &f.roaming, "marker"), None);
        assert_eq!(f.left_behind(), 0, "no marker stays");
    }

    #[test]
    fn a_marker_that_cannot_be_written_warns_of_nothing() {
        let f = Folders::new("unwritable");
        std::fs::write(f.store("Some_pkg", "Roaming").join("marker"), b"").unwrap();
        assert_eq!(probe(&f.local, &f.base.join("missing"), "marker"), None);
        // A file of that name is not the app's: it stays as it is.
        std::fs::write(f.roaming.join("marker"), b"theirs").unwrap();
        assert_eq!(probe(&f.local, &f.roaming, "marker"), None);
        assert_eq!(std::fs::read(f.roaming.join("marker")).unwrap(), b"theirs");
    }

    /// The real thing: run it once from a program of a packaged app and once from a normal terminal.
    #[test]
    #[ignore = "its answer depends on where it is started"]
    fn where_this_test_runs() {
        println!("package: {:?}", package());
    }
}
