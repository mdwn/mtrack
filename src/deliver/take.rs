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
//! Taking an arrival, undoing a take, swapping a set-aside unit, and saying
//! where a rig stands.
//!
//! A take compares three versions of each unit ([`super::units`]): what was
//! delivered last (`delivered.json`), what is on the rig, and what arrived.
//!
//! | Unit is | The take |
//! | --- | --- |
//! | unchanged here | takes the arrival's copy |
//! | changed here, and the arrival doesn't change it | keeps the rig's |
//! | changed here, and the arrival changes it too | keeps the rig's, and sets the arrival's aside |
//! | added here, and absent from the arrival | keeps it |
//! | deleted here, and changed in the arrival | stays deleted; the arrival's copy is set aside |
//!
//! A rig with no record of a take's files (one never delivered to, or
//! migrated from a record that no longer fits its files) can't tell what
//! changed here from what the files are, so its first take goes by
//! `changes.json`: a unit mtrack recorded an edit to is kept, and the
//! arrival's copy set aside (one the edit removed stays removed); every
//! other unit the arrival has takes the arrival's copy. What that replaces
//! is in `previous/`, so the take's undo puts a change made by hand back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use mtrack_core::project::{self, Manifest, Report};
use serde::Serialize;

use super::apply::{self, Journal, Kind, Source, changed, file_at};
use super::arrival;
use super::changes::{Change, unit_stamp};
use super::hashes::manifest_of;
use super::record::{By, Delivered, FORMAT, Where, now};
use super::state::{Lock, StateDir, remove_dir};
use super::units::{self, Files, Units};

/// What a take says when there is nothing whole to take.
pub const NOTHING_ARRIVED: &str = "Nothing has arrived whole, so there is nothing to take.";

/// Why a command did nothing. Each kind has its exit code
/// ([`DeliverError::exit_code`]), the same for every command.
#[derive(Debug, thiserror::Error)]
pub enum DeliverError {
    /// There was nothing to do: nothing has arrived whole, nothing to undo,
    /// the rig already plays it.
    #[error("{0}")]
    Nothing(String),
    /// Refused, with nothing changed: it does not load, a file is not the
    /// one named, a unit is not set aside.
    #[error("{0}")]
    Refused(String),
    /// Not now, with nothing changed: another command held the project, or
    /// files were written meanwhile. Run it again.
    #[error("{0}")]
    Again(String),
    #[error(transparent)]
    Io(std::io::Error),
    #[error("{0}")]
    Scan(#[from] project::ScanError),
}

impl From<std::io::Error> for DeliverError {
    fn from(e: std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::WouldBlock {
            DeliverError::Again(e.to_string())
        } else {
            DeliverError::Io(e)
        }
    }
}

impl DeliverError {
    /// The command line's exit code for it.
    pub fn exit_code(&self) -> i32 {
        match self {
            DeliverError::Nothing(_) => 3,
            DeliverError::Refused(_) => 4,
            DeliverError::Again(_) => 75,
            DeliverError::Io(_) | DeliverError::Scan(_) => 1,
        }
    }

    /// Its kind, as `--json` names it.
    pub fn kind(&self) -> &'static str {
        match self {
            DeliverError::Nothing(_) => "nothing",
            DeliverError::Refused(_) => "refused",
            DeliverError::Again(_) => "again",
            DeliverError::Io(_) | DeliverError::Scan(_) => "failed",
        }
    }
}

/// The lock, a cut-short take finished under it, waiting
/// [`super::state::LOCK_WAIT`] at most for another command to let it go.
pub fn lock(state: &StateDir) -> Result<Lock, DeliverError> {
    lock_waiting(state, super::state::LOCK_WAIT)
}

/// The lock, as a command takes it beside a player that may be playing:
/// with a player running, which finished any take cut short when it
/// started, the journal is left alone; with none, as [`lock`].
pub fn lock_beside_player(state: &StateDir) -> Result<Lock, DeliverError> {
    if state.player_running() {
        Ok(state.lock()?)
    } else {
        lock(state)
    }
}

/// [`lock`], waiting `wait` at most.
pub fn lock_waiting(state: &StateDir, wait: std::time::Duration) -> Result<Lock, DeliverError> {
    let lock = state.lock_waiting(wait)?;
    if apply::recover(state)? {
        tracing::info!("Finished a take that was cut short");
    }
    Ok(lock)
}

