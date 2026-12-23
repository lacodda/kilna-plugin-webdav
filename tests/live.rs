//! The plugin run as kilna runs it, against a real WebDAV server.
//!
//! Left out of an ordinary `cargo test`; run with a server named by the environment:
//!
//! ```sh
//! KILNA_WEBDAV_ADDRESS=http://127.0.0.1:28080/dav KILNA_WEBDAV_USER=… \
//! KILNA_WEBDAV_PASSWORD=… cargo test --test live -- --ignored
//! ```
//!
//! Everything it writes goes under one folder of its own, and is taken away.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

fn told(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} names the server to run against"))
}

/// One call, answered: what stdout says.
fn run_with(command: &str, subject: &Value, more: &Value) -> Value {
    let mut settings = json!({
        "address": told("KILNA_WEBDAV_ADDRESS"),
        "user": told("KILNA_WEBDAV_USER"),
        "password": told("KILNA_WEBDAV_PASSWORD"),
    });
    settings
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    let mut plugin = Command::new(env!("CARGO_BIN_EXE_kilna-plugin-webdav"))
        .arg("run")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let call = json!({
        "command": command, "target": "storage", "subject": subject,
        "settings": settings, "language": "en",
    });
    plugin
        .stdin
        .take()
        .unwrap()
        .write_all(call.to_string().as_bytes())
        .unwrap();
    let output = plugin.wait_with_output().unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}

/// One call that has to do, and the entries it answers with.
fn run(command: &str, subject: &Value) -> Value {
    let answer = run_with(command, subject, &json!({}));
    assert_eq!(answer.get("error"), None, "{command} {subject}");
    answer.get("entries").cloned().unwrap_or(json!([]))
}

#[test]
#[ignore = "needs a WebDAV server"]
fn a_file_goes_up_moves_and_comes_back_as_it_was() {
    let top = format!("/kilna live {}", std::process::id());
    let dir = tempfile::tempdir().unwrap();
    // A name in two scripts with the signs a URL is touchy about; and
    // more bytes than one read of the disk gives.
    let name = "Ночь + 1 & 100% (ä).wav";
    let small = vec![7_u8; 1000];
    let large: Vec<u8> = (0..40_000_000_u32)
        .map(|at| u8::try_from((at ^ (at >> 11)) & 0xff).unwrap())
        .collect();
    for (step, body) in [("small", &small), ("large", &large)] {
        let local = dir.path().join(step);
        std::fs::write(&local, body).unwrap();
        let at = |folder: &str| format!("{top}/{step}/{folder}/{name}");
        let entry = |path: String| json!([{ "path": path, "size": body.len() }]);

        let put = json!({ "local": local, "remote": at("v1"), "size": body.len() });
        assert_eq!(run("put", &put), entry(at("v1")));
        assert_eq!(run("put", &put), entry(at("v1")), "asked again");
        assert_eq!(run("stat", &json!({ "remote": at("v1") })), entry(at("v1")));

        let moved = json!({ "from": at("v1"), "to": at("v1/old") });
        assert_eq!(run("move", &moved), entry(at("v1/old")));
        assert_eq!(run("stat", &json!({ "remote": at("v1") })), json!([]));

        let back = dir.path().join(format!("{step}.part"));
        run(
            "get",
            &json!({ "remote": at("v1/old"), "local": back, "size": body.len() }),
        );
        assert!(
            std::fs::read(&back).unwrap() == *body,
            "{step} came back other"
        );
    }
    let listed = run("list", &json!({ "remote": top }));
    let mut files: Vec<&str> = listed
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry.get("folder").is_none())
        .map(|entry| entry["path"].as_str().unwrap())
        .collect();
    files.sort_unstable();
    assert_eq!(
        files,
        [
            format!("{top}/large/v1/old/{name}"),
            format!("{top}/small/v1/old/{name}")
        ]
    );
    for file in &files {
        run("remove", &json!({ "remote": file }));
    }
    for step in ["small", "large"] {
        let folder = format!("{top}/{step}/v1/old");
        let gone = run("prune", &json!({ "remote": folder, "above": "/" }));
        // The last of them leaves the top itself empty.
        let count = if step == "small" { 3 } else { 4 };
        assert_eq!(gone.as_array().unwrap().len(), count);
    }
    assert_eq!(run("stat", &json!({ "remote": top })), json!([]));
}

#[test]
#[ignore = "needs a WebDAV server"]
fn a_wrong_password_and_a_wrong_address_are_said_in_words() {
    let subject = json!({ "remote": "/" });
    let said = |more: Value| {
        let answer = run_with("list", &subject, &more);
        format!("{} {}", answer["stop"], answer["error"])
    };
    let refused = said(json!({ "password": "another" }));
    assert!(refused.contains("does not take the user name"), "{refused}");
    assert!(refused.contains("signed_out"), "{refused}");
    let silent = said(json!({ "address": "http://127.0.0.1:9" }));
    assert!(silent.contains("does not answer"), "{silent}");
    assert!(silent.contains("unreachable"), "{silent}");
}
