//! A WebDAV server in memory, for the tests: strict about folders as Apache
//! is, and told to drop, to be busy or to be short of parts.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::dav::{Place, Server};
use crate::http::{Body, Following, Request, Response, Silence, Transport};

/// What stands at a path: a file with its bytes, or a folder.
type Thing = Option<Vec<u8>>;

#[derive(Default)]
pub struct Held {
    pub things: BTreeMap<String, Thing>,
    /// Every request, as `METHOD path`.
    pub asked: Vec<String>,
    /// The requests to come that get no answer.
    pub drops: usize,
    /// The requests to come answered `503`.
    pub busy: usize,
    /// How many bytes of a file come down before the line drops, once.
    pub cut_after: Option<usize>,
    /// Answer a range with the whole file.
    pub no_ranges: bool,
    /// A file is taken whole, and the answer to it lost.
    pub mute_put: bool,
    /// A file arrives this much shorter.
    pub short_put: usize,
    /// Name a folder asked about without its `/` by a redirect.
    pub strict_slash: bool,
}

#[derive(Clone, Default)]
pub struct Fake(pub Rc<RefCell<Held>>);

impl Fake {
    /// A server that holds `files`, and the folders they are in.
    pub fn holding(files: &[(&str, &[u8])]) -> Self {
        let fake = Self::default();
        for (path, body) in files {
            fake.folder(&path[..path.rfind('/').unwrap()]);
            let mut held = fake.0.borrow_mut();
            held.things.insert((*path).to_owned(), Some(body.to_vec()));
        }
        fake
    }

    pub fn folder(&self, path: &str) {
        let mut held = self.0.borrow_mut();
        for (cut, _) in path.match_indices('/').skip(1) {
            held.things.insert(path[..cut].to_owned(), None);
        }
        if !path.is_empty() {
            held.things.insert(path.to_owned(), None);
        }
    }

    pub fn server(&self) -> Server {
        let settings = serde_json::json!({
            "address": "http://nas.example/my dav",
            "user": "ann",
            "password": "tide",
        });
        Server::hurried(
            Place::read(settings.as_object().unwrap()).unwrap(),
            Box::new(self.clone()),
        )
    }

    pub fn paths(&self) -> Vec<String> {
        self.0.borrow().things.keys().cloned().collect()
    }

    pub fn body(&self, path: &str) -> Vec<u8> {
        self.0.borrow().things[path].clone().unwrap()
    }

    /// How many requests began with `start`.
    pub fn asked(&self, start: &str) -> usize {
        let held = self.0.borrow();
        held.asked
            .iter()
            .filter(|one| one.starts_with(start))
            .count()
    }
}

fn unescaped(text: &str) -> String {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let pair = [bytes.next().unwrap(), bytes.next().unwrap()];
            out.push(u8::from_str_radix(std::str::from_utf8(&pair).unwrap(), 16).unwrap());
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).unwrap()
}

fn said(status: u16) -> Response {
    Response {
        status,
        ..Response::default()
    }
}

fn path_in(url: &str) -> String {
    let path = unescaped(url.strip_prefix("http://nas.example/my%20dav").unwrap());
    path.trim_end_matches('/').to_owned()
}

impl Held {
    fn over(&self, path: &str) -> bool {
        let folder = &path[..path.rfind('/').unwrap()];
        folder.is_empty() || matches!(self.things.get(folder), Some(None))
    }

    fn described(&self, path: &str) -> String {
        let thing = self.things.get(path).cloned().unwrap_or(None);
        let href = format!(
            "/my%20dav{}",
            path.replace(' ', "%20").replace('&', "&amp;")
        );
        match thing {
            Some(body) => format!(
                "<D:response><D:href>{href}</D:href><D:propstat><D:prop><D:resourcetype/><D:getcontentlength>{}</D:getcontentlength><D:getetag>\"t\"</D:getetag></D:prop></D:propstat></D:response>",
                body.len()
            ),
            None => format!(
                "<D:response><D:href>{href}/</D:href><D:propstat><D:prop><D:resourcetype><D:collection/></D:resourcetype></D:prop></D:propstat></D:response>"
            ),
        }
    }