/// "This rig still plays v14.", or nothing for a rig that has taken
/// nothing.
fn still_plays(plays: Option<u64>) -> String {
    plays
        .map(|plays| format!(" This rig still plays v{plays}."))
        .unwrap_or_default()
}

/// The Refused sentence.
fn cant_take(version: Option<u64>, what: &str, plays: Option<u64>) -> String {
    match version {
        Some(version) => format!("v{version} can't be taken: {what}.{}", still_plays(plays)),
        None => format!(
            "What has arrived can't be taken: {what}.{}",
            still_plays(plays)
        ),
    }
}

/// What a take does to each unit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Decision {
    /// The project's files after it.
    pub target: Manifest,
    /// The arrival's files set aside, not put in place.
    pub set_aside: Vec<String>,
    /// The units kept with the arrival's copy set aside.
    pub kept: Vec<String>,
}

/// The units mtrack recorded an edit to, whether or not their files have
/// moved on since: what counts as changed here before a first take.
#[derive(Clone, Debug, Default)]
pub struct Edited {
    /// Units the rig has, edited.
    pub units: BTreeSet<String>,
    /// Units an edit removed.
    pub removed: BTreeSet<String>,
}

impl Edited {
    fn of(recorded: &[Change]) -> Edited {
        let mut edited = Edited::default();
        for change in recorded {
            if change.removed() {
                edited.removed.insert(change.unit.clone());
            } else {
                edited.units.insert(change.unit.clone());
            }
        }
        edited
    }

    /// Whether `unit`, as the rig has it (`here`), counts as changed here
    /// when there is no version to compare it with.
    fn changed(&self, unit: &str, here: Option<&Files>) -> bool {
        match here {
            Some(_) => self.units.contains(unit),
            None => self.removed.contains(unit),
        }
    }
}

/// The take's table, unit by unit: `delivered` is what was taken last, if
/// known; `edited` the units mtrack recorded an edit to, which count as
/// changed here when `delivered` is not known; `rig` what the project
/// holds; `arrival` what arrived.
pub fn decide(
    units: &Units,
    delivered: Option<&Manifest>,
    edited: &Edited,
    rig: &Manifest,
    arrival: &Manifest,
) -> Decision {
    let delivered = delivered.map(|m| units.split(m));
    let rig = units.split(rig);
    let arrival = units.split(arrival);
    let all: BTreeSet<&String> = rig.keys().chain(arrival.keys()).collect();
    let mut decision = Decision::default();
    for unit in all {
        let here = rig.get(unit);
        let there = arrival.get(unit);
        let last = delivered.as_ref().map(|d| d.get(unit));
        let changed_here = match last {
            Some(last) => here != last,
            // A unit the arrival does not have is kept: with nothing to
            // compare it with, its absence is not a change the arrival makes.
            // One an edit removed stays removed.
            None => (here.is_some() && there.is_none()) || edited.changed(unit, here),
        };
        let arrival_changes = match last {
            Some(last) => there != last,
            None => true,
        };
        let keep = |files: Option<&Files>, target: &mut Manifest| {
            if let Some(files) = files {
                target.files.extend(files.clone());
            }
        };
        if !changed_here {
            keep(there, &mut decision.target);
        } else {
            keep(here, &mut decision.target);
            if arrival_changes
                && here != there
                && let Some(there) = there
            {
                decision.set_aside.extend(there.keys().cloned());
                decision.kept.push(unit.clone());
            }
        }
    }
    decision
}

