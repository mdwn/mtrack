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
//! A playlist's operations: an entry (a song, with its transitions, auto
//! play, ambient light and palette in the playlist) put in, changed, moved
//! or taken out; and the playlist's own ambient light set.
//!
//! Each works on the text of a playlist's file and changes only the entry it
//! is about: the rest of the file, its comments, its order and its spacing,
//! is left as it was written. An entry written anew is written as mtrack
//! writes YAML: a song's name alone when it has no settings, else a map,
//! `song` first. Each answers its inverse, which, applied to the result,
//! gives back the text it was applied to.
//!
//! An operation names an entry by its place among the playlist's, as
//! written. Each checks that the file reads back as the playlist it meant,
//! and is refused when it would not. [`checked`] says whether the player
//! would take it.

use serde::{Deserialize, Serialize};

use crate::config::ambient::PlaylistAmbient;
use crate::config::{Playlist, PlaylistEntry};

use super::yaml::{
    blocks, insert_entry, item_text, list_steps, put_block, remove_entry, replace_entry, set_part,
    yaml, Kind, Step,
};
use super::Operation;

/// The playlist's operations, by name.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "playlist.insert_entry",
        area: "playlist",
    },
    Operation {
        name: "playlist.remove_entry",
        area: "playlist",
    },
    Operation {
        name: "playlist.replace_entry",
        area: "playlist",
    },
    Operation {
        name: "playlist.move_entry",
        area: "playlist",
    },
    Operation {
        name: "playlist.set_ambient",
        area: "playlist",
    },
];

/// The part of a playlist's file its entries are.
const SONGS: &str = "songs";

/// The part of a playlist's file its own ambient light is.
const AMBIENT: &str = "ambient";

/// One edit of a playlist's file.
///
/// `text`, where an operation has it, is the entry as it was written: an
/// inverse carries it, so that what it puts back is what was there, comments
/// and all. `was`, likewise only an inverse's, is the whole of the
/// playlist's `songs:` as it was, when putting back the one entry would not
/// give back the file (it was written inline, `songs: [...]`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PlaylistOp {
    /// `entry` put at place `at` among the playlist's (after the last, when
    /// `at` is their number).
    InsertEntry {
        at: usize,
        entry: PlaylistEntry,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The entry at place `entry` taken out, with the comments written above
    /// it. The last taken out leaves `songs: []`.
    RemoveEntry {
        entry: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The entry at place `entry` made `with`: another song, or its
    /// settings changed.
    ReplaceEntry {
        entry: usize,
        with: PlaylistEntry,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The entry at place `from` moved to place `to`, among the entries as
    /// they are once it is taken out, as written, comments and all.
    MoveEntry {
        from: usize,
        to: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The playlist's own `ambient:`: `false` for none between its songs, a
    /// map of settings over the player's, or none written (`null`), when the
    /// player's is played. `text` and `before`, an inverse's, put it back as
    /// it was written and where it was, as a song's tempo map is put back.
    SetAmbient {
        ambient: Option<PlaylistAmbient>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        /// How many lines `before`'s part was below it (or, with no
        /// `before`, how many below the part above it): an inverse's, so that
        /// what it puts back is where it was among the file's comments.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<usize>,
    },
}

impl PlaylistOp {
    /// Its name, as [`OPERATIONS`] lists it.
    pub fn name(&self) -> &'static str {
        match self {
            PlaylistOp::InsertEntry { .. } => "playlist.insert_entry",
            PlaylistOp::RemoveEntry { .. } => "playlist.remove_entry",
            PlaylistOp::ReplaceEntry { .. } => "playlist.replace_entry",
            PlaylistOp::MoveEntry { .. } => "playlist.move_entry",
            PlaylistOp::SetAmbient { .. } => "playlist.set_ambient",
        }
    }

    fn was(&self) -> Option<&str> {
        match self {
            PlaylistOp::InsertEntry { was, .. }
            | PlaylistOp::RemoveEntry { was, .. }
            | PlaylistOp::ReplaceEntry { was, .. }
            | PlaylistOp::MoveEntry { was, .. } => was.as_deref(),
            PlaylistOp::SetAmbient { .. } => None,
        }
    }

    fn set_was(&mut self, block: String) {
        match self {
            PlaylistOp::InsertEntry { was, .. }
            | PlaylistOp::RemoveEntry { was, .. }
            | PlaylistOp::ReplaceEntry { was, .. }
            | PlaylistOp::MoveEntry { was, .. } => *was = Some(block),
            // Put back whole, `text`, where it was, `before`.
            PlaylistOp::SetAmbient { .. } => {}
        }
    }
}

/// What applying an operation did.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The operation that takes it back, applied to the text as it now is.
    pub inverse: PlaylistOp,
}

/// Why an operation could not be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("the file does not read as a playlist: {0}")]
    Unreadable(String),
    #[error("the playlist has no entry {0}")]
    NoEntry(usize),
    #[error("an entry cannot go at {0}: the playlist has fewer entries than that")]
    EntryOutOfRange(usize),
    #[error("the playlist's entry could not be written: {0}")]
    Unwritable(String),
    #[error("the playlist's songs are written in a way this edit would not read back as it meant")]
    NotAsMeant,
}

