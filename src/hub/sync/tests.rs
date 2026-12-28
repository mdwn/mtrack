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
//! A rig against the stand-in hub ([`crate::standin::hub`]), end to end.

use std::path::{Path, PathBuf};

use mtrack_core::project::{FileEntry, Manifest, hash_file};

use super::*;
use crate::deliver::apply::{Journal, Kind, Source};
use crate::deliver::record::By;
use crate::deliver::take::{DeliverError, Taken};
use crate::standin::hub::{Corruption, StandIn};

fn write(dir: &Path, path: &str, contents: &str) {
    let file = file_at(dir, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
}

/// A project that loads: one song with one track, in one playlist.
fn a_project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "mtrack.yaml",
        "songs: songs\nplaylists_dir: playlists\n",
    );
    write(
        dir.path(),
        "songs/one/song.yaml",
        "kind: song\nname: One\ntracks:\n  - name: click\n    file: click.wav\n",
    );
    crate::testutil::write_wav(
        dir.path().join("songs/one/click.wav"),
        vec![vec![1_i32; 4410]],
        44100,
    )
    .unwrap();
    write(
        dir.path(),
        "playlists/set.yaml",
        "kind: playlist\nsongs:\n  - One\n",
    );
    dir
}

fn config(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("mtrack.yaml")
}

fn files(dir: &tempfile::TempDir) -> Manifest {
    Manifest::of_dir(dir.path()).unwrap()
}

/// Pairs the project in `dir` as a rig named `name`, a person entering the
/// code as soon as it is shown.
async fn paired(hub: &StandIn, dir: &tempfile::TempDir, name: &str) -> Rig {
    pair(&config(dir), &hub.url, name, |started| {
        assert!(hub.codes().contains(&started.user_code));
        hub.approve_all();
    })
    .await
    .unwrap();
    Rig::open(&config(dir)).unwrap()
}

/// What `mtrack hub pull` does with no player running: the target fetched
/// into the arrivals folder, taken as `mtrack take` takes, and the hub told.
async fn pull(rig: &Rig) -> Result<Taken, SyncError> {
    rig.fetch_target(&mut |_, _| {}).await?;
    let taken = take::take(&rig.state, &rig.config_path, &By::terminal())?;
    rig.tell().await;
    Ok(taken)
}

/// What `mtrack hub undo` does with no player running.
async fn undo(rig: &Rig) -> Result<Option<u64>, SyncError> {
    let back = take::undo(&rig.state)?;
    rig.tell().await;
    Ok(back)
}

/// The files fetched into `rig`'s arrivals folder so far.
fn arrived(rig: &Rig, path: &str) -> PathBuf {
    file_at(&rig.state.next(), path)
}

/// A hub, a rig that has uploaded [`a_project`] to it, and a second rig
/// that has pulled it into an empty directory.
async fn two_rigs() -> (StandIn, tempfile::TempDir, Rig, tempfile::TempDir, Rig) {
    let hub = StandIn::start("The show").await;
    let first_dir = a_project();
    let first = paired(&hub, &first_dir, "first").await;
    first.upload().await.unwrap();
    let second_dir = tempfile::tempdir().unwrap();
    let second = paired(&hub, &second_dir, "second").await;
    pull(&second).await.unwrap();
    (hub, first_dir, first, second_dir, second)
}

#[tokio::test]
async fn a_project_goes_from_one_rig_to_another() {
    let hub = StandIn::start("The show").await;
    let first_dir = a_project();
    let first = paired(&hub, &first_dir, "first").await;
    assert_eq!(first.credentials.project.name, "The show");
    assert!(first.status().unwrap().local_changes, "never uploaded");

    let uploaded = first.upload().await.unwrap();
    let Uploaded::Saved { revision, sent, .. } = uploaded else {
        panic!("{uploaded:?}");
    };
    assert_eq!(revision.number, 1);
    assert_eq!(sent, 4, "each file once");
    assert_eq!(hub.uploads().len(), 4);
    assert!(!first.status().unwrap().local_changes);
    assert_eq!(hub.reported("first"), Some(revision.id.clone()));
    // With it, the host the player picks its profile by.
    assert_eq!(
        hub.reported_hostname("first"),
        Some(mtrack_core::config::resolve_hostname())
    );

    let second_dir = tempfile::tempdir().unwrap();
    let second = paired(&hub, &second_dir, "second").await;
    let (at, fetched) = second.fetch_target(&mut |_, _| {}).await.unwrap();
    assert_eq!(at, revision);
    assert!(
        matches!(&fetched, Fetched::Arrived(pulled) if pulled.fetched_files == 4),
        "{fetched:?}"
    );
    assert!(files(&second_dir).files.is_empty(), "nothing taken yet");
    let taken = take::take(&second.state, &second.config_path, &By::terminal()).unwrap();
    assert!(taken.problems.is_empty(), "{taken:?}");
    second.tell().await;
    assert_eq!(files(&second_dir), files(&first_dir));
    assert_eq!(hub.reported("second"), Some(revision.id.clone()));
    // The second rig's copy plays: it loads as the player loads it.
    let loaded = mtrack_core::project::check(&config(&second_dir)).unwrap();
    assert_eq!(loaded.songs, 1);
    // And nothing is left over from the fetch.
    let status = second.status().unwrap();
    assert!(!status.local_changes);
    assert_eq!(status.revision, Some(revision));
}

