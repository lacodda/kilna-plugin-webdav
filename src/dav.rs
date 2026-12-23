//! A WebDAV server, and the few calls the plugin makes of it.
//!
//! Paths go in and come out as kilna writes them: from `/`, below the
//! address the person set, no `/` at the end.

use std::path::Path;
use std::time::Duration;

use base64::Engine;
use serde_json::{Map, Value};

use crate::http::{Body, Following, Request, Response, Silence, Sink, Transport};
use crate::protocol::Stop;

/// How many times a call is made before its failure is the answer.
const TRIES: u32 = 5;

const ASKED: &str = r#"<?xml version="1.0" encoding="utf-8"?><propfind xmlns="DAV:"><prop><resourcetype/><getcontentlength/><getetag/></prop></propfind>"#;

/// Where the files go, as the settings say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    scheme: &'static str,
    host: String,
    /// The path of the address, encoded, with no `/` at its end.
    base: String,
    /// The `Authorization` header.
    sign_in: String,
}

impl Place {
    /// The place the settings name, or the keys of the ones left empty.
    pub fn read(settings: &Map<String, Value>) -> Result<Self, Vec<&'static str>> {
        let text = |key: &str| {
            settings
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
        };
        let unset: Vec<&'static str> = ["address", "user", "password"]
            .into_iter()
            .filter(|key| text(key).is_empty())
            .collect();
        if !unset.is_empty() {
            return Err(unset);
        }
        let address = text("address");
        let (scheme, rest) = match address.split_once("://") {
            // `dav://` is how file managers write the plain one.
            Some((scheme, rest))
                if ["http", "dav"]
                    .iter()
                    .any(|one| scheme.eq_ignore_ascii_case(one)) =>
            {
                ("http", rest)
            }
            Some((_, rest)) => ("https", rest),
            None => ("https", address),
        };
        let (host, base) = rest.split_once('/').unwrap_or((rest, ""));
        let base = base.trim_matches('/');
        // Copied from a browser it is in percents already; written by hand
        // it is not.
        let base = if decoded(base) == base {
            encode(base)
        } else {
            base.to_owned()
        };
        let sign_in = base64::engine::general_purpose::STANDARD.encode(format!(
            "{}:{}",
            text("user"),
            text("password")
        ));
        Ok(Self {
            scheme,
            host: host.to_owned(),
            base: if base.is_empty() {
                base
            } else {
                format!("/{base}")
            },
            sign_in: format!("Basic {sign_in}"),
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    fn url(&self, path: &str, folder: bool) -> String {
        let path = encode(path.trim_matches('/'));
        let end = if folder && !path.is_empty() { "/" } else { "" };
        format!("{}://{}{}/{path}{end}", self.scheme, self.host, self.base)
    }

    /// The path an answer's `href` names: a whole address, or one from the
    /// top of the host.
    fn path_of(&self, href: &str) -> Option<String> {
        let from_top = match href.split_once("://") {
            Some((_, rest)) => rest.find('/').map_or("/", |cut| &rest[cut..]),
            None => href,
        };
        let path = decoded(from_top);
        let below = path.strip_prefix(&decoded(&self.base))?;
        if !below.is_empty() && !below.starts_with('/') {
            return None;
        }
        Some(format!("/{}", below.trim_matches('/')))
    }
}

/// A path as a URL holds it: everything but letters, digits, `-._~` and `/`
/// in percents.
fn encode(text: &str) -> String {
    use std::fmt::Write;
    text.bytes().fold(String::new(), |mut out, byte| {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                out.push(byte as char);
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
        out
    })
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let hex = |at: usize| {
        bytes
            .get(at)
            .and_then(|byte| (*byte as char).to_digit(16))
            .and_then(|digit| u8::try_from(digit).ok())
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if let (b'%', Some(high), Some(low)) = (bytes[at], hex(at + 1), hex(at + 2)) {
            out.push(high * 16 + low);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Why a call failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The server refused, with a status and at times a word.
    Refused { status: u16, message: String },
    /// The server sends to another address.
    Elsewhere(String),
    /// No answer came.
    Unreachable(String),
    /// The disk did not take what came down, or did not give what goes up.
    Disk(String),
    /// A whole file came where the rest of one was asked for.
    NoParts,
    /// The answer is none a WebDAV server gives.
    Unreadable,
}

impl Failure {
    /// Whether this would meet every file alike.
    pub fn stop(&self) -> Option<Stop> {
        match self {
            Self::Unreachable(_) => Some(Stop::Unreachable),
            Self::Elsewhere(_) | Self::Unreadable => Some(Stop::SignedOut),
            Self::Refused { status, .. } => match status {
                401 | 405 | 501 => Some(Stop::SignedOut),
                507 => Some(Stop::Quota),
                429 | 502..=504 => Some(Stop::Unreachable),
                _ => None,
            },
            Self::Disk(_) | Self::NoParts => None,
        }
    }

    fn of(response: &Response) -> Self {
        if (300..400).contains(&response.status)
            && let Some(to) = response.header("location")
        {
            return Self::Elsewhere(to.to_owned());
        }
        let body = String::from_utf8_lossy(&response.body);
        let message = roxmltree::Document::parse(&body)
            .ok()
            .and_then(|document| {
                document
                    .descendants()
                    .find(|node| node.tag_name().name() == "message")
                    .and_then(|node| node.text().map(|text| text.trim().to_owned()))
            })
            .unwrap_or_default();
        Self::Refused {
            status: response.status,
            message,
        }
    }

    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Refused { status, .. } => Some(*status),
            _ => None,
        }
    }
}

impl From<Silence> for Failure {
    fn from(silence: Silence) -> Self {
        match silence {
            Silence::Web(cause) => Self::Unreachable(cause),
            Silence::Disk(cause) => Self::Disk(cause),
        }
    }
}

/// What the server says of one file or folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thing {
    pub path: String,
    pub folder: bool,
    pub size: u64,
    pub etag: Option<String>,
}

/// What is told of a body going up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// A try begins, from the first byte.
    Again,
    Bytes(usize),
}

