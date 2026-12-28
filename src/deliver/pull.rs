// Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
//
// This program is free software: you can redistribute it and/or modify it under
// the terms of the GNU General Public License as published by the Free Software
// Foundation, version 3.
//
// This program is distributed in the hope that it will be useful, but WITHOUT
// ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
// FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License along with
// this program. If not, see <https://www.gnu.org/licenses/>.
//
//! `mtrack pull --from`: a published show (the static layout,
//! [`mtrack_core::project::layout`]) brought from an https address or a
//! folder into the arrivals folder, to be taken there. Nothing the player
//! reads is touched.
//!
//! The marker goes into `next/` first, naming every file, so the rig says
//! how much has arrived; each file goes in whole, fetched beside it and
//! renamed in once its hash is checked. A pull cut short keeps every file
//! it finished, and the next one fetches only the rest. A file the project
//! has already, at the same path, is linked in rather than fetched.
//!
//! Over HTTP, a pull asks for nothing but `project.json`, the manifest it
//! names, and `blobs/<sha256>`. The address's credentials, `~/.netrc`'s
//! and the configured headers go only to the address's own origin; a
//! redirect is followed to https only (or to this machine).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use mtrack_core::project::layout::{self, Published, VersionManifest};
use mtrack_core::project::{FileEntry, Manifest, ScanError, file_at, hex};
use mtrack_core::steady::SteadyWrites;
use sha2::{Digest, Sha256};

use super::arrival::{MARKER, Marker, Stopped};
use super::hashes::manifest_of;
use super::record::now;
use super::state::{LOCK_WAIT, StateDir, read_json, remove_dir, write_json};
use super::take::{self, DeliverError};
use super::words;

/// How long a source may go without sending anything before the pull
/// stops: a stem takes minutes on a venue's connection, but never a
/// minute of silence.
const PATIENCE: Duration = Duration::from_secs(60);

/// The most a `project.json` or a manifest may be: a reader keeps it whole
/// in memory.
const MOST_PROJECT_FILE: u64 = 1 << 20;
const MOST_MANIFEST: u64 = 64 << 20;

const MOST_REDIRECTS: usize = 10;

/// The environment variable of headers every request to a source carries:
/// one `Name: value` per line.
pub const HEADERS_VAR: &str = "MTRACK_PULL_HEADERS";

/// What a pull is told besides where from.
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Pull a version lower than the one last taken from the same source.
    pub allow_older: bool,
    /// [`HEADERS_VAR`]'s value.
    pub headers: Option<String>,
    /// The `.netrc` to read credentials from, when there is one.
    pub netrc: Option<PathBuf>,
}

/// What a pull did.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Pulled {
    pub version: u64,
    /// Where from, as it is said.
    pub source: String,
    /// The files and bytes fetched from the source this time.
    pub fetched_files: usize,
    pub fetched_bytes: u64,
    /// The files linked or copied in from the project, which had them.
    pub from_project: usize,
}

/// Why fetching one file did not work.
#[derive(Debug)]
pub(crate) enum Fail {
    /// The source has no such file: a 404, or no file in the folder.
    Missing,
    /// Try again later: the source can't be reached, stopped part-way, or
    /// is unwell. Said as the cause.
    Again(String),
    /// The source refused, or sent what can't be the file.
    Refused(String),
}

/// A file arriving: written beside where it goes and hashed as it comes,
/// so it is put in place only whole.
struct Incoming<'a> {
    file: std::fs::File,
    writes: SteadyWrites,
    hasher: Sha256,
    size: u64,
    entry: &'a FileEntry,
    path: &'a str,
}