#[tokio::test]
async fn only_what_changed_is_sent_and_fetched() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    assert_eq!(first.upload().await.unwrap(), {
        let revision = first.status().unwrap().revision.unwrap();
        Uploaded::UpToDate(revision)
    });
    assert_eq!(
        second.fetch_target(&mut |_, _| {}).await.unwrap().1,
        Fetched::Plays
    );
    let (sent_before, fetched_before) = (hub.uploads().len(), hub.downloads().len());

    write(
        first_dir.path(),
        "playlists/encore.yaml",
        "kind: playlist\nsongs:\n  - One\n",
    );
    let uploaded = first.upload().await.unwrap();
    // The new playlist has the bytes of the one the hub holds: nothing is
    // sent for it, and it is still a new revision.
    assert!(
        matches!(uploaded, Uploaded::Saved { ref revision, sent: 0, .. } if revision.number == 2),
        "{uploaded:?}"
    );
    write(
        first_dir.path(),
        "playlists/set.yaml",
        "kind: playlist\nsongs: []\n",
    );
    assert!(matches!(
        first.upload().await.unwrap(),
        Uploaded::Saved { sent: 1, .. }
    ));
    assert_eq!(hub.uploads().len(), sent_before + 1);

    let (at, fetched) = second.fetch_target(&mut |_, _| {}).await.unwrap();
    assert_eq!(at.number, 3);
    // The new playlist has the bytes of one the rig holds: it is copied
    // from there, and only the changed one is fetched.
    assert!(
        matches!(&fetched, Fetched::Arrived(pulled) if pulled.fetched_files == 1),
        "{fetched:?}"
    );
    assert_eq!(hub.downloads().len(), fetched_before + 1);
    take::take(&second.state, &second.config_path, &By::terminal()).unwrap();
    assert_eq!(files(&second_dir), files(&first_dir));
}

#[tokio::test]
async fn a_pull_is_undone_with_no_hub() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    let before = files(&second_dir);
    std::fs::remove_file(first_dir.path().join("playlists/set.yaml")).unwrap();
    write(first_dir.path(), "songs/one/notes.txt", "louder");
    first.upload().await.unwrap();
    pull(&second).await.unwrap();
    assert_eq!(files(&second_dir), files(&first_dir));
    assert!(!second_dir.path().join("playlists").exists());
    assert!(second.status().unwrap().undoable);

    drop(hub);
    let back = undo(&second).await.unwrap();
    assert_eq!(back, Some(1));
    assert_eq!(files(&second_dir), before);
    assert!(!second.status().unwrap().local_changes);
}

#[tokio::test]
async fn a_song_changed_here_is_kept_and_the_hubs_set_aside() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "from the first");
    write(
        first_dir.path(),
        "songs/one/song.yaml",
        "kind: song\nname: One\ntracks:\n  - name: click\n    file: click.wav\n# v2\n",
    );
    write(
        first_dir.path(),
        "playlists/set.yaml",
        "kind: playlist\nsongs: []\n",
    );
    first.upload().await.unwrap();

    write(
        second_dir.path(),
        "songs/one/song.yaml",
        "kind: song\nname: Mine\n",
    );
    let taken = pull(&second).await.unwrap();
    assert_eq!(taken.kept, ["songs/one"]);
    assert_eq!(
        std::fs::read_to_string(second_dir.path().join("songs/one/song.yaml")).unwrap(),
        "kind: song\nname: Mine\n",
        "the rig's song is kept"
    );
    assert!(!second_dir.path().join("songs/one/notes.txt").exists());
    assert_eq!(
        std::fs::read_to_string(second_dir.path().join("playlists/set.yaml")).unwrap(),
        "kind: playlist\nsongs: []\n",
        "the rest is the hub's"
    );
    let aside = second.state.set_aside(2);
    assert_eq!(
        std::fs::read_to_string(file_at(&aside, "songs/one/notes.txt")).unwrap(),
        "from the first"
    );
    // The hub hears which song the rig kept, and that it plays revision 2.
    let report = hub.reports("second").pop().unwrap();
    assert_eq!(report.revision, Some(hub.revision_id(2)));
    let kept = report.kept.unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(
        (
            kept[0].unit.as_str(),
            kept[0].name.as_deref(),
            kept[0].place.as_str()
        ),
        ("songs/one", Some("one"), "by_hand")
    );
    assert_eq!(report.taken.unwrap().place, "terminal");
}