/// Loads the project as it would be once `manifest` is in place, with the
/// player's own loader, before anything is: a tree of links in
/// `.mtrack/view`, to the file in `source` for each path in `incoming` and
/// else to the project's own. What it reports is by the path the file will
/// have.
pub fn check_as_it_would_be(
    state: &StateDir,
    config_name: &str,
    manifest: &Manifest,
    incoming: &BTreeSet<&String>,
    source: &Path,
) -> Result<Report, String> {
    let view = state.dir().join("view");
    let built = (|| {
        remove_dir(&view)?;
        for path in manifest.files.keys() {
            let from = if incoming.contains(path) {
                file_at(source, path)
            } else {
                file_at(state.project(), path)
            };
            let link = file_at(&view, path);
            if let Some(parent) = link.parent() {
                std::fs::create_dir_all(parent)?;
            }
            link_or_copy(&std::path::absolute(&from)?, &link)?;
        }
        Ok::<_, std::io::Error>(())
    })();
    if let Err(e) = built {
        let _ = std::fs::remove_dir_all(&view);
        return Err(e.to_string());
    }
    let checked = project::check(&view.join(config_name)).map_err(|e| e.to_string());
    // Where the files will be, not where they were looked at: the loader
    // names a file by where its link leads, which for an incoming one is
    // the source folder.
    let seen_at =
        [&view, source].map(|dir| dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf()));
    let _ = std::fs::remove_dir_all(&view);
    checked.map(|mut report| {
        for (file, _) in &mut report.problems {
            if let Some(relative) = seen_at.iter().find_map(|dir| file.strip_prefix(dir).ok()) {
                *file = state.project().join(relative);
            }
        }
        // The links are to files of the project or of the source: none is
        // outside it, whatever resolving them says.
        report.outside.clear();
        report
    })
}

#[cfg(unix)]
fn link_or_copy(source: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(source, link)
}

#[cfg(not(unix))]
fn link_or_copy(source: &Path, link: &Path) -> std::io::Result<()> {
    std::fs::copy(source, link).map(|_| ())
}

/// The player config's file name, as a version must hold it.
fn config_name(config_path: &Path) -> &str {
    config_path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("mtrack.yaml")
}

/// A take, worked out and checked, not yet made.
#[derive(Debug)]
pub struct Plan {
    pub version: u64,
    pub source: String,
    /// The source's own name for the version ([`arrival::Marker::source_id`]).
    pub source_id: Option<String>,
    pub plays: Option<u64>,
    pub rig: Manifest,
    pub incoming: Manifest,
    pub decision: Decision,
    pub record_before: Option<Delivered>,
    /// What loading the project as it would be found.
    pub report: Report,
    /// The project's files' stamps when the plan was made.
    stamps: super::changes::Stamps,
}

/// Works out a take of what has arrived and checks it, changing nothing:
/// the arrival is whole, each file is the one named, it loads with the
/// player's own loader, and nothing would stop a move part-way. The lock
/// must be held.
pub fn plan(state: &StateDir, config_path: &Path) -> Result<Plan, DeliverError> {
    let record_before = state.delivered_record()?;
    let plays = record_before.as_ref().and_then(|r| r.version);
    let arrival = match arrival::read(state) {
        Ok(Some(arrival)) if arrival.whole => arrival,
        Ok(_) => return Err(DeliverError::Nothing(NOTHING_ARRIVED.to_string())),
        Err(e) => return Err(DeliverError::Refused(cant_take(None, &e, plays))),
    };
    let version = arrival.marker.version;
    let refused = |what: &str| DeliverError::Refused(cant_take(Some(version), what, plays));
    let incoming = arrival::manifest(state, &arrival).map_err(|e| refused(&e))?;
    incoming.validate().map_err(|e| refused(&e.to_string()))?;
    let config = config_name(config_path);
    if !incoming.files.contains_key(config) {
        return Err(refused(&format!("it has no player config named {config}")));
    }
    if let Some(record) = &record_before
        && record.version == Some(version)
        && record.files.as_ref() == Some(&incoming.files)
    {
        return Err(DeliverError::Nothing(format!(
            "This rig already plays v{version}."
        )));
    }
    let stamps = project::stamps(state.project())?;
    let rig = manifest_of(state, state.project())?;
    let delivered = record_before.as_ref().and_then(Delivered::manifest);
    let mut all = vec![&rig, &incoming];
    all.extend(delivered.as_ref());
    let units = Units::of(&all);
    let edited = Edited::of(&state.changes_recorded()?);
    let decision = decide(&units, delivered.as_ref(), &edited, &rig, &incoming);
    let from_next: BTreeSet<&String> = changed(&rig, &decision.target).collect();
    let report = check_as_it_would_be(state, config, &decision.target, &from_next, &state.next())
        .map_err(|e| refused(&format!("it does not load ({e})")))?;
    apply::preflight(state, &rig, &decision.target).map_err(|e| refused(&e.to_string()))?;
    Ok(Plan {
        version,
        source: arrival.source(),
        source_id: arrival.marker.source_id.clone(),
        plays,
        rig,
        incoming,
        decision,
        record_before,
        report,
        stamps,
    })
}

