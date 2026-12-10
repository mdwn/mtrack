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
//! `changes.json`: which unit was changed on the rig, where and when. The
//! files themselves say whether a unit was changed since the version taken
//! (their hashes against `delivered.json`); this says by what. A unit whose
//! files have moved on since its record was written was changed by hand
//! after it, so a record holds what the unit's files were when it was made.
//!
//! The player records every write a control surface makes ([`Recorder`]
//! around it), and so does a command-line edit. A file changed any other
//! way has no record that fits it, and is said to be changed by hand.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use mtrack_core::project;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::record::{By, FORMAT, now};
use super::state::{StateDir, read_json, write_json};
use super::units::Units;

/// A project's files by path, with their lengths and last writes
/// ([`project::stamps`]).
pub type Stamps = BTreeMap<String, (u64, Option<SystemTime>)>;

/// A unit's last change on the rig.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub unit: String,
    #[serde(flatten)]
    pub by: By,
    /// When (RFC 3339).
    pub at: String,
    /// What the unit's files were just after ([`unit_stamp`]).
    pub stamp: String,
}

impl Change {
    /// Whether the change removed the unit: its files were none just after.
    pub fn removed(&self) -> bool {
        self.stamp == project::hex(&Sha256::digest([]))
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ChangesFile {
    format: u32,
    changes: Vec<Change>,
}

/// One digest of a unit's files' paths, lengths and last writes in
/// `stamps`: equal while none of them is added, removed or written.
pub fn unit_stamp(stamps: &Stamps, units: &Units, unit: &str) -> String {
    let mut hasher = Sha256::new();
    for (path, (len, written)) in stamps {
        if units.unit(path) != unit {
            continue;
        }
        let nanos = written
            .and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |since| since.as_nanos());
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(len.to_be_bytes());
        hasher.update(nanos.to_be_bytes());
    }
    project::hex(&hasher.finalize())
}

impl StateDir {
    /// Every unit's last recorded change.
    pub fn changes_recorded(&self) -> std::io::Result<Vec<Change>> {
        Ok(read_json::<ChangesFile>(&self.changes())?
            .map(|file| file.changes)
            .unwrap_or_default())
    }

    /// Records that the units whose files differ between `before` and
    /// `after` were changed now, by `by`.
    pub fn record_changes(&self, before: &Stamps, after: &Stamps, by: &By) -> std::io::Result<()> {
        let units = Units::of_paths(before.keys().chain(after.keys()).map(String::as_str));
        let mut changed: Vec<String> = Vec::new();
        for path in before.keys().chain(after.keys()) {
            if before.get(path) != after.get(path) {
                let unit = units.unit(path).to_string();
                if !changed.contains(&unit) {
                    changed.push(unit);
                }
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        // One writer at a time in this process: a record is read, changed
        // and written whole.
        static WRITING: parking_lot::Mutex<()> = parking_lot::Mutex::new(());
        let _writing = WRITING.lock();
        let mut changes = self.changes_recorded()?;
        let at = now();
        for unit in changed {
            changes.retain(|change| change.unit != unit);
            changes.push(Change {
                stamp: unit_stamp(after, &units, &unit),
                unit,
                by: by.clone(),
                at: at.clone(),
            });
        }
        changes.sort_by(|a, b| a.unit.cmp(&b.unit));
        write_json(
            &self.changes(),
            &ChangesFile {
                format: FORMAT,
                changes,
            },
            false,
        )
    }
}

tokio::task_local! {
    /// Who the request being answered comes from, set by the surface that
    /// answers it, for a write made later on its behalf (a track gain saved
    /// once the fader rests).
    pub static ACTING: By;
}

/// Who the request being answered comes from, if a surface said.
pub fn acting() -> Option<By> {
    ACTING.try_with(Clone::clone).ok()
}

/// Watches a project across one edit, and records what it changed.
pub struct Recorder {
    state: StateDir,
    before: Option<Stamps>,
}

impl Recorder {
    /// Notes the project's files as they are before an edit.
    pub fn start(project: &Path) -> Recorder {
        let before = project::stamps(project)
            .inspect_err(|e| tracing::debug!("The project's files were not read: {e}"))
            .ok();
        Recorder {
            state: StateDir::of(project),
            before,
        }
    }

    /// Records the units the edit changed as changed by `by`. An edit is
    /// made whether or not its record is: a failure here is only logged.
    pub fn finish(self, by: &By) {
        let Some(before) = self.before else { return };
        let recorded = project::stamps(self.state.project())
            .map_err(|e| e.to_string())
            .and_then(|after| {
                self.state
                    .record_changes(&before, &after, by)
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = recorded {
            tracing::warn!("Where this edit was made was not recorded: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliver::record::Where;

    #[test]
    fn an_edit_records_the_units_it_changed_and_no_others() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        std::fs::create_dir_all(project.join("songs/Hold On")).unwrap();
        std::fs::write(project.join("songs/Hold On/song.yaml"), "a").unwrap();
        std::fs::write(project.join("mtrack.yaml"), "a").unwrap();
        let recorder = Recorder::start(project);
        std::fs::write(project.join("songs/Hold On/song.yaml"), "bb").unwrap();
        recorder.finish(&By {
            place: Where::Phone,
            device: Some("Moose's iPhone".into()),
        });
        let changes = StateDir::of(project).changes_recorded().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].unit, "songs/Hold On");
        assert_eq!(changes[0].by.place, Where::Phone);
        let stamps = project::stamps(project).unwrap();
        let units = Units::of_paths(stamps.keys().map(String::as_str));
        assert_eq!(
            changes[0].stamp,
            unit_stamp(&stamps, &units, "songs/Hold On")
        );
    }

    #[test]
    fn an_edit_that_removes_a_unit_is_recorded_as_its_removal() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        std::fs::create_dir_all(project.join("songs/Hold On")).unwrap();
        std::fs::write(project.join("songs/Hold On/song.yaml"), "a").unwrap();
        std::fs::write(project.join("mtrack.yaml"), "a").unwrap();
        let recorder = Recorder::start(project);
        std::fs::write(project.join("mtrack.yaml"), "b").unwrap();
        std::fs::remove_dir_all(project.join("songs/Hold On")).unwrap();
        recorder.finish(&By::new(Where::Web));
        let changes = StateDir::of(project).changes_recorded().unwrap();
        let removed: Vec<_> = changes
            .iter()
            .map(|c| (c.unit.as_str(), c.removed()))
            .collect();
        assert_eq!(removed, [("mtrack.yaml", false), ("songs/Hold On", true)]);
    }

    #[test]
    fn a_later_change_replaces_a_units_record() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        std::fs::write(project.join("mtrack.yaml"), "a").unwrap();
        for (contents, place) in [("bb", Where::Web), ("ccc", Where::Mcp)] {
            let recorder = Recorder::start(project);
            std::fs::write(project.join("mtrack.yaml"), contents).unwrap();
            recorder.finish(&By::new(place));
        }
        let changes = StateDir::of(project).changes_recorded().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].by.place, Where::Mcp);
    }
}