#[tokio::test]
async fn a_file_that_does_not_arrive_whole_leaves_the_project_as_it_was() {
    for how in [Corruption::OtherBytes, Corruption::Short, Corruption::Long] {
        let (hub, first_dir, first, second_dir, second) = two_rigs().await;
        write(first_dir.path(), "songs/one/notes.txt", "a new file");
        write(
            first_dir.path(),
            "playlists/set.yaml",
            "kind: playlist\nsongs: []\n",
        );
        first.upload().await.unwrap();
        let before = files(&second_dir);
        let bad = hash_file(&first_dir.path().join("songs/one/notes.txt")).unwrap();
        hub.corrupt(&bad.sha256, how);

        let failed = pull(&second).await.unwrap_err();
        assert!(
            matches!(&failed, SyncError::Deliver(DeliverError::Refused(why) | DeliverError::Again(why))
                if why.contains("v2 stopped arriving")),
            "{how:?}: {failed}"
        );
        assert_eq!(files(&second_dir), before, "{how:?}");
        assert!(!second.state.journal().exists());
        assert!(
            !arrived(&second, "songs/one/notes.txt").exists(),
            "{how:?}: what arrived is not kept"
        );
        assert_eq!(second.status().unwrap().revision.unwrap().number, 1);
        let status = take::status(&second.state).unwrap();
        assert!(
            status.arrived.unwrap().stopped.is_some(),
            "{how:?}: the arrival says it stopped"
        );
    }
}

#[tokio::test]
async fn a_pull_picks_up_where_one_left_off() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "a new file");
    write(
        first_dir.path(),
        "playlists/set.yaml",
        "kind: playlist\nsongs: []\n",
    );
    first.upload().await.unwrap();
    let bad = hash_file(&first_dir.path().join("songs/one/notes.txt"))
        .unwrap()
        .sha256;
    hub.corrupt(&bad, Corruption::OtherBytes);
    assert!(pull(&second).await.is_err());
    // The playlist arrived before the bad file stopped the fetch.
    let fetched_before = hub.downloads().len();
    assert!(arrived(&second, "playlists/set.yaml").is_file());

    // The hub serving it right now, only the file that failed is fetched.
    drop(first);
    hub.uncorrupt(&bad);
    let (_, fetched) = second.fetch_target(&mut |_, _| {}).await.unwrap();
    assert!(
        matches!(&fetched, Fetched::Arrived(pulled) if pulled.fetched_files == 1),
        "{fetched:?}"
    );
    take::take(&second.state, &second.config_path, &By::terminal()).unwrap();
    assert_eq!(hub.downloads().len(), fetched_before + 1);
    assert_eq!(files(&second_dir), files(&first_dir));
}

fn entry(bytes: &[u8]) -> FileEntry {
    use sha2::{Digest, Sha256};
    FileEntry {
        sha256: mtrack_core::project::hex(&Sha256::digest(bytes)),
        size: bytes.len() as u64,
    }
}

#[tokio::test]
async fn a_revision_that_names_a_path_outside_the_project_is_refused_whole() {
    let (hub, _first_dir, _first, second_dir, second) = two_rigs().await;
    let before = files(&second_dir);
    for path in [
        "../escaped.txt",
        "/tmp/escaped.txt",
        ".mtrack/hub/rig.json",
        ".mtrack-hub/rig.json",
        "songs/../../x",
    ] {
        let mut manifest = before.clone();
        manifest.files.insert(path.to_string(), entry(b"gotcha"));
        hub.force_revision(manifest, &[b"gotcha"]);
        assert!(
            matches!(pull(&second).await, Err(SyncError::BadRevision(_))),
            "{path}"
        );
        assert_eq!(files(&second_dir), before, "{path}");
    }
    assert!(
        !second_dir
            .path()
            .parent()
            .unwrap()
            .join("escaped.txt")
            .exists()
    );
    assert_eq!(hub.downloads().len(), 4, "nothing was even fetched");
}

#[tokio::test]
async fn a_revision_that_does_not_load_is_not_put_in_place() {
    let (hub, _first_dir, _first, second_dir, second) = two_rigs().await;
    let before = files(&second_dir);

    let mut broken = before.clone();
    broken
        .files
        .insert("mtrack.yaml".to_string(), entry(b"songs: [not, a, path]\n"));
    hub.force_revision(broken, &[b"songs: [not, a, path]\n"]);
    let refused = pull(&second).await.unwrap_err();
    assert!(
        matches!(&refused, SyncError::Deliver(DeliverError::Refused(why)) if why.contains("does not load")),
        "{refused}"
    );
    assert_eq!(files(&second_dir), before);
    assert!(!second.state.journal().exists());

    let mut no_config = before.clone();
    no_config.files.remove("mtrack.yaml");
    hub.force_revision(no_config, &[]);
    let refused = pull(&second).await.unwrap_err();
    assert!(
        matches!(&refused, SyncError::Deliver(DeliverError::Refused(why)) if why.contains("no player config")),
        "{refused}"
    );
    assert_eq!(files(&second_dir), before);
}

