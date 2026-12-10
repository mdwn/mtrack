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
//! The take's table, one case per row, and what surrounds it: a partial
//! arrival, one that does not load, a take cut short, the undo, the swaps,
//! and a copy that wrote through the arrival's links into the project.

use std::path::Path;

use mtrack_core::project::Manifest;

use super::*;
use crate::deliver::arrival::{MARKER, Marker};
use crate::deliver::state::write_json;

fn write(root: &Path, path: &str, contents: &str) {
    let file = file_at(root, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
}

fn read(root: &Path, path: &str) -> Option<String> {
    std::fs::read_to_string(file_at(root, path)).ok()
}

const CONFIG: &str = "songs: songs\n";

fn song(name: &str, note: &str) -> String {
    format!("kind: song\nname: {name}\n# {note}\n")
}

/// A rig that took v14: two songs, Hold On and Neon.
fn rig_at_v14() -> (tempfile::TempDir, StateDir) {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path();
    write(project, "mtrack.yaml", CONFIG);
    write(project, "songs/Hold On/song.yaml", &song("Hold On", "v14"));
    write(project, "songs/Neon/song.yaml", &song("Neon", "v14"));
    let state = StateDir::of(project);
    let mut record = Delivered::of(Some(14), &Manifest::of_dir(project).unwrap());
    record.taken_at = Some(now());
    record.taken = Some(By::new(Where::Web));
    state.set_delivered(Some(&record)).unwrap();
    (dir, state)
}

/// v15 arrives: v14's files with `changes` made (a `None` removes the
/// file), its marker written last.
fn arrive(state: &StateDir, changes: &[(&str, Option<&str>)]) -> Manifest {
    arrive_as(state, 15, changes)
}

/// [`arrive`], as `version`.
fn arrive_as(state: &StateDir, version: u64, changes: &[(&str, Option<&str>)]) -> Manifest {
    let next = state.next();
    write(&next, "mtrack.yaml", CONFIG);
    write(&next, "songs/Hold On/song.yaml", &song("Hold On", "v14"));
    write(&next, "songs/Neon/song.yaml", &song("Neon", "v14"));
    for (path, contents) in changes {
        match contents {
            Some(contents) => write(&next, path, contents),
            None => std::fs::remove_file(file_at(&next, path)).unwrap(),
        }
    }
    write_json(
        &next.join(MARKER),
        &Marker {
            format: 1,
            version,
            source: Some("files.example.org".into()),
            sent: None,
            by: Some("Alex".into()),
            source_id: None,
            files: None,
            stopped: None,
        },
        false,
    )
    .unwrap();
    Manifest::of_dir(&next).unwrap()
}

fn config(state: &StateDir) -> std::path::PathBuf {
    state.project().join("mtrack.yaml")
}

fn take_now(state: &StateDir) -> Result<Taken, DeliverError> {
    take(state, &config(state), &By::terminal())
}

/// After a take of `arrival`: the rig records v15 as `arrival`, and the
/// arrival is gone.
fn assert_took_v15(state: &StateDir, arrival: &Manifest) {
    let record = state.delivered_record().unwrap().unwrap();
    assert_eq!(record.version, Some(15));
    assert_eq!(record.manifest().as_ref(), Some(arrival));
    assert_eq!(record.source.as_deref(), Some("files.example.org"));
    assert!(!state.next().exists(), "the arrival is the take's");
    assert!(!apply::pending(state));
}

fn set_aside(state: &StateDir) -> Option<Manifest> {
    let dir = state.set_aside(15);
    dir.is_dir().then(|| Manifest::of_dir(&dir).unwrap())
}

#[test]
fn a_unit_unchanged_here_takes_the_arrivals_copy() {
    let (dir, state) = rig_at_v14();
    let arrival = arrive(
        &state,
        &[("songs/Hold On/song.yaml", Some(&song("Hold On", "v15")))],
    );
    let taken = take_now(&state).unwrap();
    assert_eq!(taken.kept, Vec::<String>::new());
    assert_eq!(Manifest::of_dir(dir.path()).unwrap(), arrival);
    assert_eq!(set_aside(&state), None);
    assert_took_v15(&state, &arrival);
}

#[test]
fn a_unit_changed_here_that_the_arrival_does_not_change_keeps_the_rigs() {
    let (dir, state) = rig_at_v14();
    write(
        dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "edited on the rig"),
    );
    let arrival = arrive(
        &state,
        &[("songs/Neon/song.yaml", Some(&song("Neon", "v15")))],
    );
    take_now(&state).unwrap();
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "edited on the rig"))
    );
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "v15"))
    );
    assert_eq!(set_aside(&state), None);
    assert_took_v15(&state, &arrival);
}

