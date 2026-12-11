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
//! Upload and fetch: a rig's project against the hub's. A fetch fills the
//! arrivals folder ([`crate::deliver`]), from where a take puts it in place;
//! what the hub is told of the rig is made from the rig's own status
//! ([`Rig::report_of`]).

use std::path::{Path, PathBuf};
use std::time::Duration;

use mtrack_core::project::{self, FileEntry, Manifest, Report, hash_file};

use super::client::{Client, HubError, Poll};
use super::protocol::{
    ACCESS_DENIED, ArrivedReport, DeclinedReport, EXPIRED_TOKEN, KeptReport, Newest,
    PairingStarted, Revision, RigReport, TakenReport,
};
use super::state::{self as hub_state, Credentials};
use crate::deliver::apply::{self, file_at};
use crate::deliver::arrival::{self, Marker};
use crate::deliver::pull::{self, Fail};
use crate::deliver::record::Delivered;
use crate::deliver::state::{LOCK_WAIT, StateDir, remove_dir};
use crate::deliver::take;

/// What went wrong with an upload or a fetch.
#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("this project is not paired with a hub")]
    NotPaired,
    #[error(transparent)]
    Hub(#[from] HubError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Scan(#[from] project::ScanError),
    /// The project here does not load, so it is not sent.
    #[error("this project does not load, so it was not uploaded: {0}")]
    DoesNotLoad(String),
    /// The project here has files a copy made from the hub could not have.
    #[error("this project cannot be uploaded as it is: {0}")]
    NotUploadable(String),
    #[error("{0}")]
    Deliver(#[from] crate::deliver::take::DeliverError),
    /// The hub's revision is not a project: nothing of it was fetched.
    #[error("the hub's revision is not one this rig can take: {0}")]
    BadRevision(String),
    /// Files here were written while the upload was sending them.
    #[error(
        "files in this project were written while they were being sent, so no revision was \
         saved. Stop what is writing them and upload again"
    )]
    ChangedMeanwhile,
    /// The hub has nothing to fetch.
    #[error("nothing has been uploaded to this project yet")]
    NothingToPull,
    /// A fetch could not reach the hub, so nothing here was changed: the
    /// rig is still on `on`, the revision it plays.
    #[error(
        "the hub at {hub} can't be reached: {cause}. Nothing here was changed: {}. Pull again \
         once the hub can be reached",
        still_on(.on.as_ref(), *.changed_here)
    )]
    Unreachable {
        hub: String,
        cause: String,
        on: Option<Revision>,
        changed_here: bool,
    },
    /// The pairing code was not entered in time, or was refused.
    #[error("the pairing was not completed: {0}")]
    NotPairedInTime(&'static str),
}

/// What a rig that could not fetch is left on.
fn still_on(on: Option<&Revision>, changed_here: bool) -> String {
    match (on, changed_here) {
        (Some(on), false) => format!(
            "this rig is still on revision {} and plays it from its own copy",
            on.number
        ),
        (Some(on), true) => format!(
            "this rig is still on revision {}, with the changes made here since, and plays it \
             from its own copy",
            on.number
        ),
        (None, _) => "this rig has no revision from the hub yet".to_string(),
    }
}

/// A paired project on this rig.
pub struct Rig {
    config_path: PathBuf,
    state: StateDir,
    credentials: Credentials,
    client: Client,
    /// The host the player picks its hardware profile by, told to the hub
    /// with every report. Resolved as the player resolves it, in this
    /// process: a player started with another `MTRACK_HOSTNAME` than the
    /// one `mtrack hub` runs with picks by its own.
    hostname: String,
}

/// What an upload did.
#[derive(Debug, PartialEq, Eq)]
pub enum Uploaded {
    /// The hub already had exactly these files as its current revision.
    UpToDate(Revision),
    /// A new revision; `sent` files had to be sent for it. `report` is what
    /// loading the project here found.
    Saved {
        revision: Revision,
        sent: usize,
        report: Report,
    },
}

/// Where a project stands, for `mtrack hub status`.
#[derive(Debug)]
pub struct Status {
    pub credentials: Credentials,
    /// The revision the files were last at, if any.
    pub revision: Option<Revision>,
    /// Whether the files have changed since.
    pub local_changes: bool,
    /// Whether a pull can be undone.
    pub undoable: bool,
}