/// A server, reached through a transport.
pub struct Server {
    place: Place,
    transport: Box<dyn Transport>,
    /// How long the second try waits; each one after it twice as long.
    pause: Duration,
}

impl Server {
    pub fn new(place: Place, transport: Box<dyn Transport>) -> Self {
        Self {
            place,
            transport,
            pause: Duration::from_secs(1),
        }
    }

    /// The same, never waiting between tries: a test's.
    #[cfg(test)]
    pub fn hurried(place: Place, transport: Box<dyn Transport>) -> Self {
        Self {
            pause: Duration::ZERO,
            ..Self::new(place, transport)
        }
    }

    pub fn place(&self) -> &Place {
        &self.place
    }

    /// Wait before the try after `tries` of them; `false` when there were
    /// enough.
    pub fn wait(&self, tries: u32) -> bool {
        if tries >= TRIES {
            return false;
        }
        std::thread::sleep(self.pause * 2u32.pow(tries.saturating_sub(1)));
        true
    }

    fn request(&self, method: &'static str, url: String, headers: &[(&str, &str)]) -> Request {
        let mut request = Request {
            method,
            url,
            headers: vec![("authorization".into(), self.place.sign_in.clone())],
            body: Body::None,
        };
        request.headers.extend(
            headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
        );
        request
    }

    /// Make a call and read its answer, whatever its status: made again when
    /// the server was busy or let go.
    fn ask(&mut self, request: &Request, sent: &mut dyn FnMut(Sent)) -> Result<Response, Failure> {
        let mut tries = 0;
        loop {
            tries += 1;
            sent(Sent::Again);
            let answer = self.transport.send(
                request,
                &mut Following {
                    sent: &mut |bytes| sent(Sent::Bytes(bytes)),
                    into: None,
                },
            );
            match answer {
                Ok(response) if !is_busy(response.status) => return Ok(response),
                Err(silence @ Silence::Disk(_)) => return Err(silence.into()),
                answer => {
                    if !self.wait(tries) {
                        return Ok(answer?);
                    }
                }
            }
        }
    }

    fn quietly(&mut self, request: &Request) -> Result<Response, Failure> {
        self.ask(request, &mut |_| {})
    }