/// What a take did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Taken {
    pub version: u64,
    /// The units kept, with the arrival's copy set aside.
    pub kept: Vec<String>,
    /// The songs that did not load, by file, as the player will say.
    pub problems: Vec<(PathBuf, String)>,
}

/// Takes what has arrived, as `by`: the whole of [`plan`], and then the
/// moves. The lock must be held. Nothing is changed unless it all is.
pub fn take_locked(state: &StateDir, config_path: &Path, by: &By) -> Result<Taken, DeliverError> {
    take_planned(state, plan(state, config_path)?, by)
}

/// [`take_locked`], of `version` alone: a take that waited for a song is
/// of the version it was asked for, and what has arrived may have been
/// replaced meanwhile.
pub fn take_version_locked(
    state: &StateDir,
    config_path: &Path,
    by: &By,
    version: u64,
) -> Result<Taken, DeliverError> {
    let plan = plan(state, config_path)?;
    if plan.version != version {
        return Err(not_in_place(version, &plan));
    }
    take_planned(state, plan, by)
}

/// Why a take of `version` was refused when `plan`'s version arrived in
/// its place.
pub fn not_in_place(version: u64, plan: &Plan) -> DeliverError {
    DeliverError::Refused(format!(
        "v{version} was not taken: v{} has arrived in its place.{}",
        plan.version,
        still_plays(plan.plays)
    ))
}

fn take_planned(state: &StateDir, plan: Plan, by: &By) -> Result<Taken, DeliverError> {
    // The same, no file was added, removed or written since the plan read
    // them: what a player saving a song does.
    if project::stamps(state.project())? != plan.stamps {
        return Err(DeliverError::Again(
            "Files in this project were written while the take was being checked, so \
             nothing was put in place. Run it again."
                .to_string(),
        ));
    }
    let mut journal = Journal::new(
        Kind::Take,
        Source::Next,
        plan.rig.clone(),
        plan.decision.target.clone(),
        plan.record_before.clone(),
        Some(Delivered {
            format: FORMAT,
            version: Some(plan.version),
            source: Some(plan.source.clone()),
            source_id: plan.source_id.clone(),
            taken_at: Some(now()),
            taken: Some(by.clone()),
            files: Some(plan.incoming.files.clone()),
        }),
    );
    journal.set_aside = plan.decision.set_aside.clone();
    journal.set_aside_as = Some(plan.version);
    apply::apply(state, &journal)?;
    arrival::clear_not_now(state)?;
    Ok(Taken {
        version: plan.version,
        kept: plan.decision.kept,
        problems: plan.report.problems,
    })
}

/// [`take_locked`], the lock taken for it.
pub fn take(state: &StateDir, config_path: &Path, by: &By) -> Result<Taken, DeliverError> {
    let _lock = lock(state)?;
    take_locked(state, config_path, by)
}

/// Puts back what the last take replaced, with no network: the version
/// before it, but for any unit changed here since the take, which stays as
/// it is. The version it is back to, when it is one.
pub fn undo(state: &StateDir) -> Result<Option<u64>, DeliverError> {
    let _lock = lock(state)?;
    undo_locked(state)
}

/// [`undo`], the lock held by the caller.
pub fn undo_locked(state: &StateDir) -> Result<Option<u64>, DeliverError> {
    let Some(previous) = apply::undoable(state)? else {
        return Err(DeliverError::Nothing(
            "There is no take to undo.".to_string(),
        ));
    };
    let record = state.delivered_record()?;
    let rig = manifest_of(state, state.project())?;
    apply::undo(state, record, &rig, true)?;
    Ok(previous.record.and_then(|record| record.version))
}

/// Which copy of a unit is set aside.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Copy {
    /// The arrival's: the rig's is in place.
    Arrival,
    /// The rig's: the arrival's is in place.
    Rig,
}

