//! `streamtap-app --check-start`: the program answers in one line `appkit-check-start/1` without a window, reads its
//! configuration from the folder it is given and writes nothing there; wrong usage is exit 2.

use std::path::Path;
use std::process::Command;

fn ask(dir: &Path, extra: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_streamtap-app"))
        .arg("--check-start")
        .args(extra)
        .env("STREAMTAP_APP_DIR", dir)
        .output()
        .expect("the app runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "streamtap-cli-check-start-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn check_start_answers_in_one_line_without_a_window() {
    let dir = folder("fresh");
    let (code, out, err) = ask(&dir, &[]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 1, "one line: {out}{err}");
    let v: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(v["schema"], "appkit-check-start/1");
    assert_eq!(v["proves"], "no window");
    let names: Vec<&str> = v["checks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["config", "assets", "sink", "webview2"]);
    assert_eq!(v["checks"][0]["ok"], true, "a first start: {}", lines[0]);
    assert_eq!(
        v["checks"][1]["ok"], true,
        "the page is embedded: {}",
        lines[0]
    );
    // the sink is a program of the workspace: green where it is built beside the app
    assert_eq!(code, i32::from(v["ok"] != true), "{}", lines[0]);
    assert!(
        std::fs::read_dir(&dir).unwrap().next().is_none(),
        "the check wrote nothing into the config folder"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_broken_config_is_red() {
    let dir = folder("broken");
    std::fs::write(dir.join("config.json"), "{ not json").unwrap();
    let (code, out, _) = ask(&dir, &[]);
    let v: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(code, 1, "{out}");
    assert_eq!(v["checks"][0]["ok"], false, "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn check_start_with_other_arguments_is_wrong_usage() {
    let dir = folder("usage");
    let (code, out, err) = ask(&dir, &["--verbose"]);
    assert_eq!(code, 2, "{out}{err}");
    assert!(out.is_empty(), "{out}");
    assert!(err.contains("--verbose"), "{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}