#[tokio::test]
async fn one_rigs_upload_cannot_silently_undo_anothers() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "from the first");
    first.upload().await.unwrap();

    write(second_dir.path(), "songs/one/notes.txt", "from the second");
    assert!(matches!(
        second.upload().await,
        Err(SyncError::Hub(HubError::NotCurrent))
    ));
    assert_eq!(hub.revisions(), 2);
    assert!(second.status().unwrap().local_changes);
}

#[tokio::test]
async fn what_the_hub_will_not_take_is_said_and_nothing_is_recorded() {
    let hub = StandIn::start("The show").await;
    let dir = a_project();
    let rig = paired(&hub, &dir, "first").await;
    hub.refuse_next("songs/one/song.yaml: no such track file");
    let refused = rig.upload().await.unwrap_err();
    assert!(
        matches!(&refused, SyncError::Hub(HubError::InvalidProject(why)) if why.contains("no such track")),
        "{refused}"
    );
    assert_eq!(hub.revisions(), 0);
    assert_eq!(rig.status().unwrap().revision, None);
}

#[tokio::test]
async fn a_project_that_does_not_load_here_is_not_sent() {
    let hub = StandIn::start("The show").await;
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "mtrack.yaml", "songs: [not, a, path]\n");
    let rig = paired(&hub, &dir, "first").await;
    assert!(matches!(rig.upload().await, Err(SyncError::DoesNotLoad(_))));
    assert!(hub.uploads().is_empty());
}

#[tokio::test]
async fn a_project_that_was_never_paired_says_so() {
    let dir = a_project();
    assert!(matches!(
        Rig::open(&config(&dir)),
        Err(SyncError::NotPaired)
    ));
}

#[tokio::test]
async fn there_is_nothing_to_pull_from_an_empty_project() {
    let hub = StandIn::start("The show").await;
    let dir = tempfile::tempdir().unwrap();
    let rig = paired(&hub, &dir, "first").await;
    assert!(matches!(
        rig.fetch_target(&mut |_, _| {}).await,
        Err(SyncError::NothingToPull)
    ));
}

#[tokio::test]
async fn a_refusal_of_the_rigs_token_is_said_as_one() {
    let hub = StandIn::start("The show").await;
    let dir = a_project();
    let rig = paired(&hub, &dir, "first").await;
    let mut credentials = rig.credentials.clone();
    credentials.token = "not-a-token".to_string();
    crate::hub::state::set_credentials(&rig.state, &credentials).unwrap();
    let rig = Rig::open(&config(&dir)).unwrap();
    let refused = rig.upload().await.unwrap_err();
    assert!(
        matches!(
            refused,
            SyncError::Hub(HubError::Refused { status: 401, .. })
        ),
        "{refused}"
    );
    assert!(!format!("{:?}", rig.credentials).contains("not-a-token"));
}

#[tokio::test]
async fn the_token_goes_to_the_hub_and_not_to_where_files_are_sent() {
    let mut hub = StandIn::start("The show").await;
    hub.store_elsewhere().await;
    let dir = a_project();
    let rig = paired(&hub, &dir, "first").await;
    assert!(matches!(
        rig.upload().await.unwrap(),
        Uploaded::Saved { sent: 4, .. }
    ));
    assert_eq!(hub.uploads().len(), 4, "the files arrived");
    assert!(!hub.storage_saw_token());
}

/// A rig with [`a_project`], whose hub takes files over 8000 bytes in parts;
/// the project's track, 17708 bytes long, is the one that is.
async fn sending_in_parts() -> (StandIn, tempfile::TempDir, Rig, String) {
    let mut hub = StandIn::start("The show").await;
    hub.store_elsewhere().await;
    hub.take_parts(8000);
    let dir = a_project();
    let rig = paired(&hub, &dir, "first").await;
    let track = files(&dir).files["songs/one/click.wav"].clone();
    assert_eq!(track.size, 17708);
    (hub, dir, rig, track.sha256)
}

#[tokio::test]
async fn a_long_file_is_sent_in_parts_with_no_token() {
    let (hub, dir, rig, track) = sending_in_parts().await;
    assert!(matches!(
        rig.upload().await.unwrap(),
        Uploaded::Saved { sent: 4, .. }
    ));
    let parts = [0, 8000, 16000].map(|at| (track.clone(), at));
    assert_eq!(hub.parts_taken(), parts);
    assert!(!hub.storage_saw_token());

    let other_dir = tempfile::tempdir().unwrap();
    let other = paired(&hub, &other_dir, "second").await;
    pull(&other).await.unwrap();
    assert_eq!(files(&other_dir), files(&dir));
}