/// The least a rig waits between asks for a pairing's token, whatever the
/// hub says.
const LEAST_POLL: Duration = if cfg!(test) {
    Duration::from_millis(5)
} else {
    Duration::from_secs(1)
};

/// The longest a rig waits for a pairing code to be entered, whatever the
/// hub says.
const LONGEST_PAIRING: Duration = Duration::from_secs(60 * 60);

impl Rig {
    /// The paired project whose player config is at `config_path`.
    pub fn open(config_path: &Path) -> Result<Rig, SyncError> {
        let state = StateDir::of_config(config_path);
        // A rig from before deliveries keeps its pairing in `.mtrack-hub`
        // until it is moved.
        drop(take::lock_beside_player(&state)?);
        Rig::paired(config_path)?.ok_or(SyncError::NotPaired)
    }

    /// The paired project whose player config is at `config_path`, as a
    /// running player reads it: without the lock, which would finish a take
    /// cut short under a song. None when it is not paired.
    pub fn paired(config_path: &Path) -> Result<Option<Rig>, SyncError> {
        let state = StateDir::of_config(config_path);
        let Some(credentials) = hub_state::credentials(&state)? else {
            return Ok(None);
        };
        let client = Client::new(&credentials.hub, Some(credentials.token.clone()))?;
        Ok(Some(Rig {
            config_path: config_path.to_path_buf(),
            state,
            credentials,
            client,
            hostname: mtrack_core::config::resolve_hostname(),
        }))
    }

    pub fn state(&self) -> &StateDir {
        &self.state
    }

    pub fn client(&self) -> &Client {
        &self.client
    }

    fn project(&self) -> &Path {
        self.state.project()
    }

    /// The lock, a take cut short finished under it unless a player runs,
    /// whose start finished it and which may be playing.
    fn lock(&self) -> Result<crate::deliver::state::Lock, SyncError> {
        Ok(take::lock_beside_player(&self.state)?)
    }

    /// The project's files as they are.
    fn local(&self) -> Result<Manifest, SyncError> {
        Ok(Manifest::of_dir(self.project())?)
    }

    fn changed_since(recorded: Option<&Delivered>, local: &Manifest) -> bool {
        match recorded.and_then(|recorded| recorded.files.as_ref()) {
            Some(files) => *files != local.files,
            // Never taken, or its files not known: any file here is this
            // rig's own.
            None => !local.files.is_empty(),
        }
    }

    /// The hub's revision the project was recorded at, if any.
    fn recorded_revision(&self) -> Result<Option<Revision>, SyncError> {
        Ok(self
            .state
            .delivered_record()?
            .as_ref()
            .and_then(hub_state::revision))
    }

    /// Tells the hub where the rig stands, read from its files, the lock
    /// held. With a player running, which alone knows what plays and what
    /// waits, only the revision is said, as a report that leaves the rest
    /// as the player last said it. The rig is where it is whether or not
    /// the hub hears, so a hub that cannot be told is only logged.
    async fn report_locked(&self) {
        let told = async {
            if self.state.player_running() {
                let report = RigReport {
                    revision: self.state.delivered_record()?.and_then(|r| r.source_id),
                    hostname: Some(self.hostname.clone()),
                    ..RigReport::default()
                };
                return Ok(self.client.send_report(&report).await?);
            }
            let status = take::status(&self.state)?;
            self.report_status(&status).await
        }
        .await;
        if let Err(e) = told {
            tracing::warn!("The hub was not told where this rig stands: {e}");
        }
    }

    /// Where the project stands, without asking the hub. A pull that was
    /// cut short is finished first.
    pub fn status(&self) -> Result<Status, SyncError> {
        let _lock = self.lock()?;
        let local = self.local()?;
        let recorded = self.state.delivered_record()?;
        Ok(Status {
            credentials: self.credentials.clone(),
            local_changes: Self::changed_since(recorded.as_ref(), &local),
            revision: recorded.as_ref().and_then(hub_state::revision),
            undoable: apply::undoable(&self.state)?.is_some(),
        })
    }

