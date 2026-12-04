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
//! What changed between two states of a project, as a musician would say
//! it: a playlist's songs moved, added and taken out; a song's tempo, count-in,
//! sections in bars, tracks and audio; its light shows' cues, where each
//! falls among the song's sections and in what colours; a profile's routing;
//! a venue's fixtures. Not which files changed, though a file nothing else
//! here accounts for is still named, so that nothing changes unsaid.
//!
//! [`describe_changes`] compares two [`Snapshot`]s, each a project read as
//! the player loads it. [`describe_edit`] says the same of one edit of one
//! file, from its text before and after, for saying who changed what one
//! operation at a time. The changes are data, not sentences: numbers,
//! names, bars and positions, for whoever shows them to write in their own
//! words.
//!
//! Some changes cannot be said in musical terms, and are said for what they
//! are: an audio file replaced is the track and both lengths, a light show
//! that does not read as a document is the file changed, and a song that
//! does not load is why.

mod edited;
mod lighting;
mod rig;
mod setlist;
mod snapshot;
mod song;

use serde::{Deserialize, Serialize};

use crate::config::TransitionConfig;
use crate::edit::looks::Lit;
use crate::lighting::parser::document::EffectKind;

pub use edited::{Edited, describe_edit};
pub use snapshot::Snapshot;
pub(crate) use snapshot::{section_at, section_ref};

/// One change, and what it is a change of.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Change {
    pub at: At,
    pub what: What,
}

/// What a change is a change of. `file` is the path of the file that
/// declares it, in the newer state (the older, for one taken out).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "area", rename_all = "snake_case")]
pub enum At {
    /// A playlist, by its name.
    Playlist {
        playlist: String,
        file: String,
    },
    /// A song, by its name, and its `song.yaml`.
    Song {
        song: String,
        file: String,
    },
    /// A hardware profile, by its hostname, else its file's name, else its
    /// place among those the player config writes (`#1`).
    Profile {
        profile: String,
        file: String,
    },
    Venue {
        venue: String,
        file: String,
    },
    /// The player config's own settings.
    Config {
        file: String,
    },
    /// A file no song, playlist, profile, venue or config accounts for.
    File {
        file: String,
    },
}

