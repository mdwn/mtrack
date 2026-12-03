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
//! A song brought back as it was in an older state of its project
//! (`song.restore`): its `song.yaml`, its tracks' audio, its MIDI files and
//! its light shows, each file as it was, byte for byte. The rest of the
//! project is left as it is: the playlists keep the songs they have, and a
//! file the song names now and did not then stays, named by nothing. What a
//! light show `include`s, the song's samples, and a file outside the
//! project are not brought back.
//!
//! Both states are [`Snapshot`]s, and a file is named by its manifest entry,
//! so a caller that keeps a project as a manifest of stored files (the
//! Nonchord hub's draft) applies the restoration as it applies any change
//! of files, and takes it back with [`Restoration::inverse`].

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::project::FileEntry;
use crate::project::changes::Snapshot;

/// What a path holds after a change: a file, or none (`to: None`, taken
/// out).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub to: Option<FileEntry>,
}

/// What bringing a song back does to the current state's files.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Restoration {
    pub song: String,
    /// Each file of the song as it was; and, for a song whose `song.yaml`
    /// is elsewhere now, that one taken out, so the song is not there
    /// twice. Empty when the song is already as it was.
    pub changes: Vec<FileChange>,
    /// What puts back what the changes replaced: each path as the current
    /// state has it.
    pub inverse: Vec<FileChange>,
    /// Files it puts back that other songs play too, which they will then
    /// play as they were as well.
    pub shared: Vec<Shared>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Shared {
    pub path: String,
    pub songs: Vec<String>,
}

/// Why a song cannot be brought back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RestoreError {
    /// The older state has no song of the name.
    NotThere(String),
    /// The song does not load in the older state, so which files it was
    /// made of cannot be told.
    Unreadable { song: String, why: String },
    /// The song has been renamed since, and playlists name it by its new
    /// name: bringing its old name back would leave them naming no song.
    Renamed {
        from: String,
        to: String,
        playlists: Vec<String>,
    },
    /// Another song has the song's name now, at `path`: two songs of one
    /// name do not load.
    Taken { song: String, path: String },
}

impl fmt::Display for RestoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RestoreError::NotThere(song) => write!(f, "there was no song \"{song}\" then"),
            RestoreError::Unreadable { song, why } => {
                write!(f, "\"{song}\" did not load then: {why}")
            }
            RestoreError::Renamed {
                from,
                to,
                playlists,
            } => write!(
                f,
                "\"{to}\" is called \"{from}\" now, and {} name it so: rename it back first",
                playlists.join(", ")
            ),
            RestoreError::Taken { song, path } => {
                write!(f, "another song is called \"{song}\" now ({path})")
            }
        }
    }
}

impl std::error::Error for RestoreError {}

/// Brings the song `song`, as `old` has it, back into `current`.
pub fn restore(
    old: &Snapshot,
    current: &Snapshot,
    song: &str,
) -> Result<Restoration, RestoreError> {
    let Some(was) = old.songs.iter().find(|s| s.name == song) else {
        return Err(match old.failed.iter().find(|(_, name, _)| name == song) {
            Some((_, _, why)) => RestoreError::Unreadable {
                song: song.to_string(),
                why: why.clone(),
            },
            None => RestoreError::NotThere(song.to_string()),
        });
    };
    // Every song the current state has, loaded or not, by its file and name.
    let songs: Vec<(&str, &str)> = current
        .songs
        .iter()
        .map(|s| (s.file.as_str(), s.name.as_str()))
        .chain(
            current
                .failed
                .iter()
                .map(|(file, name, _)| (file.as_str(), name.as_str())),
        )
        .collect();
    // The song now: at its file, else by its name.
    let now = songs
        .iter()
        .find(|(file, _)| *file == was.file)
        .or_else(|| songs.iter().find(|(_, name)| *name == song))
        .copied();
    if let Some((file, name)) = songs
        .iter()
        .find(|(file, name)| *name == song && Some((*file, *name)) != now)
    {
        return Err(RestoreError::Taken {
            song: name.to_string(),
            path: file.to_string(),
        });
    }
    if let Some((_, name)) = now
        && name != song
    {
        let playlists: Vec<String> = current
            .playlists
            .iter()
            .filter(|p| {
                p.read
                    .as_ref()
                    .is_ok_and(|p| p.songs().iter().any(|s| s == name))
            })
            .map(|p| p.name.clone())
            .collect();
        if !playlists.is_empty() {
            return Err(RestoreError::Renamed {
                from: name.to_string(),
                to: song.to_string(),
                playlists,
            });
        }
    }

    let mut changes: Vec<FileChange> = was
        .files
        .iter()
        .filter_map(|path| {
            let to = old.manifest.files.get(path)?;
            (current.manifest.files.get(path) != Some(to)).then(|| FileChange {
                path: path.clone(),
                to: Some(to.clone()),
            })
        })
        .collect();
    if let Some((file, _)) = now
        && file != was.file
    {
        changes.push(FileChange {
            path: file.to_string(),
            to: None,
        });
    }
    let inverse = changes
        .iter()
        .map(|change| FileChange {
            path: change.path.clone(),
            to: current.manifest.files.get(&change.path).cloned(),
        })
        .collect();
    let shared = changes
        .iter()
        .filter(|change| change.to.is_some())
        .filter_map(|change| {
            let songs: Vec<String> = current
                .songs
                .iter()
                .filter(|s| Some(s.file.as_str()) != now.map(|n| n.0))
                .filter(|s| s.files.contains(&change.path))
                .map(|s| s.name.clone())
                .collect();
            (!songs.is_empty()).then(|| Shared {
                path: change.path.clone(),
                songs,
            })
        })
        .collect();
    Ok(Restoration {
        song: song.to_string(),
        changes,
        inverse,
        shared,
    })
}