impl<'a> Incoming<'a> {
    fn create(at: &Path, entry: &'a FileEntry, path: &'a str) -> Result<Incoming<'a>, Fail> {
        if let Some(parent) = at.parent() {
            std::fs::create_dir_all(parent).map_err(|e| Fail::Again(local(at, &e)))?;
        }
        let file = std::fs::File::create(at).map_err(|e| Fail::Again(local(at, &e)))?;
        Ok(Incoming {
            file,
            writes: SteadyWrites::default(),
            hasher: Sha256::new(),
            size: 0,
            entry,
            path,
        })
    }

    /// Carries on writing the file cut short at `at`, `from` being what
    /// [`partial`] found in it.
    fn resume(
        at: &Path,
        entry: &'a FileEntry,
        path: &'a str,
        from: Partial,
    ) -> Result<Incoming<'a>, Fail> {
        let file = std::fs::OpenOptions::new()
            .append(true)
            .open(at)
            .map_err(|e| Fail::Again(local(at, &e)))?;
        Ok(Incoming {
            file,
            writes: SteadyWrites::default(),
            hasher: from.hasher,
            size: from.size,
            entry,
            path,
        })
    }

    fn push(&mut self, bytes: &[u8], at: &Path) -> Result<(), Fail> {
        self.size += bytes.len() as u64;
        if self.size > self.entry.size {
            return Err(Fail::Refused(format!(
                "{} is longer than its manifest says",
                self.path
            )));
        }
        self.hasher.update(bytes);
        self.file
            .write_all(bytes)
            .map_err(|e| Fail::Again(local(at, &e)))?;
        if self.writes.wrote(bytes.len()) {
            self.file
                .sync_data()
                .map_err(|e| Fail::Again(local(at, &e)))?;
        }
        Ok(())
    }

    /// Whole when it ended at its length with its hash. Short is a stop
    /// part-way; the right length with other bytes is not the file.
    fn finish(self, at: &Path, short: impl FnOnce() -> String) -> Result<(), Fail> {
        if self.size < self.entry.size {
            return Err(Fail::Again(short()));
        }
        if hex(&self.hasher.finalize()) != self.entry.sha256 {
            return Err(Fail::Refused(format!(
                "{} is not the file its manifest names (its hash differs)",
                self.path
            )));
        }
        self.file.sync_all().map_err(|e| Fail::Again(local(at, &e)))
    }
}

/// What a fetch cut short left of a file: its length, and its bytes
/// hashed, to carry on from rather than start again.
pub(crate) struct Partial {
    pub size: u64,
    pub hasher: Sha256,
}

/// What is at `at` to carry on from, for the file `entry` names: nothing
/// when there is no file there, an empty one, or one as long as the file
/// or longer (whole, or not the file: fetched again either way).
pub(crate) fn partial(at: &Path, entry: &FileEntry) -> Option<Partial> {
    let size = std::fs::symlink_metadata(at)
        .ok()
        .filter(|m| m.is_file())?
        .len();
    if size == 0 || size >= entry.size {
        return None;
    }
    let mut file = std::fs::File::open(at).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        match file.read(&mut buffer).ok()? {
            0 => break,
            read => hasher.update(&buffer[..read]),
        }
    }
    Some(Partial { size, hasher })
}

/// The `Range` asked for to carry on from `size` bytes in.
pub(crate) fn range_from(size: u64) -> String {
    format!("bytes={size}-")
}

/// Whether `response`, to a request for what follows `size` bytes in, sends
/// just that: a 206 whose `Content-Range` starts there. Anything else (a
/// 200 with the whole file, from a source that does not do ranges) is
/// written from the start.
pub(crate) fn carries_on(response: &reqwest::Response, size: u64) -> bool {
    response.status() == reqwest::StatusCode::PARTIAL_CONTENT
        && response
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|range| range.to_str().ok())
            .is_some_and(|range| range.starts_with(&format!("bytes {size}-")))
}

fn local(path: &Path, e: &std::io::Error) -> String {
    format!("{} can't be written: {e}", path.display())
}

/// Where a pull pulls from.
enum Source {
    Http(Http),
    Dir(PathBuf),
}

impl Source {
    fn open(from: &str, state: &StateDir, options: &Options) -> Result<Source, DeliverError> {
        let scheme = from.split_once("://").map(|(scheme, _)| scheme);
        match scheme {
            Some(scheme)
                if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") =>
            {
                Http::open(from, state, options).map(Source::Http)
            }
            // Not the address itself, which may carry credentials.
            Some(scheme) => Err(DeliverError::Refused(format!(
                "An address of {scheme}:// is neither https nor a folder, so nothing was pulled."
            ))),
            None => Ok(Source::Dir(std::path::absolute(from)?)),
        }
    }

    /// Where it is, as the rig says it: a host, or a folder.
    fn said(&self) -> String {
        match self {
            Source::Http(http) => http.said.clone(),
            Source::Dir(dir) => dir.display().to_string(),
        }
    }