/// A playlist with no songs, as a new playlist's file is written.
pub const NEW: &str = "kind: playlist\nsongs: []\n";

/// Applies `op` to `text`, a playlist's file, and answers its inverse.
/// `text` is left as it was when the operation is refused.
pub fn apply(text: &mut String, op: &PlaylistOp) -> Result<Applied, OpError> {
    let before = read(text)?;
    let (edited, mut inverse) = edit(text, &before, op)?;
    // Taken back, the file is the one it was; when putting the one entry
    // back would not give that, the inverse puts back the whole list.
    let back = read(&edited).and_then(|after| edit(&edited, &after, &inverse).map(|(t, _)| t));
    if back.ok().as_deref() != Some(text.as_str()) {
        inverse.set_was(
            blocks(text)
                .into_iter()
                .find(|b| b.key == SONGS)
                .map(|b| text[b.span].to_string())
                .unwrap_or_default(),
        );
    }
    *text = edited;
    Ok(Applied { inverse })
}

/// `text`, a playlist's file, brought to say `to`, by this module's
/// operations: its entries changed, put in or taken out among the others
/// as the two lists differ (those they share kept as written), and its
/// ambient light set, so the rest of the file stays as written. What a
/// service that makes a new playlist from an old one writes, so that nothing
/// but these operations edits a playlist's file. Refused when what it makes
/// does not read back as `to`.
pub fn bring(text: &str, to: &Playlist) -> Result<String, OpError> {
    let mut text = text.to_string();
    let from = read(&text)?;
    let (old, new) = (from.entries(), to.entries());
    for step in list_steps(old, new) {
        let op = match step {
            Step::Remove(at) => PlaylistOp::RemoveEntry {
                entry: at,
                was: None,
            },
            Step::Insert(at, j) => PlaylistOp::InsertEntry {
                at,
                entry: new[j].clone(),
                text: None,
                was: None,
            },
            Step::Replace(at, j) => PlaylistOp::ReplaceEntry {
                entry: at,
                with: new[j].clone(),
                text: None,
                was: None,
            },
        };
        apply(&mut text, &op)?;
    }
    if from.ambient() != to.ambient() {
        apply(
            &mut text,
            &PlaylistOp::SetAmbient {
                ambient: to.ambient().cloned(),
                text: None,
                before: None,
                gap: None,
            },
        )?;
    }
    let unwritable = |e: serde_json::Error| OpError::Unwritable(e.to_string());
    if serde_json::to_value(read(&text)?).map_err(unwritable)?
        != serde_json::to_value(to).map_err(unwritable)?
    {
        return Err(OpError::NotAsMeant);
    }
    Ok(text)
}

/// A new file of a playlist that says `value`, as mtrack writes one: what a
/// service that makes one where there was none writes. Refused when it does
/// not read back as `value`.
pub fn new_file(value: &Playlist) -> Result<String, OpError> {
    let text =
        crate::util::to_yaml_string(value).map_err(|e| OpError::Unwritable(e.to_string()))?;
    let text = text.strip_prefix("---\n").unwrap_or(&text).to_string();
    let text = if text.ends_with('\n') {
        text
    } else {
        format!("{text}\n")
    };
    let back = read(&text)?;
    let unwritable = |e: serde_json::Error| OpError::Unwritable(e.to_string());
    if serde_json::to_value(back).map_err(unwritable)?
        != serde_json::to_value(value).map_err(unwritable)?
    {
        return Err(OpError::NotAsMeant);
    }
    Ok(text)
}

