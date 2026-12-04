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
//! A playlist's changes: its songs added, taken out and moved, and its and
//! its entries' settings. A playlist is the same playlist by its name.

use super::snapshot::{PlaylistState, Snapshot};
use super::{At, Change, What, differing_parts};
use crate::config::{Playlist, PlaylistEntry};

pub(super) fn describe(old: &Snapshot, new: &Snapshot, changes: &mut Vec<Change>) {
    let mut names: Vec<&str> = old
        .playlists
        .iter()
        .chain(&new.playlists)
        .map(|p| p.name.as_str())
        .collect();
    names.sort();
    names.dedup();
    for name in names {
        let (was, now) = (find(old, name), find(new, name));
        let at = At::Playlist {
            playlist: name.to_string(),
            file: now.or(was).map(|p| p.file.clone()).unwrap_or_default(),
        };
        let mut push = |what| {
            changes.push(Change {
                at: at.clone(),
                what,
            })
        };
        let songs = |p: Option<&PlaylistState>| {
            p.and_then(|p| p.read.as_ref().ok())
                .map(Playlist::songs)
                .unwrap_or_default()
        };
        match (was, now) {
            (None, Some(_)) => push(What::PlaylistAdded { songs: songs(now) }),
            (Some(_), None) => push(What::PlaylistRemoved { songs: songs(was) }),
            (Some(was), Some(now)) => match (&was.read, &now.read) {
                (Ok(was), Ok(now)) => entries(was, now, &mut push),
                // One that does not read is a file changed, and said as
                // one when its bytes differ.
                _ => {
                    if old.sha256(&was.file) != new.sha256(&now.file) {
                        push(What::FileReplaced);
                    }
                }
            },
            (None, None) => {}
        }
    }
}

fn find<'a>(of: &'a Snapshot, name: &str) -> Option<&'a PlaylistState> {
    of.playlists.iter().find(|p| p.name == name)
}

/// Each entry as its song's name and which of that song's entries it is,
/// so a song played twice is two entries.
fn tagged(entries: &[PlaylistEntry]) -> Vec<(&str, usize)> {
    let mut tags: Vec<(&str, usize)> = Vec::with_capacity(entries.len());
    for entry in entries {
        let song = entry.song();
        let n = tags.iter().filter(|(s, _)| *s == song).count();
        tags.push((song, n));
    }
    tags
}

pub(super) fn entries(was: &Playlist, now: &Playlist, push: &mut impl FnMut(What)) {
    let (from, to) = (was.songs(), now.songs());
    let (old, new) = (tagged(was.entries()), tagged(now.entries()));
    if from != to {
        push(What::Setlist {
            from: from.clone(),
            to: to.clone(),
        });
    }
    for (i, tag) in old.iter().enumerate() {
        if !new.contains(tag) {
            push(What::PlaylistSongRemoved {
                song: tag.0.to_string(),
                position: i + 1,
            });
        }
    }
    for (i, tag) in new.iter().enumerate() {
        if !old.contains(tag) {
            push(What::PlaylistSongAdded {
                song: tag.0.to_string(),
                position: i + 1,
            });
        }
    }
    // Of the entries in both, those outside the longest run kept in order
    // moved; the rest only shifted along. Where two runs are as long (two
    // neighbours swapped: one went up, or the other down), the song that
    // went up is the one said to move, as a band says "Undertow to the
    // top", not "Breakwater down one": the run is taken from the newer
    // order, whose ties `longest_common` settles by passing over its first
    // argument's entry.
    let kept_old: Vec<_> = old.iter().filter(|t| new.contains(t)).collect();
    let kept_new: Vec<_> = new.iter().filter(|t| old.contains(t)).collect();
    let stayed = longest_common(&kept_new, &kept_old);
    for (j, tag) in new.iter().enumerate() {
        let Some(i) = old.iter().position(|t| t == tag) else {
            continue;
        };
        if !stayed.contains(&tag) {
            push(What::PlaylistSongMoved {
                song: tag.0.to_string(),
                from: i + 1,
                to: j + 1,
            });
        }
        let parts = entry_parts(&was.entries()[i], &now.entries()[j]);
        if !parts.is_empty() {
            push(What::PlaylistEntryChanged {
                song: tag.0.to_string(),
                position: j + 1,
                parts,
            });
        }
    }
    let parts = differing_parts(was, now, &["ambient"]);
    if !parts.is_empty() {
        push(What::PlaylistSettings { parts });
    }
}

/// The keys an entry's settings differ by: a bare name is an entry with
/// none.
fn entry_parts(was: &PlaylistEntry, now: &PlaylistEntry) -> Vec<String> {
    let fields = |entry: &PlaylistEntry| match serde_json::to_value(entry) {
        Ok(serde_json::Value::Object(fields)) => fields,
        _ => serde_json::Map::new(),
    };
    let (was, now) = (fields(was), fields(now));
    let mut keys: Vec<&String> = was.keys().chain(now.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|key| *key != "song" && was.get(*key) != now.get(*key))
        .cloned()
        .collect()
}

/// The longest run of `a` that is also, in order, in `b`. Of two runs as
/// long, the one that leaves out `a`'s earlier entry.
pub(super) fn longest_common<T: PartialEq + Copy>(a: &[T], b: &[T]) -> Vec<T> {
    let mut lengths = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lengths[i][j] = if a[i] == b[j] {
                lengths[i + 1][j + 1] + 1
            } else {
                lengths[i + 1][j].max(lengths[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut run) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            run.push(a[i]);
            i += 1;
            j += 1;
        } else if lengths[i + 1][j] >= lengths[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    run
}
