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
//! A rig's state from before deliveries: `.mtrack-hub` in the project's
//! directory, which held only a hub's. It is moved into `.mtrack` the
//! first time any mtrack command or the player works on the project:
//!
//! - `rig.json`, the pairing, to `hub/rig.json`, and a pull's fetched files
//!   to `hub/staging`;
//! - `previous/` and `displaced/`, and a journal of a pull cut short, as
//!   they are, in the form this build reads;
//! - `state.json` (the revision last pulled or uploaded, and one digest of
//!   the files then) to `delivered.json`. The files are known when the
//!   project's, or what the last pull left it as, still have that digest.
//!   Otherwise they are not, and no unit counts as changed here but one
//!   mtrack recorded an edit to: the next take is a first take
//!   ([`super::take`]).

use std::path::Path;

use mtrack_core::project::Manifest;
use serde::Deserialize;

use super::apply::{Journal, Kind, Previous, Source};
use super::record::{Delivered, FORMAT};
use super::state::{StateDir, read_json, remove_file, write_json};

/// The directory's old name.
pub const OLD_DIR: &str = ".mtrack-hub";

#[derive(Deserialize)]
struct OldRevision {
    id: String,
    number: u64,
}

#[derive(Deserialize)]
struct OldState {
    revision: Option<OldRevision>,
    digest: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
enum OldSource {
    Staging,
    Previous,
}

#[derive(Deserialize)]
struct OldJournal {
    source: OldSource,
    manifest: Manifest,
    state: Option<OldState>,
    before: Manifest,
    state_before: Option<OldState>,
    #[serde(default)]
    moved: bool,
}

#[derive(Deserialize)]
struct OldPrevious {
    state: Option<OldState>,
    manifest: Manifest,
    after: Manifest,
}

/// What was recorded as `old`, its files whichever of `candidates` has its
/// digest.
fn record(old: Option<OldState>, candidates: &[&Manifest]) -> Option<Delivered> {
    let old = old?;
    let files = candidates
        .iter()
        .find(|manifest| manifest.digest() == old.digest)
        .map(|manifest| manifest.files.clone());
    Some(Delivered {
        format: FORMAT,
        version: old.revision.as_ref().map(|r| r.number),
        source: Some("the hub".to_string()),
        source_id: old.revision.map(|r| r.id),
        taken_at: None,
        taken: None,
        files,
    })
}

/// Moves `from` to `to` unless `to` is there already.
fn move_over(from: &Path, to: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(from).is_err() || std::fs::symlink_metadata(to).is_ok() {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(from, to)
}

/// Rewrites a `previous.json` written by a build before this one.
fn convert_previous(path: &Path) -> std::io::Result<()> {
    // The old form says `state` where this one says `record`.
    let Some(value) = read_json::<serde_json::Value>(path)? else {
        return Ok(());
    };
    if value.get("state").is_none() {
        return Ok(());
    }
    let old: OldPrevious = serde_json::from_value(value).map_err(std::io::Error::other)?;
    write_json(
        path,
        &Previous {
            record: record(old.state, &[&old.manifest]),
            manifest: old.manifest,
            after: old.after,
        },
        false,
    )
}

/// Moves `state`'s project's `.mtrack-hub`, if it has one, into `.mtrack`.
/// Each step is skipped once made, so one cut short is finished by the
/// next. True when there was one. The lock must be held.
pub fn migrate(state: &StateDir) -> std::io::Result<bool> {
    let old = state.project().join(OLD_DIR);
    if !old.is_dir() {
        return Ok(false);
    }
    tracing::info!("Moving {} into {}", old.display(), state.dir().display());
    std::fs::create_dir_all(state.dir())?;
    move_over(&old.join("rig.json"), &state.hub().join("rig.json"))?;
    move_over(&old.join("staging"), &state.hub_staging())?;
    move_over(&old.join("displaced"), &state.displaced())?;
    move_over(&old.join("previous"), &state.previous())?;
    convert_previous(&state.previous().join("previous.json"))?;
    convert_previous(&state.displaced().join("previous.json"))?;

    if let Some(journal) = read_json::<OldJournal>(&old.join("journal.json"))? {
        let (kind, source) = match journal.source {
            OldSource::Staging => (Kind::Take, Source::HubStaging),
            OldSource::Previous => (Kind::Undo, Source::Previous),
        };
        let mut new = Journal::new(
            kind,
            source,
            journal.before.clone(),
            journal.manifest.clone(),
            record(journal.state_before, &[&journal.before]),
            record(journal.state, &[&journal.manifest]),
        );
        new.moved = journal.moved;
        write_json(&state.journal(), &new, false)?;
        remove_file(&old.join("journal.json"))?;
    }

    if let Some(old_state) = read_json::<OldState>(&old.join("state.json"))? {
        if state.delivered_record()?.is_none() {
            let current = Manifest::of_dir(state.project()).map_err(std::io::Error::other)?;
            let after = super::apply::undoable(state)?.map(|previous| previous.after);
            let mut candidates = vec![&current];
            candidates.extend(after.as_ref());
            state.set_delivered(record(Some(old_state), &candidates).as_ref())?;
        }
        remove_file(&old.join("state.json"))?;
    }
    remove_file(&old.join("lock"))?;
    if let Err(e) = std::fs::remove_dir(&old) {
        tracing::warn!(
            "{} holds files mtrack does not know, so it was left: {e}",
            old.display()
        );
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deliver::take::status;

    fn write(root: &Path, path: &str, contents: &str) {
        let file = super::super::apply::file_at(root, path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, contents).unwrap();
    }

    /// A rig as a build before deliveries left it: paired, at revision 14,
    /// pulled once.
    fn old_rig() -> (tempfile::TempDir, Manifest) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path();
        write(project, "mtrack.yaml", "songs: songs\n");
        write(project, "songs/Hold On/song.yaml", "name: Hold On\n");
        write(project, "songs/Neon/song.yaml", "name: Neon\n");
        let files = Manifest::of_dir(project).unwrap();
        let old = project.join(OLD_DIR);
        write(
            &old,
            "rig.json",
            r#"{"hub":"https://hub.example","token":"secret","rig":{"id":"r","name":"Club rig"},"project":{"id":"p","name":"The Lanterns"}}"#,
        );
        write(
            &old,
            "state.json",
            &format!(
                r#"{{"revision":{{"id":"rev-14","number":14}},"digest":"{}"}}"#,
                files.digest()
            ),
        );
        write(
            &old,
            "previous/previous.json",
            &serde_json::json!({
                "state": {"revision": {"id": "rev-13", "number": 13}, "digest": Manifest::default().digest()},
                "manifest": Manifest::default(),
                "after": files,
            })
            .to_string(),
        );
        write(&old, "lock", "");
        (dir, files)
    }

    #[test]
    fn a_rig_from_before_moves_into_mtrack_with_its_record() {
        let (dir, files) = old_rig();
        let state = StateDir::of(dir.path());
        assert!(migrate(&state).unwrap());
        assert!(!dir.path().join(OLD_DIR).exists());
        assert!(state.hub().join("rig.json").is_file());
        let record = state.delivered_record().unwrap().unwrap();
        assert_eq!(record.version, Some(14));
        assert_eq!(record.source_id.as_deref(), Some("rev-14"));
        assert_eq!(record.manifest(), Some(files));
        let previous = super::super::apply::undoable(&state).unwrap().unwrap();
        assert_eq!(previous.record.unwrap().version, Some(13));
        assert!(!migrate(&state).unwrap(), "once is enough");
        let status = status(&state).unwrap();
        assert_eq!(status.plays, Some(14));
        assert!(status.changed_here.is_empty());
        assert_eq!(status.undo.unwrap().back_to, Some(13));
    }

    #[test]
    fn a_rig_whose_files_moved_on_knows_its_record_by_what_its_last_pull_left() {
        let (dir, files) = old_rig();
        write(dir.path(), "songs/Neon/song.yaml", "name: Neon, changed\n");
        let state = StateDir::of(dir.path());
        migrate(&state).unwrap();
        assert_eq!(
            state.delivered_record().unwrap().unwrap().manifest(),
            Some(files)
        );
        let status = status(&state).unwrap();
        let changed: Vec<_> = status
            .changed_here
            .iter()
            .map(|c| c.unit.as_str())
            .collect();
        assert_eq!(changed, ["songs/Neon"]);
        assert_eq!(
            status.changed_here[0].place,
            crate::deliver::record::Where::ByHand
        );
    }

    #[test]
    fn a_rig_whose_files_match_nothing_recorded_counts_no_unit_changed_and_takes_the_arrival() {
        let (dir, _) = old_rig();
        std::fs::remove_dir_all(dir.path().join(OLD_DIR).join("previous")).unwrap();
        write(dir.path(), "songs/Neon/song.yaml", "name: Neon, changed\n");
        let state = StateDir::of(dir.path());
        migrate(&state).unwrap();
        let record = state.delivered_record().unwrap().unwrap();
        assert_eq!((record.version, record.files), (Some(14), None));
        let st = status(&state).unwrap();
        assert_eq!(st.plays, Some(14));
        assert!(st.changed_here.is_empty(), "{:?}", st.changed_here);

        // v15 changes Neon: the take puts it in place over the change by hand.
        let next = state.next();
        write(&next, "mtrack.yaml", "songs: songs\n");
        write(&next, "songs/Hold On/song.yaml", "name: Hold On\n");
        write(&next, "songs/Neon/song.yaml", "name: Neon 15\n");
        write(
            &next,
            crate::deliver::arrival::MARKER,
            r#"{"format": 1, "version": 15}"#,
        );
        assert!(status(&state).unwrap().would_set_aside.is_empty());
        let taken = crate::deliver::take::take(
            &state,
            &dir.path().join("mtrack.yaml"),
            &crate::deliver::record::By::terminal(),
        )
        .unwrap();
        assert!(taken.kept.is_empty());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("songs/Neon/song.yaml")).unwrap(),
            "name: Neon 15\n"
        );
    }