#[tokio::test]
async fn a_file_cut_off_carries_on_from_the_part_it_was_cut_in() {
    let (hub, _dir, rig, track) = sending_in_parts().await;
    hub.take_only(Some(1));
    let refused = rig.upload().await.unwrap_err();
    assert!(
        matches!(
            refused,
            SyncError::Hub(HubError::Refused { status: 503, .. })
        ),
        "{refused}"
    );
    assert_eq!(hub.parts_taken(), [(track.clone(), 0)]);

    hub.take_only(None);
    rig.upload().await.unwrap();
    let parts = [0, 8000, 16000].map(|at| (track.clone(), at));
    assert_eq!(hub.parts_taken(), parts, "none sent twice");
}

#[tokio::test]
async fn addresses_that_ran_out_are_asked_for_again() {
    let (hub, _dir, rig, _) = sending_in_parts().await;
    hub.stale_until(1);
    rig.upload().await.unwrap();
    assert_eq!(hub.parts_taken().len(), 3);
}

#[tokio::test]
async fn a_hub_that_is_not_https_is_not_given_a_token() {
    for hub in [
        "http://hub.example",
        "http://127.0.0.1.evil.example",
        "http://127.0.0.1:80@evil.example",
        "http://localhost:@evil.example",
        "https://user:secret@hub.example",
        "ftp://hub.example",
    ] {
        assert!(
            matches!(Client::new(hub, None), Err(HubError::NotHttps(_))),
            "{hub}"
        );
    }
    assert!(Client::new("https://hub.example", None).is_ok());
    assert!(Client::new("HTTPS://hub.example/", None).is_ok());
    assert!(Client::new("http://127.0.0.1:8080", None).is_ok());
}

#[tokio::test]
async fn what_a_failed_take_fetched_does_not_poison_the_next() {
    let (hub, _first_dir, _first, second_dir, second) = two_rigs().await;
    let good = files(&second_dir);

    // A revision whose config does not load: fetched, refused, left there.
    let mut broken = good.clone();
    broken
        .files
        .insert("mtrack.yaml".to_string(), entry(b"songs: [not, a, path]\n"));
    hub.force_revision(broken, &[b"songs: [not, a, path]\n"]);
    assert!(matches!(
        pull(&second).await,
        Err(SyncError::Deliver(DeliverError::Refused(_)))
    ));

    // The next revision puts the config back and adds a file. The broken
    // config that arrived is not this revision's, and must not be what is
    // checked.
    let mut fixed = good.clone();
    fixed
        .files
        .insert("songs/one/notes.txt".to_string(), entry(b"fixed"));
    hub.force_revision(fixed.clone(), &[b"fixed"]);
    pull(&second).await.unwrap();
    assert_eq!(files(&second_dir), fixed);

    // A file that arrived where a later revision has a folder is no
    // obstacle.
    let mut as_file = fixed.clone();
    as_file.files.insert("extra".to_string(), entry(b"a file"));
    as_file.files.insert(
        "mtrack.yaml".to_string(),
        entry(b"songs: [still, broken]\n"),
    );
    hub.force_revision(as_file, &[b"a file", b"songs: [still, broken]\n"]);
    assert!(pull(&second).await.is_err());
    assert!(arrived(&second, "extra").is_file());
    let mut as_folder = fixed.clone();
    as_folder
        .files
        .insert("extra/inside.txt".to_string(), entry(b"in a folder"));
    hub.force_revision(as_folder.clone(), &[b"in a folder"]);
    pull(&second).await.unwrap();
    assert_eq!(files(&second_dir), as_folder);
}

#[tokio::test]
async fn a_file_written_while_the_hub_is_fetched_from_is_kept_by_the_take() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "from the first");
    write(
        first_dir.path(),
        "playlists/set.yaml",
        "kind: playlist\nsongs:\n  - One\n# v2\n",
    );
    first.upload().await.unwrap();
    // The player, say, saving a playlist while the fetch goes on.
    hub.write_on_download(
        second_dir.path().join("playlists/set.yaml"),
        "kind: playlist\nsongs: []\n",
    );
    let taken = pull(&second).await.unwrap();
    assert_eq!(taken.kept, ["playlists/set.yaml"]);
    assert_eq!(
        std::fs::read_to_string(second_dir.path().join("playlists/set.yaml")).unwrap(),
        "kind: playlist\nsongs: []\n",
        "what was written is still there"
    );
    assert!(second_dir.path().join("songs/one/notes.txt").is_file());
}

#[tokio::test]
async fn a_pull_that_happened_is_not_a_failure_because_the_hub_was_not_told() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "from the first");
    hub.fail_reports();
    assert!(matches!(
        first.upload().await.unwrap(),
        Uploaded::Saved { .. }
    ));
    pull(&second).await.unwrap();
    assert_eq!(files(&second_dir), files(&first_dir));
}