#[test]
fn a_unit_changed_here_and_in_the_arrival_keeps_the_rigs_and_sets_the_arrivals_aside() {
    let (dir, state) = rig_at_v14();
    write(
        dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "edited on the rig"),
    );
    let arrival = arrive(
        &state,
        &[("songs/Hold On/song.yaml", Some(&song("Hold On", "v15")))],
    );
    let taken = take_now(&state).unwrap();
    assert_eq!(taken.kept, ["songs/Hold On"]);
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "edited on the rig"))
    );
    assert_eq!(
        read(&state.set_aside(15), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "v15"))
    );
    assert_eq!(set_aside(&state).unwrap().files.len(), 1);
    assert_took_v15(&state, &arrival);
}

#[test]
fn a_unit_added_here_and_absent_from_the_arrival_is_kept() {
    let (dir, state) = rig_at_v14();
    write(
        dir.path(),
        "songs/Mine/song.yaml",
        &song("Mine", "added on the rig"),
    );
    let arrival = arrive(
        &state,
        &[("songs/Neon/song.yaml", Some(&song("Neon", "v15")))],
    );
    take_now(&state).unwrap();
    assert_eq!(
        read(dir.path(), "songs/Mine/song.yaml"),
        Some(song("Mine", "added on the rig"))
    );
    assert_eq!(set_aside(&state), None);
    assert_took_v15(&state, &arrival);
}

#[test]
fn a_unit_deleted_here_and_changed_in_the_arrival_stays_deleted_and_is_set_aside() {
    let (dir, state) = rig_at_v14();
    std::fs::remove_dir_all(dir.path().join("songs/Neon")).unwrap();
    let arrival = arrive(
        &state,
        &[("songs/Neon/song.yaml", Some(&song("Neon", "v15")))],
    );
    let taken = take_now(&state).unwrap();
    assert_eq!(taken.kept, ["songs/Neon"]);
    assert!(!dir.path().join("songs/Neon").exists());
    assert_eq!(
        read(&state.set_aside(15), "songs/Neon/song.yaml"),
        Some(song("Neon", "v15"))
    );
    assert_took_v15(&state, &arrival);
}

#[test]
fn nothing_arrived_whole_is_nothing_to_take() {
    let (dir, state) = rig_at_v14();
    let before = Manifest::of_dir(dir.path()).unwrap();
    let err = take_now(&state).unwrap_err();
    assert_eq!(
        (err.exit_code(), err.to_string()),
        (3, NOTHING_ARRIVED.to_string())
    );

    // A marker naming a file that is not there yet: partial.
    write(&state.next(), "mtrack.yaml", CONFIG);
    let mut files = Manifest::of_dir(&state.next()).unwrap();
    files.files.insert(
        "songs/Neon/click.flac".into(),
        mtrack_core::project::FileEntry {
            sha256: "a".repeat(64),
            size: 30_211_874,
        },
    );
    write_json(
        &state.next().join(MARKER),
        &Marker {
            format: 1,
            version: 15,
            source: None,
            sent: None,
            by: None,
            source_id: None,
            files: Some(files.files),
            stopped: None,
        },
        false,
    )
    .unwrap();
    let err = take_now(&state).unwrap_err();
    assert_eq!(err.exit_code(), 3, "{err}");
    assert_eq!(Manifest::of_dir(dir.path()).unwrap(), before);
    assert_eq!(state.delivered_record().unwrap().unwrap().version, Some(14));
    let status = status(&state).unwrap();
    let arrived = status.arrived.unwrap();
    assert!(!arrived.whole);
    assert_eq!(arrived.total_bytes, CONFIG.len() as u64 + 30_211_874);
}