    /// Where it is in full, with no credentials.
    fn shown(&self) -> String {
        match self {
            Source::Http(http) => http.root.to_string(),
            Source::Dir(dir) => dir.display().to_string(),
        }
    }

    /// A `project.json` or a manifest, whole, if it is at most `most` bytes.
    async fn small(&self, path: &str, most: u64) -> Result<Vec<u8>, Fail> {
        match self {
            Source::Http(http) => http.small(path, most).await,
            Source::Dir(dir) => {
                let file = file_at(dir, path);
                let opened = std::fs::File::open(&file);
                let mut opened = match opened {
                    Ok(opened) => opened,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound && dir.is_dir() => {
                        return Err(Fail::Missing);
                    }
                    Err(e) => {
                        return Err(Fail::Again(format!(
                            "{} can't be read: {e}",
                            file.display()
                        )));
                    }
                };
                let mut bytes = Vec::new();
                (&mut opened)
                    .take(most + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| Fail::Again(format!("{} can't be read: {e}", file.display())))?;
                if bytes.len() as u64 > most {
                    return Err(Fail::Refused(format!("{path} is larger than {most} bytes")));
                }
                Ok(bytes)
            }
        }
    }

    /// The file `entry` names, as `path`, fetched to `to`.
    async fn blob(&self, entry: &FileEntry, path: &str, to: &Path) -> Result<(), Fail> {
        let name = layout::blob_path(&entry.sha256);
        match self {
            Source::Http(http) => http.blob(&name, entry, path, to).await,
            Source::Dir(dir) => {
                let from = file_at(dir, &name);
                let mut file = match std::fs::File::open(&from) {
                    Ok(file) => file,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(Fail::Missing);
                    }
                    Err(e) => {
                        return Err(Fail::Again(format!(
                            "{} can't be read: {e}",
                            from.display()
                        )));
                    }
                };
                copy_into(&mut file, &from, entry, path, to)
            }
        }
    }
}

/// What fetches a version's files by their hashes into `next/`: a
/// published show ([`pull`]) or the hub (`crate::hub`). [`fill`] does the
/// rest, for either.
pub(crate) trait Blobs: Sync {
    /// Where from, as the rig says it: "the hub", a host, a folder.
    fn said(&self) -> String;

    /// The file `entry` names, as `path`, fetched to `to`: there whole after
    /// an `Ok`, and not to be used after an error. What a fetch cut short
    /// left at `to` is carried on from ([`partial`]) where the source can.
    fn blob<'a>(
        &'a self,
        entry: &'a FileEntry,
        path: &'a str,
        to: &'a Path,
    ) -> futures_util::future::BoxFuture<'a, Result<(), Fail>>;
}

impl Blobs for Source {
    fn said(&self) -> String {
        Source::said(self)
    }

    fn blob<'a>(
        &'a self,
        entry: &'a FileEntry,
        path: &'a str,
        to: &'a Path,
    ) -> futures_util::future::BoxFuture<'a, Result<(), Fail>> {
        Box::pin(Source::blob(self, entry, path, to))
    }
}

/// Copies what `reader` (the file at `from`) holds into `to`, checked as
/// [`Incoming`] checks.
fn copy_into(
    reader: &mut dyn Read,
    from: &Path,
    entry: &FileEntry,
    path: &str,
    to: &Path,
) -> Result<(), Fail> {
    let mut incoming = Incoming::create(to, entry, path)?;
    let mut buffer = vec![0u8; 1 << 16];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|e| Fail::Again(format!("{} can't be read: {e}", from.display())))?;
        if read == 0 {
            break;
        }
        incoming.push(&buffer[..read], to)?;
    }
    incoming.finish(to, || format!("{} is shorter than its manifest says", path))
}

/// An https source.
struct Http {
    client: reqwest::Client,
    /// The address, with no credentials, ending in `/`.
    root: reqwest::Url,
    said: String,
    /// Basic credentials, from the address or `.netrc`.
    basic: Option<(String, String)>,
    headers: Vec<(reqwest::header::HeaderName, reqwest::header::HeaderValue)>,
}

