//! kilna-plugin-webdav: keeps a kilna space's files on a WebDAV server.
//!
//! A kilna storage plugin: an executable named `kilna-plugin-*`, run once
//! per call. `--manifest` names the service and what can be set; `run` reads
//! one storage command from stdin - `put`, `get`, `list`, `stat`, `remove`,
//! `cancel`, `move` or `prune` - does it over WebDAV, and answers on
//! stdout with what the server holds. The plugin keeps no state of its own:
//! kilna hands it the sign-in with every call.

mod dav;
mod http;
mod protocol;
mod storage;
mod words;

#[cfg(test)]
mod fake;

use std::io::Read;
use std::process::ExitCode;

use protocol::{Invocation, Outcome};
use words::Words;

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--manifest") => {
            println!("{}", protocol::manifest());
            ExitCode::SUCCESS
        }
        Some("run") => match serde_json::to_string(&run()) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(cause) => {
                eprintln!("could not write the outcome: {cause}");
                ExitCode::FAILURE
            }
        },
        Some("--version") => {
            println!("kilna-plugin-webdav {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "kilna-plugin-webdav {}: a kilna plugin. kilna runs it as `--manifest` and `run`.",
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::from(2)
        }
    }
}

/// One call: read, do, answer. A failure is answered as `error`, in words a
/// person can act on, rather than as a crash.
fn run() -> Outcome {
    let mut input = String::new();
    if let Err(cause) = std::io::stdin().read_to_string(&mut input) {
        return Outcome::failed(format!("could not read the invocation: {cause}"));
    }
    let invocation: Invocation = match serde_json::from_str(&input) {
        Ok(invocation) => invocation,
        Err(cause) => return Outcome::failed(format!("could not read the invocation: {cause}")),
    };
    let words = Words::of(invocation.language.as_deref());
    if invocation.target.as_deref() != Some("storage") {
        return Outcome::failed(words.unknown(&invocation.command));
    }
    dav::Place::read(&invocation.settings)
        .map_err(|unset| protocol::Fault::of_settings(words.unset(&unset)))
        .and_then(|place| {
            let mut server = dav::Server::new(place, Box::new(http::Web::new()));
            storage::answer(&mut server, words, &invocation.command, &invocation.subject)
        })
        .map_or_else(Outcome::failed, Outcome::entries)
}