#[test]
fn an_arrival_that_does_not_load_is_refused_and_changes_nothing() {
    let (dir, state) = rig_at_v14();
    let before = Manifest::of_dir(dir.path()).unwrap();
    arrive(&state, &[("mtrack.yaml", Some("songs: [not, a, path]\n"))]);
    let err = take_now(&state).unwrap_err();
    assert_eq!(err.exit_code(), 4, "{err}");
    assert!(err.to_string().starts_with("v15 can't be taken: "), "{err}");
    assert!(
        err.to_string().ends_with(" This rig still plays v14."),
        "{err}"
    );
    assert_eq!(Manifest::of_dir(dir.path()).unwrap(), before);
    assert_eq!(state.delivered_record().unwrap().unwrap().version, Some(14));
    assert!(state.next().join(MARKER).is_file(), "the arrival stays");
}

#[test]
fn an_arrival_whose_file_is_not_the_one_named_is_refused() {
    let (dir, state) = rig_at_v14();
    let before = Manifest::of_dir(dir.path()).unwrap();
    let arrival = arrive(
        &state,
        &[("songs/Neon/song.yaml", Some(&song("Neon", "v15")))],
    );
    let mut marker: Marker = crate::deliver::state::read_json(&state.next().join(MARKER))
        .unwrap()
        .unwrap();
    marker.files = Some(arrival.files);
    write_json(&state.next().join(MARKER), &marker, false).unwrap();
    write(&state.next(), "songs/Neon/song.yaml", &song("Neon", "v16"));
    let err = take_now(&state).unwrap_err();
    assert_eq!(err.exit_code(), 4, "{err}");
    assert_eq!(Manifest::of_dir(dir.path()).unwrap(), before);
}

#[test]
fn a_take_of_what_the_rig_plays_already_is_nothing_to_do() {
    let (dir, state) = rig_at_v14();
    let arrival = arrive(&state, &[]);
    let mut record = state.delivered_record().unwrap().unwrap();
    record.version = Some(15);
    record.files = Some(arrival.files.clone());
    state.set_delivered(Some(&record)).unwrap();
    let err = take_now(&state).unwrap_err();
    assert_eq!(
        (err.exit_code(), err.to_string()),
        (3, "This rig already plays v15.".into())
    );
    assert!(status(&state).unwrap().arrived.is_none());
    drop(dir);
}

#[test]
fn a_take_cut_short_between_moves_is_finished_by_the_next_command() {
    let (dir, state) = rig_at_v14();
    let arrival = arrive(
        &state,
        &[("songs/Hold On/song.yaml", Some(&song("Hold On", "v15")))],
    );
    let plan = plan(&state, &config(&state)).unwrap();
    let mut journal = Journal::new(
        Kind::Take,
        Source::Next,
        plan.rig.clone(),
        plan.decision.target.clone(),
        plan.record_before.clone(),
        Some(Delivered::of(Some(15), &arrival)),
    );
    journal.set_aside_as = Some(15);
    apply::begin(&state, &journal).unwrap();
    // The project's Hold On moved out, and then the power went.
    let displaced = state.displaced().join("files");
    std::fs::create_dir_all(displaced.join("songs/Hold On")).unwrap();
    std::fs::rename(
        dir.path().join("songs/Hold On/song.yaml"),
        displaced.join("songs/Hold On/song.yaml"),
    )
    .unwrap();
    drop(lock(&state).unwrap());
    assert_eq!(Manifest::of_dir(dir.path()).unwrap(), arrival);
    assert_eq!(state.delivered_record().unwrap().unwrap().version, Some(15));
}

#[test]
fn an_undo_puts_back_what_the_take_replaced_and_keeps_what_changed_since() {
    let (dir, state) = rig_at_v14();
    let v14 = Manifest::of_dir(dir.path()).unwrap();
    arrive(
        &state,
        &[
            ("songs/Hold On/song.yaml", Some(&song("Hold On", "v15"))),
            ("songs/Neon/song.yaml", Some(&song("Neon", "v15"))),
        ],
    );
    take_now(&state).unwrap();
    assert_eq!(status(&state).unwrap().undo.unwrap().back_to, Some(14));
    write(
        dir.path(),
        "songs/Neon/song.yaml",
        &song("Neon", "edited after the take"),
    );
    assert_eq!(undo(&state).unwrap(), Some(14));
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        v14.files
            .contains_key("songs/Hold On/song.yaml")
            .then(|| song("Hold On", "v14"))
    );
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "edited after the take")),
        "a unit changed since the take is the rig's"
    );
    assert_eq!(state.delivered_record().unwrap().unwrap().version, Some(14));
    // And undone again, back on v15.
    assert_eq!(undo(&state).unwrap(), Some(15));
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "v15"))
    );
}