    /// What is at `path`, and in it when it is a folder and `within`. None
    /// when nothing is.
    fn look(&mut self, path: &str, within: bool) -> Result<Option<Vec<Thing>>, Failure> {
        let depth = if within { "1" } else { "0" };
        let headers = [("depth", depth), ("content-type", "application/xml")];
        let mut request = self.request("PROPFIND", self.place.url(path, within), &headers);
        request.body = Body::Text(ASKED);
        let mut response = self.quietly(&request)?;
        // Some servers take a folder's name only with a `/` at its end.
        let slashed = self.place.url(path, true);
        if !within
            && matches!(response.status, 301 | 302 | 307 | 308)
            && response
                .header("location")
                .is_some_and(|to| slashed.ends_with(to) || to == slashed)
        {
            request.url = slashed;
            response = self.quietly(&request)?;
        }
        if response.status == 404 {
            return Ok(None);
        }
        if response.status != 207 {
            return Err(if response.is_ok() {
                Failure::Unreadable
            } else {
                Failure::of(&response)
            });
        }
        self.things(&response.body).map(Some)
    }

    /// The things a `PROPFIND` is answered with.
    fn things(&self, body: &[u8]) -> Result<Vec<Thing>, Failure> {
        let body = String::from_utf8_lossy(body);
        let document = roxmltree::Document::parse(&body).map_err(|_| Failure::Unreadable)?;
        let named = |node: roxmltree::Node<'_, '_>, name: &str| node.tag_name().name() == name;
        document
            .descendants()
            .filter(|node| named(*node, "response"))
            .map(|response| {
                let found = |name: &str| {
                    response
                        .descendants()
                        .find(|node| named(*node, name))
                        .and_then(|node| node.text())
                        .map(str::trim)
                };
                let folder = response.descendants().any(|node| {
                    named(node, "collection")
                        && node
                            .parent()
                            .is_some_and(|parent| named(parent, "resourcetype"))
                });
                Ok(Thing {
                    path: found("href")
                        .and_then(|href| self.place.path_of(href))
                        .ok_or(Failure::Unreadable)?,
                    folder,
                    // A file whose size the server does not say is one
                    // nothing can be checked by.
                    size: match found("getcontentlength").map(str::parse) {
                        Some(Ok(size)) => size,
                        _ if folder => 0,
                        _ => return Err(Failure::Unreadable),
                    },
                    etag: found("getetag").map(str::to_owned),
                })
            })
            .collect()
    }

    /// What is at `path`, when something is.
    pub fn stat(&mut self, path: &str) -> Result<Option<Thing>, Failure> {
        let there = self.look(path, false)?;
        Ok(there.and_then(|things| things.into_iter().next()))
    }

    /// What the folder `path` holds, itself left out; none when there is no
    /// such folder.
    pub fn within(&mut self, path: &str) -> Result<Option<Vec<Thing>>, Failure> {
        let own = format!("/{}", path.trim_matches('/'));
        let there = self.look(path, true)?;
        Ok(there.map(|things| {
            things
                .into_iter()
                .filter(|thing| thing.path != own)
                .collect()
        }))
    }

    /// Make the folder `path`, and each one over it that is not there.
    pub fn make_folder(&mut self, path: &str) -> Result<(), Failure> {
        let path = path.trim_matches('/');
        if path.is_empty() {
            return Ok(());
        }
        let request = self.request("MKCOL", self.place.url(path, true), &[]);
        let mut response = self.quietly(&request)?;
        // 409 is the one over it missing. Some answer 404 instead.
        if matches!(response.status, 404 | 409)
            && let Some((over, _)) = path.rsplit_once('/')
        {
            self.make_folder(over)?;
            response = self.quietly(&request)?;
        }
        // 405: there already.
        if response.is_ok() || response.status == 405 {
            return Ok(());
        }
        Err(Failure::of(&response))
    }

    /// Write the first `size` bytes of `local` to `path`, over what is there.
    pub fn put(
        &mut self,
        local: &Path,
        size: u64,
        path: &str,
        sent: &mut dyn FnMut(Sent),
    ) -> Result<(), Failure> {
        let headers = [("content-type", "application/octet-stream")];
        let mut request = self.request("PUT", self.place.url(path, false), &headers);
        request.body = Body::File {
            path: local.to_owned(),
            size,
        };
        let response = self.ask(&request, sent)?;
        if response.is_ok() {
            Ok(())
        } else {
            Err(Failure::of(&response))
        }
    }