/// Whether a request may go to `url`: https, or plain http to this machine
/// alone, where nothing passes over a network.
fn allowed(url: &reqwest::Url) -> bool {
    let own = url.host_str().is_some_and(|host| {
        host.eq_ignore_ascii_case("localhost")
            || host
                .trim_start_matches('[')
                .trim_end_matches(']')
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    url.scheme() == "https" || (url.scheme() == "http" && own)
}

/// `path`'s parts, each percent-encoded but for what an address keeps
/// plain, so a name with `#` or `?` in it is a name.
fn encoded(path: &str) -> String {
    path.split('/')
        .map(|part| {
            part.bytes().fold(String::new(), |mut out, byte| {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    out.push(byte as char);
                } else {
                    out.push_str(&format!("%{byte:02X}"));
                }
                out
            })
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// The innermost cause of an error: it says it plainly ("Connection
/// refused"); those around it say only that a request failed, and to which
/// address.
fn innermost(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cause = e;
    while let Some(inner) = cause.source() {
        cause = inner;
    }
    cause.to_string()
}

impl Http {
    fn open(from: &str, state: &StateDir, options: &Options) -> Result<Http, DeliverError> {
        let refused = |why: String| DeliverError::Refused(format!("{why} Nothing was pulled."));
        let mut root = reqwest::Url::parse(from)
            .map_err(|e| refused(format!("The address given does not read ({e}).")))?;
        if root.query().is_some() {
            return Err(refused(
                "The address given has a query (after a ?), which a show's address can't: \
                 every file is asked for by its path from it. Send a key as a header instead."
                    .to_string(),
            ));
        }
        let basic = (!root.username().is_empty()).then(|| {
            (
                percent_decode(root.username()),
                percent_decode(root.password().unwrap_or_default()),
            )
        });
        let _ = root.set_username("");
        let _ = root.set_password(None);
        root.set_fragment(None);
        if !root.path().ends_with('/') {
            let path = format!("{}/", root.path());
            root.set_path(&path);
        }
        if !allowed(&root) {
            return Err(refused(format!(
                "{root} is not https, and a show is pulled over plain http only from this \
                 machine."
            )));
        }
        let host = root.host_str().unwrap_or_default().to_string();
        let said = match root.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.clone(),
        };
        let basic = basic.or_else(|| {
            options
                .netrc
                .as_deref()
                .and_then(|netrc| std::fs::read_to_string(netrc).ok())
                .and_then(|text| netrc_login(&text, &host))
        });
        let mut headers = Vec::new();
        let configured = read_json::<BTreeMap<String, SourceSettings>>(&state.sources())
            .map_err(|e| refused(format!("{} does not read: {e}.", state.sources().display())))?
            .unwrap_or_default();
        let mut lines = Vec::new();
        for line in options.headers.iter().flat_map(|text| text.lines()) {
            if line.trim().is_empty() {
                continue;
            }
            let Some((name, value)) = line.split_once(':') else {
                return Err(refused(format!(
                    "{HEADERS_VAR} has a line that is not `Name: value`."
                )));
            };
            lines.push((name.trim().to_string(), value.trim().to_string()));
        }
        let entries = configured
            .into_iter()
            .filter(|(address, _)| {
                reqwest::Url::parse(address).is_ok_and(|address| {
                    let mut address = address;
                    if !address.path().ends_with('/') {
                        let path = format!("{}/", address.path());
                        address.set_path(&path);
                    }
                    address.origin() == root.origin() && root.path().starts_with(address.path())
                })
            })
            .flat_map(|(_, settings)| settings.headers);
        for (name, value) in lines.into_iter().chain(entries) {
            let name = reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| refused(format!("{name:?} is not a header's name.")))?;
            let value = reqwest::header::HeaderValue::from_str(&value)
                .map_err(|_| refused(format!("The value of the header {name} can't be sent.")))?;
            headers.push((name, value));
        }
        let client = reqwest::Client::builder()
            .user_agent(concat!("mtrack/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| DeliverError::Io(std::io::Error::other(e)))?;
        Ok(Http {
            client,
            root,
            said,
            basic,
            headers,
        })
    }

    /// The answer to a `GET` of `path`, from the root, once no redirect is
    /// left to follow.
    async fn get(&self, path: &str, from: Option<u64>) -> Result<reqwest::Response, Fail> {
        let dropped = || {
            Fail::Again(format!(
                "the connection dropped at {}",
                words::clock(&now())
            ))
        };
        let mut url = self
            .root
            .join(&encoded(path))
            .map_err(|e| Fail::Refused(format!("{path} is not a path that reads ({e})")))?;
        for _ in 0..=MOST_REDIRECTS {
            if !allowed(&url) {
                return Err(Fail::Refused(format!(
                    "{} sent the request for {path} on to an address that is not https",
                    self.said
                )));
            }
            let mut request = self.client.get(url.clone());
            if let Some(size) = from {
                request = request.header(reqwest::header::RANGE, range_from(size));
            }
            if url.origin() == self.root.origin() {
                if let Some((user, password)) = &self.basic {
                    request = request.basic_auth(user, Some(password));
                }
                for (name, value) in &self.headers {
                    request = request.header(name, value);
                }
            }
            let response = match tokio::time::timeout(PATIENCE, request.send()).await {
                Err(_) => {
                    return Err(Fail::Again(format!(
                        "{} did not answer within a minute",
                        self.said
                    )));
                }
                Ok(Err(e)) if e.is_connect() => {
                    return Err(Fail::Again(format!(
                        "{} can't be reached: {}",
                        self.said,
                        innermost(&e)
                    )));
                }
                // Reached, and gone before it answered.
                Ok(Err(_)) => return Err(dropped()),
                Ok(Ok(response)) => response,
            };
            let status = response.status();
            if status.is_redirection() {
                let next = response
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|location| location.to_str().ok())
                    .and_then(|location| url.join(location).ok());
                match next {
                    Some(next) => {
                        url = next;
                        continue;
                    }
                    None => {
                        return Err(Fail::Refused(format!(
                            "{} answered {status} for {path}, and said nowhere to go",
                            self.said
                        )));
                    }
                }
            }
            if status.is_success() {
                return Ok(response);
            }
            return Err(match status.as_u16() {
                404 | 410 => Fail::Missing,
                408 | 429 | 500..=599 => {
                    Fail::Again(format!("{} answered {status} for {path}", self.said))
                }
                _ => Fail::Refused(format!("{} refused {path}: {status}", self.said)),
            });
        }
        Err(Fail::Refused(format!(
            "{} sent the request for {path} on more than {MOST_REDIRECTS} times",
            self.said
        )))
    }

    /// The next part of `response`'s body, or why there is none.
    async fn chunk(
        &self,
        response: &mut reqwest::Response,
    ) -> Result<Option<impl std::ops::Deref<Target = [u8]> + use<>>, Fail> {
        let dropped = || {
            Fail::Again(format!(
                "the connection dropped at {}",
                words::clock(&now())
            ))
        };
        match tokio::time::timeout(PATIENCE, response.chunk()).await {
            Err(_) => Err(dropped()),
            Ok(Err(_)) => Err(dropped()),
            Ok(Ok(chunk)) => Ok(chunk),
        }
    }

    async fn small(&self, path: &str, most: u64) -> Result<Vec<u8>, Fail> {
        let mut response = self.get(path, None).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = self.chunk(&mut response).await? {
            bytes.extend_from_slice(&chunk);
            if bytes.len() as u64 > most {
                return Err(Fail::Refused(format!("{path} is larger than {most} bytes")));
            }
        }
        Ok(bytes)
    }

    async fn blob(&self, name: &str, entry: &FileEntry, path: &str, to: &Path) -> Result<(), Fail> {
        let partial = partial(to, entry);
        let mut response = self.get(name, partial.as_ref().map(|p| p.size)).await?;
        let mut incoming = match partial {
            Some(partial) if carries_on(&response, partial.size) => {
                Incoming::resume(to, entry, path, partial)?
            }
            _ => Incoming::create(to, entry, path)?,
        };
        while let Some(chunk) = self.chunk(&mut response).await? {
            incoming.push(&chunk, to)?;
        }
        incoming.finish(to, || {
            format!("the connection dropped at {}", words::clock(&now()))
        })
    }
}

/// An address's user or password as it was meant: an address carries
/// them percent-encoded.
pub(crate) fn percent_decode(part: &str) -> String {
    let bytes = part.as_bytes();
    let digit = |byte: u8| (byte as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let pair = (bytes[at] == b'%')
            .then(|| Some(digit(*bytes.get(at + 1)?)? * 16 + digit(*bytes.get(at + 2)?)?))
            .flatten();
        match pair {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A source's entry in `.mtrack/sources.json`, by its address.
#[derive(Clone, Debug, Default, serde::Deserialize)]
struct SourceSettings {
    #[serde(default)]
    headers: BTreeMap<String, String>,
}

/// The login and password `.netrc`'s text gives `host`: its `machine`
/// entry, else its `default`.
fn netrc_login(text: &str, host: &str) -> Option<(String, String)> {
    /// Which entry the words are in.
    #[derive(Clone, Copy, PartialEq)]
    enum In {
        Host,
        Default,
        Other,
    }
    let mut entries: Vec<(In, String, String)> = Vec::new();
    let mut tokens = text.split_whitespace();
    while let Some(token) = tokens.next() {
        match token {
            "machine" => {
                let name = tokens.next().unwrap_or_default();
                let which = if name.eq_ignore_ascii_case(host) {
                    In::Host
                } else {
                    In::Other
                };
                entries.push((which, String::new(), String::new()));
            }
            "default" => entries.push((In::Default, String::new(), String::new())),
            "login" | "password" | "account" => {
                let value = tokens.next().unwrap_or_default().to_string();
                if let Some(entry) = entries.last_mut() {
                    match token {
                        "login" => entry.1 = value,
                        "password" => entry.2 = value,
                        _ => {}
                    }
                }
            }
            // A macro runs to the end of what is read here: its words are
            // not entries.
            "macdef" => break,
            _ => {}
        }
    }
    [In::Host, In::Default].into_iter().find_map(|which| {
        entries
            .iter()
            .find(|entry| entry.0 == which)
            .map(|entry| (entry.1.clone(), entry.2.clone()))
    })
}

fn present(at: &Path, size: u64) -> bool {
    std::fs::symlink_metadata(at).is_ok_and(|m| m.is_file() && m.len() == size)
}

/// Readies `next/` for `marker`'s version: every file there that is not
/// one it names goes (they are the folder's, never the project's: a link
/// to a project file is only unlinked), the files it names that are there
/// already stay, and the marker is written. A folder that can't be read
/// as a project's files is emptied.
fn prepare(state: &StateDir, marker: &Marker) -> Result<(), DeliverError> {
    let next = state.next();
    let files = marker
        .files
        .as_ref()
        .expect("a pull's marker names its files");
    let there = match manifest_of(state, &next) {
        Ok(there) => there,
        Err(ScanError::Io(_, e)) if e.kind() == std::io::ErrorKind::NotFound => Manifest::default(),
        Err(_) => {
            remove_dir(&next)?;
            Manifest::default()
        }
    };
    for (path, entry) in &there.files {
        if files.get(path) != Some(entry) {
            super::state::remove_file(&file_at(&next, path))?;
        }
    }
    keep_partials(&state.pulling(), files)?;
    write_json(&next.join(MARKER), marker, false)?;
    Ok(())
}

/// Empties `pulling` but for the files cut short of a hash `files` lists,
/// which a fetch carries on from.
fn keep_partials(pulling: &Path, files: &BTreeMap<String, FileEntry>) -> Result<(), DeliverError> {
    let Ok(entries) = std::fs::read_dir(pulling) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let listed = entry.file_type().is_ok_and(|kind| kind.is_file())
            && entry
                .file_name()
                .to_str()
                .is_some_and(|name| files.values().any(|file| file.sha256 == name));
        if !listed {
            let at = entry.path();
            if at.is_dir() {
                remove_dir(&at)?;
            } else {
                super::state::remove_file(&at)?;
            }
        }
    }
    Ok(())
}

/// Says in the marker, if it is still this pull's, that the pull stopped
/// and why: the rig then says so rather than that it is arriving.
fn record_stop(state: &StateDir, marker: &Marker, cause: &str) {
    let Ok(_lock) = take::lock_beside_player(state) else {
        return;
    };
    let at = state.next().join(MARKER);
    let Ok(Some(mut there)) = read_json::<Marker>(&at) else {
        return;
    };
    if there.version != marker.version
        || there.files != marker.files
        || there.source != marker.source
    {
        return;
    }
    there.stopped = Some(Stopped {
        at: now(),
        cause: cause.to_string(),
    });
    if let Err(e) = write_json(&at, &there, false) {
        tracing::debug!("Why the pull stopped was not kept: {e}");
    }
}

/// Puts what is at `from` in `next/` as `to`, through `staged`: whole, or
/// not at all.
fn copy_local(from: &Path, staged: &Path, to: &Path, entry: &FileEntry, path: &str) -> bool {
    let Ok(mut file) = std::fs::File::open(from) else {
        return false;
    };
    copy_into(&mut file, from, entry, path, staged).is_ok() && place(staged, to).is_ok()
}

/// Renames a file whole into `to`, in place of anything there.
fn place(staged: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::symlink_metadata(to).is_ok_and(|m| m.is_dir()) {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::rename(staged, to)
}

/// Pulls the show published at `from` into `state`'s arrivals folder.
/// `progress` is told the bytes there and the bytes of all of it after
/// each file.
pub async fn pull(
    state: &StateDir,
    from: &str,
    options: &Options,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Pulled, DeliverError> {
    let source = Source::open(from, state, options)?;
    let said = source.said();
    let _pulling = state.pull_lock(LOCK_WAIT)?;
    let unchanged = "Nothing on this rig changed.";
    let again = |cause: String| {
        DeliverError::Again(format!(
            "{cause}. {unchanged} Run the same pull to carry on."
        ))
    };

    let published = match source.small(layout::PROJECT_FILE, MOST_PROJECT_FILE).await {
        Ok(bytes) => Published::read(&bytes).map_err(|e| {
            DeliverError::Refused(format!(
                "{said}'s {} can't be pulled: {e}. {unchanged}",
                layout::PROJECT_FILE
            ))
        })?,
        Err(Fail::Missing) => {
            return Err(DeliverError::Refused(format!(
                "There is no published show at {}: it has no {}. {unchanged}",
                source.shown(),
                layout::PROJECT_FILE
            )));
        }
        Err(Fail::Again(cause)) => return Err(again(cause)),
        Err(Fail::Refused(cause)) => {
            return Err(DeliverError::Refused(format!("{cause}. {unchanged}")));
        }
    };
    let version = published.version;

    let record = {
        let _lock = take::lock_beside_player(state)?;
        state.delivered_record()?
    };
    let taken_here = record
        .as_ref()
        .filter(|record| record.source.as_deref() == Some(said.as_str()))
        .and_then(|record| record.version);
    if let Some(taken) = taken_here
        && version < taken
        && !options.allow_older
    {
        return Err(DeliverError::Refused(format!(
            "{said} has v{version}, older than the v{taken} this rig took from it, so it was not \
             pulled. --allow-older pulls it."
        )));
    }

    let listed = match source.small(&published.manifest, MOST_MANIFEST).await {
        Ok(bytes) => VersionManifest::read(&bytes, &published).map_err(|e| {
            DeliverError::Refused(format!(
                "v{version}'s manifest, {}, can't be pulled: {e}. {unchanged}",
                published.manifest
            ))
        })?,
        Err(Fail::Missing) => {
            return Err(again(format!(
                "{said} names {} for v{version}, and does not have it yet",
                published.manifest
            )));
        }
        Err(Fail::Again(cause)) => return Err(again(cause)),
        Err(Fail::Refused(cause)) => {
            return Err(DeliverError::Refused(format!("{cause}. {unchanged}")));
        }
    };
    let plays = record.as_ref().and_then(|record| record.version);
    if let Some(record) = &record
        && record.version == Some(version)
        && record.files.as_ref() == Some(&listed.files)
    {
        return Err(DeliverError::Nothing(format!(
            "This rig already plays v{version}."
        )));
    }
    if taken_here == Some(version) {
        return Err(DeliverError::Refused(format!(
            "{said} has a v{version} that is not the v{version} this rig took from it, so it was \
             not pulled. A changed show is published as a new version."
        )));
    }

    let marker = Marker {
        format: super::arrival::FORMAT,
        version,
        source: Some(said.clone()),
        sent: published.published.clone(),
        by: published.by.clone(),
        source_id: None,
        files: Some(listed.files),
        stopped: None,
    };
    let plays_source = record.and_then(|record| record.source);
    fill(state, &source, marker, plays, plays_source, progress).await
}

/// Fills `next/` with `marker`'s version, every file it names whole, from
/// `blobs`: what is there already stays, a file the project has is linked or
/// copied in, and the rest is fetched. A stop says why in the marker. The
/// pull lock must be held; `plays` is the version the rig plays and
/// `plays_source` where from, for what a stop says.
pub(crate) async fn fill(
    state: &StateDir,
    blobs: &dyn Blobs,
    marker: Marker,
    plays: Option<u64>,
    plays_source: Option<String>,
    progress: &mut (dyn FnMut(u64, u64) + Send),
) -> Result<Pulled, DeliverError> {
    let said = blobs.said();
    let version = marker.version;
    let listed = Manifest {
        files: marker
            .files
            .clone()
            .expect("a marker filled by a fetch names its files"),
    };
    // Off the async runtime: it waits for the lock, and reads the whole
    // project the first time, which a player's following of the hub must
    // not hold up the player for.
    let project = {
        let (state, marker) = (state.clone(), marker.clone());
        super::blocking(move || {
            let _lock = take::lock_beside_player(&state)?;
            prepare(&state, &marker)?;
            Ok(manifest_of(&state, state.project())?)
        })
        .await?
    };

    let next = state.next();
    let pulling = state.pulling();
    let total = listed.size();
    let mut pulled = Pulled {
        version,
        source: said.clone(),
        fetched_files: 0,
        fetched_bytes: 0,
        from_project: 0,
    };
    // A copy of each hash already in the project, to copy from rather than
    // fetch.
    let in_project: BTreeMap<&str, &str> = project
        .files
        .iter()
        .map(|(path, entry)| (entry.sha256.as_str(), path.as_str()))
        .collect();
    // Each hash in `next/` already, to copy from when another path has it.
    let mut placed: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut have = 0;
    for (path, entry) in &listed.files {
        let at = file_at(&next, path);
        if present(&at, entry.size) {
            have += entry.size;
            placed.entry(entry.sha256.clone()).or_insert(at);
        }
    }
    progress(have, total);
    for (path, entry) in &listed.files {
        let to = file_at(&next, path);
        if present(&to, entry.size) {
            continue;
        }
        let staged = pulling.join(&entry.sha256);
        // The project's own file at this path, unchanged: a link costs no
        // space, and a take leaves the file where it is.
        let same = project.files.get(path) == Some(entry);
        let linked = same && {
            let _ = std::fs::create_dir_all(to.parent().unwrap_or(&next));
            std::fs::hard_link(file_at(state.project(), path), &to).is_ok()
        };
        let copied = linked
            || in_project.get(entry.sha256.as_str()).is_some_and(|from| {
                copy_local(&file_at(state.project(), from), &staged, &to, entry, path)
            });
        if copied {
            pulled.from_project += 1;
        } else if placed
            .get(&entry.sha256)
            .is_some_and(|from| copy_local(from, &staged, &to, entry, path))
        {
            // Another path of this version has the same bytes.
        } else {
            let fetched = match blobs.blob(entry, path, &staged).await {
                Ok(()) => place(&staged, &to).map_err(|e| Fail::Again(local(&to, &e))),
                Err(fail) => Err(fail),
            };
            if let Err(fail) = fetched {
                // A file cut short is kept, for the next fetch to carry on
                // from; one that can't be the file is not.
                if !matches!(fail, Fail::Again(_)) {
                    let _ = std::fs::remove_file(&staged);
                }
                let (cause, refused) = match fail {
                    Fail::Missing => (format!("{said} has no file for {path} yet"), false),
                    Fail::Again(cause) => (cause, false),
                    Fail::Refused(cause) => (cause, true),
                };
                {
                    let (state, marker, cause) = (state.clone(), marker.clone(), cause.clone());
                    let _ = super::blocking(move || {
                        record_stop(&state, &marker, &cause);
                        Ok(())
                    })
                    .await;
                }
                let said = words::stopped(
                    version,
                    have,
                    total,
                    &cause,
                    plays,
                    plays_source.as_deref(),
                    &said,
                );
                return Err(if refused {
                    DeliverError::Refused(said)
                } else {
                    DeliverError::Again(said)
                });
            }
            pulled.fetched_files += 1;
            pulled.fetched_bytes += entry.size;
        }
        placed.entry(entry.sha256.clone()).or_insert(to);
        have += entry.size;
        progress(have, total);
    }
    let _ = remove_dir(&pulling);
    Ok(pulled)
}

#[cfg(test)]
mod tests;