#[test]
fn there_is_nothing_to_undo_before_a_take() {
    let (_dir, state) = rig_at_v14();
    assert_eq!(undo(&state).unwrap_err().exit_code(), 3);
}

#[test]
fn a_set_aside_unit_swaps_in_and_back_and_the_takes_undo_holds() {
    let (dir, state) = rig_at_v14();
    write(
        dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "edited on the rig"),
    );
    arrive(
        &state,
        &[("songs/Hold On/song.yaml", Some(&song("Hold On", "v15")))],
    );
    take_now(&state).unwrap();
    let undo_before = apply::undoable(&state).unwrap();
    let st = status(&state).unwrap();
    assert_eq!(st.set_aside.len(), 1);
    assert_eq!(st.set_aside[0].copy, Copy::Arrival);
    assert_eq!(
        st.set_aside[0].path,
        ".mtrack/arrivals/set-aside/v15/songs/Hold On"
    );

    assert_eq!(
        swap(&state, &config(&state), "Hold On", Copy::Rig)
            .unwrap_err()
            .exit_code(),
        3,
        "the rig's is in place already"
    );
    swap(&state, &config(&state), "Hold On", Copy::Arrival).unwrap();
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "v15"))
    );
    assert_eq!(
        read(&state.set_aside(15), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "edited on the rig"))
    );
    let st = status(&state).unwrap();
    assert!(st.changed_here.is_empty(), "Hold On is v15's now");
    assert_eq!(st.set_aside[0].copy, Copy::Rig);
    assert_eq!(
        apply::undoable(&state).unwrap(),
        undo_before,
        "the take's undo holds"
    );

    swap(&state, &config(&state), "songs/Hold On", Copy::Rig).unwrap();
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "edited on the rig"))
    );
    assert_eq!(status(&state).unwrap().set_aside[0].copy, Copy::Arrival);
    assert_eq!(
        swap(&state, &config(&state), "Nope", Copy::Arrival)
            .unwrap_err()
            .exit_code(),
        4
    );
}

#[test]
fn the_status_names_where_each_change_was_made() {
    let (dir, state) = rig_at_v14();
    let recorder = crate::deliver::changes::Recorder::start(dir.path());
    write(
        dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "edited on the web page"),
    );
    recorder.finish(&By::new(Where::Web));
    std::thread::sleep(std::time::Duration::from_millis(10));
    write(dir.path(), "mtrack.yaml", "songs: songs\n# by hand\n");
    let st = status(&state).unwrap();
    let by: Vec<_> = st
        .changed_here
        .iter()
        .map(|c| (c.unit.as_str(), c.place))
        .collect();
    assert_eq!(
        by,
        [
            ("mtrack.yaml", Where::ByHand),
            ("songs/Hold On", Where::Web)
        ]
    );
    assert_eq!(st.names["songs/Hold On"], "Hold On");

    // Changed by hand after the web page's edit: by hand now.
    std::thread::sleep(std::time::Duration::from_millis(10));
    write(
        dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "then by hand"),
    );
    let st = status(&state).unwrap();
    assert!(st.changed_here.iter().all(|c| c.place == Where::ByHand));
}

#[test]
fn the_status_says_what_a_take_would_set_aside() {
    let (dir, state) = rig_at_v14();
    write(
        dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "edited"),
    );
    arrive(
        &state,
        &[
            ("songs/Hold On/song.yaml", Some(&song("Hold On", "v15"))),
            ("songs/Neon/song.yaml", Some(&song("Neon", "v15"))),
        ],
    );
    let st = status(&state).unwrap();
    assert_eq!(st.plays, Some(14));
    assert_eq!(st.would_set_aside, ["songs/Hold On"]);
    let arrived = st.arrived.unwrap();
    assert!(arrived.whole);
    assert_eq!(arrived.changes, ["songs/Hold On", "songs/Neon"]);
    assert_eq!(arrived.by.as_deref(), Some("Alex"));
}