    /// Read `path` from byte `from` on into `into`, in one try: what came
    /// down stays, and the caller asks for the rest. The rest only of the
    /// file `etag` names, when it names one.
    pub fn read(
        &mut self,
        path: &str,
        from: u64,
        etag: Option<&str>,
        into: Sink<'_>,
    ) -> Result<(), Failure> {
        let mut request = self.request("GET", self.place.url(path, false), &[]);
        if from > 0 {
            request
                .headers
                .push(("range".to_owned(), format!("bytes={from}-")));
            // A weak tag holds for no range.
            if let Some(etag) = etag.filter(|etag| !etag.starts_with("W/")) {
                request.headers.push(("if-range".into(), etag.to_owned()));
            }
        }
        let response = self.transport.send(
            &request,
            &mut Following {
                sent: &mut |_| {},
                into: Some(into),
            },
        )?;
        if response.answers(&request) {
            Ok(())
        } else if response.is_ok() {
            Err(Failure::NoParts)
        } else {
            Err(Failure::of(&response))
        }
    }

    /// Move a file, never onto another.
    pub fn move_to(&mut self, from: &str, to: &str) -> Result<(), Failure> {
        let to = self.place.url(to, false);
        let headers = [("destination", to.as_str()), ("overwrite", "F")];
        let request = self.request("MOVE", self.place.url(from, false), &headers);
        let response = self.quietly(&request)?;
        if response.is_ok() {
            Ok(())
        } else {
            Err(Failure::of(&response))
        }
    }

    /// Delete what is at `path`; nothing there is as good.
    pub fn delete(&mut self, path: &str, folder: bool) -> Result<(), Failure> {
        let request = self.request("DELETE", self.place.url(path, folder), &[]);
        let response = self.quietly(&request)?;
        if response.is_ok() || response.status == 404 {
            Ok(())
        } else {
            Err(Failure::of(&response))
        }
    }
}

/// Whether a status says the server may answer otherwise in a moment.
fn is_busy(status: u16) -> bool {
    matches!(status, 408 | 423 | 429 | 500 | 502 | 503 | 504)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn place(address: &str) -> Place {
        let settings = json!({ "address": address, "user": "ann", "password": "tide" });
        Place::read(settings.as_object().unwrap()).unwrap()
    }

    #[test]
    fn an_address_is_taken_as_it_is_written_or_copied() {
        for (address, url) in [
            ("webdav.example", "https://webdav.example/a%20b/"),
            (
                "https://cloud.example/dav/ann/",
                "https://cloud.example/dav/ann/a%20b/",
            ),
            (
                "dav://nas:5005/my files",
                "http://nas:5005/my%20files/a%20b/",
            ),
            (
                "http://nas:5005/my%20files/",
                "http://nas:5005/my%20files/a%20b/",
            ),
        ] {
            assert_eq!(place(address).url("/a b", true), url);
        }
        assert_eq!(place("cloud.example").sign_in, "Basic YW5uOnRpZGU=");
    }

    #[test]
    fn what_is_not_set_is_named_all_at_once() {
        let settings = json!({ "user": "ann" });
        assert_eq!(
            Place::read(settings.as_object().unwrap()).unwrap_err(),
            ["address", "password"]
        );
    }

    #[test]
    fn an_answers_address_is_read_below_the_one_that_is_set() {
        let there = place("https://cloud.example/my%20dav/ann");
        for href in [
            "/my%20dav/ann/%D0%9D%D0%BE%D1%87%D1%8C/a+b.wav",
            "https://cloud.example/my%20dav/ann/Ночь/a+b.wav",
        ] {
            assert_eq!(there.path_of(href).as_deref(), Some("/Ночь/a+b.wav"));
        }
        assert_eq!(there.path_of("/my%20dav/ann/").as_deref(), Some("/"));
        assert_eq!(there.path_of("/my%20dav/anna/a.wav"), None);
    }

    #[test]
    fn an_answer_is_read_whatever_its_names_are_short_for() {
        let server = Server::hurried(
            place("cloud.example"),
            Box::new(crate::fake::Fake::default()),
        );
        let things = server
            .things(
                br#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:"><d:response><d:href>/Dusk/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat><d:propstat><d:prop><d:getcontentlength/></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat></d:response><d:response><d:href>/Dusk/a%20b.wav</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>12</d:getcontentlength><d:getetag>"t"</d:getetag></d:prop></d:propstat></d:response></d:multistatus>"#,
            )
            .unwrap();
        assert_eq!(things[0].path, "/Dusk");
        assert!(things[0].folder);
        assert_eq!(
            (things[1].path.as_str(), things[1].size),
            ("/Dusk/a b.wav", 12)
        );
        assert_eq!(things[1].etag.as_deref(), Some("\"t\""));
        assert_eq!(
            server.things(b"<html><body>hello<br></body></html>"),
            Err(Failure::Unreadable)
        );
    }
}
