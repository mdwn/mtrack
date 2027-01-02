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
//! An arrival: one version of the project in `.mtrack/arrivals/next`,
//! waiting to be taken. Whatever fills the folder (a hub, `rsync`, a USB
//! stick, a script) writes the version's files there as the project would
//! hold them, and then, last, `next/.arrival.json`, which says which
//! version it is and that it is all there. The player never reads the
//! folder; a take does ([`super::take`]).
//!
//! `.arrival.json` holds `format` (1) and `version`, and may hold `source`,
//! `sent` and `by`, which are only said, `source_id`, the source's own name
//! for the version, and `files`: the version's
//! manifest, by path, as `mtrack-core`'s `project::Manifest` has it. With
//! `files`, the arrival is whole once every file named is there at its
//! length, and each must have its hash to be taken; files the folder holds
//! besides are not the version's. Without it, the version is every file in
//! the folder, by the project's own rule (`project::Manifest::of_dir`). Its
//! name starts with a dot, so it is never one of the project's files.

use std::collections::BTreeMap;
use std::path::Path;

use mtrack_core::project::{FileEntry, Manifest};
use serde::{Deserialize, Serialize};

use super::apply::file_at;
use super::record::By;
use super::state::{StateDir, read_json, remove_file, write_json};

/// The file that says an arrival is there, in `next/`.
pub const MARKER: &str = ".arrival.json";

/// The format this build reads.
pub const FORMAT: u32 = 1;

/// What `.arrival.json` says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub format: u32,
    pub version: u64,
    /// Where it came from, as it is said: a host, a folder.
    #[serde(default)]
    pub source: Option<String>,
    /// When it was sent (RFC 3339).
    #[serde(default)]
    pub sent: Option<String>,
    /// Who sent it.
    #[serde(default)]
    pub by: Option<String>,
    /// The source's own name for the version, when it has one (the hub's
    /// revision id): what the rig reports it plays once it is taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// Its files, when the source says them.
    #[serde(default)]
    pub files: Option<BTreeMap<String, FileEntry>>,
    /// Why filling the folder stopped before every file was there, when
    /// what fills it says so; written again without it when it carries on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<Stopped>,
}

/// When and why an arrival stopped arriving part-way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stopped {
    /// RFC 3339.
    pub at: String,
    /// What went wrong, as it is said: "the connection dropped at 17:52".
    pub cause: String,
}

/// An arrival as it stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrival {
    pub marker: Marker,
    /// Whether every file is there at its length. Its hashes are checked by
    /// the take.
    pub whole: bool,
    /// The bytes there of the files it names, and the bytes of all of them.
    pub have_bytes: u64,
    pub total_bytes: u64,
}

impl Arrival {
    /// Where it came from, as it is said: what the marker says, or the
    /// folder it is in.
    pub fn source(&self) -> String {
        self.marker
            .source
            .clone()
            .unwrap_or_else(|| format!("{}/arrivals/next", super::state::DIR))
    }
}

impl StateDir {
    fn marker(&self) -> std::path::PathBuf {
        self.next().join(MARKER)
    }

    fn not_now_record(&self) -> std::path::PathBuf {
        self.arrivals().join("not-now.json")
    }
}

/// "Not now", said at the rig of the version in `next/`, or a take of it
/// that waited for a song cancelled there: the rig's own choice to stay on
/// what it plays, which a source that moves rigs (the hub) is told. It
/// holds for that arrival alone: a take ends it, and so does another
/// version arriving.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotNow {
    pub version: u64,
    /// The arrival's [`Marker::source_id`].
    #[serde(default)]
    pub source_id: Option<String>,
    /// RFC 3339.
    pub at: String,
    #[serde(flatten)]
    pub by: By,
}

/// Records Not now for `version`, when it is what has arrived. Whether it
/// was.
pub fn set_not_now(state: &StateDir, version: u64, by: &By) -> std::io::Result<bool> {
    let marker: Option<Marker> = read_json(&state.marker()).ok().flatten();
    let Some(marker) = marker.filter(|marker| marker.version == version) else {
        return Ok(false);
    };
    write_json(
        &state.not_now_record(),
        &NotNow {
            version,
            source_id: marker.source_id,
            at: super::record::now(),
            by: by.clone(),
        },
        false,
    )?;
    Ok(true)
}

/// The Not now said of what has arrived, if one was and it is still there.
pub fn not_now(state: &StateDir) -> std::io::Result<Option<NotNow>> {
    let Some(said) = read_json::<NotNow>(&state.not_now_record())? else {
        return Ok(None);
    };
    let marker: Option<Marker> = read_json(&state.marker()).ok().flatten();
    Ok(marker
        .is_some_and(|marker| marker.version == said.version && marker.source_id == said.source_id)
        .then_some(said))
}

/// Forgets a Not now.
pub fn clear_not_now(state: &StateDir) -> std::io::Result<()> {
    remove_file(&state.not_now_record())
}