    /// Sends this rig's project to the hub as its next revision: the files
    /// the hub lacks, then the manifest. After it there is no take to undo.
    /// Not sent: a project whose config
    /// does not load here, and one a copy made from the hub could not be
    /// the same as (a file a song uses from outside the project, two names
    /// that differ only by case).
    pub async fn upload(&self) -> Result<Uploaded, SyncError> {
        let _lock = self.lock()?;
        let local = self.local()?;
        let report =
            project::check(&self.config_path).map_err(|e| SyncError::DoesNotLoad(e.to_string()))?;
        if let Some(outside) = report.outside.first() {
            return Err(SyncError::NotUploadable(format!(
                "a song uses {}, which is not one of the project's files (it is outside the \
                 project's folder, or under a name starting with a dot)",
                outside.display()
            )));
        }
        // What another rig will check before it takes the revision.
        local
            .validate()
            .map_err(|e| SyncError::NotUploadable(e.to_string()))?;

        let remote = self.client.project().await?;
        if let Some(current) = &remote.revision
            && self.client.manifest(current).await? == local
        {
            self.state
                .set_delivered(Some(&hub_state::record(current, &local, None)))?;
            self.report_locked().await;
            return Ok(Uploaded::UpToDate(current.clone()));
        }

        let mut hashes: Vec<String> = local.files.values().map(|e| e.sha256.clone()).collect();
        hashes.sort();
        hashes.dedup();
        let missing = self.client.missing(hashes).await?;
        let mut sent = 0;
        for upload in &missing {
            // Any file of that hash: they are the same bytes.
            let Some((path, entry)) = local
                .files
                .iter()
                .find(|(_, entry)| entry.sha256 == upload.sha256)
            else {
                continue;
            };
            let file = file_at(self.project(), path);
            // The file as it is now, which a write since the scan may have
            // changed: the manifest must name what was sent.
            if &hash_file(&file)? != entry {
                return Err(SyncError::ChangedMeanwhile);
            }
            tracing::info!(path, size = entry.size, "Uploading");
            self.client.upload(upload, &file, entry.size).await?;
            sent += 1;
        }

        let base = self.recorded_revision()?;
        let revision = self.client.create_revision(base.as_ref(), &local).await?;
        self.state
            .set_delivered(Some(&hub_state::record(&revision, &local, None)))?;
        // The project has moved on from the pull an undo would take back:
        // undoing it now would put old files under a revision made since.
        remove_dir(&self.state.previous())?;
        self.report_locked().await;
        Ok(Uploaded::Saved {
            revision,
            sent,
            report,
        })
    }