/// The units of the version the rig plays that have a copy set aside, each
/// with which copy it is, in the context of `rig` and `delivered`.
fn set_aside_units(
    state: &StateDir,
    plays: u64,
    rig: &Manifest,
    delivered: Option<&Manifest>,
) -> Result<BTreeMap<String, Copy>, DeliverError> {
    let dir = state.set_aside(plays);
    if !dir.is_dir() {
        return Ok(BTreeMap::new());
    }
    let paths: Vec<String> = project::stamps(&dir)?.into_keys().collect();
    let mut all: Vec<&str> = paths.iter().map(String::as_str).collect();
    all.extend(rig.files.keys().map(String::as_str));
    if let Some(delivered) = delivered {
        all.extend(delivered.files.keys().map(String::as_str));
    }
    let units = Units::of_paths(all.into_iter());
    let here = units.split(rig);
    let last = delivered.map(|d| units.split(d));
    let mut found = BTreeMap::new();
    for path in &paths {
        let unit = units.unit(path).to_string();
        let as_delivered = last
            .as_ref()
            .is_some_and(|last| last.get(&unit) == here.get(&unit));
        found.insert(
            unit,
            if as_delivered {
                Copy::Rig
            } else {
                Copy::Arrival
            },
        );
    }
    Ok(found)
}

/// What a swap did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Swapped {
    pub unit: String,
    pub version: u64,
    /// The copy now in place.
    pub now: Copy,
}

/// Puts the set-aside copy of `unit` (its path, or a song's name) in
/// place, and sets the copy that was there aside in its place: `to` says
/// which copy is wanted, so asking for the one already in place is
/// nothing to do. Neither the take's undo nor the record is touched.
pub fn swap(
    state: &StateDir,
    config_path: &Path,
    unit: &str,
    to: Copy,
) -> Result<Swapped, DeliverError> {
    let _lock = lock(state)?;
    swap_locked(state, config_path, unit, to)
}

/// [`swap`], the lock held by the caller.
pub fn swap_locked(
    state: &StateDir,
    config_path: &Path,
    unit: &str,
    to: Copy,
) -> Result<Swapped, DeliverError> {
    let record = state.delivered_record()?;
    let Some(plays) = record.as_ref().and_then(|r| r.version) else {
        return Err(DeliverError::Nothing(
            "This rig has taken no version, so nothing is set aside.".to_string(),
        ));
    };
    let rig = manifest_of(state, state.project())?;
    let delivered = record.as_ref().and_then(Delivered::manifest);
    let aside = set_aside_units(state, plays, &rig, delivered.as_ref())?;
    let dir = state.set_aside(plays);
    let set_aside_manifest = manifest_of(state, &dir)?;
    let mut all = vec![&rig, &set_aside_manifest];
    all.extend(delivered.as_ref());
    let units = Units::of(&all);
    let Some((unit, copy)) = aside
        .iter()
        .find(|(path, _)| *path == unit || units::name(&units, path) == unit)
        .map(|(path, copy)| (path.clone(), *copy))
    else {
        return Err(DeliverError::Refused(format!(
            "v{plays} set nothing called {unit} aside."
        )));
    };
    let name = units::name(&units, &unit);
    // The copy wanted in place must be the one set aside.
    if copy != to {
        return Err(DeliverError::Nothing(match to {
            Copy::Arrival => format!("{name} is v{plays}'s already."),
            Copy::Rig => format!("{name} is the rig's already."),
        }));
    }
    let mut target = rig.clone();
    target.files.retain(|path, _| units.unit(path) != unit);
    for (path, entry) in &set_aside_manifest.files {
        if units.unit(path) == unit {
            target.files.insert(path.clone(), entry.clone());
        }
    }
    let incoming: BTreeSet<&String> = changed(&rig, &target).collect();
    let config = config_name(config_path);
    check_as_it_would_be(state, config, &target, &incoming, &dir).map_err(|e| {
        DeliverError::Refused(format!(
            "{name} can't be swapped: the project would not load ({e}).{}",
            still_plays(Some(plays))
        ))
    })?;
    apply::apply(
        state,
        &Journal::new(
            Kind::Swap,
            Source::SetAside(plays),
            rig,
            target,
            record.clone(),
            record,
        ),
    )?;
    Ok(Swapped {
        unit,
        version: plays,
        now: to,
    })
}

