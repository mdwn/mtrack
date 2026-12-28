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
//! A hub for tests: the rig's protocol ([`crate::hub::protocol`]) answered from
//! memory, on a port of this machine. It keeps files by project and hash and
//! revisions in order, as the hub does, and counts what it is asked for.
//!
//! Each rig's target is the newest revision until a test sets one
//! ([`StandIn::set_target`]). A report moves it as the hub is to: to the
//! revision a rig took at the rig (`taken.where` other than `hub`), to the
//! revision a rig stays on when it declines its target, and to the one a
//! rig that was on its target reports going to (an undo).

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use mtrack_core::project::{Manifest, hex};
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

use crate::hub::protocol::{
    API, AUTHORIZATION_PENDING, ApiError, INVALID_PROJECT, MissingRequest, MissingResponse,
    NOT_CURRENT, Named, NewRevision, Newest, Paired, PairingRequest, PairingStarted, ProjectState,
    Revision, RigReport, TokenRequest, Upload, UploadPart,
};

#[derive(Default)]
struct Project {
    name: String,
    revisions: Vec<(Revision, Manifest)>,
    blobs: HashMap<String, Vec<u8>>,
}

struct Pairing {
    user_code: String,
    rig_name: String,
    /// The project a person approved it for.
    project: Option<String>,
}

#[derive(Default)]
struct Inner {
    address: String,
    pairings: HashMap<String, Pairing>,
    /// Token to (rig, project).
    tokens: HashMap<String, (Named, String)>,
    projects: BTreeMap<String, Project>,
    /// What each rig last reported.
    reports: HashMap<String, RigReport>,
    /// Every report, by rig, in order.
    report_log: Vec<(String, RigReport)>,
    /// The revision each rig is to be on, by rig, once one is set.
    targets: HashMap<String, String>,
    /// Who sent each revision, by its id.
    senders: HashMap<String, String>,
    /// Whether `GET project` leaves `newest` out, as a hub from before it.
    without_newest: bool,
    /// Whether reports leave targets alone, as a hub from before rigs said
    /// why they moved.
    targets_stay: bool,
    /// Whether every request fails, as a hub that is down.
    down: bool,
    /// Hashes not served for now.
    withheld: std::collections::HashSet<String>,
    downloads: Vec<String>,
    /// For each fetch asked to carry on part-way, its hash and from where.
    ranges: Vec<(String, u64)>,
    /// Whether a fetch asked to carry on is sent the whole file, as by a
    /// hub that does not do ranges.
    no_ranges: bool,
    uploads: Vec<String>,
    /// Hashes served with the wrong bytes, and how.
    corrupt: HashMap<String, Corruption>,
    /// Where files are sent, when not to the hub itself.
    storage: Option<String>,
    /// Whether a file sent to storage came with a rig's token.
    storage_saw_token: bool,
    /// How long a part is, when files longer than one are sent in parts.
    part: Option<u64>,
    /// The parts that have come, by project and hash, and where each begins.
    parts: HashMap<(String, String), BTreeMap<u64, Vec<u8>>>,
    /// Every part taken: its file's hash and where it begins, in order.
    parts_taken: Vec<(String, u64)>,
    /// How many times it was asked where files go: a part's address names the
    /// time it was given.
    asks: u64,
    /// Addresses given up to this ask are no longer good.
    stale_until: u64,
    /// How many more parts are taken before every one is refused.
    parts_left: Option<u64>,
    /// Files said to have been sent, and still being read.
    being_read: std::collections::HashSet<String>,
    /// A file to write when the next file is fetched: something else on the
    /// rig writing to the project while a pull is under way.
    write_on_download: Option<(std::path::PathBuf, String)>,
    /// Whether `PUT rig` fails.
    reports_fail: bool,
    /// Whether every pairing is refused.
    deny: bool,
    /// The next revision is refused as a project that does not load.
    refuse_next: Option<String>,
    counter: u64,
}

impl Inner {
    fn next(&mut self, what: &str) -> String {
        self.counter += 1;
        format!("{what}-{}", self.counter)
    }
}

