//! Requests and their answers: over the web, or to a test's stand-in.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

/// What a request carries.
#[derive(Debug, Clone, Default)]
pub enum Body {
    #[default]
    None,
    Text(&'static str),
    /// A file of the disk, read as it goes: it may be larger than the
    /// memory.
    File {
        path: PathBuf,
        size: u64,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Body,
}

#[derive(Debug, Clone, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Empty when the body went where the call sent it.
    pub body: Vec<u8>,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn is_ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// Whether its body is the one `request` asked for: of a request for a
    /// range, only an answer that says it is a part.
    pub fn answers(&self, request: &Request) -> bool {
        let ranged = request.headers.iter().any(|(name, _)| name == "range");
        self.is_ok() && (!ranged || self.status == 206)
    }
}

/// Why a request got no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Silence {
    /// The server could not be reached, or let go part way.
    Web(String),
    /// The disk did not give what goes up, or take what comes down: asking
    /// again helps nothing.
    Disk(String),
}

/// Where a body goes as it comes down, piece by piece.
pub type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> std::io::Result<()>;

/// How a request is followed.
pub struct Following<'a> {
    /// Told how many bytes of the body went up, each time some do.
    pub sent: &'a mut dyn FnMut(usize),
    /// Where the body of a good answer goes; kept in the answer when
    /// nowhere.
    pub into: Option<Sink<'a>>,
}

/// Where requests go: the web, or a test's stand-in.
pub trait Transport {
    /// Send one request and read its whole answer; `Err` only when no whole
    /// answer came - one with an error status is still an answer.
    fn send(
        &mut self,
        request: &Request,
        following: &mut Following<'_>,
    ) -> Result<Response, Silence>;
}

/// The web, through ureq: every status read as an answer, no redirect
/// followed - the password goes to the address the person wrote only.
pub struct Web {
    agent: ureq::Agent,
}

impl Web {
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .allow_non_standard_methods(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            // A server that has taken a large file may read it through again
            // before it answers.
            .timeout_recv_response(Some(Duration::from_secs(1800)))
            .user_agent("kilna-plugin")
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

/// A body read out bit by bit, each bit told.
struct Told<'a, R> {
    left: R,
    sent: &'a mut dyn FnMut(usize),
}

impl<R: Read> Read for Told<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.left.read(buffer)?;
        (self.sent)(count);
        Ok(count)
    }
}

fn web(cause: impl std::fmt::Display) -> Silence {
    Silence::Web(cause.to_string())
}

fn disk(cause: impl std::fmt::Display) -> Silence {
    Silence::Disk(cause.to_string())
}

impl Transport for Web {
    fn send(
        &mut self,
        request: &Request,
        following: &mut Following<'_>,
    ) -> Result<Response, Silence> {
        let mut builder = ureq::http::Request::builder()
            .method(request.method)
            .uri(&request.url);
        for (name, value) in &request.headers {
            builder = builder.header(name, value);
        }
        let mut answer = match &request.body {
            Body::None => self.agent.run(builder.body(()).map_err(web)?),
            Body::Text(text) => self.agent.run(builder.body(*text).map_err(web)?),
            Body::File { path, size } => {
                let mut told = Told {
                    left: File::open(path).map_err(disk)?.take(*size),
                    sent: &mut *following.sent,
                };
                let built = builder
                    .header("content-length", size.to_string())
                    .body(ureq::SendBody::from_reader(&mut told))
                    .map_err(web)?;
                self.agent.run(built)
            }
        }
        .map_err(web)?;
        let mut response = Response {
            status: answer.status().as_u16(),
            headers: answer
                .headers()
                .iter()
                .filter_map(|(name, value)| {
                    let value = value.to_str().ok()?;
                    Some((name.as_str().to_owned(), value.to_owned()))
                })
                .collect(),
            body: Vec::new(),
        };
        let good = response.answers(request);
        // A whole file where a part was asked for is not read at all.
        if response.is_ok() && !good {
            return Ok(response);
        }
        let mut reader = answer.body_mut().as_reader();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let count = reader.read(&mut buffer).map_err(web)?;
            if count == 0 {
                return Ok(response);
            }
            match following.into.as_mut().filter(|_| good) {
                Some(sink) => sink(&buffer[..count]).map_err(disk)?,
                None => response.body.extend_from_slice(&buffer[..count]),
            }
        }
    }
}