#[tokio::test]
async fn a_project_paired_anew_with_another_starts_afresh() {
    let (hub, _first_dir, _first, second_dir, second) = two_rigs().await;
    assert_eq!(second.status().unwrap().revision.unwrap().number, 1);
    let other = hub.add_project("Another show");
    pair(&config(&second_dir), &hub.url, "second", |_| {
        hub.approve_all_for(&other)
    })
    .await
    .unwrap();
    let again = Rig::open(&config(&second_dir)).unwrap();
    assert_eq!(again.credentials.project.name, "Another show");

    let status = again.status().unwrap();
    assert_eq!(status.revision, None, "it is no revision of this project");
    assert!(status.local_changes, "its files were never this project's");
    assert!(!status.undoable);
    // And it uploads as that project's first revision.
    let uploaded = again.upload().await.unwrap();
    assert!(
        matches!(uploaded, Uploaded::Saved { ref revision, .. } if revision.number == 1),
        "{uploaded:?}"
    );

    // Paired again with the same project, what it was recorded as stays.
    pair(&config(&second_dir), &hub.url, "second", |_| {
        hub.approve_all_for(&other)
    })
    .await
    .unwrap();
    let same = Rig::open(&config(&second_dir)).unwrap();
    assert_eq!(same.status().unwrap().revision.unwrap().number, 1);
}

#[tokio::test]
async fn a_folders_own_files_stay_through_its_first_take() {
    let (hub, first_dir, _first, _second_dir, _second) = two_rigs().await;
    let home = tempfile::tempdir().unwrap();
    write(home.path(), "notes/todo.txt", "mine");
    let rig = paired(&hub, &home, "third").await;
    pull(&rig).await.unwrap();
    assert_eq!(
        std::fs::read_to_string(home.path().join("notes/todo.txt")).unwrap(),
        "mine"
    );
    let mut expected = files(&first_dir);
    expected
        .files
        .insert("notes/todo.txt".into(), entry(b"mine"));
    assert_eq!(files(&home), expected);
    // Undone, it is the folder it was.
    undo(&rig).await.unwrap();
    assert_eq!(
        files(&home).files.keys().collect::<Vec<_>>(),
        ["notes/todo.txt"]
    );
}

#[tokio::test]
async fn a_project_another_rig_could_not_take_is_not_uploaded() {
    let hub = StandIn::start("The show").await;

    // A song whose track is outside the project's folder.
    let elsewhere = tempfile::tempdir().unwrap();
    crate::testutil::write_wav(
        elsewhere.path().join("click.wav"),
        vec![vec![1_i32; 4410]],
        44100,
    )
    .unwrap();
    let dir = a_project();
    write(
        dir.path(),
        "songs/two/song.yaml",
        &format!(
            "kind: song\nname: Two\ntracks:\n  - name: click\n    file: {}\n",
            elsewhere.path().join("click.wav").display()
        ),
    );
    let rig = paired(&hub, &dir, "first").await;
    let refused = rig.upload().await.unwrap_err();
    assert!(
        matches!(&refused, SyncError::NotUploadable(why) if why.contains("click.wav")),
        "{refused}"
    );

    // Two names that differ only by case, where the disk tells them apart.
    let dir = a_project();
    write(dir.path(), "songs/one/Notes.txt", "a");
    write(dir.path(), "songs/one/notes.txt", "b");
    if files(&dir).files.len() == 6 {
        let rig = paired(&hub, &dir, "other").await;
        let refused = rig.upload().await.unwrap_err();
        assert!(
            matches!(&refused, SyncError::NotUploadable(why) if why.contains("differ only by case")),
            "{refused}"
        );
    }
    assert!(hub.uploads().is_empty());
    assert_eq!(hub.revisions(), 0);
}

#[tokio::test]
async fn a_pairing_refused_in_the_hub_is_said_plainly() {
    let hub = StandIn::start("The show").await;
    let dir = a_project();
    let refused = pair(&config(&dir), &hub.url, "first", |_| hub.deny_all())
        .await
        .unwrap_err();
    assert!(
        matches!(refused, SyncError::NotPairedInTime(_)),
        "{refused}"
    );
    assert!(
        refused.to_string().contains("refused in the hub"),
        "{refused}"
    );
    assert!(matches!(
        Rig::open(&config(&dir)),
        Err(SyncError::NotPaired)
    ));
}