/// A unit changed on the rig since the version it plays.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChangedHere {
    pub unit: String,
    #[serde(rename = "where")]
    pub place: Where,
    pub device: Option<String>,
    /// When (RFC 3339): the edit's time, or for a change by hand its
    /// newest file's last write. None for a unit removed by hand.
    pub at: Option<String>,
}

/// An arrival, as the status says it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Arrived {
    pub version: u64,
    pub source: String,
    pub whole: bool,
    pub have_bytes: u64,
    pub total_bytes: u64,
    pub sent: Option<String>,
    pub by: Option<String>,
    /// The units it changes from the version the rig plays.
    pub changes: Vec<String>,
    /// Why it stopped arriving part-way, when it did.
    pub stopped: Option<arrival::Stopped>,
}

/// A unit's set-aside copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SetAside {
    pub unit: String,
    pub from_version: u64,
    /// Where it is, from the project's directory.
    pub path: String,
    /// Whose copy it is.
    pub copy: Copy,
}

/// What an undo goes back to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct UndoTo {
    pub back_to: Option<u64>,
    /// Where that version came from, as it is said.
    pub source: Option<String>,
}

/// When and where the version the rig plays was taken.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TakenAt {
    pub at: String,
    #[serde(rename = "where")]
    pub place: Where,
    pub device: Option<String>,
}

/// Where a rig stands: `mtrack status --json`, `GetDelivery`, and what
/// every surface's words are made from ([`super::words`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    pub format: u32,
    pub project_dir: String,
    pub plays: Option<u64>,
    /// Where the version it plays came from, as it is said.
    pub plays_source: Option<String>,
    pub changed_here: Vec<ChangedHere>,
    pub arrived: Option<Arrived>,
    pub set_aside: Vec<SetAside>,
    pub would_set_aside: Vec<String>,
    pub undo: Option<UndoTo>,
    pub waits_for_song: bool,
    /// The hub's version the rig fetches nothing of until the player is
    /// idle.
    pub fetch_waits: Option<u64>,
    pub playing: Option<String>,
    pub taken: Option<TakenAt>,
    /// Why what has arrived can't be taken, when it can't.
    pub refused: Option<String>,
    /// How each unit named here is said: a song by its name.
    pub names: BTreeMap<String, String>,
}

fn rfc3339(time: std::time::SystemTime) -> Option<String> {
    jiff::Timestamp::try_from(time).ok().map(|t| t.to_string())
}

