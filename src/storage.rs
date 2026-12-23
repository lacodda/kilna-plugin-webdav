//! The storage commands kilna asks, done over WebDAV: the six every storage
//! plugin answers, `move` and `prune`.
//!
//! A file goes up under a name of the plugin's own and takes its place only
//! once the server lists it whole: half a file never stands as the file, not
//! even after a transfer was cut short.

use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::dav::{Failure, Sent, Server};
use crate::protocol::{Entry, Fault, progress};
use crate::words::Words;

/// How often a transfer says how far along it is.
const SAY_EVERY: Duration = Duration::from_millis(300);

/// One storage command, answered with what the server holds after it.
pub fn answer(
    server: &mut Server,
    words: Words,
    command: &str,
    subject: &Value,
) -> Result<Vec<Entry>, Fault> {
    let host = server.place().host().to_owned();
    let mut doing = Doing {
        server,
        words,
        command,
    };
    doing.answer(subject).map_err(|trouble| match trouble {
        Trouble::Said(said) => said.into(),
        Trouble::Failed(failure) => Fault {
            said: words.failure(command, &host, &failure),
            stop: failure.stop(),
        },
    })
}

/// Why a command did not do.
enum Trouble {
    /// In words already.
    Said(String),
    Failed(Failure),
}

impl From<Failure> for Trouble {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<std::io::Error> for Trouble {
    fn from(cause: std::io::Error) -> Self {
        Self::Failed(Failure::Disk(cause.to_string()))
    }
}

type Done<T> = Result<T, Trouble>;

/// A path with nothing at its end, from `/`.
fn trimmed(remote: &str) -> String {
    format!("/{}", remote.trim_matches('/'))
}

/// The folder a path is in; empty at the top.
fn folder_of(path: &str) -> &str {
    path.rfind('/').map_or("", |cut| &path[..cut])
}

/// Where a file goes first on its way up: beside its place, under the same
/// name for every call about the same file, so the next call writes over
/// what a stopped one left. Its ending is no known one: a service neither
/// works on it as the video it is to be, nor refuses it, as Nextcloud does a
/// `.part`.
fn arriving(path: &str) -> String {
    let folder = folder_of(path);
    format!("{folder}/.{}.kilna", &path[folder.len() + 1..])
}

/// Where a file being brought back lands first: beside its place, under a
/// name that begins with a dot - one kilna never lists.
fn landing_of(local: &Path) -> PathBuf {
    let mut name = std::ffi::OsString::from(".");
    name.push(local.file_name().unwrap_or_default());
    name.push(".webdav");
    local.with_file_name(name)
}

/// Says how far along a transfer is, not more often than a bar needs.
struct Bar {
    whole: u64,
    done: u64,
    said: Option<Instant>,
    message: &'static str,
}

impl Bar {
    fn new(whole: u64, message: &'static str) -> Self {
        Self {
            whole,
            done: 0,
            said: None,
            message,
        }
    }

    fn told(&mut self, sent: Sent) {
        match sent {
            Sent::Again => self.done = 0,
            Sent::Bytes(count) => self.done += count as u64,
        }
        if self.said.is_none_or(|said| said.elapsed() >= SAY_EVERY) {
            self.said = Some(Instant::now());
            #[allow(clippy::cast_precision_loss)]
            progress(self.done as f64 / self.whole.max(1) as f64, self.message);
        }
    }
}

struct Doing<'a> {
    server: &'a mut Server,
    words: Words,
    command: &'a str,
}

