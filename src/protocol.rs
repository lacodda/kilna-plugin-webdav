//! What kilna hands the plugin, and what the plugin hands back.
//!
//! kilna's plugin protocol 1: `--manifest` prints what the plugin offers,
//! `run` reads one invocation from stdin and prints one outcome to stdout.
//! A manifest that names a storage service is asked to `put`, `get`, `list`,
//! `stat`, `remove` and `cancel`, each with `"target": "storage"`; what the
//! cloud holds comes back as `entries`. This plugin offers two more: `move`
//! (kilna v0.257) and `prune` (kilna v1.25), which takes away the folders a
//! move left empty.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The protocol this plugin speaks.
pub const PROTOCOL_VERSION: u32 = 1;

/// The service this plugin keeps files in, as kilna names it.
pub const SERVICE: &str = "WebDAV";

/// The storage commands it answers beyond the ones every storage plugin
/// answers.
pub const OFFERS: [&str; 2] = ["move", "prune"];

/// What `--manifest` prints.
pub fn manifest() -> Value {
    json!({
        "protocol_version": PROTOCOL_VERSION,
        "name": "WebDAV",
        "version": env!("CARGO_PKG_VERSION"),
        "repository": env!("CARGO_PKG_REPOSITORY"),
        "description": "Keeps the space's files on a WebDAV server: Nextcloud, ownCloud, Yandex Disk, a NAS, or a server of your own.",
        "descriptions": {
            "ru": "Хранит файлы пространства на сервере WebDAV: Nextcloud, ownCloud, Яндекс Диск, домашнее хранилище или свой сервер."
        },
        "storage": { "service": SERVICE, "offers": OFFERS },
        "settings": [
            {
                "key": "address",
                "type": "text",
                "default": "",
                "label": "Address",
                "labels": { "ru": "Адрес" },
                "description": "The WebDAV address the service gives, such as webdav.yandex.ru or cloud.example/remote.php/dav/files/name. Without http:// it is asked over https.",
                "descriptions": {
                    "ru": "Адрес WebDAV, который даёт сервис, например webdav.yandex.ru или cloud.example/remote.php/dav/files/name. Без http:// запросы идут по https."
                },
            },
            {
                "key": "user",
                "type": "text",
                "default": "",
                "label": "User name",
                "labels": { "ru": "Имя пользователя" },
            },
            {
                "key": "password",
                "type": "text",
                "secret": true,
                "label": "App password",
                "labels": { "ru": "Пароль приложения" },
                "description": "One made for kilna in the service's settings, not the account's own. Kept on this machine only, never in the space.",
                "descriptions": {
                    "ru": "Созданный для kilna в настройках сервиса, а не пароль от аккаунта. Хранится только на этом компьютере, не в пространстве."
                },
            },
        ],
        "commands": [],
    })
}

/// One call, as kilna hands it.
#[derive(Debug, Deserialize)]
pub struct Invocation {
    pub command: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub subject: Value,
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// The base of the window's language tag: `en`, `ru`.
    #[serde(default)]
    pub language: Option<String>,
}

/// A file or a folder the cloud holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Its whole path in the cloud, from `/`.
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub folder: bool,
}

impl Entry {
    pub fn file(path: impl Into<String>, size: u64) -> Self {
        Self {
            path: path.into(),
            size: Some(size),
            folder: false,
        }
    }

    pub fn folder(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            size: None,
            folder: true,
        }
    }
}

/// Why a call did not do, said to a person - and to kilna, when no other
/// call would do either until something is put right.
#[derive(Debug, PartialEq, Eq)]
pub struct Fault {
    pub said: String,
    pub stop: Option<Stop>,
}

/// What stops every call and not this one alone (kilna v1.27): kilna then
/// rests its queue, and tries again by itself, rather than fail each file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// The settings do not open the storage: a key, a password, an address.
    SignedOut,
    /// There is no room left.
    Quota,
    /// Nothing answers.
    Unreachable,
}

impl Fault {
    /// A fault of the settings, not of the file.
    pub fn of_settings(said: String) -> Self {
        Self {
            said,
            stop: Some(Stop::SignedOut),
        }
    }
}

impl From<String> for Fault {
    fn from(said: String) -> Self {
        Self { said, stop: None }
    }
}

/// What the plugin answers.
#[derive(Debug, Default, Serialize)]
pub struct Outcome {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop: Option<Stop>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<Entry>,
}

impl Outcome {
    pub fn entries(entries: Vec<Entry>) -> Self {
        Self {
            entries,
            ..Self::default()
        }
    }

    pub fn failed(fault: impl Into<Fault>) -> Self {
        let Fault { said, stop } = fault.into();
        Self {
            error: Some(said),
            stop,
            entries: Vec::new(),
        }
    }
}

/// Say how far along a transfer is, on stderr, as kilna reads it.
pub fn progress(share: f64, message: &str) {
    eprintln!(
        "{}",
        json!({ "progress": share.clamp(0.0, 1.0), "message": message })
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_manifest_names_its_service_and_keeps_the_password_secret() {
        let manifest = manifest();
        assert_eq!(manifest["protocol_version"], 1);
        assert_eq!(manifest["storage"]["service"], "WebDAV");
        assert_eq!(manifest["storage"]["offers"], json!(["move", "prune"]));
        assert_eq!(manifest["commands"], json!([]));
        let secret: Vec<&str> = manifest["settings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|setting| setting["secret"] == true)
            .map(|setting| setting["key"].as_str().unwrap())
            .collect();
        assert_eq!(secret, ["password"]);
    }

    #[test]
    fn an_answer_says_only_what_it_has() {
        let said = serde_json::to_value(Outcome::entries(vec![
            Entry::file("/kilna/a.wav", 3),
            Entry::folder("/kilna/b"),
        ]))
        .unwrap();
        assert_eq!(
            said,
            json!({ "entries": [
                { "path": "/kilna/a.wav", "size": 3 },
                { "path": "/kilna/b", "folder": true },
            ]})
        );
        assert_eq!(serde_json::to_value(Outcome::default()).unwrap(), json!({}));
        assert_eq!(
            serde_json::to_value(Outcome::failed("no".to_owned())).unwrap(),
            json!({ "error": "no" })
        );
        assert_eq!(
            serde_json::to_value(Outcome::failed(Fault::of_settings("no".into()))).unwrap(),
            json!({ "error": "no", "stop": "signed_out" })
        );
    }
}
