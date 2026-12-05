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
//! A song's operations: a section or a track added, changed or taken out;
//! the tempo map set or taken out; a palette override set or taken out; and
//! any other part of its file (its name, MIDI, loop, metronome, pilot,
//! samples, notification sounds, light shows) set or taken out whole. And
//! a song made from a set of files ([`propose`], then [`create`]), removed
//! from its project ([`remove`]): its file goes, and it comes out of every
//! playlist that names it; and brought back as it was in an older state of
//! the project ([`restore`]).
//!
//! Each works on the text of a song's `song.yaml` and changes only the part
//! of it the operation is about: the rest of the file, its comments, its
//! order and its spacing, is left as it was written. A section or an
//! override is changed in place among the others; what an operation writes
//! anew is written as mtrack writes YAML, a section's and a tempo map's
//! fields in the order their types declare them. Each answers its inverse,
//! which, applied to the result, gives back the text it was applied to.
//!
//! An operation names a section by its place among the song's sections as
//! written, and an override by its palette slot.
//!
//! What an operation does not do is decide whether the song still loads:
//! [`checked`] says that, as mtrack checks a song before it saves one. Each
//! does check that the file reads afterwards as the song it meant to make,
//! and is refused when it would not.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::config::{Section, Song, TempoConfig, Track};

use super::Operation;

mod creation;
mod removal;
mod restoration;
use super::yaml::{
    Kind, PartError, Step, blocks, default_of, entries, insert_entry, item_text, list_steps,
    part_brought, put_block, read_as, remove_entry, replace_entry, set_part, top_key, whole_file,
    yaml,
};
pub use creation::{
    CreateError, Creation, NamedFrom, Proposal, ProposedTrack, TempoGuess, TrackRole, UnusedFile,
    create, propose,
};
pub use removal::{PlaylistRemoval, Removal, remove};
pub use restoration::{FileChange, Restoration, RestoreError, Shared, restore};

/// The song's operations, by name.
pub const OPERATIONS: &[Operation] = &[
    Operation {
        name: "song.insert_section",
        area: "song",
    },
    Operation {
        name: "song.remove_section",
        area: "song",
    },
    Operation {
        name: "song.replace_section",
        area: "song",
    },
    Operation {
        name: "song.replace_sections",
        area: "song",
    },
    Operation {
        name: "song.set_tempo",
        area: "song",
    },
    Operation {
        name: "song.set_palette_color",
        area: "song",
    },
    Operation {
        name: "song.insert_track",
        area: "song",
    },
    Operation {
        name: "song.remove_track",
        area: "song",
    },
    Operation {
        name: "song.replace_track",
        area: "song",
    },
    Operation {
        name: "song.set_part",
        area: "song",
    },
    Operation {
        name: "song.create",
        area: "song",
    },
    Operation {
        name: "song.remove",
        area: "song",
    },
    Operation {
        name: "song.restore",
        area: "song",
    },
];

/// A part of a song's file that is set whole ([`SongOp::SetPart`]): every
/// one its `song.yaml` has but its sections, tracks, tempo map and palette,
/// which have operations of their own.
#[derive(
    Serialize,
    Deserialize,
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    strum::VariantArray,
    strum::IntoStaticStr,
)]
#[serde(rename_all = "snake_case")]
#[strum(serialize_all = "snake_case")]
pub enum SongPart {
    Name,
    MidiEvent,
    MidiFile,
    MidiPlayback,
    /// Its MIDI light shows: DMX from a MIDI file.
    LightShows,
    /// Its `.light` shows.
    Lighting,
    Samples,
    SampleTriggers,
    LoopPlayback,
    LoopCrossfade,
    LoopCrossfadeCut,
    Metronome,
    Pilot,
    NotificationAudio,
}

impl SongPart {
    pub const ALL: &[SongPart] = <SongPart as strum::VariantArray>::VARIANTS;

    /// Its key in the file: its name as serde writes it (a test holds the
    /// two, and the song's fields, together).
    pub fn key(self) -> &'static str {
        self.into()
    }
}

