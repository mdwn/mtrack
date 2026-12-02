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
//! A song removed from a project (`song.remove`), as mtrack removes one: its
//! config file goes, which unregisters it; it comes out of every playlist
//! that names it (the files `SongSources::playlist_files` lists, the legacy
//! single playlist among them); and its audio, MIDI and lighting files are
//! kept. It works on text and says what to write, so a caller that keeps a
//! project as a list of files (the Nonchord hub's draft) removes a song as
//! the player does; the player writes what it says to disk.
//!
//! Each playlist is edited by `edit::playlist`'s operations, so its
//! comments, and every entry but the song's, stay as written. Whether the
//! song is playing, and holding the files still while they are written, is
//! the caller's.

use std::path::PathBuf;

use crate::edit::playlist::{self, PlaylistOp};

/// A playlist a song's removal edits.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistRemoval {
    /// The playlist's file, as the caller named it.
    pub path: PathBuf,
    /// Its new text: what to write.
    pub text: String,
    /// The operations that take it back, to apply in order to `text`;
    /// `None` when its entries could not be taken out one by one and the
    /// file was written anew (its comments not kept), as a playlist is
    /// when it cannot be edited in place.
    pub inverse: Option<Vec<PlaylistOp>>,
    /// Its text as it was: what taking the removal back writes.
    pub was: String,
}

/// What removing a song does to a project's files.
#[derive(Clone, Debug, PartialEq)]
pub struct Removal {
    /// The song's name.
    pub song: String,
    /// The song's config file, which goes, and its text as it was.
    pub song_file: PathBuf,
    pub song_text: String,
    /// Each playlist that named the song, and what it becomes; a playlist
    /// that did not name it, or does not read as one, is not here.
    pub playlists: Vec<PlaylistRemoval>,
}

impl Removal {
    /// What taking the removal back writes: each file as it was, the song's
    /// config among them.
    pub fn take_back(&self) -> Vec<(PathBuf, String)> {
        std::iter::once((self.song_file.clone(), self.song_text.clone()))
            .chain(
                self.playlists
                    .iter()
                    .map(|edit| (edit.path.clone(), edit.was.clone())),
            )
            .collect()
    }
}

/// Removes the song `song`, whose config is `song_file` holding
/// `song_text`, from a project whose playlists are `playlists` (each file
/// and its text, as `SongSources::playlist_files` lists them): the config
/// goes, and each playlist that names the song is brought to name it no
/// more.
pub fn remove(
    song: &str,
    song_file: (PathBuf, String),
    playlists: &[(PathBuf, String)],
) -> Removal {
    let (song_file, song_text) = song_file;
    let playlists = playlists
        .iter()
        .filter_map(|(path, text)| {
            without(song, text).map(|(edited, inverse)| PlaylistRemoval {
                path: path.clone(),
                text: edited,
                inverse,
                was: text.clone(),
            })
        })
        .collect();
    Removal {
        song: song.to_string(),
        song_file,
        song_text,
        playlists,
    }
}