/// Where the rig whose state is `state` stands, read from its files alone.
/// `waits_for_song`, `fetch_waits` and `playing` are the player's to fill in.
pub fn status(state: &StateDir) -> Result<Status, DeliverError> {
    let record = state.delivered_record()?;
    let plays = record.as_ref().and_then(|r| r.version);
    let stamps = project::stamps(state.project())?;
    let rig = manifest_of(state, state.project())?;
    let delivered = record.as_ref().and_then(Delivered::manifest);

    let mut refused = None;
    let mut arrived = None;
    let mut incoming = None;
    match arrival::read(state) {
        Err(e) => refused = Some(cant_take(None, &e, plays)),
        Ok(None) => {}
        Ok(Some(arrival)) => {
            if arrival.whole {
                match arrival::manifest(state, &arrival) {
                    Ok(manifest) => incoming = Some(manifest),
                    Err(e) => refused = Some(cant_take(Some(arrival.marker.version), &e, plays)),
                }
            }
            arrived = Some(arrival);
        }
    }

    let mut all = vec![&rig];
    all.extend(delivered.as_ref());
    all.extend(incoming.as_ref());
    let set_aside_dir = plays.map(|plays| state.set_aside(plays));
    let set_aside_paths: Vec<String> = match &set_aside_dir {
        Some(dir) if dir.is_dir() => project::stamps(dir)?.into_keys().collect(),
        _ => Vec::new(),
    };
    let units = Units::of_paths(
        all.iter()
            .flat_map(|m| m.files.keys().map(String::as_str))
            .chain(set_aside_paths.iter().map(String::as_str)),
    );
    let here = units.split(&rig);
    let last = delivered.as_ref().map(|d| units.split(d));
    let mut names = BTreeMap::new();

    let recorded = state.changes_recorded()?;
    let edited = Edited::of(&recorded);
    let mut changed_here = Vec::new();
    let mut seen: BTreeSet<&String> = here.keys().collect();
    match &last {
        Some(last) => seen.extend(last.keys()),
        None => seen.extend(&edited.removed),
    }
    for unit in seen {
        let now_files = here.get(unit);
        // With no version's files to compare with, only an edit mtrack
        // recorded is a change here, as a take decides.
        let changed = match &last {
            Some(last) => now_files != last.get(unit),
            None => edited.changed(unit, now_files),
        };
        if !changed {
            continue;
        }
        let stamp = unit_stamp(&stamps, &units, unit);
        let entry = match recorded
            .iter()
            .find(|change| &change.unit == unit && change.stamp == stamp)
        {
            Some(change) => ChangedHere {
                unit: unit.clone(),
                place: change.by.place,
                device: change.by.device.clone(),
                at: Some(change.at.clone()),
            },
            None => ChangedHere {
                unit: unit.clone(),
                place: Where::ByHand,
                device: None,
                at: stamps
                    .iter()
                    .filter(|(path, _)| units.unit(path) == unit)
                    .filter_map(|(_, (_, written))| *written)
                    .max()
                    .and_then(rfc3339),
            },
        };
        names.insert(unit.clone(), units::name(&units, unit));
        changed_here.push(entry);
    }

    let mut would_set_aside = Vec::new();
    let arrived = arrived.map(|arrival| {
        let mut changes = Vec::new();
        if let Some(incoming) = &incoming {
            let there = units.split(incoming);
            let base = last.as_ref().unwrap_or(&here);
            for unit in there.keys().chain(base.keys()).collect::<BTreeSet<_>>() {
                if there.get(unit) != base.get(unit) {
                    names.insert(unit.clone(), units::name(&units, unit));
                    changes.push(unit.clone());
                }
            }
            let decision = decide(&units, delivered.as_ref(), &edited, &rig, incoming);
            for unit in decision.kept {
                names.insert(unit.clone(), units::name(&units, &unit));
                would_set_aside.push(unit);
            }
        }
        Arrived {
            version: arrival.marker.version,
            source: arrival.source(),
            whole: arrival.whole && incoming.is_some(),
            have_bytes: arrival.have_bytes,
            total_bytes: arrival.total_bytes,
            sent: arrival.marker.sent.clone(),
            by: arrival.marker.by.clone(),
            changes,
            stopped: arrival.marker.stopped.clone().filter(|_| !arrival.whole),
        }
    });
    // An arrival the rig plays already is nothing to take.
    let arrived = arrived.filter(|arrived| {
        !(arrived.whole
            && plays == Some(arrived.version)
            && record.as_ref().and_then(|r| r.files.as_ref())
                == incoming.as_ref().map(|m| &m.files))
    });

    let mut set_aside = Vec::new();
    if let Some(plays) = plays {
        for (unit, copy) in set_aside_units(state, plays, &rig, delivered.as_ref())? {
            names.insert(unit.clone(), units::name(&units, &unit));
            set_aside.push(SetAside {
                path: format!("{}/arrivals/set-aside/v{plays}/{unit}", super::state::DIR),
                unit,
                from_version: plays,
                copy,
            });
        }
    }

    let undo = apply::undoable(state)?.map(|previous| UndoTo {
        back_to: previous.record.as_ref().and_then(|record| record.version),
        source: previous.record.and_then(|record| record.source),
    });
    let taken = record.as_ref().and_then(|record| {
        Some(TakenAt {
            at: record.taken_at.clone()?,
            place: record.taken.as_ref()?.place,
            device: record.taken.as_ref()?.device.clone(),
        })
    });

    Ok(Status {
        format: FORMAT,
        project_dir: state.project().display().to_string(),
        plays,
        plays_source: record.as_ref().and_then(|record| record.source.clone()),
        changed_here,
        arrived,
        set_aside,
        would_set_aside,
        undo,
        waits_for_song: false,
        fetch_waits: None,
        playing: None,
        taken,
        refused,
        names,
    })
}

#[cfg(test)]
mod tests;