/// A rig that has taken nothing: v14's files, with Hold On edited on the
/// web page, Neon edited by hand, and a song of its own, Mine. v15 changes
/// all three of the arrival's units and adds New.
fn first_take_arrives() -> (tempfile::TempDir, StateDir, Manifest) {
    let (dir, state) = rig_at_v14();
    state.set_delivered(None).unwrap();
    let recorder = crate::deliver::changes::Recorder::start(dir.path());
    write(
        dir.path(),
        "songs/Hold On/song.yaml",
        &song("Hold On", "edited on the web page"),
    );
    recorder.finish(&By::new(Where::Web));
    write(
        dir.path(),
        "songs/Neon/song.yaml",
        &song("Neon", "edited by hand"),
    );
    write(
        dir.path(),
        "songs/Mine/song.yaml",
        &song("Mine", "the rig's own"),
    );
    let arrival = arrive(
        &state,
        &[
            ("mtrack.yaml", Some("songs: songs\n# v15\n")),
            ("songs/Hold On/song.yaml", Some(&song("Hold On", "v15"))),
            ("songs/Neon/song.yaml", Some(&song("Neon", "v15"))),
            ("songs/New/song.yaml", Some(&song("New", "v15"))),
        ],
    );
    (dir, state, arrival)
}

#[test]
fn a_first_take_keeps_a_recorded_edit_and_takes_the_arrival_for_the_rest() {
    let (dir, state, arrival) = first_take_arrives();
    let st = status(&state).unwrap();
    let changed: Vec<_> = st
        .changed_here
        .iter()
        .map(|c| (c.unit.as_str(), c.place))
        .collect();
    assert_eq!(changed, [("songs/Hold On", Where::Web)]);
    assert_eq!(st.would_set_aside, ["songs/Hold On"]);

    let taken = take_now(&state).unwrap();
    assert_eq!(taken.kept, ["songs/Hold On"]);
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "edited on the web page"))
    );
    assert_eq!(
        read(&state.set_aside(15), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "v15"))
    );
    assert_eq!(set_aside(&state).unwrap().files.len(), 1);
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "v15")),
        "an edit by hand is replaced"
    );
    assert_eq!(
        read(dir.path(), "mtrack.yaml").as_deref(),
        Some("songs: songs\n# v15\n")
    );
    assert_eq!(
        read(dir.path(), "songs/New/song.yaml"),
        Some(song("New", "v15"))
    );
    assert_eq!(
        read(dir.path(), "songs/Mine/song.yaml"),
        Some(song("Mine", "the rig's own")),
        "a unit the arrival does not have is kept"
    );
    assert_took_v15(&state, &arrival);
    assert_eq!(status(&state).unwrap().undo.unwrap().back_to, None);
}

#[test]
fn an_undo_of_a_first_take_puts_back_the_edit_by_hand_it_replaced() {
    let (dir, state, _) = first_take_arrives();
    take_now(&state).unwrap();
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "v15"))
    );
    assert_eq!(undo(&state).unwrap(), None);
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "edited by hand"))
    );
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "edited on the web page"))
    );
    assert_eq!(read(dir.path(), "mtrack.yaml").as_deref(), Some(CONFIG));
    assert!(!dir.path().join("songs/New").exists());
    assert_eq!(
        read(dir.path(), "songs/Mine/song.yaml"),
        Some(song("Mine", "the rig's own"))
    );
    assert_eq!(state.delivered_record().unwrap(), None);
}