/// `text` put as a playlist's whole file, as a text editor saves it: the
/// text, when the player would take it ([`checked`]), else what is wrong
/// with it.
pub fn put(text: &str) -> Result<String, Vec<String>> {
    checked(text).map(|_| text.to_string())
}

/// `text` read as a playlist, as mtrack reads one, unchecked.
pub fn read(text: &str) -> Result<Playlist, OpError> {
    ::config::Config::builder()
        .add_source(::config::File::from_str(text, ::config::FileFormat::Yaml))
        .build()
        .and_then(|c| c.try_deserialize::<Playlist>())
        .map_err(|e| OpError::Unreadable(e.to_string()))
}

/// The playlist `text` is, when the player would take it: read as mtrack
/// reads one, and each entry's transitions, auto play and palette read as
/// the player reads them. What is wrong with it, when it would not. Whether
/// its songs are the project's is the project's to say.
pub fn checked(text: &str) -> Result<Playlist, Vec<String>> {
    let playlist = read(text).map_err(|e| vec![e.to_string()])?;
    playlist.entry_transitions().map_err(|e| vec![e])?;
    Ok(playlist)
}

fn entry_text(entry: &PlaylistEntry) -> Result<String, OpError> {
    item_text(entry).map_err(OpError::Unwritable)
}

/// The playlist's `songs:` written anew as `entries`, in place.
fn rewrite(text: &str, entries: &[PlaylistEntry]) -> Result<String, OpError> {
    let block = if entries.is_empty() {
        "songs: []\n".to_string()
    } else {
        let mut block = "songs:\n".to_string();
        for entry in entries {
            block.push_str(&super::yaml::indented(&entry_text(entry)?, 2));
        }
        block
    };
    Ok(put_block(text, SONGS, &block))
}