#[tokio::test]
async fn a_take_cut_short_is_finished_before_the_player_reads_the_project() {
    // Not paired, never pulled: nothing is done, and nothing is made.
    let plain = a_project();
    assert!(!crate::deliver::ready(&config(&plain)).unwrap());
    assert!(!plain.path().join(crate::deliver::state::DIR).exists());

    let (_hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "from the first");
    first.upload().await.unwrap();
    pull(&second).await.unwrap();
    // The take undone, and then an undo of that set down and cut short
    // before any of its moves: the project is at revision 1 with a journal
    // that takes it to revision 2.
    undo(&second).await.unwrap();
    let previous = apply::undoable(&second.state).unwrap().unwrap();
    let journal = Journal::new(
        Kind::Undo,
        Source::Previous,
        files(&second_dir),
        files(&first_dir),
        second.state.delivered_record().unwrap(),
        previous.record,
    );
    apply::begin(&second.state, &journal).unwrap();
    assert!(!second_dir.path().join("songs/one/notes.txt").exists());

    assert!(crate::deliver::ready(&config(&second_dir)).unwrap());
    assert_eq!(files(&second_dir), files(&first_dir));
    let status = second.status().unwrap();
    assert_eq!(status.revision.unwrap().number, 2);
    assert!(!status.local_changes);
    assert!(status.undoable);
    assert!(!crate::deliver::ready(&config(&second_dir)).unwrap());
}

#[tokio::test]
async fn an_upload_leaves_no_older_take_to_undo() {
    let (_hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "from the first");
    first.upload().await.unwrap();
    pull(&second).await.unwrap();
    assert!(second.status().unwrap().undoable);

    write(second_dir.path(), "songs/one/notes.txt", "from the second");
    second.upload().await.unwrap();
    let status = second.status().unwrap();
    assert!(!status.undoable, "the project has moved on from that take");
    assert_eq!(status.revision.unwrap().number, 3);
    assert!(undo(&second).await.is_err());
}

#[tokio::test]
async fn a_fetched_song_that_does_not_load_is_named_where_it_now_is() {
    let (hub, _first_dir, _first, second_dir, second) = two_rigs().await;
    let mut manifest = files(&second_dir);
    let broken = b"kind: song\nname: Broken\ntracks:\n  - name: gone\n    file: gone.wav\n";
    manifest
        .files
        .insert("songs/broken/song.yaml".to_string(), entry(broken));
    hub.force_revision(manifest, &[broken]);
    let taken = pull(&second).await.unwrap();
    assert_eq!(taken.problems.len(), 1, "{taken:?}");
    let named = &taken.problems[0].0;
    assert!(named.is_file(), "{}", named.display());
    assert!(
        named.ends_with("songs/broken/song.yaml")
            && !named
                .components()
                .any(|part| part.as_os_str() == crate::deliver::state::DIR),
        "{}",
        named.display()
    );
}

/// `rig`'s project, paired to an address nothing answers at.
async fn hub_gone(dir: &tempfile::TempDir, rig: &Rig) -> (Rig, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gone = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let mut credentials = rig.credentials.clone();
    credentials.hub = gone.clone();
    crate::hub::state::set_credentials(&rig.state, &credentials).unwrap();
    (Rig::open(&config(dir)).unwrap(), gone)
}

#[tokio::test]
async fn a_pull_that_cannot_reach_the_hub_says_the_rig_stays_on_its_revision() {
    let (_hub, _first_dir, _first, second_dir, second) = two_rigs().await;
    let before = files(&second_dir);
    let (offline, gone) = hub_gone(&second_dir, &second).await;

    let failed = offline.fetch_target(&mut |_, _| {}).await.unwrap_err();
    assert!(
        matches!(&failed, SyncError::Unreachable { hub, on: Some(on), changed_here: false, .. }
            if *hub == gone && on.number == 1),
        "{failed:?}"
    );
    let said = failed.to_string();
    assert!(
        said.starts_with(&format!("the hub at {gone} can't be reached: ")),
        "{said}"
    );
    assert!(
        said.contains(
            "Nothing here was changed: this rig is still on revision 1 and plays it from its \
             own copy. Pull again once the hub can be reached"
        ),
        "{said}"
    );
    assert_eq!(files(&second_dir), before);
    assert_eq!(offline.status().unwrap().revision.unwrap().number, 1);

    // Changed here since, it says so.
    write(second_dir.path(), "songs/one/notes.txt", "mine");
    let said = offline
        .fetch_target(&mut |_, _| {})
        .await
        .unwrap_err()
        .to_string();
    assert!(
        said.contains("still on revision 1, with the changes made here since,"),
        "{said}"
    );
}

#[tokio::test]
async fn a_first_pull_that_cannot_reach_the_hub_says_there_is_no_revision_yet() {
    let hub = StandIn::start("The show").await;
    let dir = tempfile::tempdir().unwrap();
    let rig = paired(&hub, &dir, "new").await;
    let (offline, _) = hub_gone(&dir, &rig).await;
    let said = offline
        .fetch_target(&mut |_, _| {})
        .await
        .unwrap_err()
        .to_string();
    assert!(
        said.contains("Nothing here was changed: this rig has no revision from the hub yet."),
        "{said}"
    );
}