/// The arrival in `state`'s `next/`, if a marker says there is one. A
/// marker that does not read, or is of another format, is an error that
/// says so.
pub fn read(state: &StateDir) -> Result<Option<Arrival>, String> {
    let marker: Marker = match read_json(&state.marker()) {
        Ok(Some(marker)) => marker,
        Ok(None) => return Ok(None),
        Err(e) => return Err(format!("its {MARKER} does not read: {e}")),
    };
    if marker.format != FORMAT {
        return Err(format!(
            "its {MARKER} is of format {}, and this mtrack reads format {FORMAT}",
            marker.format
        ));
    }
    let next = state.next();
    let (whole, have_bytes, total_bytes) = match &marker.files {
        Some(files) => {
            // Its paths are checked before any is looked at: one that left
            // the folder would be.
            Manifest {
                files: files.clone(),
            }
            .validate()
            .map_err(|e| format!("its {MARKER} names a file wrongly: {e}"))?;
            let mut have = 0;
            let mut whole = true;
            let len_of = |at: &Path| {
                std::fs::symlink_metadata(at)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
            };
            // A file being fetched, or cut short, is in `pulling/` by its
            // hash until it is whole: what it holds so far counts once.
            let mut partly = std::collections::BTreeSet::new();
            for (path, entry) in files {
                match len_of(&file_at(&next, path)) {
                    Some(len) if len == entry.size => have += len,
                    len => {
                        whole = false;
                        let fetching = partly
                            .insert(entry.sha256.as_str())
                            .then(|| len_of(&state.pulling().join(&entry.sha256)))
                            .flatten();
                        have += len.max(fetching).unwrap_or(0).min(entry.size);
                    }
                }
            }
            (whole, have, files.values().map(|e| e.size).sum())
        }
        None => {
            let size: u64 = mtrack_core::project::stamps(&next)
                .map_err(|e| format!("its files cannot be read: {e}"))?
                .values()
                .map(|(len, _)| len)
                .sum();
            (true, size, size)
        }
    };
    Ok(Some(Arrival {
        marker,
        whole,
        have_bytes,
        total_bytes,
    }))
}

/// The manifest of a whole arrival: its files, each checked against the
/// hash its marker names, if it names them. An error says which file is
/// not the version's.
pub fn manifest(state: &StateDir, arrival: &Arrival) -> Result<Manifest, String> {
    let there = super::hashes::manifest_of(state, &state.next())
        .map_err(|e| format!("its files cannot be read: {e}"))?;
    let Some(files) = &arrival.marker.files else {
        return Ok(there);
    };
    for (path, entry) in files {
        match there.files.get(path) {
            Some(found) if found == entry => {}
            Some(_) => {
                return Err(format!(
                    "{path} is not the file its {MARKER} names (its hash differs)"
                ));
            }
            None => return Err(format!("{path} is not there")),
        }
    }
    Ok(Manifest {
        files: files.clone(),
    })
}

/// What `arrivals open` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Opened {
    /// The files put in `next/` from the project.
    pub files: usize,
    /// Whether they are copies, where links cannot be made, and so take
    /// their bytes again: `bytes`.
    pub copied: bool,
    pub bytes: u64,
    /// The version that had arrived whole, and now waits for its marker
    /// again.
    pub reopened: Option<u64>,
}