/// One edit of a song's `song.yaml`.
///
/// `text`, where an operation has it, is the part of the file it puts, as
/// it was written: an inverse carries it, so that what it puts back is
/// what was there, comments and all. Without it, the part is written as
/// mtrack writes it. `was`, likewise only an inverse's, is the whole of
/// the song's `sections:`, `tempo:` or `palette:` as it was, when putting
/// back the one part would not give back the file: where the operation
/// had to write them anew (they were written inline, `sections: [...]`,
/// or not there at all, which `was` gives as empty).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum SongOp {
    /// `section` put at place `at` among the song's sections (after the
    /// last, when `at` is their number).
    InsertSection {
        at: usize,
        section: Section,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The section at place `section` taken out, with the comments written
    /// above it. The last taken out leaves `sections: []`.
    RemoveSection {
        section: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The section at place `section` made `with`.
    ReplaceSection {
        section: usize,
        with: Section,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The song's sections made `sections`, all of them in one operation:
    /// those it keeps stay as written, comments and all, and the others are
    /// put in, taken out or changed among them. An empty list leaves
    /// `sections: []`.
    ReplaceSections {
        sections: Vec<Section>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The song's tempo map made `tempo`, or taken out (`None`), when the
    /// beat grid comes from the click track. A tempo map put where there
    /// was none goes before the part of the file `before` names, when it
    /// names one there, or after the file's last part. Taken out, it goes
    /// with the comments written just above it.
    SetTempo {
        tempo: Option<TempoConfig>,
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
    /// `track` put at place `at` among the song's tracks (after the last,
    /// when `at` is their number), as a section is put in.
    InsertTrack {
        at: usize,
        track: Track,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The track at place `track` taken out, with the comments above it.
    RemoveTrack {
        track: usize,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The track at place `track` made `with`.
    ReplaceTrack {
        track: usize,
        with: Track,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
    /// The part `part` of the file made `value`, as its YAML reads (JSON
    /// here), or taken out (`null`), when the song plays as it does without
    /// it. Refused when the song would not read with it. `text` and
    /// `before`, an inverse's, put it back as written and where it was, as
    /// a tempo map is put back.
    SetPart {
        part: SongPart,
        value: Option<serde_json::Value>,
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
    /// The palette slot `slot` played in `color` for this song, over the
    /// colour its shows give it, or as they give it (`None`).
    SetPaletteColor {
        slot: String,
        color: Option<String>,
        /// Where among the overrides, as written, one the song has not got
        /// goes: an inverse's, which puts it back where it was. Without it,
        /// last.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<String>,
    },
}

impl SongOp {
    /// Its name, as [`OPERATIONS`] lists it.
    pub fn name(&self) -> &'static str {
        match self {
            SongOp::InsertSection { .. } => "song.insert_section",
            SongOp::RemoveSection { .. } => "song.remove_section",
            SongOp::ReplaceSection { .. } => "song.replace_section",
            SongOp::ReplaceSections { .. } => "song.replace_sections",
            SongOp::SetTempo { .. } => "song.set_tempo",
            SongOp::SetPaletteColor { .. } => "song.set_palette_color",
            SongOp::InsertTrack { .. } => "song.insert_track",
            SongOp::RemoveTrack { .. } => "song.remove_track",
            SongOp::ReplaceTrack { .. } => "song.replace_track",
            SongOp::SetPart { .. } => "song.set_part",
        }
    }

    /// The part of the file it edits.
    fn key(&self) -> &'static str {
        match self {
            SongOp::InsertSection { .. }
            | SongOp::RemoveSection { .. }
            | SongOp::ReplaceSection { .. }
            | SongOp::ReplaceSections { .. } => "sections",
            SongOp::SetTempo { .. } => "tempo",
            SongOp::SetPaletteColor { .. } => "palette",
            SongOp::InsertTrack { .. }
            | SongOp::RemoveTrack { .. }
            | SongOp::ReplaceTrack { .. } => "tracks",
            SongOp::SetPart { part, .. } => part.key(),
        }
    }

    fn was(&self) -> Option<&str> {
        match self {
            SongOp::InsertSection { was, .. }
            | SongOp::RemoveSection { was, .. }
            | SongOp::ReplaceSection { was, .. }
            | SongOp::ReplaceSections { was, .. }
            | SongOp::SetPaletteColor { was, .. }
            | SongOp::InsertTrack { was, .. }
            | SongOp::RemoveTrack { was, .. }
            | SongOp::ReplaceTrack { was, .. } => was.as_deref(),
            SongOp::SetTempo { .. } | SongOp::SetPart { .. } => None,
        }
    }

    fn set_was(&mut self, block: String) {
        match self {
            SongOp::InsertSection { was, .. }
            | SongOp::RemoveSection { was, .. }
            | SongOp::ReplaceSection { was, .. }
            | SongOp::ReplaceSections { was, .. }
            | SongOp::SetPaletteColor { was, .. }
            | SongOp::InsertTrack { was, .. }
            | SongOp::RemoveTrack { was, .. }
            | SongOp::ReplaceTrack { was, .. } => *was = Some(block),
            // A tempo map, or a part set whole, is put back whole, `text`.
            SongOp::SetTempo { .. } | SongOp::SetPart { .. } => {}
        }
    }
}

/// What applying an operation did.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The operation that takes it back, applied to the text as it now is.
    pub inverse: SongOp,
}

/// Why an operation could not be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("the song's file does not read as a song: {0}")]
    Unreadable(String),
    #[error("the song has no section {0}")]
    NoSection(usize),
    #[error("a section cannot go at {0}: the song has fewer sections than that")]
    SectionOutOfRange(usize),
    #[error("{0:?} is not a palette slot's name")]
    BadSlot(String),
    #[error("the song's {0} could not be written: {1}")]
    Unwritable(&'static str, String),
    #[error("the song's {0} are written in a way this edit would not read back as it meant")]
    NotAsMeant(&'static str),
    #[error("the song has no track {0}")]
    NoTrack(usize),
    #[error("a track cannot go at {0}: the song has fewer tracks than that")]
    TrackOutOfRange(usize),
    #[error("the song would not read with that {0}: {1}")]
    NotASetting(&'static str, String),
}

/// Applies `op` to `text`, a song's `song.yaml`, and answers its inverse.
/// `text` is left as it was when the operation is refused.
pub fn apply(text: &mut String, op: &SongOp) -> Result<Applied, OpError> {
    let before = read(text)?;
    let (edited, inverse) = edit(text, &before, op)?;
    // Taken back, the file is the one it was; when putting the one part
    // back would not give that, the inverse puts back the whole of the
    // part of the file, as it was.
    let mut inverse = inverse;
    let back = read(&edited).and_then(|after| edit(&edited, &after, &inverse).map(|(t, _)| t));
    if back.ok().as_deref() != Some(text.as_str()) {
        inverse.set_was(
            blocks(text)
                .into_iter()
                .find(|b| b.key == op.key())
                .map(|b| text[b.span].to_string())
                .unwrap_or_default(),
        );
    }
    *text = edited;
    Ok(Applied { inverse })
}

/// The song `text` is, when mtrack would save it: read as mtrack reads a
/// song, and checked as it checks one before a save. What is wrong with
/// it, when it would not.
pub fn checked(text: &str) -> Result<Song, Vec<String>> {
    let song = read(text).map_err(|e| vec![e.to_string()])?;
    song.validate()?;
    Ok(song)
}

/// `text`, a song's file, with its key `key` made `value` (as its YAML reads,
/// JSON here) or taken out (`None`), by this module's operations: sections
/// and tracks changed, put in and taken out among the others as the lists
/// differ (those they share kept as written), the palette slot by slot, the
/// tempo map set whole, any other part set whole. What a service that works
/// out a song's new settings writes, so that nothing but these operations
/// edits a song's file (decision 0402 of the hub). Refused when the song
/// would not read with it.
/// `written`, when given, is the part as the caller writes it, its key and
/// all (`samples:` and what is under it), for a whole part: written so,
/// in the order and spelling the caller keeps, and read back as `value`.
pub fn set(
    text: &str,
    key: &str,
    value: Option<serde_json::Value>,
    written: Option<&str>,
) -> Result<String, OpError> {
    let mut text = text.to_string();
    let from = read(&text)?;
    // The song as it would be: what its lists and slots are made.
    let mut meant =
        serde_json::to_value(&from).map_err(|e| OpError::Unwritable("song", e.to_string()))?;
    if let Some(fields) = meant.as_object_mut() {
        match &value {
            Some(value) => fields.insert(key.to_string(), value.clone()),
            None => fields.remove(key),
        };
    }
    let to: Song =
        serde_json::from_value(meant).map_err(|e| OpError::NotASetting("song", e.to_string()))?;
    let mut ops: Vec<SongOp> = Vec::new();
    match key {
        "kind" => {}
        "sections" => ops.push(SongOp::ReplaceSections {
            sections: to.sections().to_vec(),
            was: None,
        }),
        "tracks" => {
            let (old, new) = (from.tracks(), to.tracks());
            for step in list_steps(old, new) {
                ops.push(match step {
                    Step::Remove(at) => SongOp::RemoveTrack {
                        track: at,
                        was: None,
                    },
                    Step::Insert(at, j) => SongOp::InsertTrack {
                        at,
                        track: new[j].clone(),
                        text: None,
                        was: None,
                    },
                    Step::Replace(at, j) => SongOp::ReplaceTrack {
                        track: at,
                        with: new[j].clone(),
                        text: None,
                        was: None,
                    },
                });
            }
        }
        "tempo" => ops.push(SongOp::SetTempo {
            tempo: to.tempo().cloned(),
            text: None,
            before: None,
            gap: None,
        }),
        "palette" => {
            let (old, new) = (from.palette(), to.palette());
            for slot in old.keys().chain(new.keys()) {
                if old.get(slot) != new.get(slot) {
                    ops.push(SongOp::SetPaletteColor {
                        slot: slot.clone(),
                        color: new.get(slot).cloned(),
                        at: None,
                        text: None,
                        was: None,
                    });
                }
            }
        }
        other => {
            let part: SongPart = serde_json::from_value(serde_json::Value::String(
                other.to_string(),
            ))
            .map_err(|_| OpError::NotASetting("song", format!("{other:?} is no part of a song")))?;
            // A list written an entry a line, changed entry by entry, and a
            // map written a key a line, key by key: what they keep stays as
            // written, comments and all.
            let kept = || {
                let old = serde_json::to_value(&from).ok()?.get(other)?.clone();
                let new = value.as_ref()?;
                match (old.as_array(), new.as_array()) {
                    (Some(old), Some(new)) => list_written(&text, other, old, new),
                    _ => part_brought(&text, other, &old, new),
                }
            };
            let set = |written: Option<String>| SongOp::SetPart {
                part,
                text: value.as_ref().and(written),
                value: value.clone(),
                before: None,
                gap: None,
            };
            if written.is_none()
                && let Some(kept) = kept()
            {
                // Written so when it reads back as meant; anew when not
                // (a key the file spells another way, `note_off:` for
                // `release_behavior:`, is then written as mtrack does).
                let mut tried = text.clone();
                if apply(&mut tried, &set(Some(kept))).is_ok() {
                    return Ok(tried);
                }
            }
            ops.push(set(written.map(str::to_string)));
        }
    }
    for op in ops {
        apply(&mut text, &op)?;
    }
    Ok(text)
}

/// The list `key` of `text`, written an entry a line, as it would be with
/// `old`'s entries changed, put in and taken out to make `new`'s, its key and
/// all: what [`set`] writes a list as, so the entries it keeps stay as
/// written. `None` when the list is not written so.
fn list_written(
    text: &str,
    key: &str,
    old: &[serde_json::Value],
    new: &[serde_json::Value],
) -> Option<String> {
    let scratch = list_edited(text, key, old, new)?;
    let block = blocks(&scratch).into_iter().find(|b| b.key == key)?;
    Some(scratch[block.span].to_string())
}

/// `text` with its list `key`, written an entry a line, made `new` from
/// `old` entry by entry: the entries both have stay as written, comments
/// and all. `None` when the list is not written so (inline, or not there).
fn list_edited<T: PartialEq + Serialize>(
    text: &str,
    key: &str,
    old: &[T],
    new: &[T],
) -> Option<String> {
    let mut scratch = text.to_string();
    for step in list_steps(old, new) {
        scratch = match step {
            Step::Remove(at) => remove_entry(&scratch, key, Kind::Sequence, at)?.0,
            Step::Insert(at, j) => {
                insert_entry(&scratch, key, Kind::Sequence, at, &item_text(&new[j]).ok()?)?
            }
            Step::Replace(at, j) => {
                replace_entry(&scratch, key, Kind::Sequence, at, &item_text(&new[j]).ok()?)?.0
            }
        };
    }
    Some(scratch)
}

/// The part `part` of `text`, a song's file, as the file writes it,
/// comments on its lines and all: its lines from its key on, as
/// [`SongOp::SetPart`] takes them and an inverse carries them. `None` when
/// the file does not write it.
pub fn part_text(text: &str, part: SongPart) -> Option<String> {
    super::yaml::part_text(text, part.key())
}

/// `text`, a song's file, brought to say `to`: each key that differs [`set`]
/// to `to`'s, or taken out when `to`'s is what a song without it reads as,
/// so the rest of the file, its comments and all, stays as written. What a
/// service that makes a new song from an old one writes. Refused when what
/// it makes does not read back as `to`.
pub fn bring(text: &str, to: &Song) -> Result<String, OpError> {
    let unwritable = |e: serde_json::Error| OpError::Unwritable("song", e.to_string());
    let was = serde_json::to_value(read(text)?).map_err(unwritable)?;
    let want = serde_json::to_value(to).map_err(unwritable)?;
    let none = serde_json::Map::new();
    let (was, wanted) = (
        was.as_object().unwrap_or(&none),
        want.as_object().unwrap_or(&none),
    );
    let mut keys: Vec<&String> = was.keys().chain(wanted.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut text = text.to_string();
    for key in keys {
        if key == "kind" || was.get(key) == wanted.get(key) {
            continue;
        }
        let value = wanted.get(key).filter(|v| !v.is_null()).cloned();
        let value = match value {
            Some(value) if value == default_of::<Song>(&want, key) => None,
            value => value,
        };
        text = set(&text, key, value, None)?;
    }
    if serde_json::to_value(read(&text)?).map_err(unwritable)? != want {
        return Err(OpError::NotAsMeant("song"));
    }
    Ok(text)
}

/// A new file of a song that says `value`, as mtrack writes one: what a
/// service that makes one where there was none writes. Refused when it does
/// not read back as `value`.
pub fn new_file(value: &Song) -> Result<String, OpError> {
    whole_file(value).map_err(|e| match e {
        PartError::Unreadable(e) => OpError::Unreadable(e),
        PartError::NotASetting(e) => OpError::NotASetting("song", e),
        PartError::Unwritable(e) => OpError::Unwritable("song", e),
        PartError::NotAsMeant => OpError::NotAsMeant("song"),
    })
}

/// `text` put as a song's whole file, as a text editor saves it: the text,
/// when mtrack would take it ([`checked`]), else what is wrong with it.
pub fn put(text: &str) -> Result<String, Vec<String>> {
    checked(text).map(|_| text.to_string())
}

/// `text` read as a song, as mtrack reads one, unchecked: what an editor
/// shows of a song, and what its operations' places are places in, even
/// when [`checked`] would say something is wrong with it.
pub fn read(text: &str) -> Result<Song, OpError> {
    read_as(text).map_err(OpError::Unreadable)
}

/// The text `op` makes of `text` (which reads as `song`), and its inverse.
fn edit(text: &str, song: &Song, op: &SongOp) -> Result<(String, SongOp), OpError> {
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
    let key = op.key();
    let mut edited = match op.was() {
        Some(was) => put_block(text, key, was),
        None => text.to_string(),
    };
    // The whole song an operation means, where it says it whole (a part
    // set by its value), rather than the one part.
    let mut whole: Option<serde_json::Value> = None;
    let (expected, inverse) = match op {
        SongOp::InsertTrack {
            at,
            track,
            text: given,
            was,
        } => {
            let mut tracks = song.tracks().to_vec();
            if *at > tracks.len() {
                return Err(OpError::TrackOutOfRange(*at));
            }
            tracks.insert(*at, track.clone());
            if was.is_none() {
                edited = put_item(&edited, key, &tracks, *at, track, given.as_ref())?;
            }
            (
                serde_json::to_value(&tracks),
                SongOp::RemoveTrack {
                    track: *at,
                    was: None,
                },
            )
        }
        SongOp::RemoveTrack { track, was } => {
            let mut tracks = song.tracks().to_vec();
            if *track >= tracks.len() {
                return Err(OpError::NoTrack(*track));
            }
            let old = tracks.remove(*track);
            let mut taken = None;
            if was.is_none() {
                (edited, taken) = take_item(&edited, key, &tracks, *track)?;
            }
            (
                serde_json::to_value(&tracks),
                SongOp::InsertTrack {
                    at: *track,
                    track: old,
                    text: taken,
                    was: None,
                },
            )
        }
        SongOp::ReplaceTrack {
            track,
            with,
            text: given,
            was,
        } => {
            let mut tracks = song.tracks().to_vec();
            let Some(slot) = tracks.get_mut(*track) else {
                return Err(OpError::NoTrack(*track));
            };
            let old = std::mem::replace(slot, with.clone());
            let mut taken = None;
            if was.is_none() {
                (edited, taken) = swap_item(&edited, key, &tracks, *track, with, given.as_ref())?;
            }
            (
                serde_json::to_value(&tracks),
                SongOp::ReplaceTrack {
                    track: *track,
                    with: old,
                    text: taken,
                    was: None,
                },
            )
        }
        SongOp::SetPart {
            part,
            value,
            text: given,
            before,
            gap,
        } => {
            // The song as it would be with it: refused when it would not
            // read so, and the whole of it what the file must read back as.
            let mut meant =
                serde_json::to_value(song).map_err(|e| OpError::Unwritable(key, e.to_string()))?;
            let old = meant.get(key).cloned();
            if let Some(fields) = meant.as_object_mut() {
                match value {
                    Some(value) => fields.insert(key.to_string(), value.clone()),
                    None => fields.remove(key),
                };
            }
            let meant: Song = serde_json::from_value(meant)
                .map_err(|e| OpError::NotASetting(key, e.to_string()))?;
            whole = Some(
                serde_json::to_value(&meant)
                    .map_err(|e| OpError::Unwritable(key, e.to_string()))?,
            );
            let block = match (value, given) {
                (None, _) => None,
                (Some(_), Some(given)) => Some(given.clone()),
                (Some(value), None) => Some(block_text(key, value)?),
            };
            let (old_text, next, next_gap) =
                set_part(&mut edited, key, block, before.as_deref(), *gap);
            (
                Ok(serde_json::Value::Null),
                SongOp::SetPart {
                    part: *part,
                    // As it was written, when it was: what is not there
                    // reads as its default, which taking it out gives back.
                    value: old_text.as_ref().and(old),
                    text: old_text,
                    before: next,
                    gap: next_gap,
                },
            )
        }
        SongOp::InsertSection {
            at,
            section,
            text: given,
            was,
        } => {
            let mut sections = song.sections().to_vec();
            if *at > sections.len() {
                return Err(OpError::SectionOutOfRange(*at));
            }
            sections.insert(*at, section.clone());
            if was.is_none() {
                let entry = match given {
                    Some(given) => given.clone(),
                    None => entry_text(section, key)?,
                };
                edited = insert_entry(&edited, key, Kind::Sequence, *at, &entry)
                    .map_or_else(|| rewrite_list(&edited, "sections", &sections), Ok)?;
            }
            (
                serde_json::to_value(&sections),
                SongOp::RemoveSection {
                    section: *at,
                    was: None,
                },
            )
        }
        SongOp::RemoveSection { section, was } => {
            let mut sections = song.sections().to_vec();
            if *section >= sections.len() {
                return Err(OpError::NoSection(*section));
            }
            let old = sections.remove(*section);
            let mut taken = None;
            if was.is_none() {
                edited = match remove_entry(&edited, key, Kind::Sequence, *section) {
                    Some((rest, entry)) => {
                        taken = Some(entry);
                        rest
                    }
                    None => rewrite_list(&edited, "sections", &sections)?,
                };
            }
            (
                serde_json::to_value(&sections),
                SongOp::InsertSection {
                    at: *section,
                    section: old,
                    text: taken,
                    was: None,
                },
            )
        }
        SongOp::ReplaceSection {
            section,
            with,
            text: given,
            was,
        } => {
            let mut sections = song.sections().to_vec();
            let Some(slot) = sections.get_mut(*section) else {
                return Err(OpError::NoSection(*section));
            };
            let old = std::mem::replace(slot, with.clone());
            let mut taken = None;
            if was.is_none() {
                let entry = match given {
                    Some(given) => given.clone(),
                    None => entry_text(with, key)?,
                };
                edited = match replace_entry(&edited, key, Kind::Sequence, *section, &entry) {
                    Some((rest, entry)) => {
                        taken = Some(entry);
                        rest
                    }
                    None => rewrite_list(&edited, "sections", &sections)?,
                };
            }
            (
                serde_json::to_value(&sections),
                SongOp::ReplaceSection {
                    section: *section,
                    with: old,
                    text: taken,
                    was: None,
                },
            )
        }
        SongOp::ReplaceSections { sections, was } => {
            let old = song.sections().to_vec();
            if was.is_none() {
                edited = match list_edited(&edited, key, &old, sections) {
                    Some(rest) => rest,
                    None => rewrite_list(&edited, key, sections)?,
                };
            }
            (
                serde_json::to_value(sections),
                SongOp::ReplaceSections {
                    sections: old,
                    was: None,
                },
            )
        }
        SongOp::SetTempo {
            tempo,
            text: given,
            before,
            gap,
        } => {
            let block = match (tempo, given) {
                (None, _) => None,
                (Some(_), Some(given)) => Some(given.clone()),
                (Some(tempo), None) => Some(block_text(key, tempo)?),
            };
            let (old_text, next, next_gap) =
                set_part(&mut edited, key, block, before.as_deref(), *gap);
            (
                serde_json::to_value(tempo),
                SongOp::SetTempo {
                    tempo: song.tempo().cloned(),
                    text: old_text,
                    before: next,
                    gap: next_gap,
                },
            )
        }
        SongOp::SetPaletteColor {
            slot,
            color,
            at: given_at,
            text: given,
            was,
        } => {
            if slot.trim().is_empty() || slot.contains(['\n', '\r']) {
                return Err(OpError::BadSlot(slot.clone()));
            }
            let mut palette = song.palette().clone();
            let old = match color {
                Some(color) => palette.insert(slot.clone(), color.clone()),
                None => palette.remove(slot),
            };
            let mut taken = None;
            let mut taken_at = None;
            if was.is_none() {
                let place = palette_place(&edited, slot);
                let entry = match (color, given) {
                    (None, _) => None,
                    (Some(_), Some(given)) => Some(given.clone()),
                    (Some(color), None) => Some(entry_text(&BTreeMap::from([(slot, color)]), key)?),
                };
                let done = match (place, entry) {
                    (Some(Some(at)), Some(entry)) => {
                        replace_entry(&edited, key, Kind::Mapping, at, &entry)
                            .map(|(rest, was)| (rest, Some(was)))
                    }
                    (Some(Some(at)), None) => {
                        taken_at = Some(at);
                        remove_entry(&edited, key, Kind::Mapping, at)
                            .map(|(rest, was)| (rest, Some(was)))
                    }
                    (Some(None), Some(entry)) => {
                        let count = entries(&edited, key, Kind::Mapping).map_or(0, |e| e.len());
                        let at = given_at.map_or(count, |at| at.min(count));
                        insert_entry(&edited, key, Kind::Mapping, at, &entry)
                            .map(|rest| (rest, None))
                    }
                    (Some(None), None) => Some((edited.clone(), None)),
                    (None, _) => None,
                };
                edited = match done {
                    Some((rest, was)) => {
                        taken = was;
                        rest
                    }
                    None => rewrite_palette(&edited, &palette)?,
                };
            }
            (
                serde_json::to_value(&palette),
                SongOp::SetPaletteColor {
                    slot: slot.clone(),
                    at: taken_at,
                    color: old,
                    text: taken,
                    was: None,
                },
            )
        }
    };
    // The file reads back as the song meant: the part edited as the
    // operation says, and the rest as it was.
    let expected = expected.map_err(|e| OpError::Unwritable(key, e.to_string()))?;
    let mut want = match whole {
        Some(whole) => whole,
        None => serde_json::to_value(song).map_err(|e| OpError::Unwritable(key, e.to_string()))?,
    };
    let got = read(&edited)
        .ok()
        .and_then(|after| serde_json::to_value(after).ok());
    if let (false, Some(fields)) = (matches!(op, SongOp::SetPart { .. }), want.as_object_mut()) {
        // A song leaves out an empty palette and no tempo map when it is
        // written; its sections it writes, empty or not.
        let left_out = expected.is_null() || expected.as_object().is_some_and(|o| o.is_empty());
        if left_out {
            fields.remove(key);
        } else {
            fields.insert(key.to_string(), expected);
        }
    }
    if got.as_ref() != Some(&want) {
        return Err(OpError::NotAsMeant(key));
    }
    if unended && edited.ends_with('\n') {
        edited.pop();
    }
    Ok((edited, inverse))
}

/// Where among the palette's overrides `slot` is: `Some(None)` when it is
/// not one of them, and `None` when the palette is not written a line an
/// override.
fn palette_place(text: &str, slot: &str) -> Option<Option<usize>> {
    let found = entries(text, "palette", Kind::Mapping)?;
    let at = found.iter().position(|e| {
        let line = text[e.head..].lines().next().unwrap_or_default();
        top_key(line.trim_start()).as_deref() == Some(slot)
    });
    Some(at)
}

/// An entry of the part `key` written anew, at column 0: a section as
/// `- name: …`, an override as `slot: colour`.
fn entry_text(value: &impl Serialize, key: &'static str) -> Result<String, OpError> {
    let written = if key == "sections" {
        item_text(value)
    } else {
        yaml(value)
    };
    written.map_err(|e| OpError::Unwritable(key, e))
}

/// The part `key` written anew as `value`, its key and all.
fn block_text(key: &'static str, value: &impl Serialize) -> Result<String, OpError> {
    yaml(&BTreeMap::from([(key, value)])).map_err(|e| OpError::Unwritable(key, e))
}

/// `item` put at place `at` of the list `key` (which, with it, is
/// `items`): as written when `given`, in place among the others when they
/// are written a line an entry, or the list written anew.
fn put_item<T: Serialize>(
    text: &str,
    key: &'static str,
    items: &[T],
    at: usize,
    item: &T,
    given: Option<&String>,
) -> Result<String, OpError> {
    let entry = match given {
        Some(given) => given.clone(),
        None => item_text(item).map_err(|e| OpError::Unwritable(key, e))?,
    };
    insert_entry(text, key, Kind::Sequence, at, &entry)
        .map_or_else(|| rewrite_list(text, key, items), Ok)
}

/// The list `key`'s entry at `at` taken out (`items` is the list without
/// it), and its text as written when it was taken out in place.
fn take_item<T: Serialize>(
    text: &str,
    key: &'static str,
    items: &[T],
    at: usize,
) -> Result<(String, Option<String>), OpError> {
    match remove_entry(text, key, Kind::Sequence, at) {
        Some((rest, taken)) => Ok((rest, Some(taken))),
        None => Ok((rewrite_list(text, key, items)?, None)),
    }
}

/// The list `key`'s entry at `at` made `item` (`items` is the list with
/// it), and its text as it was when it was changed in place.
fn swap_item<T: Serialize>(
    text: &str,
    key: &'static str,
    items: &[T],
    at: usize,
    item: &T,
    given: Option<&String>,
) -> Result<(String, Option<String>), OpError> {
    let entry = match given {
        Some(given) => given.clone(),
        None => item_text(item).map_err(|e| OpError::Unwritable(key, e))?,
    };
    match replace_entry(text, key, Kind::Sequence, at, &entry) {
        Some((rest, taken)) => Ok((rest, Some(taken))),
        None => Ok((rewrite_list(text, key, items)?, None)),
    }
}

/// The list `key` written anew as `items`, in its place.
fn rewrite_list<T: Serialize>(
    text: &str,
    key: &'static str,
    items: &[T],
) -> Result<String, OpError> {
    super::yaml::rewritten_list(text, key, items).map_err(|e| OpError::Unwritable(key, e))
}

fn rewrite_palette(text: &str, palette: &BTreeMap<String, String>) -> Result<String, OpError> {
    let block = if palette.is_empty() {
        String::new()
    } else {
        block_text("palette", palette)?
    };
    Ok(put_block(text, "palette", &block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TempoChangeConfig;

    const SONG: &str = "\
# The opener.
name: Battle Scarred
tracks:
  - name: click
    file: click.wav # the click
sections:
  # Before the band comes in.
  - name: intro
    start_measure: 1
    end_measure: 5

  # The first verse.
  - name: verse
    start_measure: 5
    end_measure: 13
    color: \"#5ecaea\"
  - name: chorus
    start_measure: 13
    end_measure: 21
  # Trailing remark.

# The light shows.
lighting:
  - file: lighting/show.light
palette:
  front: \"#ff2000\" # hot
  back: blue
";

    fn section(name: &str, start: usize, end: usize) -> Section {
        Section {
            name: name.to_string(),
            start_measure: start,
            end_measure: end,
            start_beat: None,
            end_beat: None,
            color: None,
        }
    }

    fn tempo() -> TempoConfig {
        TempoConfig {
            bpm: 132.0,
            time_signature: "4/4".to_string(),
            start: Some(0.5),
            changes: vec![TempoChangeConfig {
                measure: 17,
                beat: None,
                bpm: Some(140.0),
                time_signature: None,
                transition: None,
            }],
        }
    }

    /// `op` applied to `text`, its result read, and its inverse giving
    /// back `text`; answers the result.
    fn round_trip(text: &str, op: SongOp) -> String {
        round_trip_by(text, op).0
    }

    /// As [`round_trip`], answering the inverse too.
    fn round_trip_by(text: &str, op: SongOp) -> (String, SongOp) {
        let mut edited = text.to_string();
        let applied = apply(&mut edited, &op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        checked(&edited).unwrap_or_else(|e| panic!("{op:?} gave {edited}: {e:?}"));
        let mut back = edited.clone();
        apply(&mut back, &applied.inverse).unwrap_or_else(|e| panic!("{:?}: {e}", applied.inverse));
        assert_eq!(back, text, "{op:?}, taken back by {:?}", applied.inverse);
        (edited, applied.inverse)
    }

    /// As [`round_trip`], its inverse putting back only what `op` changed,
    /// so that what others changed since stays.
    fn local(text: &str, op: SongOp) -> String {
        let (edited, inverse) = round_trip_by(text, op);
        assert!(!whole(&inverse), "{inverse:?}");
        edited
    }

    /// Whether `inverse` puts back the whole of its part of the file, and
    /// not only what its operation changed.
    fn whole(inverse: &SongOp) -> bool {
        inverse.was().is_some()
    }

    fn sections(text: &str) -> Vec<String> {
        read(text)
            .unwrap()
            .sections()
            .iter()
            .map(|s| s.name.clone())
            .collect()
    }

    /// Every song's `song.yaml` in the repository's examples, and this
    /// file's own.
    fn examples() -> Vec<String> {
        let mut found: Vec<_> = std::fs::read_dir("../../examples/songs")
            .unwrap()
            .flatten()
            .map(|e| e.path().join("song.yaml"))
            .filter(|p| p.exists())
            .collect();
        found.sort();
        assert!(!found.is_empty(), "the examples have songs");
        let mut texts: Vec<String> = found
            .iter()
            .map(|p| std::fs::read_to_string(p).unwrap())
            .collect();
        texts.push(SONG.to_string());
        texts.push(COMPACT.to_string());
        texts
    }

    /// A list written with its items at the start of the line, and a file
    /// whose last line has no line break.
    const COMPACT: &str = "name: x\nsections:\n- name: a\n  start_measure: 1\n  end_measure: 3\n# b\n- name: b\n  start_measure: 3\n  end_measure: 5\ntracks: []\npalette:\n  one: red";

    #[test]
    fn a_list_written_at_the_start_of_the_line_is_edited_in_place() {
        let edited = local(
            COMPACT,
            SongOp::InsertSection {
                at: 1,
                section: section("new", 2, 3),
                text: None,
                was: None,
            },
        );
        assert!(edited.contains(
            "  end_measure: 3\n- name: new\n  start_measure: 2\n  end_measure: 3\n# b\n- name: b"
        ));
        let edited = local(
            COMPACT,
            SongOp::RemoveSection {
                section: 1,
                was: None,
            },
        );
        assert!(edited.contains("  end_measure: 3\ntracks: []"));
        assert!(edited.ends_with("one: red"));
    }

    #[test]
    fn every_operation_on_every_example_song_is_taken_back() {
        for text in examples() {
            let song = read(&text).unwrap();
            let count = song.sections().len();
            for at in 0..=count {
                round_trip(
                    &text,
                    SongOp::InsertSection {
                        at,
                        section: section("new", 1, 2),
                        text: None,
                        was: None,
                    },
                );
            }
            for at in 0..count {
                round_trip(
                    &text,
                    SongOp::RemoveSection {
                        section: at,
                        was: None,
                    },
                );
                round_trip(
                    &text,
                    SongOp::ReplaceSection {
                        section: at,
                        with: section("changed", 2, 3),
                        text: None,
                        was: None,
                    },
                );
            }
            for tempo in [Some(tempo()), None] {
                round_trip(
                    &text,
                    SongOp::SetTempo {
                        tempo,
                        text: None,
                        before: None,
                        gap: None,
                    },
                );
            }
            let slots = song.palette().keys().cloned().chain(["new".to_string()]);
            for slot in slots.collect::<Vec<_>>() {
                for color in [Some("#123456".to_string()), None] {
                    round_trip(
                        &text,
                        SongOp::SetPaletteColor {
                            slot: slot.clone(),
                            at: None,
                            color,
                            text: None,
                            was: None,
                        },
                    );
                }
            }
        }
    }

    fn track(name: &str, file: &str) -> Track {
        serde_json::from_value(serde_json::json!({ "name": name, "file": file })).unwrap()
    }

    #[test]
    fn every_track_operation_on_every_example_song_is_taken_back_in_place() {
        for text in examples() {
            let count = read(&text).unwrap().tracks().len();
            for at in 0..=count {
                local(
                    &text,
                    SongOp::InsertTrack {
                        at,
                        track: track("bass", "bass.wav"),
                        text: None,
                        was: None,
                    },
                );
            }
            for at in 0..count {
                let remove = SongOp::RemoveTrack {
                    track: at,
                    was: None,
                };
                // The last taken out leaves `tracks: []`, written anew, as a
                // song's last section does: its undo puts the list back whole.
                if count == 1 {
                    round_trip(&text, remove);
                } else {
                    local(&text, remove);
                }
                local(
                    &text,
                    SongOp::ReplaceTrack {
                        track: at,
                        with: track("keys", "keys.flac"),
                        text: None,
                        was: None,
                    },
                );
            }
        }
    }

    #[test]
    fn every_part_set_and_taken_out_on_every_example_song_is_taken_back() {
        let parts = [
            (SongPart::Name, serde_json::json!("Another name")),
            (SongPart::LoopPlayback, serde_json::json!(true)),
            (SongPart::LoopCrossfade, serde_json::json!("2measures")),
            (SongPart::LoopCrossfadeCut, serde_json::json!(["click"])),
            (SongPart::MidiFile, serde_json::json!("song.mid")),
            (
                SongPart::MidiEvent,
                serde_json::json!({ "type": "program_change", "channel": 16, "program": 3 }),
            ),
            (
                SongPart::LightShows,
                serde_json::json!([{ "universe_name": "light-show", "dmx_file": "dmx.mid" }]),
            ),
            (
                SongPart::Lighting,
                serde_json::json!([{ "file": "lighting/show.light" }]),
            ),
            (
                SongPart::Metronome,
                serde_json::json!({ "track": "the-click" }),
            ),
            (
                SongPart::Samples,
                serde_json::json!({ "hit": { "file": "samples/hit.wav" } }),
            ),
            (
                SongPart::MidiPlayback,
                serde_json::json!({ "file": "song.mid", "exclude_midi_channels": [15] }),
            ),
        ];
        for text in examples() {
            for (part, value) in &parts {
                let edited = round_trip(
                    &text,
                    SongOp::SetPart {
                        part: *part,
                        value: Some(value.clone()),
                        text: None,
                        before: None,
                        gap: None,
                    },
                );
                // As read: what mtrack makes of the value, its defaults
                // filled in.
                let mut meant = serde_json::to_value(read(&text).unwrap()).unwrap();
                meant[part.key()] = value.clone();
                let meant: Song = serde_json::from_value(meant).unwrap();
                assert_eq!(
                    serde_json::to_value(read(&edited).unwrap()).unwrap()[part.key()],
                    serde_json::to_value(meant).unwrap()[part.key()],
                    "{part:?}"
                );
                // And taken out again, from what set it.
                if *part != SongPart::Name {
                    round_trip(
                        &edited,
                        SongOp::SetPart {
                            part: *part,
                            value: None,
                            text: None,
                            before: None,
                            gap: None,
                        },
                    );
                }
            }
        }
    }

    #[test]
    fn a_part_the_song_would_not_read_with_is_refused_and_the_text_kept() {
        let mut text = SONG.to_string();
        let refused = apply(
            &mut text,
            &SongOp::SetPart {
                part: SongPart::LoopPlayback,
                value: Some(serde_json::json!("sometimes")),
                text: None,
                before: None,
                gap: None,
            },
        );
        assert!(
            matches!(refused, Err(OpError::NotASetting("loop_playback", _))),
            "{refused:?}"
        );
        assert_eq!(text, SONG);
    }

    #[test]
    fn a_part_comes_back_on_its_side_of_comments_set_apart_from_it() {
        for text in [
            // A paragraph between it and the part after it.
            "name: x\ntracks: []\n\n# Its own.\ntempo:\n  bpm: 120\n\n# A paragraph of its own.\n\n# The next's.\nmidi_file: a.mid\n",
            // The last part, a paragraph between it and the part before.
            "name: x\ntracks: []\n\n# A paragraph of its own.\n\ntempo:\n  bpm: 120\n",
        ] {
            round_trip(
                text,
                SongOp::SetTempo {
                    tempo: None,
                    text: None,
                    before: None,
                    gap: None,
                },
            );
        }
    }

    #[test]
    fn a_part_written_with_a_comment_comes_back_with_it() {
        let text = "name: x\n# The keys, live.\nmidi_file: keys.mid\ntracks: []\n";
        let gone = round_trip(
            text,
            SongOp::SetPart {
                part: SongPart::MidiFile,
                value: None,
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(gone, "name: x\ntracks: []\n");
    }

    /// `text`'s song with `change` made to it, as JSON.
    fn changed(text: &str, change: impl Fn(&mut serde_json::Value)) -> Song {
        let mut value = serde_json::to_value(read(text).unwrap()).unwrap();
        change(&mut value);
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_song_brought_to_itself_is_its_text_byte_for_byte() {
        for text in examples() {
            assert_eq!(bring(&text, &read(&text).unwrap()).unwrap(), text);
        }
    }

    #[test]
    fn a_song_brought_to_another_changes_only_what_differs() {
        let to = changed(SONG, |v| {
            // The chorus moved first, the verse recoloured, a track added,
            // a palette slot changed and one added, and it loops.
            let sections = v["sections"].as_array_mut().unwrap();
            let chorus = sections.remove(2);
            sections.insert(0, chorus);
            v["sections"][2]["color"] = serde_json::json!("#000000");
            v["tracks"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::json!({ "name": "bass", "file": "bass.wav" }));
            v["palette"]["front"] = serde_json::json!("red");
            v["palette"]["accent"] = serde_json::json!("blue");
            v["loop_playback"] = serde_json::json!(true);
        });
        let edited = bring(SONG, &to).unwrap();
        assert_eq!(
            serde_json::to_value(read(&edited).unwrap()).unwrap(),
            serde_json::to_value(&to).unwrap()
        );
        // What it did not change is as written, comments and all.
        for kept in [
            "# The opener.",
            "file: click.wav # the click",
            "  # Before the band comes in.\n  - name: intro",
            "# The light shows.\nlighting:",
            "  back: blue\n",
        ] {
            assert!(edited.contains(kept), "{kept:?} in {edited}");
        }
        for text in examples() {
            let to = changed(&text, |v| {
                v["name"] = serde_json::json!("Renamed");
                v["loop_playback"] = serde_json::json!(true);
            });
            let edited = bring(&text, &to).unwrap();
            assert_eq!(read(&edited).unwrap().name(), "Renamed");
        }
    }

    #[test]
    fn a_key_set_as_written_is_written_so_and_a_default_brought_back_is_taken_out() {
        // A sample as a request names it: written so, not with every
        // default spelled out.
        let edited = set(
            SONG,
            "samples",
            Some(serde_json::json!({ "hit": { "file": "hit.wav" } })),
            None,
        )
        .unwrap();
        assert!(
            edited.contains("samples:\n  hit:\n    file: hit.wav\n"),
            "{edited}"
        );
        assert!(!edited.contains("fade_time_ms"), "{edited}");
        // Looping on, then back to the default: the key goes.
        let looping = set(SONG, "loop_playback", Some(serde_json::json!(true)), None).unwrap();
        let back = bring(&looping, &read(SONG).unwrap()).unwrap();
        assert_eq!(back, SONG);
        // A key that is no part of a song is refused.
        assert!(set(SONG, "nonsense", Some(serde_json::json!(1)), None).is_err());
        // Written by the caller: kept as it writes it, a number a number.
        let written = set(
            SONG,
            "samples",
            Some(serde_json::json!({ "808": { "file": "808.wav" } })),
            Some("samples:\n  808:\n    file: 808.wav\n"),
        )
        .unwrap();
        assert!(written.contains("samples:\n  808:\n"), "{written}");
    }

    #[test]
    fn a_whole_song_put_is_checked_as_mtrack_checks_one() {
        assert_eq!(put(SONG).unwrap(), SONG);
        assert!(put("name: \"\"\ntracks: []\n").is_err());
    }

    #[test]
    fn the_catalogue_names_each_operation() {
        let ops = [
            SongOp::RemoveSection {
                section: 0,
                was: None,
            },
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
                gap: None,
            },
        ];
        for op in ops {
            assert!(OPERATIONS.iter().any(|o| o.name == op.name()));
        }
        assert!(OPERATIONS.iter().all(|o| o.area == "song"));
    }

    #[test]
    fn a_section_is_put_in_and_taken_back_among_the_others() {
        for at in 0..=3 {
            let edited = local(
                SONG,
                SongOp::InsertSection {
                    at,
                    section: section("bridge", 21, 25),
                    text: None,
                    was: None,
                },
            );
            assert_eq!(sections(&edited)[at], "bridge");
            assert_eq!(sections(&edited).len(), 4);
            // Only the sections changed: the rest is as written.
            assert!(edited.contains("file: click.wav # the click"));
            assert!(edited.contains("  # The first verse.\n  - name: verse"));
            assert!(edited.ends_with("palette:\n  front: \"#ff2000\" # hot\n  back: blue\n"));
        }
    }

    #[test]
    fn a_section_taken_out_goes_with_its_comments_and_comes_back_with_them() {
        for at in 0..3 {
            let (edited, inverse) = round_trip_by(
                SONG,
                SongOp::RemoveSection {
                    section: at,
                    was: None,
                },
            );
            assert_eq!(sections(&edited).len(), 2);
            // Put back by itself, so that what others changed since stays.
            assert!(!whole(&inverse), "{inverse:?}");
        }
        let edited = round_trip(
            SONG,
            SongOp::RemoveSection {
                section: 0,
                was: None,
            },
        );
        assert!(!edited.contains("Before the band"));
        assert!(edited.contains("sections:\n\n  # The first verse.\n  - name: verse"));
        let edited = round_trip(
            SONG,
            SongOp::RemoveSection {
                section: 1,
                was: None,
            },
        );
        assert!(!edited.contains("The first verse"));
        assert!(edited.contains("# Before the band comes in."));
    }

    #[test]
    fn a_section_is_changed_in_place_and_changed_back() {
        let mut moved = section("verse", 6, 14);
        moved.start_beat = Some(2.5);
        moved.color = Some("#ff8800".to_string());
        let edited = local(
            SONG,
            SongOp::ReplaceSection {
                section: 1,
                with: moved.clone(),
                text: None,
                was: None,
            },
        );
        assert_eq!(read(&edited).unwrap().sections()[1], moved);
        // Its comment stays above it.
        assert!(edited.contains("  # The first verse.\n  - name: verse\n    start_measure: 6"));
    }

    #[test]
    fn every_section_taken_out_one_by_one_and_put_back() {
        let mut text = SONG.to_string();
        let mut inverses = Vec::new();
        while !read(&text).unwrap().sections().is_empty() {
            let applied = apply(
                &mut text,
                &SongOp::RemoveSection {
                    section: 0,
                    was: None,
                },
            )
            .unwrap();
            inverses.push(applied.inverse);
        }
        assert!(text.contains("sections: []\n"));
        checked(&text).unwrap();
        for inverse in inverses.into_iter().rev() {
            apply(&mut text, &inverse).unwrap();
        }
        assert_eq!(text, SONG);
    }

    #[test]
    fn the_sections_replaced_whole_keep_those_they_share_as_written() {
        let (edited, inverse) = round_trip_by(
            SONG,
            SongOp::ReplaceSections {
                sections: vec![
                    section("intro", 1, 5),
                    section("verse", 5, 14),
                    section("bridge", 14, 18),
                    section("chorus", 18, 26),
                ],
                was: None,
            },
        );
        assert_eq!(sections(&edited), ["intro", "verse", "bridge", "chorus"]);
        // The section kept as it was keeps its comment; the rest of the
        // file is as written.
        assert!(edited.contains("  # Before the band comes in.\n  - name: intro\n"));
        assert!(edited.contains("palette:\n  front: \"#ff2000\" # hot\n"));
        // Its inverse taken back gives the edit again: an undo's redo.
        let mut redone = edited.clone();
        let undo = apply(&mut redone, &inverse).unwrap();
        assert_eq!(redone, SONG);
        apply(&mut redone, &undo.inverse).unwrap();
        assert_eq!(redone, edited);
    }

    #[test]
    fn every_example_songs_sections_replaced_whole_are_taken_back() {
        for text in examples() {
            let old = read(&text).unwrap().sections().to_vec();
            let mut shifted = old.clone();
            if let Some(first) = shifted.first_mut() {
                first.end_measure += 1;
            }
            let mut fewer = old.clone();
            fewer.pop();
            for sections in [
                vec![],
                vec![section("only", 1, 9)],
                old.clone(),
                shifted,
                fewer,
                [old.clone(), vec![section("tail", 90, 99)]].concat(),
            ] {
                let edited = round_trip(
                    &text,
                    SongOp::ReplaceSections {
                        sections: sections.clone(),
                        was: None,
                    },
                );
                assert_eq!(read(&edited).unwrap().sections(), sections.as_slice());
            }
            // The same sections leave the file as it is.
            assert_eq!(
                round_trip(
                    &text,
                    SongOp::ReplaceSections {
                        sections: old,
                        was: None
                    }
                ),
                text
            );
        }
    }

    #[test]
    fn sections_replaced_whole_where_none_were_or_they_were_inline_are_given_back() {
        let none = round_trip(
            SONG,
            SongOp::ReplaceSections {
                sections: vec![],
                was: None,
            },
        );
        assert!(none.contains("sections: []\n"));
        let bare = "name: x\ntracks: []\n";
        let edited = round_trip(
            bare,
            SongOp::ReplaceSections {
                sections: vec![section("intro", 1, 5), section("verse", 5, 9)],
                was: None,
            },
        );
        assert_eq!(sections(&edited), ["intro", "verse"]);
        let inline =
            "name: x\nsections: [{name: a, start_measure: 1, end_measure: 2}]\ntracks: []\n";
        let edited = round_trip(
            inline,
            SongOp::ReplaceSections {
                sections: vec![section("a", 1, 3), section("b", 3, 5)],
                was: None,
            },
        );
        assert_eq!(sections(&edited), ["a", "b"]);
        assert!(edited.ends_with("tracks: []\n"));
    }

    #[test]
    fn sections_replaced_whole_that_would_not_read_as_meant_are_refused_and_the_text_kept() {
        let mut text = SONG.to_string();
        // A `was` that does not say the sections the operation means.
        assert_eq!(
            apply(
                &mut text,
                &SongOp::ReplaceSections {
                    sections: vec![section("intro", 1, 5)],
                    was: Some("sections: []\n".to_string()),
                }
            ),
            Err(OpError::NotAsMeant("sections"))
        );
        assert_eq!(text, SONG);
        let mut unreadable = "name: [\n".to_string();
        assert!(matches!(
            apply(
                &mut unreadable,
                &SongOp::ReplaceSections {
                    sections: vec![],
                    was: None
                }
            ),
            Err(OpError::Unreadable(_))
        ));
        assert_eq!(unreadable, "name: [\n");
    }

    #[test]
    fn sections_written_inline_or_not_at_all_are_written_anew_and_given_back() {
        let bare = "name: x\ntracks: []\n";
        let edited = round_trip(
            bare,
            SongOp::InsertSection {
                at: 0,
                section: section("intro", 1, 5),
                text: None,
                was: None,
            },
        );
        assert_eq!(sections(&edited), ["intro"]);
        let inline =
            "name: x\nsections: [{name: a, start_measure: 1, end_measure: 2}]\ntracks: []\n";
        let edited = round_trip(
            inline,
            SongOp::InsertSection {
                at: 1,
                section: section("b", 2, 3),
                text: None,
                was: None,
            },
        );
        assert_eq!(sections(&edited), ["a", "b"]);
        // In its place among the file's parts.
        assert!(edited.starts_with("name: x\nsections:\n  - name: a\n"));
        assert!(edited.ends_with("tracks: []\n"));
        round_trip(
            inline,
            SongOp::RemoveSection {
                section: 0,
                was: None,
            },
        );
    }

    #[test]
    fn a_section_out_of_place_is_refused_and_the_text_kept() {
        let mut text = SONG.to_string();
        assert_eq!(
            apply(
                &mut text,
                &SongOp::RemoveSection {
                    section: 3,
                    was: None
                }
            ),
            Err(OpError::NoSection(3))
        );
        assert_eq!(
            apply(
                &mut text,
                &SongOp::InsertSection {
                    at: 4,
                    section: section("x", 1, 2),
                    text: None,
                    was: None
                }
            ),
            Err(OpError::SectionOutOfRange(4))
        );
        assert_eq!(text, SONG);
    }

    #[test]
    fn the_tempo_map_is_put_in_changed_and_taken_out() {
        let edited = round_trip(
            SONG,
            SongOp::SetTempo {
                tempo: Some(tempo()),
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(read(&edited).unwrap().tempo(), Some(&tempo()));
        assert!(edited.starts_with(&SONG[..SONG.len() - 1]));
        let mut slower = tempo();
        slower.bpm = 90.0;
        slower.changes.clear();
        let changed = round_trip(
            &edited,
            SongOp::SetTempo {
                tempo: Some(slower.clone()),
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(read(&changed).unwrap().tempo(), Some(&slower));
        assert_eq!(
            read(&round_trip(
                &edited,
                SongOp::SetTempo {
                    tempo: None,
                    text: None,
                    before: None,
                    gap: None
                }
            ))
            .unwrap()
            .tempo(),
            None
        );
    }

    #[test]
    fn a_tempo_map_taken_out_comes_back_where_it_was_as_it_was() {
        let text = "\
name: x
# The click is wrong here.
tempo:
  bpm: 120 # by ear
  time_signature: 4/4
tracks: []
";
        let edited = round_trip(
            text,
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(edited, "name: x\ntracks: []\n");
        // Between comments: above it its own, below it the next part's.
        let text = "\
name: x

# By ear.
tempo:
  bpm: 120

# The tracks.
tracks: []
";
        let edited = round_trip(
            text,
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
                gap: None,
            },
        );
        assert_eq!(edited, "name: x\n\n# The tracks.\ntracks: []\n");
        // With comments after it, the file's last.
        round_trip(
            "name: x\ntracks: []\ntempo:\n  bpm: 120\n\n# The end.\n",
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
                gap: None,
            },
        );
        // And as the last part of the file.
        round_trip(
            "name: x\ntracks: []\n# By ear.\ntempo:\n  bpm: 120\n",
            SongOp::SetTempo {
                tempo: None,
                text: None,
                before: None,
                gap: None,
            },
        );
    }

    #[test]
    fn a_palette_override_is_set_changed_and_taken_out_in_place() {
        let edited = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "accent".to_string(),
                at: None,
                color: Some("#2040ff".to_string()),
                text: None,
                was: None,
            },
        );
        assert_eq!(read(&edited).unwrap().palette()["accent"], "#2040ff");
        assert!(edited.contains("  back: blue\n  accent:"));
        let edited = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: Some("red".to_string()),
                text: None,
                was: None,
            },
        );
        assert!(edited.contains("palette:\n  front: red\n  back: blue\n"));
        let edited = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: None,
                text: None,
                was: None,
            },
        );
        assert!(edited.ends_with("palette:\n  back: blue\n"));
        // Taking out one that is not there changes nothing.
        let same = local(
            SONG,
            SongOp::SetPaletteColor {
                slot: "nowhere".to_string(),
                at: None,
                color: None,
                text: None,
                was: None,
            },
        );
        assert_eq!(same, SONG);
    }

    #[test]
    fn a_palette_is_made_and_emptied() {
        let bare = "name: x\ntracks: []\n";
        let edited = round_trip(
            bare,
            SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: Some("#2040ff".to_string()),
                text: None,
                was: None,
            },
        );
        assert_eq!(read(&edited).unwrap().palette()["front"], "#2040ff");
        let mut text = edited;
        apply(
            &mut text,
            &SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: None,
                text: None,
                was: None,
            },
        )
        .unwrap();
        assert!(read(&text).unwrap().palette().is_empty());
        checked(&text).unwrap();
    }

    #[test]
    fn a_bad_colour_is_applied_but_not_checked() {
        let mut text = SONG.to_string();
        apply(
            &mut text,
            &SongOp::SetPaletteColor {
                slot: "front".to_string(),
                at: None,
                color: Some("not a colour".to_string()),
                text: None,
                was: None,
            },
        )
        .unwrap();
        assert!(checked(&text).is_err());
    }

    #[test]
    fn an_operation_reads_and_writes_as_json() {
        let op: SongOp = serde_json::from_value(serde_json::json!({
            "op": "set_palette_color", "slot": "front", "color": "red"
        }))
        .unwrap();
        assert_eq!(op.name(), "song.set_palette_color");
        let back = serde_json::to_value(&op).unwrap();
        assert_eq!(
            back,
            serde_json::json!({"op": "set_palette_color", "slot": "front", "color": "red"})
        );
    }
}