    /// Fetches `want` into the arrivals folder, to be taken there
    /// ([`crate::deliver`]), resuming from whatever of it is there already.
    /// Nothing the player reads is touched. An arrival from another source
    /// is replaced only when `replace_other`: one carried in by hand or
    /// pulled from elsewhere is the rig's people's, and the hub's fetches
    /// wait until it is taken or cleared.
    pub async fn fetch(
        &self,
        want: &Newest,
        replace_other: bool,
        progress: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<Fetched, SyncError> {
        let record = self.state.delivered_record()?;
        if record.as_ref().and_then(|r| r.source_id.as_ref()) == Some(&want.id) {
            return Ok(Fetched::Plays);
        }
        let _pulling = {
            let state = self.state.clone();
            crate::deliver::blocking(move || Ok(state.pull_lock(LOCK_WAIT)?)).await?
        };
        match arrival::read(&self.state) {
            Ok(Some(there)) if there.marker.source_id.as_ref() == Some(&want.id) && there.whole => {
                return Ok(Fetched::There);
            }
            Ok(Some(there))
                if !replace_other && there.marker.source.as_deref() != Some(hub_state::SOURCE) =>
            {
                return Ok(Fetched::OtherWaits(there.source()));
            }
            _ => {}
        }
        let revision = want.revision();
        let manifest = self.client.manifest(&revision).await?;
        manifest
            .validate()
            .map_err(|e| SyncError::BadRevision(e.to_string()))?;
        let marker = Marker {
            format: crate::deliver::arrival::FORMAT,
            version: revision.number,
            source: Some(hub_state::SOURCE.to_string()),
            sent: want.sent_at.clone(),
            by: want.sent_by.clone(),
            source_id: Some(revision.id),
            files: Some(manifest.files),
            stopped: None,
        };
        let plays = record.as_ref().and_then(|record| record.version);
        let plays_source = record.and_then(|record| record.source);
        let blobs = HubBlobs {
            client: &self.client,
        };
        Ok(Fetched::Arrived(
            pull::fill(&self.state, &blobs, marker, plays, plays_source, progress).await?,
        ))
    }

    /// Fetches the revision this rig is to be on into the arrivals folder,
    /// replacing whatever is there, for `mtrack hub pull` to take: the
    /// revision, and what the fetch found.
    pub async fn fetch_target(
        &self,
        progress: &mut (dyn FnMut(u64, u64) + Send),
    ) -> Result<(Revision, Fetched), SyncError> {
        let fetched = async {
            let remote = self.client.project().await?;
            let target = remote.target().ok_or(SyncError::NothingToPull)?;
            let fetched = self.fetch(&target, true, progress).await?;
            Ok::<_, SyncError>((target.revision(), fetched))
        }
        .await;
        fetched.map_err(|e| self.unreachable(e))
    }

    /// `e`, said as the hub being out of reach when that is what it was:
    /// nothing that plays was changed.
    fn unreachable(&self, e: SyncError) -> SyncError {
        let SyncError::Hub(hub) = &e else {
            return e;
        };
        let Some(cause) = hub.unreachable() else {
            return e;
        };
        let recorded = self.state.delivered_record().ok().flatten();
        let changed_here = self
            .local()
            .is_ok_and(|local| Self::changed_since(recorded.as_ref(), &local));
        SyncError::Unreachable {
            hub: self.credentials.hub.clone(),
            cause,
            on: recorded.as_ref().and_then(hub_state::revision),
            changed_here,
        }
    }

    /// What the hub is told of where the rig stands, from `status`, the
    /// rig's own words for it ([`crate::deliver::take::status`]).
    pub fn report_of(&self, status: &take::Status) -> Result<RigReport, SyncError> {
        let record = self.state.delivered_record()?;
        let revision = record.as_ref().and_then(|record| record.source_id.clone());
        let arrived = match (&status.arrived, arrival::read(&self.state)) {
            (Some(arrived), Ok(Some(there))) if there.marker.version == arrived.version => {
                there.marker.source_id.map(|revision| ArrivedReport {
                    revision,
                    whole: arrived.whole,
                    have_bytes: arrived.have_bytes,
                    total_bytes: arrived.total_bytes,
                })
            }
            _ => None,
        };
        let kept = status
            .changed_here
            .iter()
            .map(|changed| KeptReport {
                unit: changed.unit.clone(),
                name: status.names.get(&changed.unit).cloned(),
                place: changed.place.as_str().to_string(),
                device: changed.device.clone(),
                at: changed.at.clone(),
            })
            .collect();
        let taken = status.taken.as_ref().map(|taken| TakenReport {
            revision: revision.clone(),
            at: taken.at.clone(),
            place: taken.place.as_str().to_string(),
            device: taken.device.clone(),
        });
        let declined = arrival::not_now(&self.state)?.and_then(|said| {
            Some(DeclinedReport {
                revision: said.source_id?,
                at: said.at,
                place: said.by.place.as_str().to_string(),
                device: said.by.device,
            })
        });
        Ok(RigReport {
            revision,
            hostname: Some(self.hostname.clone()),
            arrived,
            kept: Some(kept),
            taken,
            waits_for_song: Some(status.waits_for_song),
            playing: status.playing.clone(),
            declined,
        })
    }

    /// Tells the hub where the rig stands, as `status` says.
    pub async fn report_status(&self, status: &take::Status) -> Result<(), SyncError> {
        Ok(self.client.send_report(&self.report_of(status)?).await?)
    }

    /// Tells the hub where the rig stands, read from its files, with no
    /// player running: after a command moved the rig. The rig is where it
    /// is whether or not the hub hears, so a hub that cannot be told is
    /// only logged.
    pub async fn tell(&self) {
        match self.lock() {
            Ok(_lock) => self.report_locked().await,
            Err(e) => tracing::warn!("The hub was not told where this rig stands: {e}"),
        }
    }
}

/// What [`Rig::fetch`] found or did.
#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    /// The rig plays it already.
    Plays,
    /// It is in the arrivals folder whole already.
    There,
    /// Another source's arrival, named as it is said, waits there.
    OtherWaits(String),
    /// It arrived.
    Arrived(crate::deliver::pull::Pulled),
}