/// `text`, a playlist's file, with every entry of `song` taken out, and the
/// operations that put them back; `None` when it names no such song, or
/// does not read as a playlist (it is left as it is).
fn without(song: &str, text: &str) -> Option<(String, Option<Vec<PlaylistOp>>)> {
    let read = playlist::read(text).ok()?;
    let at: Vec<usize> = read
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.song() == song)
        .map(|(i, _)| i)
        .collect();
    if at.is_empty() {
        return None;
    }
    // The last first, so each place still names the entry it meant; taken
    // back in the reverse order.
    let mut edited = text.to_string();
    let mut inverse = Vec::with_capacity(at.len());
    for &entry in at.iter().rev() {
        match playlist::apply(&mut edited, &PlaylistOp::RemoveEntry { entry, was: None }) {
            Ok(applied) => inverse.push(applied.inverse),
            Err(e) => {
                // Written anew, as the player has always written a playlist
                // its operations cannot edit.
                let filtered: Vec<String> =
                    read.songs().into_iter().filter(|s| s != song).collect();
                let anew = playlist::new_file(&read.with_songs(&filtered)).ok()?;
                tracing::warn!(
                    "a playlist naming \"{song}\" is written anew, its comments not kept, as it \
                     could not be edited in place: {e}"
                );
                return Some((anew, None));
            }
        }
    }
    inverse.reverse();
    Some((edited, Some(inverse)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SET: &str = "# Friday's set.\nkind: playlist\nsongs:\n  # The opener.\n  - Gone\n  - Kept  # stays\n  # Encore, again.\n  - song: Gone\n    palette:\n      wash: red\n";

    /// Each playlist's inverse applied to its new text: its old text, byte
    /// for byte.
    fn taken_back(edit: &PlaylistRemoval) -> String {
        let mut text = edit.text.clone();
        for op in edit.inverse.as_ref().expect("edited in place") {
            playlist::apply(&mut text, op).unwrap();
        }
        text
    }

    #[test]
    fn the_song_comes_out_of_a_commented_playlist_and_the_rest_stays() {
        let removal = remove(
            "Gone",
            (PathBuf::from("songs/gone/song.yaml"), "name: Gone\n".into()),
            &[(PathBuf::from("playlists/set.yaml"), SET.to_string())],
        );
        assert_eq!(removal.playlists.len(), 1);
        let edit = &removal.playlists[0];
        assert!(!edit.text.contains("Gone"), "{}", edit.text);
        assert!(edit.text.starts_with("# Friday's set.\n"), "{}", edit.text);
        assert!(edit.text.contains("  - Kept  # stays\n"), "{}", edit.text);
        assert_eq!(
            playlist::read(&edit.text).unwrap().songs(),
            vec!["Kept".to_string()]
        );
        assert_eq!(taken_back(edit), SET);
        assert_eq!(edit.was, SET);
    }

    #[test]
    fn the_legacy_playlist_and_every_other_naming_it_are_edited_and_the_rest_left() {
        let legacy = "songs:\n- Gone\n- Other\n";
        let elsewhere = "kind: playlist\nsongs: [Other, Gone]\n";
        let unrelated = "kind: playlist\nsongs:\n  - Other\n";
        let broken = "songs: {";
        let files = [
            (PathBuf::from("playlist.yaml"), legacy.to_string()),
            (PathBuf::from("playlists/a.yaml"), elsewhere.to_string()),
            (PathBuf::from("playlists/b.yaml"), unrelated.to_string()),
            (PathBuf::from("playlists/c.yaml"), broken.to_string()),
        ];
        let removal = remove(
            "Gone",
            (PathBuf::from("songs/gone/song.yaml"), "name: Gone\n".into()),
            &files,
        );
        let edited: Vec<&std::path::Path> =
            removal.playlists.iter().map(|e| e.path.as_path()).collect();
        assert_eq!(
            edited,
            [
                std::path::Path::new("playlist.yaml"),
                std::path::Path::new("playlists/a.yaml")
            ]
        );
        for edit in &removal.playlists {
            assert_eq!(
                playlist::read(&edit.text).unwrap().songs(),
                vec!["Other".to_string()]
            );
            assert_eq!(taken_back(edit), edit.was);
        }
    }

    #[test]
    fn taking_it_back_writes_every_file_as_it_was() {
        let song_text = "# mine\nname: Gone\ntracks: []\n";
        let removal = remove(
            "Gone",
            (PathBuf::from("songs/gone/song.yaml"), song_text.into()),
            &[(PathBuf::from("playlists/set.yaml"), SET.to_string())],
        );
        assert_eq!(
            removal.take_back(),
            [
                (PathBuf::from("songs/gone/song.yaml"), song_text.to_string()),
                (PathBuf::from("playlists/set.yaml"), SET.to_string()),
            ]
        );
    }

    #[test]
    fn a_playlist_that_does_not_name_it_is_not_touched() {
        let removal = remove(
            "Nowhere",
            (PathBuf::from("song.yaml"), String::new()),
            &[(PathBuf::from("set.yaml"), SET.to_string())],
        );
        assert!(removal.playlists.is_empty());
    }
}