    #[test]
    fn a_pull_cut_short_before_the_move_is_finished_after_it() {
        let (dir, files) = old_rig();
        let project = dir.path();
        let old = project.join(OLD_DIR);
        // Revision 15 changes Neon; the pull was cut short before any move.
        write(
            &old,
            "staging/files/songs/Neon/song.yaml",
            "name: Neon 15\n",
        );
        let target = {
            let t = tempfile::tempdir().unwrap();
            write(t.path(), "mtrack.yaml", "songs: songs\n");
            write(t.path(), "songs/Hold On/song.yaml", "name: Hold On\n");
            write(t.path(), "songs/Neon/song.yaml", "name: Neon 15\n");
            Manifest::of_dir(t.path()).unwrap()
        };
        write(
            &old,
            "displaced/previous.json",
            &serde_json::json!({
                "state": {"revision": {"id": "rev-14", "number": 14}, "digest": files.digest()},
                "manifest": files,
                "after": target,
            })
            .to_string(),
        );
        write(
            &old,
            "journal.json",
            &serde_json::json!({
                "source": "Staging",
                "manifest": target,
                "state": {"revision": {"id": "rev-15", "number": 15}, "digest": target.digest()},
                "before": files,
                "state_before": {"revision": {"id": "rev-14", "number": 14}, "digest": files.digest()},
                "moved": false,
            })
            .to_string(),
        );
        let state = StateDir::of(project);
        migrate(&state).unwrap();
        assert!(super::super::apply::recover(&state).unwrap());
        assert_eq!(Manifest::of_dir(project).unwrap(), target);
        assert_eq!(state.delivered_record().unwrap().unwrap().version, Some(15));
        let previous = super::super::apply::undoable(&state).unwrap().unwrap();
        assert_eq!(previous.record.unwrap().version, Some(14));
    }
}