/// The hub's files, fetched for [`pull::fill`].
struct HubBlobs<'a> {
    client: &'a Client,
}

impl pull::Blobs for HubBlobs<'_> {
    fn said(&self) -> String {
        hub_state::SOURCE.to_string()
    }

    fn blob<'a>(
        &'a self,
        entry: &'a FileEntry,
        path: &'a str,
        to: &'a Path,
    ) -> futures_util::future::BoxFuture<'a, Result<(), Fail>> {
        Box::pin(async move {
            self.client.download(entry, to).await.map_err(|e| match e {
                HubError::Corrupt(_) => Fail::Refused(format!(
                    "{path} is not the file its manifest names (its hash differs)"
                )),
                HubError::Refused { status: 404, .. } => Fail::Missing,
                HubError::Refused {
                    status: status @ (408 | 429 | 500..=599),
                    ..
                } => Fail::Again(format!("the hub answered {status} for {path}")),
                HubError::Refused { .. } => Fail::Refused(e.to_string()),
                other => match other.unreachable() {
                    Some(_) if matches!(&other, HubError::Http(http) if http.is_connect()) => {
                        Fail::Again(other.to_string())
                    }
                    _ => Fail::Again(format!(
                        "the connection dropped at {}",
                        crate::deliver::words::clock(&crate::deliver::record::now())
                    )),
                },
            })
        })
    }
}

/// Pairs the project whose player config is at `config_path` with the hub at
/// `hub`: starts a pairing, hands its code to `show` for a person to enter,
/// and waits until they have or the code runs out. A project paired before
/// with another hub or project starts afresh: what it was recorded as, and
/// its undo, were about that one.
pub async fn pair(
    config_path: &Path,
    hub: &str,
    rig_name: &str,
    show: impl FnOnce(&PairingStarted),
) -> Result<Credentials, SyncError> {
    let state = StateDir::of_config(config_path);
    let _lock = crate::deliver::take::lock(&state)?;
    let client = Client::new(hub, None)?;
    let started = client.start_pairing(rig_name).await?;
    show(&started);

    let mut interval = Duration::from_secs(started.interval).max(LEAST_POLL);
    let patience = Duration::from_secs(started.expires_in).min(LONGEST_PAIRING);
    let deadline = tokio::time::Instant::now() + patience;
    let paired = loop {
        tokio::time::sleep(interval).await;
        match client.poll_pairing(&started.device_code).await {
            Ok(Poll::Paired(paired)) => break paired,
            Ok(Poll::Pending) => {}
            Ok(Poll::SlowDown) => interval += Duration::from_secs(5),
            Err(HubError::Refused { error, .. }) if error == EXPIRED_TOKEN => {
                return Err(SyncError::NotPairedInTime(
                    "the code ran out before it was entered",
                ));
            }
            Err(HubError::Refused { error, .. }) if error == ACCESS_DENIED => {
                return Err(SyncError::NotPairedInTime("it was refused in the hub"));
            }
            Err(e) => return Err(e.into()),
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(SyncError::NotPairedInTime(
                "the code ran out before it was entered",
            ));
        }
    };
    let credentials = Credentials {
        hub: hub.trim_end_matches('/').to_string(),
        token: paired.token,
        rig: paired.rig,
        project: paired.project,
    };
    let same = hub_state::credentials(&state)?.is_some_and(|before| {
        before.hub == credentials.hub && before.project.id == credentials.project.id
    });
    if !same {
        hub_state::forget_sync(&state)?;
    }
    hub_state::set_credentials(&state, &credentials)?;
    Ok(credentials)
}

#[cfg(test)]
mod tests;