/// The change itself. Positions in a playlist, numbers of sections and bars
/// count from 1; times are milliseconds from the song's start.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum What {
    PlaylistAdded {
        songs: Vec<String>,
    },
    PlaylistRemoved {
        songs: Vec<String>,
    },
    /// The playlist's songs, before and after: given once, before the
    /// changes of its entries, whenever its order or membership changed.
    Setlist {
        from: Vec<String>,
        to: Vec<String>,
    },
    PlaylistSongAdded {
        song: String,
        position: usize,
    },
    PlaylistSongRemoved {
        song: String,
        /// Where it was.
        position: usize,
    },
    /// A song that moved against the others: one that only shifted along
    /// because songs before it were added or taken out is not here.
    PlaylistSongMoved {
        song: String,
        from: usize,
        to: usize,
    },
    /// The entry's own settings in the playlist (its fades, auto play,
    /// ambient light, colours), by their keys.
    PlaylistEntryChanged {
        song: String,
        position: usize,
        parts: Vec<String>,
    },
    /// The playlist's own settings (its ambient light), by their keys.
    PlaylistSettings {
        parts: Vec<String>,
    },

    /// A new song: followed by a [`What::SectionAdded`] for each of its
    /// sections and a [`What::LightShowAdded`] for each of its light shows,
    /// since whoever did not have the song has none of them either.
    SongAdded {
        tracks: Vec<String>,
        /// `None` where only the song's text was read ([`describe_edit`]).
        length_ms: Option<f64>,
        /// Its starting tempo, when it has a tempo map.
        bpm: Option<f64>,
    },
    SongRemoved,
    SongRenamed {
        from: String,
        to: String,
    },
    /// Its `song.yaml` is in another folder.
    SongMoved {
        from: String,
        to: String,
    },
    /// The song does not load in one state or both, so what changed in it
    /// cannot be said beyond this: why each does not load.
    SongUnreadable {
        old: Option<String>,
        new: Option<String>,
    },
    /// How long the song plays.
    Length {
        from_ms: f64,
        to_ms: f64,
    },
    /// The starting tempo, in quarter notes a minute: `None` for a song
    /// with no tempo map, whose beats come from its click track.
    Tempo {
        from: Option<f64>,
        to: Option<f64>,
    },
    /// The starting time signature, `"4/4"`.
    TimeSignature {
        from: String,
        to: String,
    },
    /// How long before bar 1 the song's audio starts, in seconds and in
    /// beats at the starting tempo.
    CountIn {
        from_s: f64,
        to_s: f64,
        from_beats: f64,
        to_beats: f64,
    },
    /// A tempo or time signature change at a bar, added (`from: None`),
    /// taken out (`to: None`) or changed.
    TempoChange {
        bar: u32,
        beat: f64,
        from: Option<TempoPoint>,
        to: Option<TempoPoint>,
    },
    TrackAdded {
        track: String,
    },
    TrackRemoved {
        track: String,
    },
    /// The same audio, by another name.
    TrackRenamed {
        from: String,
        to: String,
    },
    /// The track plays other audio: another file, another channel of it, or
    /// the same file with other contents. What it sounds like cannot be
    /// said; how long it lasts can.
    AudioReplaced {
        track: String,
        /// `None` where only the song's text was read
        /// ([`describe_edit`]).
        from_ms: Option<f64>,
        to_ms: Option<f64>,
    },
    /// The song's MIDI file, or a MIDI light show's, has other contents.
    MidiReplaced {
        file: String,
    },
    SectionAdded {
        section: SectionRef,
        span: Span,
    },
    SectionRemoved {
        section: SectionRef,
        span: Span,
    },
    SectionRenamed {
        from: SectionRef,
        to: SectionRef,
        span: Span,
    },
    /// Longer or shorter (`bars` says by how much).
    SectionResized {
        section: SectionRef,
        from: Span,
        to: Span,
    },
    /// The same length, elsewhere in the song: one that only moved because
    /// a section before it grew or shrank is not here.
    SectionMoved {
        section: SectionRef,
        from: Span,
        to: Span,
    },
    /// The colour a palette slot plays in for this song, over its shows'
    /// default (`None`: the shows' own).
    SongColour {
        slot: String,
        from: Option<Colour>,
        to: Option<Colour>,
    },
    /// The song's other settings (its MIDI file and MIDI light shows, MIDI
    /// event, samples, looping, metronome, pilot, notification sounds), by
    /// their keys in `song.yaml`.
    SongSettings {
        parts: Vec<String>,
    },

    LightShowAdded {
        file: String,
        cues: usize,
    },
    LightShowRemoved {
        file: String,
    },
    /// The light show changed, but it does not read as a document in one
    /// state or both (`why`), so its cues cannot be told apart.
    LightShowChanged {
        file: String,
        why: String,
    },
    /// The light show's own tempo block.
    LightShowTempo {
        file: String,
    },
    /// A palette slot's default colour in the light show's file.
    PaletteColour {
        file: String,
        slot: String,
        from: Option<Colour>,
        to: Option<Colour>,
    },
    CueAdded {
        file: String,
        show: String,
        at: Place,
        cue: CueSummary,
    },
    CueRemoved {
        file: String,
        show: String,
        at: Place,
        cue: CueSummary,
    },
    /// The same cue, at another time.
    CueMoved {
        file: String,
        show: String,
        from: Place,
        to: Place,
    },
    /// The cue at the same time does something else: `effects` is what
    /// changed among its effects, and `from` and `to` the cue whole.
    CueChanged {
        file: String,
        show: String,
        at: Place,
        effects: Vec<EffectChange>,
        from: CueSummary,
        to: CueSummary,
    },
    /// A cue that stayed where it is written while the music moved under
    /// it: one set in seconds, not bars, that falls at another bar or
    /// section after the tempo changed, or one whose section moved away
    /// from its bar.
    CueShifted {
        file: String,
        show: String,
        from: Place,
        to: Place,
    },

    ProfileAdded,
    ProfileRemoved,
    /// The output channels a track goes to: `None`, not routed.
    Routing {
        track: String,
        from: Option<Vec<u16>>,
        to: Option<Vec<u16>>,
    },
    /// The profile's other settings, by their keys.
    ProfileSettings {
        parts: Vec<String>,
    },

    VenueAdded {
        fixtures: usize,
    },
    VenueRemoved,
    /// The venue's fixtures, by name.
    Fixtures {
        added: Vec<String>,
        removed: Vec<String>,
        changed: Vec<String>,
    },

    /// The player config's settings, by their keys.
    ConfigSettings {
        parts: Vec<String>,
    },

    FileAdded,
    FileRemoved,
    FileReplaced,
}