/// Opens `next/` to be filled: its marker goes, so nothing there can be
/// taken until it is written again, and each of the project's files that
/// `next/` lacks is linked into it, so a copy tool that compares files sends
/// only what differs. Where links cannot be made (FAT and exFAT), the files
/// are copied instead, which takes their bytes again. Nothing in the project
/// is changed, and nothing already in `next/` is removed.
pub fn open(state: &StateDir, project: &Manifest) -> std::io::Result<Opened> {
    let reopened = read(state)
        .ok()
        .flatten()
        .filter(|arrival| arrival.whole)
        .map(|arrival| arrival.marker.version);
    remove_file(&state.marker())?;
    let next = state.next();
    std::fs::create_dir_all(&next)?;
    let mut opened = Opened {
        files: 0,
        copied: false,
        bytes: 0,
        reopened,
    };
    for (path, entry) in &project.files {
        let to = file_at(&next, path);
        if std::fs::symlink_metadata(&to).is_ok() {
            continue;
        }
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let from = file_at(state.project(), path);
        if !opened.copied && std::fs::hard_link(&from, &to).is_ok() {
            opened.files += 1;
            continue;
        }
        opened.copied = true;
        mtrack_core::steady::copy_file(&from, &to)?;
        opened.files += 1;
        opened.bytes += entry.size;
    }
    Ok(opened)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &std::path::Path, path: &str, contents: &str) {
        let file = file_at(root, path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, contents).unwrap();
    }

    fn marker(version: u64, files: Option<&Manifest>) -> Marker {
        Marker {
            format: FORMAT,
            version,
            source: None,
            sent: None,
            by: None,
            source_id: None,
            files: files.map(|m| m.files.clone()),
            stopped: None,
        }
    }

    #[test]
    fn nothing_has_arrived_until_the_marker_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        write(&state.next(), "mtrack.yaml", "songs: songs");
        assert_eq!(read(&state).unwrap(), None);
        write_json(&state.next().join(MARKER), &marker(15, None), false).unwrap();
        let arrival = read(&state).unwrap().unwrap();
        assert!(arrival.whole);
        assert_eq!(arrival.total_bytes, 12);
        assert_eq!(
            manifest(&state, &arrival).unwrap(),
            Manifest::of_dir(&state.next()).unwrap()
        );
    }

    #[test]
    fn an_arrival_naming_its_files_is_whole_once_they_are_all_there() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        let source = tempfile::tempdir().unwrap();
        write(source.path(), "mtrack.yaml", "songs: songs");
        write(source.path(), "songs/a/song.yaml", "name: a");
        let files = Manifest::of_dir(source.path()).unwrap();
        write_json(&state.next().join(MARKER), &marker(15, Some(&files)), false).unwrap();
        write(&state.next(), "mtrack.yaml", "songs: songs");
        let arrival = read(&state).unwrap().unwrap();
        assert!(!arrival.whole);
        assert_eq!((arrival.have_bytes, arrival.total_bytes), (12, 19));
        write(&state.next(), "songs/a/song.yaml", "name: b");
        let arrival = read(&state).unwrap().unwrap();
        assert!(arrival.whole, "every file is there at its length");
        assert!(
            manifest(&state, &arrival)
                .unwrap_err()
                .contains("songs/a/song.yaml")
        );
        write(&state.next(), "songs/a/song.yaml", "name: a");
        assert_eq!(manifest(&state, &arrival).unwrap(), files);
    }

    #[test]
    fn a_marker_naming_a_file_outside_the_folder_is_refused_before_it_is_looked_at() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        let mut files = Manifest::default();
        files.files.insert(
            "../../mtrack.yaml".into(),
            FileEntry {
                sha256: "0".repeat(64),
                size: 1,
            },
        );
        write_json(&state.next().join(MARKER), &marker(15, Some(&files)), false).unwrap();
        assert!(read(&state).unwrap_err().contains("names a file wrongly"));
    }

    #[test]
    fn not_now_holds_for_the_arrival_it_was_said_of() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        let by = By::new(super::super::record::Where::Web);
        assert!(
            !set_not_now(&state, 15, &by).unwrap(),
            "nothing has arrived"
        );
        let mut v15 = marker(15, None);
        v15.source_id = Some("rev-15".into());
        write_json(&state.next().join(MARKER), &v15, false).unwrap();
        assert!(!set_not_now(&state, 16, &by).unwrap(), "not what arrived");
        assert!(set_not_now(&state, 15, &by).unwrap());
        let said = not_now(&state).unwrap().unwrap();
        assert_eq!(
            (said.version, said.source_id.as_deref()),
            (15, Some("rev-15"))
        );

        let mut v16 = marker(16, None);
        v16.source_id = Some("rev-16".into());
        write_json(&state.next().join(MARKER), &v16, false).unwrap();
        assert_eq!(not_now(&state).unwrap(), None, "another version arrived");
        write_json(&state.next().join(MARKER), &v15, false).unwrap();
        clear_not_now(&state).unwrap();
        assert_eq!(not_now(&state).unwrap(), None);
    }

    #[test]
    fn a_marker_of_another_format_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        let mut other = marker(15, None);
        other.format = 2;
        write_json(&state.next().join(MARKER), &other, false).unwrap();
        assert!(read(&state).unwrap_err().contains("format 2"));
    }

    #[test]
    fn opening_links_the_project_in_and_takes_the_marker_away() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        write(dir.path(), "mtrack.yaml", "songs: songs");
        write(dir.path(), "songs/a/song.yaml", "name: a");
        write(&state.next(), "songs/a/song.yaml", "name: new");
        write_json(&state.next().join(MARKER), &marker(15, None), false).unwrap();
        let project = Manifest::of_dir(dir.path()).unwrap();
        let opened = open(&state, &project).unwrap();
        assert_eq!(opened.reopened, Some(15));
        assert_eq!(opened.files, 1, "what next/ had already is left");
        assert_eq!(read(&state).unwrap(), None);
        assert_eq!(
            std::fs::read_to_string(state.next().join("songs/a/song.yaml")).unwrap(),
            "name: new"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let live = std::fs::metadata(dir.path().join("mtrack.yaml")).unwrap();
            let linked = std::fs::metadata(state.next().join("mtrack.yaml")).unwrap();
            assert_eq!(live.ino(), linked.ino());
            assert!(!opened.copied);
        }
    }
}
