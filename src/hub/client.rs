// Copyright (C) 2027 Michael Wilson <mike@mdwn.dev>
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
//! The hub's requests ([`super::protocol`]), made.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use mtrack_core::project::{FileEntry, Manifest, hex};
use mtrack_core::steady::SteadyWrites;

use crate::deliver::pull::{carries_on, partial, range_from};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use super::protocol::{
    API, AUTHORIZATION_PENDING, ApiError, INVALID_PROJECT, MissingRequest, MissingResponse,
    NOT_CURRENT, NewRevision, Paired, PairingRequest, PairingStarted, ProjectState, Revision,
    RigReport, SLOW_DOWN, TokenRequest, Upload, UploadPart,
};

/// What went wrong talking to the hub.
#[derive(Debug, thiserror::Error)]
pub enum HubError {
    /// The hub could not be reached, or stopped answering, or what it sent
    /// could not be read.
    #[error("{}", match self.unreachable() {
        Some(cause) => format!("the hub can't be reached: {cause}"),
        None => format!("talking to the hub failed: {_0}"),
    })]
    Http(#[from] reqwest::Error),
    /// An address the rig's token cannot be sent to.
    #[error("{0} is not an https address, and a rig's token is sent only over https")]
    NotHttps(String),
    /// The hub refused.
    #[error("the hub refused ({status}): {}", .message.as_deref().unwrap_or(.error))]
    Refused {
        status: u16,
        error: String,
        message: Option<String>,
    },
    /// The project has a newer revision than the one this rig was on.
    #[error("the hub has a newer revision of this project than this rig started from")]
    NotCurrent,
    /// The hub would not take the project: the player could not load it.
    #[error("the hub would not take this project: {0}")]
    InvalidProject(String),
    /// A file's bytes were not the ones its hash names. Named by its hash
    /// here, and by its path once the caller knows it.
    #[error("{0} did not arrive whole: its hash or length is not the revision's")]
    Corrupt(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl HubError {
    /// Why the hub could not be reached, when that is what went wrong: it
    /// did not answer, or stopped answering part-way. Not a refusal, nor an
    /// answer that could not be read.
    pub fn unreachable(&self) -> Option<String> {
        let HubError::Http(e) = self else {
            return None;
        };
        if !(e.is_connect() || e.is_timeout() || e.is_request() || e.is_body()) {
            return None;
        }
        // The innermost cause says it plainly ("Connection refused"); those
        // around it only say a request failed, and to which address.
        let mut cause: &dyn std::error::Error = e;
        while let Some(inner) = cause.source() {
            cause = inner;
        }
        Some(cause.to_string())
    }
}

/// What asking for a pairing's token found.
#[derive(Debug)]
pub enum Poll {
    /// Nobody has entered the code yet.
    Pending,
    /// The same, and ask less often.
    SlowDown,
    /// Approved.
    Paired(Paired),
}

/// How long the hub may take to begin an answer, and a transfer may go
/// without a byte arriving, before it is given up.
const PATIENCE: Duration = Duration::from_secs(60);

/// The slowest link a file is still sent over: an upload is given
/// [`PATIENCE`] and its length at this many bytes a second.
const SLOWEST_UPLOAD: u64 = 16 * 1024;

/// How long the hub may go on reading a file it has been sent, and how often
/// it is asked whether it has, at the most.
const READ_WITHIN: Duration = Duration::from_secs(15 * 60);
const ASK_EVERY: Duration = Duration::from_secs(1);

/// How long a request sending `size` bytes may take: by its length, as a stem
/// takes minutes on a venue's connection.
fn upload_within(size: u64) -> Duration {
    PATIENCE + Duration::from_secs(size / SLOWEST_UPLOAD)
}

/// A connection to one hub, as one rig once it has a token.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    token: Option<String>,
}

impl Client {
    /// A client of the hub at `hub` (its address, no path), with the rig's
    /// token when it has one. The address is https, or this machine's own
    /// (a hub under test): the token is not sent in the clear.
    pub fn new(hub: &str, token: Option<String>) -> Result<Client, HubError> {
        // Read as the HTTP client will read it, so that what is checked is
        // where the token goes: `http://127.0.0.1:80@elsewhere` is elsewhere.
        let safe = reqwest::Url::parse(hub).is_ok_and(|url| {
            let own = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
            url.username().is_empty()
                && url.password().is_none()
                && (url.scheme() == "https" || (url.scheme() == "http" && own))
        });
        if !safe {
            return Err(HubError::NotHttps(hub.to_string()));
        }
        let http = reqwest::Client::builder()
            .user_agent(concat!("mtrack/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(20))
            .build()?;
        Ok(Client {
            http,
            base: format!("{}{API}", hub.trim_end_matches('/')),
            token,
        })
    }

    /// A request of the hub's API. It ends if the hub has not begun to
    /// answer in [`PATIENCE`]: every one is small but a file's, which has
    /// its own bounds ([`Self::upload`], [`Self::download`]).
    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        let request = self
            .http
            .request(method, format!("{}/{path}", self.base))
            .timeout(PATIENCE);
        match &self.token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
    }

    /// The response when the hub took the request, else what it refused
    /// with.
    async fn accepted(response: reqwest::Response) -> Result<reqwest::Response, HubError> {
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        let body = response.bytes().await.unwrap_or_default();
        let refusal: ApiError = serde_json::from_slice(&body).unwrap_or_else(|_| ApiError {
            error: status
                .canonical_reason()
                .unwrap_or("refused")
                .to_lowercase(),
            message: None,
        });
        Err(HubError::Refused {
            status: status.as_u16(),
            error: refusal.error,
            message: refusal.message,
        })
    }

    async fn json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, HubError> {
        Ok(Self::accepted(request.send().await?).await?.json().await?)
    }

    async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, HubError> {
        self.json(self.request(reqwest::Method::POST, path).json(body))
            .await
    }

    /// Starts a pairing for a rig that calls itself `rig_name`.
    pub async fn start_pairing(&self, rig_name: &str) -> Result<PairingStarted, HubError> {
        self.post(
            "pairings",
            &PairingRequest {
                rig_name: rig_name.to_string(),
            },
        )
        .await
    }

    /// Asks for the token of the pairing `device_code` started.
    pub async fn poll_pairing(&self, device_code: &str) -> Result<Poll, HubError> {
        let asked: Result<Paired, HubError> = self
            .post(
                "pairings/token",
                &TokenRequest {
                    device_code: device_code.to_string(),
                },
            )
            .await;
        match asked {
            Ok(paired) => Ok(Poll::Paired(paired)),
            Err(HubError::Refused { error, .. }) if error == AUTHORIZATION_PENDING => {
                Ok(Poll::Pending)
            }
            Err(HubError::Refused { error, .. }) if error == SLOW_DOWN => Ok(Poll::SlowDown),
            Err(e) => Err(e),
        }
    }

    /// The project this rig is paired to, the revision it is to be on, and
    /// the newest.
    pub async fn project(&self) -> Result<ProjectState, HubError> {
        self.json(self.request(reqwest::Method::GET, "project"))
            .await
    }

    /// The files of `revision`.
    pub async fn manifest(&self, revision: &Revision) -> Result<Manifest, HubError> {
        self.json(self.request(
            reqwest::Method::GET,
            &format!("revisions/{}/manifest", revision.id),
        ))
        .await
    }

    /// Which of these files, by hash and with their lengths, the hub lacks,
    /// and where each goes.
    pub async fn missing(&self, files: BTreeMap<String, u64>) -> Result<Vec<Upload>, HubError> {
        let request = MissingRequest {
            sha256: files.keys().cloned().collect(),
            sizes: files,
        };
        let answer: MissingResponse = self.post("blobs/missing", &request).await?;
        Ok(answer.missing)
    }

    /// Sends the file at `path` where the hub said to: whole, or in parts,
    /// after which the hub has read it and has it.
    ///
    /// A file cut off between parts carries on from the part it was cut in.
    /// It is given up when nothing more of it could be sent twice running:
    /// once may be only that the addresses, given before the files ahead of
    /// this one were sent, are no longer good.
    pub async fn upload(&self, upload: &Upload, path: &Path, size: u64) -> Result<(), HubError> {
        let Some(mut parts) = upload.parts.clone() else {
            return self.upload_whole(upload, path, size).await;
        };
        let mut stuck = false;
        loop {
            let mut sent = 0;
            let cut = async {
                for part in &parts {
                    self.upload_part(part, path).await?;
                    sent += 1;
                }
                Ok::<_, HubError>(())
            }
            .await;
            let Err(cut) = cut else {
                return self.all_sent(&upload.sha256).await;
            };
            if sent == 0 && stuck {
                return Err(cut);
            }
            stuck = sent == 0;
            tracing::info!("Part of a file was not sent, and is sent again: {cut}");
            let left = self
                .missing(BTreeMap::from([(upload.sha256.clone(), size)]))
                .await?;
            let Some(left) = left.into_iter().next() else {
                return Ok(());
            };
            match left.parts {
                Some(left) => parts = left,
                None => return self.upload_whole(&left, path, size).await,
            }
        }
    }

    /// Sends one part of the file at `path`. No token goes with it: its
    /// address is enough, and need not be the hub's.
    async fn upload_part(&self, part: &UploadPart, path: &Path) -> Result<(), HubError> {
        let mut file = tokio::fs::File::open(path).await?;
        file.seek(std::io::SeekFrom::Start(part.at)).await?;
        let body = tokio_util::io::ReaderStream::with_capacity(file.take(part.size), 64 * 1024);
        let sent = self
            .http
            .put(&part.url)
            .timeout(upload_within(part.size))
            .header(reqwest::header::CONTENT_LENGTH, part.size)
            .body(reqwest::Body::wrap_stream(body))
            .send()
            .await
            // The address is a key to the project's storage while it is good.
            .map_err(reqwest::Error::without_url)?;
        Self::accepted(sent).await?;
        Ok(())
    }

    /// Tells the hub that all of a file's parts have been sent, and waits for
    /// it to have read them.
    async fn all_sent(&self, sha256: &str) -> Result<(), HubError> {
        let since = tokio::time::Instant::now();
        loop {
            let request = self.request(reqwest::Method::POST, &format!("blobs/{sha256}/sent"));
            let answer = Self::accepted(request.send().await?).await?;
            if answer.status() != reqwest::StatusCode::ACCEPTED {
                return Ok(());
            }
            if since.elapsed() > READ_WITHIN {
                return Err(HubError::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "the hub has the file and has not finished reading it; upload again in a while",
                )));
            }
            tokio::time::sleep(ASK_EVERY).await;
        }
    }

    async fn upload_whole(&self, upload: &Upload, path: &Path, size: u64) -> Result<(), HubError> {
        let file = tokio::fs::File::open(path).await?;
        let mut request = self
            .http
            .put(&upload.url)
            .timeout(upload_within(size))
            .header(reqwest::header::CONTENT_LENGTH, size);
        // The token goes to the hub alone: the URL may be storage's own.
        if upload.url.starts_with(&format!("{}/", self.base))
            && let Some(token) = &self.token
        {
            request = request.bearer_auth(token);
        }
        for (name, value) in &upload.headers {
            request = request.header(name, value);
        }
        Self::accepted(request.body(file).send().await?).await?;
        Ok(())
    }

    /// Saves a revision made from `base`: `manifest`, whose files the hub
    /// has.
    pub async fn create_revision(
        &self,
        base: Option<&Revision>,
        manifest: &Manifest,
    ) -> Result<Revision, HubError> {
        let saved = self
            .post(
                "revisions",
                &NewRevision {
                    base: base.map(|revision| revision.id.clone()),
                    manifest: manifest.clone(),
                },
            )
            .await;
        match saved {
            Err(HubError::Refused { error, .. }) if error == NOT_CURRENT => {
                Err(HubError::NotCurrent)
            }
            Err(HubError::Refused { error, message, .. }) if error == INVALID_PROJECT => {
                Err(HubError::InvalidProject(message.unwrap_or(error)))
            }
            other => other,
        }
    }

    /// Fetches the file `entry` names into `to`. The bytes are hashed as
    /// they come, and a file of another hash or length is removed: after an
    /// `Ok`, `to` is the file whole. After an error it is not to be used; a
    /// file cut short is kept, and the next fetch asks only for the rest
    /// ([`partial`]), starting again if the hub sends the whole file. It may
    /// take as long as bytes keep arriving, and ends when none has for
    /// [`PATIENCE`].
    pub async fn download(&self, entry: &FileEntry, to: &Path) -> Result<(), HubError> {
        let partial = partial(to, entry);
        // No bound on the whole of it: see the loop below.
        let mut request = self
            .request(reqwest::Method::GET, &format!("blobs/{}", entry.sha256))
            .timeout(Duration::from_secs(u64::from(u32::MAX)));
        if let Some(partial) = &partial {
            request = request.header(reqwest::header::RANGE, range_from(partial.size));
        }
        // Said without the address: storage's, which the hub sends a rig on
        // to, is a key to the file while it is good.
        let sent = request.send().await.map_err(reqwest::Error::without_url)?;
        let mut response = Self::accepted(sent).await?;
        if let Some(parent) = to.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let (mut file, mut hasher, mut size) = match partial {
            Some(partial) if carries_on(&response, partial.size) => (
                tokio::fs::OpenOptions::new().append(true).open(to).await?,
                partial.hasher,
                partial.size,
            ),
            _ => (tokio::fs::File::create(to).await?, Sha256::new(), 0u64),
        };
        let mut writes = SteadyWrites::default();
        let fetched: Result<(), HubError> = async {
            loop {
                let Ok(next) = tokio::time::timeout(PATIENCE, response.chunk()).await else {
                    return Err(HubError::Io(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "the hub stopped sending",
                    )));
                };
                let next = next.map_err(reqwest::Error::without_url)?;
                let Some(chunk) = next else { break };
                size += chunk.len() as u64;
                if size > entry.size {
                    break;
                }
                hasher.update(&chunk);
                file.write_all(&chunk).await?;
                if writes.wrote(chunk.len()) {
                    file.sync_data().await?;
                }
            }
            file.sync_all().await?;
            Ok(())
        }
        .await;
        // Cut short: kept, for the next fetch to carry on from.
        if let Err(e) = fetched {
            let _ = file.sync_all().await;
            return Err(e);
        }
        drop(file);
        if size == entry.size && hex(&hasher.finalize()) == entry.sha256 {
            Ok(())
        } else {
            let _ = tokio::fs::remove_file(to).await;
            Err(HubError::Corrupt(entry.sha256.clone()))
        }
    }

    /// Tells the hub where this rig stands.
    pub async fn send_report(&self, report: &RigReport) -> Result<(), HubError> {
        Self::accepted(
            self.request(reqwest::Method::PUT, "rig")
                .json(report)
                .send()
                .await?,
        )
        .await?;
        Ok(())
    }
}
