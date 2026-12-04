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
//! What one edit of one file changed, in [`super::What`]'s terms: for
//! saying who changed what, one operation at a time, where an operation
//! edits a file's text and reading the whole project again for each would
//! cost too much.
//!
//! Only the file's text is read, so what needs more than that is not said:
//! no lengths of audio, and no bars for a light show whose song takes its
//! beats from its click track.

use std::time::Duration;

use super::lighting;
use super::setlist;
use super::snapshot::{ShowRead, TrackState};
use super::song;
use super::{At, Change, What};
use crate::lighting::effects::LayerSet;

/// The file an edit is of, and what it takes to read it.
pub enum Edited<'a> {
    /// A song's `song.yaml`.
    Song,
    /// A light show, read with the song it is one of: its `song.yaml`'s
    /// path and text (its tempo map and sections place the cues), and the
    /// player's lighting layers.
    LightShow {
        song_file: &'a str,
        song_text: &'a str,
        layers: &'a LayerSet,
    },
    /// A playlist, by its name.
    Playlist { name: &'a str },
}

/// What changed in `file` from `before` to `after`: `None` for a file the
/// edit made, or took out.
pub fn describe_edit(
    file: &str,
    edited: Edited<'_>,
    before: Option<&str>,
    after: Option<&str>,
) -> Vec<Change> {
    let mut changes = Vec::new();
    if before == after {
        return changes;
    }
    match edited {
        Edited::Song => song_file(file, before, after, &mut changes),
        Edited::LightShow {
            song_file,
            song_text,
            layers,
        } => light_show(
            file,
            song_file,
            song_text,
            layers,
            before,
            after,
            &mut changes,
        ),
        Edited::Playlist { name } => playlist(file, name, before, after, &mut changes),
    }
    changes
}

fn song_file(file: &str, before: Option<&str>, after: Option<&str>, changes: &mut Vec<Change>) {
    let read = |text: Option<&str>| {
        text.map(|text| crate::edit::song::read(text).map_err(|e| e.to_string()))
    };
    let (was, now) = (read(before), read(after));
    let name = |side: &Option<Result<crate::config::Song, String>>| {
        side.as_ref()
            .and_then(|s| s.as_ref().ok())
            .map(|s| s.name().to_string())
    };
    let at = At::Song {
        song: name(&now).or_else(|| name(&was)).unwrap_or_default(),
        file: file.to_string(),
    };
    let mut push = |what| {
        changes.push(Change {
            at: at.clone(),
            what,
        })
    };
    let tracks = |song: &crate::config::Song| -> Vec<TrackState> {
        song.tracks().iter().map(TrackState::named).collect()
    };
    match (was, now) {
        (None, Some(Ok(now))) => {
            push(What::SongAdded {
                tracks: now.tracks().iter().map(|t| t.name().to_string()).collect(),
                length_ms: None,
                bpm: now.tempo().map(|t| t.bpm),
            });
            song::added_sections(now.sections(), &mut push);
        }
        (Some(_), None) => push(What::SongRemoved),
        (Some(Ok(was)), Some(Ok(now))) => {
            if was.name() != now.name() {
                push(What::SongRenamed {
                    from: was.name().to_string(),
                    to: now.name().to_string(),
                });
            }
            song::settings(&was, &now, &mut push);
            song::tracks(&tracks(&was), &tracks(&now), &mut push);
        }
        (was, now) => push(What::SongUnreadable {
            old: was.and_then(Result::err),
            new: now.and_then(Result::err),
        }),
    }
}

fn light_show(
    file: &str,
    song_file: &str,
    song_text: &str,
    layers: &LayerSet,
    before: Option<&str>,
    after: Option<&str>,
    changes: &mut Vec<Change>,
) {
    let song = crate::edit::song::read(song_text).ok();
    let at = At::Song {
        song: song
            .as_ref()
            .map(|s| s.name().to_string())
            .unwrap_or_default(),
        file: song_file.to_string(),
    };
    let mut push = |what| {
        changes.push(Change {
            at: at.clone(),
            what,
        })
    };
    // A song that does not read places no cue and overrides no colour.
    let song = song.unwrap_or_else(|| {
        crate::config::Song::new(
            "",
            None,
            None,
            None,
            None,
            None,
            Vec::new(),
            Default::default(),
            Vec::new(),
        )
    });
    let tempo = song.tempo().and_then(|t| t.to_tempo_map().ok());
    let read =
        |text: &str| ShowRead::of_text(layers, text, None, tempo.as_ref(), Duration::ZERO, &song);
    match (before, after) {
        (None, Some(after)) => push(What::LightShowAdded {
            file: file.to_string(),
            cues: read(after)
                .map(|read| read.shows.values().map(Vec::len).sum())
                .unwrap_or_default(),
        }),
        (Some(_), None) => push(What::LightShowRemoved {
            file: file.to_string(),
        }),
        (Some(before), Some(after)) => match (read(before), read(after)) {
            (Ok(was), Ok(now)) => lighting::file(file, &was, &now, &mut push),
            (Err(why), _) | (_, Err(why)) => push(What::LightShowChanged {
                file: file.to_string(),
                why,
            }),
        },
        (None, None) => {}
    }
}

fn playlist(
    file: &str,
    name: &str,
    before: Option<&str>,
    after: Option<&str>,
    changes: &mut Vec<Change>,
) {
    let at = At::Playlist {
        playlist: name.to_string(),
        file: file.to_string(),
    };
    let mut push = |what| {
        changes.push(Change {
            at: at.clone(),
            what,
        })
    };
    let read = |text: Option<&str>| text.map(crate::edit::playlist::read);
    match (read(before), read(after)) {
        (None, Some(now)) => push(What::PlaylistAdded {
            songs: now.map(|p| p.songs()).unwrap_or_default(),
        }),
        (Some(was), None) => push(What::PlaylistRemoved {
            songs: was.map(|p| p.songs()).unwrap_or_default(),
        }),
        (Some(Ok(was)), Some(Ok(now))) => setlist::entries(&was, &now, &mut push),
        _ => push(What::FileReplaced),
    }
}