impl Doing<'_> {
    fn answer(&mut self, subject: &Value) -> Done<Vec<Entry>> {
        let words = self.words;
        let text = |field: &str| {
            subject
                .get(field)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| Trouble::Said(words.bad_subject(field)))
        };
        // A path that names something: never the top itself.
        let named = |field: &str| {
            let path = trimmed(&text(field)?);
            if path == "/" {
                return Err(Trouble::Said(words.bad_subject(field)));
            }
            Ok(path)
        };
        match self.command {
            "put" => self.put(Path::new(&text("local")?), &named("remote")?),
            "get" => self.get(&named("remote")?, Path::new(&text("local")?)),
            "list" => self.list(&trimmed(&text("remote")?)),
            "stat" => self.stat(&trimmed(&text("remote")?)),
            "remove" => self.remove(&named("remote")?),
            "move" => self.move_file(&named("from")?, &named("to")?),
            "prune" => self.prune(&named("remote")?, &trimmed(&text("above")?)),
            "cancel" => self.cancel(subject),
            other => Err(Trouble::Said(words.unknown(other))),
        }
    }

    fn failed(&self, reason: &str) -> Trouble {
        Trouble::Said(self.words.failed(self.command, reason))
    }

    /// The size of the file at `path`; none when nothing is there. A folder
    /// there is a refusal: no file can take its place.
    fn size_at(&mut self, path: &str) -> Done<Option<u64>> {
        match self.server.stat(path)? {
            Some(there) if there.folder => Err(Trouble::Said(self.words.other_there(path))),
            there => Ok(there.map(|there| there.size)),
        }
    }

    /// Send `local` to `remote`, and answer with what the server then lists
    /// there. A file of the same size there already is taken as this one;
    /// one of another size is left as it is.
    fn put(&mut self, local: &Path, remote: &str) -> Done<Vec<Entry>> {
        let size = std::fs::metadata(local)?.len();
        match self.size_at(remote)? {
            Some(there) if there == size => return Ok(vec![Entry::file(remote, size)]),
            Some(_) => return Err(Trouble::Said(self.words.other_there(remote))),
            None => {}
        }
        self.server.make_folder(folder_of(remote))?;
        let part = arriving(remote);
        let mut bar = Bar::new(size, self.words.sending());
        let sent = self
            .server
            .put(local, size, &part, &mut |sent| bar.told(sent));
        if std::fs::metadata(local).map(|meta| meta.len()).ok() != Some(size) {
            let _ = self.server.delete(&part, false);
            return Err(self.failed(self.words.changed_while_sent()));
        }
        // An answer lost after the last byte went is no transfer lost: what
        // the server lists decides.
        let there = match (&sent, self.size_at(&part)) {
            (_, Ok(there)) => there,
            (Err(_), Err(_)) => None,
            (Ok(()), Err(trouble)) => return Err(trouble),
        };
        if there != Some(size) {
            let _ = self.server.delete(&part, false);
            sent?;
            return Err(self.failed(self.words.arrived_other()));
        }
        self.place(&part, remote, size)?;
        Ok(vec![Entry::file(remote, size)])
    }

    /// Move `from` to `to`, and see it there at its size.
    fn place(&mut self, from: &str, to: &str, size: u64) -> Done<()> {
        let moved = self.server.move_to(from, to);
        if self.size_at(to)? == Some(size) {
            return Ok(());
        }
        moved?;
        Err(self.failed(self.words.arrived_other()))
    }

    /// Bring `remote` to `local`: beside its place first, and into it only
    /// once whole.
    fn get(&mut self, remote: &str, local: &Path) -> Done<Vec<Entry>> {
        let there = self
            .server
            .stat(remote)?
            .filter(|there| !there.folder)
            .ok_or_else(|| Trouble::Said(self.words.gone(remote)))?;
        if let Some(folder) = local
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
        {
            std::fs::create_dir_all(folder)?;
        }
        let landing = landing_of(local);
        let landed = self
            .bring(remote, &landing, there.size, there.etag.as_deref())
            .and_then(|()| Ok(std::fs::rename(&landing, local)?));
        if landed.is_err() {
            let _ = std::fs::remove_file(&landing);
        }
        landed.map(|()| Vec::new())
    }

    /// A connection that drops goes on from where it dropped - or from the
    /// beginning, of a server that gives no parts of a file.
    fn bring(&mut self, remote: &str, landing: &Path, size: u64, etag: Option<&str>) -> Done<()> {
        let mut file = File::create(landing)?;
        let mut bar = Bar::new(size, self.words.fetching());
        let mut written = 0;
        let mut tries = 0;
        while written < size {
            let before = written;
            let read = self.server.read(remote, written, etag, &mut |bytes| {
                file.write_all(bytes)?;
                written += bytes.len() as u64;
                bar.told(Sent::Bytes(bytes.len()));
                Ok(())
            });
            if written >= size {
                break;
            }
            if before > 0 && written > before {
                tries = 0;
            }
            tries += 1;
            let failure = match read {
                Ok(()) => Failure::Unreadable,
                Err(Failure::NoParts) => {
                    file.set_len(0)?;
                    file.rewind()?;
                    written = 0;
                    bar.told(Sent::Again);
                    Failure::NoParts
                }
                Err(failure @ Failure::Unreachable(_)) => failure,
                Err(failure) if failure.status().is_some_and(|status| status >= 500) => failure,
                Err(failure) => return Err(failure.into()),
            };
            if !self.server.wait(tries) {
                return Err(failure.into());
            }
        }
        if written != size {
            return Err(self.failed(self.words.arrived_other()));
        }
        file.flush()?;
        Ok(())
    }

    /// Every file and folder under `remote`, asked folder by folder: many
    /// servers give no more than one level at once. What is on its way up
    /// is no file yet.
    fn list(&mut self, remote: &str) -> Done<Vec<Entry>> {
        let mut found = Vec::new();
        let mut left = vec![remote.to_owned()];
        while let Some(folder) = left.pop() {
            for thing in self.server.within(&folder)?.unwrap_or_default() {
                let name = &thing.path[folder_of(&thing.path).len() + 1..];
                if thing.folder {
                    left.push(thing.path.clone());
                    found.push(Entry::folder(thing.path));
                } else if !(name.starts_with('.') && name.ends_with(".kilna")) {
                    found.push(Entry::file(thing.path, thing.size));
                }
            }
        }
        Ok(found)
    }

    /// What is at `remote`: a file, a folder, or nothing.
    fn stat(&mut self, remote: &str) -> Done<Vec<Entry>> {
        Ok(self
            .server
            .stat(remote)?
            .map(|there| {
                if there.folder {
                    Entry::folder(remote)
                } else {
                    Entry::file(remote, there.size)
                }
            })
            .into_iter()
            .collect())
    }

    /// Delete a file, and only a file: deleting a folder over WebDAV takes
    /// everything in it.
    fn remove(&mut self, remote: &str) -> Done<Vec<Entry>> {
        if self.size_at(remote)?.is_some() {
            self.server.delete(remote, false)?;
        }
        Ok(Vec::new())
    }

    /// Move `from` to `to` on the server, its bytes never coming down. Never
    /// onto a file there already, which is answered as it is.
    fn move_file(&mut self, from: &str, to: &str) -> Done<Vec<Entry>> {
        if let Some(size) = self.size_at(to)? {
            return Ok(vec![Entry::file(to, size)]);
        }
        let size = self
            .size_at(from)?
            .ok_or_else(|| Trouble::Said(self.words.gone(from)))?;
        self.server.make_folder(folder_of(to))?;
        self.place(from, to, size)?;
        Ok(vec![Entry::file(to, size)])
    }

    /// Take away the folder `remote` when it holds nothing, then each one
    /// over it that this leaves empty, up to `above`, which stays. Each is
    /// asked what it holds just before it goes.
    fn prune(&mut self, remote: &str, above: &str) -> Done<Vec<Entry>> {
        let top = format!("{}/", above.trim_end_matches('/'));
        if !remote.starts_with(&top) {
            return Err(Trouble::Said(self.words.bad_subject("above")));
        }
        let mut taken = Vec::new();
        let mut folder = remote;
        while folder.len() > top.len() {
            match self.server.within(folder)? {
                Some(held) if held.is_empty() => {
                    // A file by this name is listed as holding nothing too.
                    if !self.server.stat(folder)?.is_some_and(|there| there.folder) {
                        break;
                    }
                    self.server.delete(folder, true)?;
                    taken.push(Entry::folder(folder));
                }
                Some(_) => break,
                None => {}
            }
            folder = folder_of(folder);
        }
        Ok(taken)
    }

    /// What kilna asks after it stopped a `put` or a `get`: what it left on
    /// the way taken away.
    fn cancel(&mut self, subject: &Value) -> Done<Vec<Entry>> {
        let stopped = subject.get("command").and_then(Value::as_str);
        let of = |field: &str| {
            subject
                .get("subject")
                .and_then(|inner| inner.get(field))
                .and_then(Value::as_str)
                .filter(|text| !text.trim_matches('/').is_empty())
                .ok_or_else(|| Trouble::Said(self.words.bad_subject(field)))
        };
        match stopped {
            Some("get") => {
                let _ = std::fs::remove_file(landing_of(Path::new(of("local")?)));
            }
            Some("put") => {
                let part = arriving(&trimmed(of("remote")?));
                self.server.delete(&part, false)?;
            }
            _ => return Err(Trouble::Said(self.words.bad_subject("command"))),
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests;