/// A tempo change's settings.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct TempoPoint {
    pub bpm: Option<f64>,
    pub time_signature: Option<String>,
    pub transition: Option<TransitionConfig>,
}

/// A section of a song by its name, and, when other sections share the
/// name, which of them it is (`Chorus` 2).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SectionRef {
    pub name: String,
    pub number: Option<usize>,
}

impl std::fmt::Display for SectionRef {
    /// As a page or a message names it: `Chorus 2`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.number {
            Some(n) => write!(f, "{} {n}", self.name),
            None => f.write_str(&self.name),
        }
    }
}

/// Where a section is, in bars: from `start_bar` up to `end_bar`, which is
/// the first bar after it, so it is `bars` long. A beat, where one is
/// written, is within its bar.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Span {
    pub start_bar: usize,
    pub end_bar: usize,
    pub bars: usize,
    pub start_beat: Option<f64>,
    pub end_beat: Option<f64>,
}

/// Where a cue is in its song. `bar`, `beat` and `section` are read from
/// the song's tempo map at its time, so they say where in the music it
/// falls whichever way it is written; one written at a bar is at that bar
/// with no tempo too. Each is `None` for one written in seconds in a song
/// with no tempo, and `section` where the song's sections have none there.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Place {
    /// Whether it is written at a bar (`@3/1`) or a time (`@0:06.000`).
    pub anchor: Anchor,
    /// When it fires; `None` when the show cannot be laid out.
    pub ms: Option<f64>,
    pub bar: Option<u32>,
    pub beat: Option<f64>,
    pub section: Option<SectionRef>,
    /// It is at the very start of `section`: where a look is written.
    #[serde(default)]
    pub starts_section: bool,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    Bars,
    Seconds,
}

/// What a cue does, as written, without its comments.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct CueSummary {
    pub effects: Vec<Effect>,
    /// Its layer commands (`clear`, `freeze`, `master`…), as the DSL
    /// writes them.
    pub commands: Vec<String>,
    /// The sequences it starts, or stops (`stop` before the name).
    pub sequences: Vec<String>,
    /// The look it is, when it is one a look writes
    /// ([`crate::edit::looks`]): what a section lit by it is said as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub look: Option<Lit>,
}

/// An effect of a cue.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Effect {
    pub groups: Vec<String>,
    pub effect: EffectKind,
    /// Its colours, in order: one for a static colour, several for a cycle.
    pub colours: Vec<Colour>,
    /// Its other parameters, as written.
    pub params: Vec<Setting>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Setting {
    pub name: String,
    pub value: String,
}

/// A colour, as written and as it plays: `written` is `palette.accent`,
/// `blue` or `#2040FF`; `slot` names the palette slot it refers to, if it
/// does; `hex` is the colour it plays in for its song (`#RRGGBB`), `None`
/// when it cannot be told (a sequence's parameter, a slot nothing gives).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Colour {
    pub written: String,
    pub slot: Option<String>,
    pub hex: Option<String>,
}

/// An effect of a cue added (`from: None`), taken out (`to: None`) or
/// changed. Effects are told apart by the groups they light.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct EffectChange {
    pub groups: Vec<String>,
    pub from: Option<Effect>,
    pub to: Option<Effect>,
}

/// Every change from `old` to `new`: the playlists', then the songs' (by
/// name), then the profiles', the venues', the config's, and last the
/// files none of those account for.
pub fn describe_changes(old: &Snapshot, new: &Snapshot) -> Vec<Change> {
    let mut changes = Vec::new();
    setlist::describe(old, new, &mut changes);
    song::describe(old, new, &mut changes);
    rig::describe(old, new, &mut changes);
    rig::describe_files(old, new, &mut changes);
    changes
}

/// The keys of the top-level parts of `old` and `new` (each as serde writes
/// it) whose values differ, in `keys`' order.
fn differing_parts<T: Serialize>(old: &T, new: &T, keys: &[&'static str]) -> Vec<String> {
    let old = serde_json::to_value(old).unwrap_or_default();
    let new = serde_json::to_value(new).unwrap_or_default();
    keys.iter()
        .filter(|key| old.get(**key) != new.get(**key))
        .map(|key| key.to_string())
        .collect()
}

#[cfg(test)]
mod tests;