/// A way a file does not arrive whole.
#[derive(Clone, Copy, Debug)]
pub enum Corruption {
    /// The right length, other bytes.
    OtherBytes,
    /// Cut off before its end.
    Short,
    /// With more after its end.
    Long,
    /// Half of it sent, then the connection dropped.
    Cut,
    /// Half of it sent, then nothing more, the connection left open.
    Stall,
}

/// A running stand-in hub. It stops when dropped.
pub struct StandIn {
    /// Its address, as a rig is given one.
    pub url: String,
    inner: Arc<Mutex<Inner>>,
    servers: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for StandIn {
    fn drop(&mut self) {
        for server in &self.servers {
            server.abort();
        }
    }
}

type Shared = State<Arc<Mutex<Inner>>>;

fn refuse(status: StatusCode, error: &str, message: Option<String>) -> Response {
    (
        status,
        Json(ApiError {
            error: error.to_string(),
            message,
        }),
    )
        .into_response()
}

/// The rig and project of the request's token, when it is one of ours.
fn rig_of(inner: &Inner, headers: &HeaderMap) -> Option<(Named, String)> {
    headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .and_then(|token| inner.tokens.get(token).cloned())
}

fn unauthorized() -> Response {
    refuse(StatusCode::UNAUTHORIZED, "unauthorized", None)
}

async fn start_pairing(State(inner): Shared, Json(request): Json<PairingRequest>) -> Response {
    let mut inner = inner.lock();
    let device_code = inner.next("device");
    let user_code = format!("CODE-{}", inner.counter);
    inner.pairings.insert(
        device_code.clone(),
        Pairing {
            user_code: user_code.clone(),
            rig_name: request.rig_name,
            project: None,
        },
    );
    Json(PairingStarted {
        device_code,
        user_code,
        verification_uri: format!("{}/pair", inner.address),
        expires_in: 600,
        interval: 0,
    })
    .into_response()
}

async fn pairing_token(State(inner): Shared, Json(request): Json<TokenRequest>) -> Response {
    let mut inner = inner.lock();
    let Some(pairing) = inner.pairings.get(&request.device_code) else {
        return refuse(StatusCode::BAD_REQUEST, "expired_token", None);
    };
    if inner.deny {
        return refuse(StatusCode::BAD_REQUEST, "access_denied", None);
    }
    let Some(project) = pairing.project.clone() else {
        return refuse(StatusCode::BAD_REQUEST, AUTHORIZATION_PENDING, None);
    };
    let rig_name = pairing.rig_name.clone();
    inner.pairings.remove(&request.device_code);
    let rig = Named {
        id: inner.next("rig"),
        name: rig_name,
    };
    let token = inner.next("token");
    inner
        .tokens
        .insert(token.clone(), (rig.clone(), project.clone()));
    let name = inner.projects[&project].name.clone();
    Json(Paired {
        token,
        rig,
        project: Named { id: project, name },
    })
    .into_response()
}

fn down() -> Response {
    refuse(StatusCode::SERVICE_UNAVAILABLE, "unavailable", None)
}

async fn project(State(inner): Shared, headers: HeaderMap) -> Response {
    let inner = inner.lock();
    if inner.down {
        return down();
    }
    let Some((rig, id)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    let project = &inner.projects[&id];
    let newest = project
        .revisions
        .last()
        .map(|(revision, _)| revision.clone());
    let target = match inner.targets.get(&rig.id) {
        Some(target) => project
            .revisions
            .iter()
            .find(|(revision, _)| &revision.id == target)
            .map(|(revision, _)| revision.clone()),
        None => newest.clone(),
    };
    Json(ProjectState {
        project: Named {
            id: id.clone(),
            name: project.name.clone(),
        },
        revision: target,
        newest: newest
            .filter(|_| !inner.without_newest)
            .map(|newest| Newest {
                sent_at: Some(SENT_AT.to_string()),
                sent_by: inner.senders.get(&newest.id).cloned(),
                id: newest.id,
                number: newest.number,
            }),
    })
    .into_response()
}

/// When the stand-in says every revision was sent.
pub const SENT_AT: &str = "2026-12-08T17:20:00Z";

async fn manifest(State(inner): Shared, headers: HeaderMap, Path(id): Path<String>) -> Response {
    let inner = inner.lock();
    if inner.down {
        return down();
    }
    let Some((_, project)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    match inner.projects[&project]
        .revisions
        .iter()
        .find(|(revision, _)| revision.id == id)
    {
        Some((_, manifest)) => Json(manifest.clone()).into_response(),
        None => refuse(StatusCode::NOT_FOUND, "not_found", None),
    }
}

async fn missing(
    State(inner): Shared,
    headers: HeaderMap,
    Json(request): Json<MissingRequest>,
) -> Response {
    let mut inner = inner.lock();
    let Some((_, project)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    inner.asks += 1;
    let held = &inner.projects[&project].blobs;
    let parts_of = |sha256: &String| {
        let (part, size) = (inner.part?, *request.sizes.get(sha256)?);
        let storage = inner.storage.as_ref()?;
        let come = inner.parts.get(&(project.clone(), sha256.clone()));
        (size > part).then(|| {
            (0..size)
                .step_by(part as usize)
                .filter(|at| come.is_none_or(|come| !come.contains_key(at)))
                .map(|at| UploadPart {
                    at,
                    size: part.min(size - at),
                    url: format!("{storage}/part/{}/{project}/{sha256}/{at}", inner.asks),
                })
                .collect()
        })
    };
    Json(MissingResponse {
        missing: request
            .sha256
            .into_iter()
            .filter(|sha256| !held.contains_key(sha256))
            .map(|sha256| Upload {
                parts: parts_of(&sha256),
                url: match &inner.storage {
                    Some(storage) => format!("{storage}/store/{project}/{sha256}"),
                    None => format!("{}{API}/blobs/{sha256}", inner.address),
                },
                sha256,
                headers: BTreeMap::from([("x-standin".to_string(), "upload".to_string())]),
            })
            .collect(),
    })
    .into_response()
}

async fn put_blob(
    State(inner): Shared,
    headers: HeaderMap,
    Path(sha256): Path<String>,
    body: Bytes,
) -> Response {
    let mut inner = inner.lock();
    let Some((_, project)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    if headers.get("x-standin").is_none() {
        return refuse(StatusCode::BAD_REQUEST, "missing_header", None);
    }
    if hex(&Sha256::digest(&body)) != sha256 {
        return refuse(StatusCode::BAD_REQUEST, "hash_mismatch", None);
    }
    inner.uploads.push(sha256.clone());
    inner
        .projects
        .get_mut(&project)
        .expect("a paired project")
        .blobs
        .insert(sha256, body.to_vec());
    StatusCode::NO_CONTENT.into_response()
}

async fn get_blob(
    State(inner): Shared,
    headers: HeaderMap,
    Path(sha256): Path<String>,
) -> Response {
    let mut inner = inner.lock();
    let Some((_, project)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    if inner.down || inner.withheld.contains(&sha256) {
        return down();
    }
    let Some(bytes) = inner.projects[&project].blobs.get(&sha256).cloned() else {
        return refuse(StatusCode::NOT_FOUND, "not_found", None);
    };
    inner.downloads.push(sha256.clone());
    if let Some((path, contents)) = inner.write_on_download.take() {
        std::fs::write(path, contents).unwrap();
    }
    // A range as a rig asks for one: `bytes=N-`, the rest from N.
    let from = headers
        .get(axum::http::header::RANGE)
        .and_then(|range| range.to_str().ok())
        .and_then(|range| range.strip_prefix("bytes="))
        .and_then(|range| range.strip_suffix('-'))
        .and_then(|from| from.parse::<usize>().ok())
        .filter(|from| *from < bytes.len() && !inner.no_ranges);
    if let Some(from) = from {
        inner.ranges.push((sha256.clone(), from as u64));
    }
    let mut bytes = bytes;
    let total = bytes.len();
    match inner.corrupt.get(&sha256) {
        Some(Corruption::OtherBytes) => bytes.iter_mut().for_each(|byte| *byte ^= 0xff),
        Some(Corruption::Short) => bytes.truncate(bytes.len() / 2),
        Some(Corruption::Long) => bytes.push(b'!'),
        Some(how @ (Corruption::Cut | Corruption::Stall)) => {
            // The length of the whole, then half of it, then an error that
            // ends the connection mid-body, or nothing.
            let stalls = matches!(how, Corruption::Stall);
            let start = from.unwrap_or(0).min(total / 2);
            let half = Bytes::from(bytes[start..total / 2].to_vec());
            let length = total - start;
            // The cut comes after the half has gone out, as a network's does.
            use futures_util::StreamExt;
            let body = axum::body::Body::from_stream(
                futures_util::stream::iter([Ok::<_, std::io::Error>(half)]).chain(
                    futures_util::stream::once(async move {
                        if stalls {
                            std::future::pending::<()>().await;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        Err(std::io::Error::other("cut"))
                    }),
                ),
            );
            return (
                [(axum::http::header::CONTENT_LENGTH, length.to_string())],
                body,
            )
                .into_response();
        }
        None => {}
    }
    match from {
        Some(from) => (
            StatusCode::PARTIAL_CONTENT,
            [(
                axum::http::header::CONTENT_RANGE,
                format!("bytes {from}-{}/{total}", total - 1),
            )],
            bytes[from..].to_vec(),
        )
            .into_response(),
        None => bytes.into_response(),
    }
}

async fn create_revision(
    State(inner): Shared,
    headers: HeaderMap,
    Json(request): Json<NewRevision>,
) -> Response {
    let mut inner = inner.lock();
    let Some((rig, id)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    if let Some(message) = inner.refuse_next.take() {
        return refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            INVALID_PROJECT,
            Some(message),
        );
    }
    let project = &inner.projects[&id];
    let current = project
        .revisions
        .last()
        .map(|(revision, _)| revision.id.clone());
    if request.base != current {
        return refuse(StatusCode::CONFLICT, NOT_CURRENT, None);
    }
    if let Err(problem) = request.manifest.validate() {
        return refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            INVALID_PROJECT,
            Some(problem.to_string()),
        );
    }
    if let Some(lacking) = request
        .manifest
        .files
        .values()
        .find(|entry| !project.blobs.contains_key(&entry.sha256))
    {
        return refuse(
            StatusCode::UNPROCESSABLE_ENTITY,
            "missing_blob",
            Some(lacking.sha256.clone()),
        );
    }
    let revision = Revision {
        id: inner.next("revision"),
        number: inner.projects[&id].revisions.len() as u64 + 1,
    };
    inner
        .projects
        .get_mut(&id)
        .expect("a paired project")
        .revisions
        .push((revision.clone(), request.manifest));
    inner.senders.insert(revision.id.clone(), rig.name);
    // A rig that uploads is on what it sent.
    if let Some(target) = inner.targets.get_mut(&rig.id) {
        *target = revision.id.clone();
    }
    (StatusCode::CREATED, Json(revision)).into_response()
}

async fn report(
    State(inner): Shared,
    headers: HeaderMap,
    Json(report): Json<RigReport>,
) -> Response {
    let mut inner = inner.lock();
    let Some((rig, _)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    if inner.down {
        return down();
    }
    if inner.reports_fail {
        return refuse(StatusCode::INTERNAL_SERVER_ERROR, "unavailable", None);
    }
    if !inner.targets_stay
        && let Some(target) = inner.targets.get(&rig.id).cloned()
    {
        let before = inner.reports.get(&rig.id);
        let took_here = report.taken.as_ref().is_some_and(|taken| {
            taken.place != "hub" && before.and_then(|b| b.taken.as_ref()) != Some(taken)
        });
        let declined = report
            .declined
            .as_ref()
            .is_some_and(|declined| declined.revision == target);
        let moved_off = before.is_some_and(|b| b.revision.as_ref() == Some(&target))
            && report.revision.as_ref() != Some(&target);
        if (took_here || declined || moved_off)
            && let Some(revision) = &report.revision
        {
            inner.targets.insert(rig.id.clone(), revision.clone());
        }
    }
    inner.report_log.push((rig.id.clone(), report.clone()));
    inner.reports.insert(rig.id, report);
    StatusCode::NO_CONTENT.into_response()
}

/// Storage of the hub's own, at another address: it takes a file by the URL
/// the hub gave, and no token.
async fn store(
    State(inner): Shared,
    headers: HeaderMap,
    Path((project, sha256)): Path<(String, String)>,
    body: Bytes,
) -> Response {
    let mut inner = inner.lock();
    if headers.contains_key("authorization") {
        inner.storage_saw_token = true;
    }
    if hex(&Sha256::digest(&body)) != sha256 {
        return refuse(StatusCode::BAD_REQUEST, "hash_mismatch", None);
    }
    inner.uploads.push(sha256.clone());
    match inner.projects.get_mut(&project) {
        Some(project) => {
            project.blobs.insert(sha256, body.to_vec());
            StatusCode::NO_CONTENT.into_response()
        }
        None => refuse(StatusCode::NOT_FOUND, "not_found", None),
    }
}

/// Storage taking one part of a file.
async fn store_part(
    State(inner): Shared,
    headers: HeaderMap,
    Path((ask, project, sha256, at)): Path<(u64, String, String, u64)>,
    body: Bytes,
) -> Response {
    let mut inner = inner.lock();
    if headers.contains_key("authorization") {
        inner.storage_saw_token = true;
    }
    if ask <= inner.stale_until {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(left) = &mut inner.parts_left {
        if *left == 0 {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        *left -= 1;
    }
    inner.parts_taken.push((sha256.clone(), at));
    let parts = inner.parts.entry((project, sha256)).or_default();
    parts.insert(at, body.to_vec());
    StatusCode::OK.into_response()
}

/// A file's parts have all been sent: it is being read the first time this is
/// said, and the project's the second.
async fn sent(State(inner): Shared, headers: HeaderMap, Path(sha256): Path<String>) -> Response {
    let mut inner = inner.lock();
    let Some((_, project)) = rig_of(&inner, &headers) else {
        return unauthorized();
    };
    if inner.being_read.insert(sha256.clone()) {
        return StatusCode::ACCEPTED.into_response();
    }
    let parts = inner.parts.remove(&(project.clone(), sha256.clone()));
    let body: Vec<u8> = parts.into_iter().flatten().flat_map(|(_, p)| p).collect();
    if hex(&Sha256::digest(&body)) != sha256 {
        return refuse(StatusCode::UNPROCESSABLE_ENTITY, "hash_mismatch", None);
    }
    inner.uploads.push(sha256.clone());
    let project = inner.projects.get_mut(&project).expect("a paired project");
    project.blobs.insert(sha256, body);
    StatusCode::NO_CONTENT.into_response()
}

impl StandIn {
    /// Starts a hub with one empty project, named `project`.
    pub async fn start(project: &str) -> StandIn {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let mut inner = Inner {
            address: url.clone(),
            ..Inner::default()
        };
        inner.projects.insert(
            "project-1".to_string(),
            Project {
                name: project.to_string(),
                ..Project::default()
            },
        );
        let inner = Arc::new(Mutex::new(inner));
        let api = Router::new()
            .route("/pairings", post(start_pairing))
            .route("/pairings/token", post(pairing_token))
            .route("/project", get(project_route))
            .route("/revisions/{id}/manifest", get(manifest))
            .route("/blobs/missing", post(missing))
            .route("/blobs/{sha256}", put(put_blob).get(get_blob))
            .route("/blobs/{sha256}/sent", post(sent))
            .route("/revisions", post(create_revision))
            .route("/rig", put(report))
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(inner.clone());
        let app = Router::new().nest(API, api);
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        StandIn {
            url,
            inner,
            servers: vec![server],
        }
    }

    /// From now on files are sent to storage at an address of its own, as a
    /// hub with object storage has them sent.
    pub async fn store_elsewhere(&mut self) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        self.inner.lock().storage = Some(format!("http://{}", listener.local_addr().unwrap()));
        let app = Router::new()
            .route("/store/{project}/{sha256}", put(store))
            .route("/part/{ask}/{project}/{sha256}/{at}", put(store_part))
            .layer(axum::extract::DefaultBodyLimit::disable())
            .with_state(self.inner.clone());
        self.servers.push(tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        }));
    }

    /// From now on a file longer than `part` is sent in parts that long, to
    /// where [`Self::store_elsewhere`] has files sent.
    pub fn take_parts(&self, part: u64) {
        self.inner.lock().part = Some(part);
    }

    /// The addresses given for parts at the first `asks` asks are not good.
    pub fn stale_until(&self, asks: u64) {
        self.inner.lock().stale_until = asks;
    }

    /// Takes `parts` more parts and refuses every one after.
    pub fn take_only(&self, parts: Option<u64>) {
        self.inner.lock().parts_left = parts;
    }

    /// Every part taken: its file's hash and where it begins, in order.
    pub fn parts_taken(&self) -> Vec<(String, u64)> {
        self.inner.lock().parts_taken.clone()
    }

    /// Whether a file sent to storage came with a rig's token.
    pub fn storage_saw_token(&self) -> bool {
        self.inner.lock().storage_saw_token
    }

    /// A second project, empty; its id.
    pub fn add_project(&self, name: &str) -> String {
        let mut inner = self.inner.lock();
        let id = format!("project-{}", inner.projects.len() + 1);
        inner.projects.insert(
            id.clone(),
            Project {
                name: name.to_string(),
                ..Project::default()
            },
        );
        id
    }

    /// A person enters every code shown so far, for the hub's first project.
    pub fn approve_all(&self) {
        self.approve_all_for("project-1");
    }

    /// A person enters every code shown so far, for the project `id`.
    pub fn approve_all_for(&self, id: &str) {
        for pairing in self.inner.lock().pairings.values_mut() {
            pairing.project = Some(id.to_string());
        }
    }

    /// Every pairing is refused from now on.
    pub fn deny_all(&self) {
        self.inner.lock().deny = true;
    }

    /// Telling the hub which revision a rig is on fails from now on.
    pub fn fail_reports(&self) {
        self.inner.lock().reports_fail = true;
    }

    /// Writes `contents` to `path` when the next file is fetched.
    pub fn write_on_download(&self, path: std::path::PathBuf, contents: &str) {
        self.inner.lock().write_on_download = Some((path, contents.to_string()));
    }

    /// The codes rigs are showing.
    pub fn codes(&self) -> Vec<String> {
        self.inner
            .lock()
            .pairings
            .values()
            .map(|pairing| pairing.user_code.clone())
            .collect()
    }

    /// The hashes of the files fetched from it, in order.
    pub fn downloads(&self) -> Vec<String> {
        self.inner.lock().downloads.clone()
    }

    /// Whether a fetch asked to carry on part-way is (or, false, as by a hub
    /// that does not do ranges, is not) sent only the rest.
    pub fn set_ranges(&self, on: bool) {
        self.inner.lock().no_ranges = !on;
    }

    /// Each fetch asked to carry on part-way, by its hash and from where,
    /// in order.
    pub fn ranges(&self) -> Vec<(String, u64)> {
        self.inner.lock().ranges.clone()
    }

    /// The hashes of the files sent to it, in order.
    pub fn uploads(&self) -> Vec<String> {
        self.inner.lock().uploads.clone()
    }

    /// How many revisions the project has.
    pub fn revisions(&self) -> usize {
        self.inner.lock().projects["project-1"].revisions.len()
    }

    /// The revision the rig named `rig` last said it was on.
    pub fn reported(&self, rig: &str) -> Option<String> {
        self.last_report(rig)?.revision
    }

    /// The host the rig named `rig` last said it picks its profile by.
    pub fn reported_hostname(&self, rig: &str) -> Option<String> {
        self.last_report(rig)?.hostname
    }

    fn last_report(&self, rig: &str) -> Option<RigReport> {
        let inner = self.inner.lock();
        let id = inner
            .tokens
            .values()
            .find(|(named, _)| named.name == rig)
            .map(|(named, _)| named.id.clone())?;
        inner.reports.get(&id).cloned()
    }

    fn rig_id(&self, rig: &str) -> String {
        self.inner
            .lock()
            .tokens
            .values()
            .find(|(named, _)| named.name == rig)
            .map(|(named, _)| named.id.clone())
            .expect("a paired rig")
    }

    /// A person takes revision `number` for the rig named `rig`: it is the
    /// rig's target from now on, until the rig moves itself.
    pub fn set_target(&self, rig: &str, number: u64) {
        let id = self.rig_id(rig);
        let mut inner = self.inner.lock();
        let revision = inner.projects["project-1"].revisions[number as usize - 1]
            .0
            .id
            .clone();
        inner.targets.insert(id, revision);
    }

    /// The number of the revision the rig named `rig` is to be on.
    pub fn target(&self, rig: &str) -> Option<u64> {
        let id = self.rig_id(rig);
        let inner = self.inner.lock();
        let target = inner.targets.get(&id)?;
        inner.projects["project-1"]
            .revisions
            .iter()
            .find(|(revision, _)| &revision.id == target)
            .map(|(revision, _)| revision.number)
    }

    /// The id of revision `number`.
    pub fn revision_id(&self, number: u64) -> String {
        self.inner.lock().projects["project-1"].revisions[number as usize - 1]
            .0
            .id
            .clone()
    }

    /// `GET project` leaves `newest` out from now on, as a hub from before it.
    pub fn without_newest(&self) {
        self.inner.lock().without_newest = true;
    }

    /// Reports leave targets alone from now on.
    pub fn targets_stay(&self) {
        self.inner.lock().targets_stay = true;
    }

    /// Every request but pairing fails, or works again.
    pub fn set_down(&self, down: bool) {
        self.inner.lock().down = down;
    }

    /// The file of this hash is not served until [`Self::release`].
    pub fn withhold(&self, sha256: &str) {
        self.inner.lock().withheld.insert(sha256.to_string());
    }

    pub fn release(&self, sha256: &str) {
        self.inner.lock().withheld.remove(sha256);
    }

    /// Every report the rig named `rig` made, in order.
    pub fn reports(&self, rig: &str) -> Vec<RigReport> {
        let id = self.rig_id(rig);
        self.inner
            .lock()
            .report_log
            .iter()
            .filter(|(by, _)| *by == id)
            .map(|(_, report)| report.clone())
            .collect()
    }

    /// Serves the file of this hash other than whole from now on.
    pub fn corrupt(&self, sha256: &str, how: Corruption) {
        self.inner.lock().corrupt.insert(sha256.to_string(), how);
    }

    /// Serves the file of this hash as it is again.
    pub fn uncorrupt(&self, sha256: &str) {
        self.inner.lock().corrupt.remove(sha256);
    }

    /// Refuses the next revision as a project that does not load.
    pub fn refuse_next(&self, message: &str) {
        self.inner.lock().refuse_next = Some(message.to_string());
    }

    /// Makes `manifest` the project's current revision as it stands, checked
    /// by nothing: what a hub gone wrong might send.
    pub fn force_revision(&self, manifest: Manifest, blobs: &[&[u8]]) {
        let mut inner = self.inner.lock();
        let revision = Revision {
            id: inner.next("revision"),
            number: inner.projects["project-1"].revisions.len() as u64 + 1,
        };
        let project = inner.projects.get_mut("project-1").unwrap();
        for blob in blobs {
            project
                .blobs
                .insert(hex(&Sha256::digest(blob)), blob.to_vec());
        }
        project.revisions.push((revision, manifest));
    }
}

use project as project_route;