#[tokio::test]
async fn an_upload_that_cannot_reach_the_hub_says_so() {
    let (_hub, first_dir, first, _second_dir, _second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "new");
    let (offline, _) = hub_gone(&first_dir, &first).await;
    let said = offline.upload().await.unwrap_err().to_string();
    assert!(said.starts_with("the hub can't be reached: "), "{said}");
}

/// What `MTRACK_HOSTNAME` is set to in the process
/// [`a_report_names_the_host_mtrack_hostname_names`] runs itself in.
const NAMED_HOST: &str = "mtrack-hub-test-host";

#[tokio::test]
async fn a_report_names_the_host_mtrack_hostname_names() {
    use mtrack_core::config::hostname::HOSTNAME_VAR;
    // The variable is the whole process's, and other tests read it, so it
    // is set only in a process of this test's own: this test binary run
    // again with it set, for this one test.
    if std::env::var(HOSTNAME_VAR).as_deref() != Ok(NAMED_HOST) {
        let name = concat!(
            module_path!(),
            "::a_report_names_the_host_mtrack_hostname_names"
        );
        let name = name.split_once("::").map_or(name, |(_, path)| path);
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--test-threads", "1"])
            .env(HOSTNAME_VAR, NAMED_HOST)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success(), "{said}");
        // A name that matched no test would pass having run nothing.
        assert!(said.contains("1 passed"), "{said}");
        return;
    }
    let hub = StandIn::start("The show").await;
    let dir = a_project();
    let rig = paired(&hub, &dir, "first").await;
    rig.upload().await.unwrap();
    assert_eq!(hub.reported_hostname("first").as_deref(), Some(NAMED_HOST));
    assert_ne!(
        mtrack_core::config::hostname::machine_hostname().as_deref(),
        Some(NAMED_HOST),
        "the machine is not called what the variable says"
    );
}

#[tokio::test]
async fn a_file_cut_part_way_is_carried_on_from_where_it_stopped() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    let long = "a backing track\n".repeat(4096);
    write(first_dir.path(), "songs/one/backing.txt", &long);
    first.upload().await.unwrap();
    let cut = hash_file(&first_dir.path().join("songs/one/backing.txt"))
        .unwrap()
        .sha256;
    hub.corrupt(&cut, Corruption::Cut);

    let failed = pull(&second).await.unwrap_err();
    assert!(
        matches!(&failed, SyncError::Deliver(DeliverError::Again(why))
            if why.contains("v2 stopped arriving")),
        "{failed}"
    );
    // Half of it is kept, and counted as arrived.
    let half = (long.len() / 2) as u64;
    let kept = second.state.pulling().join(&cut);
    assert_eq!(std::fs::metadata(&kept).unwrap().len(), half);
    let arrived_bytes = take::status(&second.state)
        .unwrap()
        .arrived
        .unwrap()
        .have_bytes;
    assert!(arrived_bytes >= half, "{arrived_bytes}");

    // The next fetch asks only for the rest.
    drop(first);
    hub.uncorrupt(&cut);
    second.fetch_target(&mut |_, _| {}).await.unwrap();
    assert_eq!(hub.ranges(), vec![(cut, half)]);
    take::take(&second.state, &second.config_path, &By::terminal()).unwrap();
    assert_eq!(files(&second_dir), files(&first_dir));
}

#[tokio::test]
async fn a_kept_part_that_is_not_the_files_goes_and_the_file_is_fetched_again() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    write(first_dir.path(), "songs/one/notes.txt", "a new file");
    first.upload().await.unwrap();
    let file = hash_file(&first_dir.path().join("songs/one/notes.txt")).unwrap();
    // Other bytes than the file's, as a part of it: carried on from, it
    // does not hash as the file, so it goes and the next fetch starts again.
    let kept = second.state.pulling().join(&file.sha256);
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    std::fs::write(&kept, "XXXXX").unwrap();
    drop(first);
    assert!(pull(&second).await.is_err());
    assert!(!kept.exists());
    pull(&second).await.unwrap();
    assert_eq!(files(&second_dir), files(&first_dir));
    let _ = hub;
}

#[tokio::test]
async fn a_file_cut_short_is_fetched_whole_from_a_hub_that_sends_it_all() {
    let (hub, first_dir, first, second_dir, second) = two_rigs().await;
    let long = "a backing track\n".repeat(4096);
    write(first_dir.path(), "songs/one/backing.txt", &long);
    first.upload().await.unwrap();
    let cut = hash_file(&first_dir.path().join("songs/one/backing.txt"))
        .unwrap()
        .sha256;
    hub.corrupt(&cut, Corruption::Cut);
    assert!(pull(&second).await.is_err());
    drop(first);
    hub.uncorrupt(&cut);
    hub.set_ranges(false);
    pull(&second).await.unwrap();
    assert_eq!(files(&second_dir), files(&first_dir));
}