#[test]
fn a_song_removed_through_mtrack_before_a_first_take_stays_removed() {
    let (dir, state) = rig_at_v14();
    state.set_delivered(None).unwrap();
    let recorder = crate::deliver::changes::Recorder::start(dir.path());
    std::fs::remove_dir_all(dir.path().join("songs/Hold On")).unwrap();
    recorder.finish(&By::new(Where::Mcp));
    // Neon removed by hand: no record, so the arrival's copy comes back.
    std::fs::remove_dir_all(dir.path().join("songs/Neon")).unwrap();
    let arrival = arrive(
        &state,
        &[
            ("songs/Hold On/song.yaml", Some(&song("Hold On", "v15"))),
            ("songs/Neon/song.yaml", Some(&song("Neon", "v15"))),
        ],
    );

    let st = status(&state).unwrap();
    let changed: Vec<_> = st
        .changed_here
        .iter()
        .map(|c| (c.unit.as_str(), c.place, c.at.is_some()))
        .collect();
    assert_eq!(changed, [("songs/Hold On", Where::Mcp, true)]);
    assert_eq!(st.would_set_aside, ["songs/Hold On"]);

    let taken = take_now(&state).unwrap();
    assert_eq!(taken.kept, ["songs/Hold On"]);
    assert!(
        !dir.path().join("songs/Hold On").exists(),
        "it stays removed"
    );
    assert_eq!(
        read(&state.set_aside(15), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "v15")),
        "the arrival's copy is set aside"
    );
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "v15")),
        "a removal by hand is replaced"
    );
    assert_took_v15(&state, &arrival);

    // Once taken, the removal is a change here against v15, and the swap
    // brings v15's copy back.
    let st = status(&state).unwrap();
    assert_eq!(st.changed_here.len(), 1);
    assert_eq!(st.changed_here[0].place, Where::Mcp);
    swap(&state, &config(&state), "Hold On", Copy::Arrival).unwrap();
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "v15"))
    );
}

#[test]
fn a_take_after_the_first_keeps_an_edit_by_hand() {
    let (dir, state, _) = first_take_arrives();
    take_now(&state).unwrap();
    write(
        dir.path(),
        "songs/Neon/song.yaml",
        &song("Neon", "edited by hand after v15"),
    );
    // v16 is v15 with Neon changed.
    let arrival = arrive_as(
        &state,
        16,
        &[
            ("mtrack.yaml", Some("songs: songs\n# v15\n")),
            ("songs/Hold On/song.yaml", Some(&song("Hold On", "v15"))),
            ("songs/Neon/song.yaml", Some(&song("Neon", "v16"))),
            ("songs/New/song.yaml", Some(&song("New", "v15"))),
        ],
    );
    let st = status(&state).unwrap();
    let changed: Vec<_> = st
        .changed_here
        .iter()
        .map(|c| (c.unit.as_str(), c.place))
        .collect();
    assert_eq!(
        changed,
        [
            ("songs/Hold On", Where::Web),
            ("songs/Mine", Where::ByHand),
            ("songs/Neon", Where::ByHand)
        ]
    );
    let taken = take_now(&state).unwrap();
    assert_eq!(taken.kept, ["songs/Neon"]);
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "edited by hand after v15"))
    );
    assert_eq!(
        read(&state.set_aside(16), "songs/Neon/song.yaml"),
        Some(song("Neon", "v16"))
    );
    assert_eq!(
        read(dir.path(), "songs/Hold On/song.yaml"),
        Some(song("Hold On", "edited on the web page")),
        "kept by the first take, and v16 does not change it"
    );
    let record = state.delivered_record().unwrap().unwrap();
    assert_eq!(record.version, Some(16));
    assert_eq!(record.manifest().as_ref(), Some(&arrival));
}

#[cfg(unix)]
#[test]
fn a_copy_that_writes_through_the_arrivals_links_shows_as_changed_by_hand() {
    let (dir, state) = rig_at_v14();
    let project = Manifest::of_dir(dir.path()).unwrap();
    crate::deliver::arrival::open(&state, &project).unwrap();
    // What `rsync --inplace` does: the file in next/ written where it is,
    // which is the project's own file through the link.
    std::fs::write(
        state.next().join("songs/Neon/song.yaml"),
        song("Neon", "v15, written in place"),
    )
    .unwrap();
    assert_eq!(
        read(dir.path(), "songs/Neon/song.yaml"),
        Some(song("Neon", "v15, written in place")),
        "the live file changed with it"
    );
    let st = status(&state).unwrap();
    assert_eq!(st.plays, Some(14));
    assert_eq!(st.changed_here.len(), 1);
    assert_eq!(
        (st.changed_here[0].unit.as_str(), st.changed_here[0].place),
        ("songs/Neon", Where::ByHand)
    );
    assert!(st.arrived.is_none(), "nothing is taken without its marker");
}
