//! A small program that uses the capture API (`docs/API.md`): it pairs once, lists what is there and prints the events.
//!
//! ```text
//! cargo run -p streamtap-testkit --example capture_client -- <config directory of the app> <file for the pairing>
//! ```
//!
//! The first run asks the user in the app (Connect browser); the pairing is then kept in the file, which holds a
//! secret: keep it where only you can read it.

use std::path::Path;
use std::time::Duration;
use std::{env, fs, io};

use serde_json::{json, Value};
use streamtap_testkit::api::{pair, Client, Endpoint, Pairing};

fn stored(file: &Path) -> Option<Pairing> {
    let value: Value = serde_json::from_str(&fs::read_to_string(file).ok()?).ok()?;
    Some(Pairing {
        client: value["client"].as_str()?.to_owned(),
        token: value["token"].as_str()?.to_owned(),
    })
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [dir, file] = args.as_slice() else {
        eprintln!("usage: capture_client <config directory of the app> <file for the pairing>");
        std::process::exit(2);
    };
    let at = Endpoint::read(Path::new(dir))?;
    let file = Path::new(file);
    let pairing = if let Some(known) = stored(file) {
        known
    } else {
        println!("asking to be paired: answer in the app");
        let new = pair(&at, "capture_client")?;
        fs::write(
            file,
            json!({ "client": new.client, "token": new.token }).to_string(),
        )?;
        new
    };
    let mut client = Client::connect(&at, &pairing)?;
    println!("connected: {}", client.app["app"]);
    for request in [
        json!({ "t": "sessions" }),
        json!({ "t": "captures" }),
        json!({ "t": "subscribe" }),
    ] {
        println!("{}", client.ask(request)?);
    }
    client.wait(Duration::from_hours(24))?;
    loop {
        println!("{}", client.event()?);
    }
}