    fn answer(&mut self, request: &Request) -> Result<Response, Silence> {
        let header = |name: &str| {
            request
                .headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        let path = path_in(&request.url);
        self.asked.push(format!("{} {path}", request.method));
        if self.busy > 0 {
            self.busy -= 1;
            return Ok(said(503));
        }
        if header("authorization").as_deref() != Some("Basic YW5uOnRpZGU=") {
            return Ok(said(401));
        }
        let there = self.things.get(&path).cloned();
        Ok(match (request.method, there) {
            ("PROPFIND", there) if path.is_empty() || there.is_some() => {
                let folder = matches!(there, Some(None));
                if self.strict_slash && folder && !request.url.ends_with('/') {
                    let mut moved = said(301);
                    moved.headers = vec![("Location".into(), format!("{}/", request.url))];
                    return Ok(moved);
                }
                let mut told = self.described(&path);
                if header("depth").unwrap() == "1" {
                    let below = format!("{path}/");
                    for one in self.things.keys().filter(|one| {
                        one.strip_prefix(&below)
                            .is_some_and(|rest| !rest.contains('/'))
                    }) {
                        told += &self.described(one);
                    }
                }
                Response {
                    status: 207,
                    body: format!("<D:multistatus xmlns:D=\"DAV:\">{told}</D:multistatus>")
                        .into_bytes(),
                    ..Response::default()
                }
            }
            ("MKCOL", Some(_)) => said(405),
            ("MKCOL", None) if self.over(&path) => {
                self.things.insert(path, None);
                said(201)
            }
            ("PUT", there) if self.over(&path) && there != Some(None) => {
                let Body::File { path: local, size } = &request.body else {
                    panic!("a file is what is put");
                };
                let mut body = std::fs::read(local).unwrap();
                assert_eq!(body.len() as u64, *size);
                body.truncate(body.len() - self.short_put);
                self.things.insert(path, Some(body));
                if self.mute_put {
                    return Err(Silence::Web("the line dropped".into()));
                }
                said(201)
            }
            ("PUT" | "MKCOL", _) => said(409),
            ("GET", Some(Some(body))) => {
                let from = header("range").filter(|_| !self.no_ranges).map(|range| {
                    range
                        .trim_start_matches("bytes=")
                        .trim_end_matches('-')
                        .parse::<usize>()
                        .unwrap()
                });
                Response {
                    status: if from.is_some() { 206 } else { 200 },
                    body: body[from.unwrap_or(0)..].to_vec(),
                    ..Response::default()
                }
            }
            ("DELETE", Some(_)) => {
                let below = format!("{path}/");
                self.things
                    .retain(|one, _| *one != path && !one.starts_with(&below));
                said(204)
            }
            ("MOVE", Some(thing)) => {
                let to = path_in(&header("destination").unwrap());
                assert_eq!(header("overwrite").as_deref(), Some("F"));
                if self.things.contains_key(&to) {
                    return Ok(said(412));
                }
                if !self.over(&to) {
                    return Ok(said(409));
                }
                self.things.remove(&path);
                self.things.insert(to, thing);
                said(201)
            }
            _ => said(404),
        })
    }
}

impl Transport for Fake {
    fn send(
        &mut self,
        request: &Request,
        following: &mut Following<'_>,
    ) -> Result<Response, Silence> {
        let mut held = self.0.borrow_mut();
        if held.drops > 0 {
            held.drops -= 1;
            return Err(Silence::Web("the line dropped".into()));
        }
        (following.sent)(1);
        let mut response = held.answer(request)?;
        let good = response.answers(request);
        if let Some(sink) = following.into.as_mut().filter(|_| good) {
            let body = std::mem::take(&mut response.body);
            if let Some(cut) = held.cut_after.take_if(|cut| *cut < body.len()) {
                sink(&body[..cut]).map_err(|cause| Silence::Disk(cause.to_string()))?;
                return Err(Silence::Web("the line dropped".into()));
            }
            sink(&body).map_err(|cause| Silence::Disk(cause.to_string()))?;
        }
        Ok(response)
    }
}