/// The text `op` makes of `text` (which reads as `playlist`), and its inverse.
fn edit(text: &str, playlist: &Playlist, op: &PlaylistOp) -> Result<(String, PlaylistOp), OpError> {
    // A file whose last line has no line break is edited as though it had
    // one, and given back without it.
    let unended = !text.is_empty() && !text.ends_with('\n');
    let ended;
    let text = if unended {
        ended = format!("{text}\n");
        &ended
    } else {
        text
    };
    let mut edited = match op.was() {
        Some(was) => put_block(text, SONGS, was),
        None => text.to_string(),
    };
    let mut list = playlist.entries().to_vec();
    let inverse = match op {
        PlaylistOp::InsertEntry {
            at,
            entry,
            text: given,
            was,
        } => {
            if *at > list.len() {
                return Err(OpError::EntryOutOfRange(*at));
            }
            list.insert(*at, entry.clone());
            if was.is_none() {
                let written = match given {
                    Some(given) => given.clone(),
                    None => entry_text(entry)?,
                };
                edited = insert_entry(&edited, SONGS, Kind::Sequence, *at, &written)
                    .map_or_else(|| rewrite(&edited, &list), Ok)?;
            }
            PlaylistOp::RemoveEntry {
                entry: *at,
                was: None,
            }
        }
        PlaylistOp::RemoveEntry { entry, was } => {
            if *entry >= list.len() {
                return Err(OpError::NoEntry(*entry));
            }
            let old = list.remove(*entry);
            let mut taken = None;
            if was.is_none() {
                edited = match remove_entry(&edited, SONGS, Kind::Sequence, *entry) {
                    Some((rest, written)) => {
                        taken = Some(written);
                        rest
                    }
                    None => rewrite(&edited, &list)?,
                };
            }
            PlaylistOp::InsertEntry {
                at: *entry,
                entry: old,
                text: taken,
                was: None,
            }
        }
        PlaylistOp::ReplaceEntry {
            entry,
            with,
            text: given,
            was,
        } => {
            let Some(slot) = list.get_mut(*entry) else {
                return Err(OpError::NoEntry(*entry));
            };
            let old = std::mem::replace(slot, with.clone());
            let mut taken = None;
            if was.is_none() {
                let written = match given {
                    Some(given) => given.clone(),
                    None => entry_text(with)?,
                };
                edited = match replace_entry(&edited, SONGS, Kind::Sequence, *entry, &written) {
                    Some((rest, written)) => {
                        taken = Some(written);
                        rest
                    }
                    None => rewrite(&edited, &list)?,
                };
            }
            PlaylistOp::ReplaceEntry {
                entry: *entry,
                with: old,
                text: taken,
                was: None,
            }
        }
        PlaylistOp::SetAmbient {
            ambient,
            text: given,
            before,
            gap,
        } => {
            let block = match (ambient, given) {
                (None, _) => None,
                (Some(_), Some(given)) => Some(given.clone()),
                (Some(ambient), None) => Some(
                    yaml(&std::collections::BTreeMap::from([(AMBIENT, ambient)]))
                        .map_err(OpError::Unwritable)?,
                ),
            };
            let (old, next, next_gap) =
                set_part(&mut edited, AMBIENT, block, before.as_deref(), *gap);
            PlaylistOp::SetAmbient {
                ambient: playlist.ambient().cloned(),
                text: old,
                before: next,
                gap: next_gap,
            }
        }
        PlaylistOp::MoveEntry { from, to, was } => {
            if *from >= list.len() {
                return Err(OpError::NoEntry(*from));
            }
            if *to >= list.len() {
                return Err(OpError::EntryOutOfRange(*to));
            }
            let moving = list.remove(*from);
            list.insert(*to, moving);
            if from != to && was.is_none() {
                // Taken out as written, comments and all, and put back so.
                edited = remove_entry(&edited, SONGS, Kind::Sequence, *from)
                    .and_then(|(rest, written)| {
                        insert_entry(&rest, SONGS, Kind::Sequence, *to, &written)
                    })
                    .map_or_else(|| rewrite(&edited, &list), Ok)?;
            }
            PlaylistOp::MoveEntry {
                from: *to,
                to: *from,
                was: None,
            }
        }
    };
    // The file reads back as the playlist meant: its entries and its
    // ambient light as the operation says, and the rest as it was.
    let mut want =
        serde_json::to_value(playlist).map_err(|e| OpError::Unwritable(e.to_string()))?;
    if let Some(fields) = want.as_object_mut() {
        fields.insert(
            SONGS.to_string(),
            serde_json::to_value(&list).map_err(|e| OpError::Unwritable(e.to_string()))?,
        );
        if let PlaylistOp::SetAmbient { ambient, .. } = op {
            match ambient {
                Some(ambient) => fields.insert(
                    AMBIENT.to_string(),
                    serde_json::to_value(ambient)
                        .map_err(|e| OpError::Unwritable(e.to_string()))?,
                ),
                None => fields.remove(AMBIENT),
            };
        }
    }
    let got = read(&edited)
        .ok()
        .and_then(|after| serde_json::to_value(after).ok());
    if got.as_ref() != Some(&want) {
        return Err(OpError::NotAsMeant);
    }
    if unended && edited.ends_with('\n') {
        edited.pop();
    }
    Ok((edited, inverse))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ConfiguredEntry;
    use std::collections::BTreeMap;

    const SET: &str = "\
kind: playlist
# The opener first.
songs:
  - Sound Check
  # Loud.
  - Battle Scarred
  - song: Thunar Prelude
    auto_play: true # straight in
  - Jotunheim
";

    fn names(text: &str) -> Vec<String> {
        read(text).unwrap().songs()
    }

    /// `op` applied, its result checked, and its inverse giving back
    /// `text` by putting back only what it changed; answers the result.
    fn round_trip(text: &str, op: PlaylistOp) -> String {
        let mut edited = text.to_string();
        let applied = apply(&mut edited, &op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        checked(&edited).unwrap_or_else(|e| panic!("{op:?} gave {edited}: {e:?}"));
        let mut back = edited.clone();
        apply(&mut back, &applied.inverse).unwrap();
        assert_eq!(back, text, "{op:?}, taken back by {:?}", applied.inverse);
        edited
    }

    fn local(text: &str, op: PlaylistOp) -> String {
        let mut edited = text.to_string();
        let applied = apply(&mut edited, &op).unwrap();
        assert!(applied.inverse.was().is_none(), "{:?}", applied.inverse);
        round_trip(text, op)
    }

    fn song(name: &str) -> PlaylistEntry {
        PlaylistEntry::Song(name.to_string())
    }

    /// Every playlist in the repository's examples, and this file's own.
    fn examples() -> Vec<String> {
        let mut found: Vec<_> = std::fs::read_dir("../../examples/playlists")
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "yaml"))
            .collect();
        found.sort();
        assert!(!found.is_empty(), "the examples have playlists");
        let mut texts: Vec<String> = found
            .iter()
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        texts.push(SET.to_string());
        texts
    }

    #[test]
    fn every_operation_on_every_example_playlist_is_taken_back() {
        for text in examples() {
            let count = read(&text).unwrap().entries().len();
            for at in 0..=count {
                local(
                    &text,
                    PlaylistOp::InsertEntry {
                        at,
                        entry: song("New"),
                        text: None,
                        was: None,
                    },
                );
            }
            for at in 0..count {
                local(
                    &text,
                    PlaylistOp::RemoveEntry {
                        entry: at,
                        was: None,
                    },
                );
                local(
                    &text,
                    PlaylistOp::ReplaceEntry {
                        entry: at,
                        with: song("Other"),
                        text: None,
                        was: None,
                    },
                );
                for to in 0..count {
                    local(
                        &text,
                        PlaylistOp::MoveEntry {
                            from: at,
                            to,
                            was: None,
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn a_playlist_brought_to_another_changes_only_what_differs() {
        for text in examples() {
            assert_eq!(bring(&text, &read(&text).unwrap()).unwrap(), text);
        }
        // Reordered by the player's own builder, one song's settings kept,
        // a song added, and the playlist's ambient light turned off.
        let from = read(SET).unwrap();
        let to = from
            .with_songs(&[
                "Jotunheim".into(),
                "Sound Check".into(),
                "Thunar Prelude".into(),
                "Rime".into(),
            ])
            .with_ambient(Some(PlaylistAmbient::Off));
        let edited = bring(SET, &to).unwrap();
        assert_eq!(read(&edited).unwrap(), to);
        assert!(edited.contains("# The opener first."), "{edited}");
        assert!(edited.contains("auto_play: true # straight in"), "{edited}");
        assert!(edited.contains("ambient: false"), "{edited}");
    }

    #[test]
    fn a_whole_playlist_put_is_checked_as_the_player_reads_one() {
        assert_eq!(put(SET).unwrap(), SET);
        assert!(put("kind: playlist\nsongs:\n  - song: A\n    auto_play: soon\n").is_err());
    }

    #[test]
    fn the_catalogue_names_each_operation() {
        assert!(OPERATIONS.iter().all(|o| o.area == "playlist"));
        let op = PlaylistOp::MoveEntry {
            from: 0,
            to: 1,
            was: None,
        };
        assert!(OPERATIONS.iter().any(|o| o.name == op.name()));
    }

    #[test]
    fn a_song_is_put_in_anywhere_and_taken_back() {
        for at in 0..=4 {
            let edited = local(
                SET,
                PlaylistOp::InsertEntry {
                    at,
                    entry: song("Rime"),
                    text: None,
                    was: None,
                },
            );
            assert_eq!(names(&edited)[at], "Rime");
            assert!(edited.contains("    auto_play: true # straight in"));
        }
    }

    #[test]
    fn a_song_taken_out_goes_with_its_comment() {
        for at in 0..4 {
            local(
                SET,
                PlaylistOp::RemoveEntry {
                    entry: at,
                    was: None,
                },
            );
        }
        let edited = local(
            SET,
            PlaylistOp::RemoveEntry {
                entry: 1,
                was: None,
            },
        );
        assert!(!edited.contains("Loud"));
        assert!(edited.contains("# The opener first.\nsongs:\n  - Sound Check\n  - song: Thunar"));
    }

    #[test]
    fn an_entry_moves_as_written_and_back() {
        for from in 0..4 {
            for to in 0..4 {
                let edited = local(
                    SET,
                    PlaylistOp::MoveEntry {
                        from,
                        to,
                        was: None,
                    },
                );
                let mut want = names(SET);
                let moving = want.remove(from);
                want.insert(to, moving);
                assert_eq!(names(&edited), want);
            }
        }
        let edited = local(
            SET,
            PlaylistOp::MoveEntry {
                from: 1,
                to: 3,
                was: None,
            },
        );
        assert!(edited.ends_with("  - Jotunheim\n  # Loud.\n  - Battle Scarred\n"));
    }

    #[test]
    fn an_entry_gets_a_palette_and_loses_it_as_a_name_again() {
        let with = PlaylistEntry::Configured(Box::new(ConfiguredEntry {
            song: "Battle Scarred".to_string(),
            fade_out: None,
            fade_in: None,
            auto_play: None,
            ambient: None,
            palette: BTreeMap::from([("front".to_string(), "#2040ff".to_string())]),
        }));
        let edited = local(
            SET,
            PlaylistOp::ReplaceEntry {
                entry: 1,
                with: with.clone(),
                text: None,
                was: None,
            },
        );
        assert_eq!(
            read(&edited).unwrap().entry_palettes()[1]["front"],
            "#2040ff"
        );
        // Its comment stays above it, and the song comes first.
        assert!(
            edited.contains("  # Loud.\n  - song: Battle Scarred\n    palette:\n"),
            "{edited}"
        );
        let plain = local(
            &edited,
            PlaylistOp::ReplaceEntry {
                entry: 1,
                with: song("Battle Scarred"),
                text: None,
                was: None,
            },
        );
        assert_eq!(plain, SET);
    }

    #[test]
    fn a_new_playlist_takes_its_first_song_and_gives_it_back() {
        let edited = round_trip(
            NEW,
            PlaylistOp::InsertEntry {
                at: 0,
                entry: song("Afar"),
                text: None,
                was: None,
            },
        );
        assert_eq!(edited, "kind: playlist\nsongs:\n  - Afar\n");
        assert!(checked(NEW).is_ok());
    }

    #[test]
    fn songs_written_inline_are_written_anew_and_given_back() {
        let inline = "kind: playlist\nsongs: [A, B]\n";
        let edited = round_trip(
            inline,
            PlaylistOp::MoveEntry {
                from: 0,
                to: 1,
                was: None,
            },
        );
        assert_eq!(names(&edited), ["B", "A"]);
    }

    #[test]
    fn its_ambient_light_is_set_turned_off_and_taken_back_where_it_was() {
        use crate::config::ambient::Ambient;
        let on: Ambient = serde_json::from_value(serde_json::json!({
            "show": "lighting/house.light", "fade_in": "6s"
        }))
        .unwrap();
        // Put in where there was none, then off, then none: as it was.
        let edited = local(
            SET,
            PlaylistOp::SetAmbient {
                ambient: Some(PlaylistAmbient::On(on.clone())),
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(
            read(&edited).unwrap().ambient(),
            Some(&PlaylistAmbient::On(on))
        );
        assert!(edited.starts_with(SET));
        let off = local(
            &edited,
            PlaylistOp::SetAmbient {
                ambient: Some(PlaylistAmbient::Off),
                text: None,
                before: None,
                gap: None,
            },
        );
        assert!(off.contains("ambient: false"), "{off}");
        let none = local(
            &off,
            PlaylistOp::SetAmbient {
                ambient: None,
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(none, SET);
        // Written above the songs with a comment: taken out with it, and
        // put back there.
        let above = "kind: playlist\n# Between songs.\nambient:\n  fade_in: 2s\nsongs:\n  - A\n";
        let gone = local(
            above,
            PlaylistOp::SetAmbient {
                ambient: None,
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(gone, "kind: playlist\nsongs:\n  - A\n");
    }

    #[test]
    fn a_place_off_the_playlist_is_refused_and_the_text_kept() {
        let mut text = SET.to_string();
        assert_eq!(
            apply(
                &mut text,
                &PlaylistOp::RemoveEntry {
                    entry: 4,
                    was: None
                }
            ),
            Err(OpError::NoEntry(4))
        );
        assert_eq!(
            apply(
                &mut text,
                &PlaylistOp::MoveEntry {
                    from: 0,
                    to: 4,
                    was: None
                }
            ),
            Err(OpError::EntryOutOfRange(4))
        );
        assert_eq!(text, SET);
    }

    #[test]
    fn a_bad_auto_play_is_applied_but_not_checked() {
        let mut text = SET.to_string();
        let bad: PlaylistEntry = serde_json::from_value(serde_json::json!({
            "song": "Rime", "auto_play": "soon"
        }))
        .unwrap();
        apply(
            &mut text,
            &PlaylistOp::InsertEntry {
                at: 0,
                entry: bad,
                text: None,
                was: None,
            },
        )
        .unwrap();
        assert!(checked(&text).is_err());
    }
}
