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
//! mtrack's beat grid, tempo map, metronome, DMX patch, light show and
//! stage plot (arrange, aim) rules for the web UI, as a WebAssembly module.
//!
//! The module is the player's own `crates/mtrack-core/src/tempo.rs`, `crates/mtrack-core/src/config/tempo.rs`,
//! `crates/mtrack-core/src/config/metronome.rs`,
//! `crates/mtrack-core/src/audio/beat_grid.rs`,
//! `crates/mtrack-core/src/lighting/patch.rs`, `crates/mtrack-core/src/lighting/arrange.rs`,
//! `crates/mtrack-core/src/lighting/aim.rs` and the light show parser (`crates/mtrack-core/src/lighting/parser/*`
//! with the effect types it builds), compiled as they are, so the UI places
//! measures, beats, signatures, accents and cues exactly where the player
//! does, refuses the patch overlaps the player refuses, arranges and aims
//! fixtures on the plan as mtrack-core does, and reads a `.light` file by
//! the one grammar. No rule lives here: each export carries values
//! across the boundary to one of the player's functions. What little logic
//! it holds is the boundary's own -- reading the page's values leniently,
//! refusing magnitudes no song has (see [`bounds`]), milliseconds to and
//! from seconds, which of the player's two signature lookups a tempo point
//! reports (the bar's, by its time, and the one the changes have set), and
//! the beats-in-measure of a count-in. The TypeScript types of the
//! arguments and results are generated from the Rust structs (`tsify`), so
//! the UI has no copy of them to drift; so are the types of what the UI
//! reads from the player's HTTP API and websocket (`src/webui/wire`), which
//! are compiled here for their types alone.
//!
//! Every export is stateless and synchronous: the UI hands over the grid or
//! config it holds and gets an answer, with nothing kept on this side. An
//! unanswerable question (a position off the grid, a config that makes no
//! tempo map, a value that is not what its type says -- a measure of 1.5,
//! a DMX address of -1) is `null`, never a trap.

// Each included source is named by its own `#[path]` here, one per line:
// the Makefile reads this list to know which player sources the web UI's
// build depends on, so it lives nowhere else.
#[path = "../../mtrack-core/src/tempo.rs"]
#[allow(dead_code)]
pub mod tempo;

/// The song's `tempo:` block (`crates/mtrack-core/src/config/tempo.rs`).
#[path = "../../mtrack-core/src/config/tempo.rs"]
#[allow(dead_code)]
pub mod tempo_config;

/// The song's `metronome:` block (`crates/mtrack-core/src/config/metronome.rs`).
#[path = "../../mtrack-core/src/config/metronome.rs"]
#[allow(dead_code)]
pub mod metronome_config;

/// The player's beat grid (`crates/mtrack-core/src/audio/beat_grid.rs`).
#[path = "../../mtrack-core/src/audio/beat_grid.rs"]
#[allow(dead_code)]
pub mod beat_grid;

/// The player's DMX patch rules (`crates/mtrack-core/src/lighting/patch.rs`): which fixtures
/// overlap, which gang, which run past the universe.
#[path = "../../mtrack-core/src/lighting/patch.rs"]
#[allow(dead_code)]
pub mod patch;

/// The player's light show parser, with the effect types it builds: the
/// modules of `crates/mtrack-core/src/lighting/effects` and `crates/mtrack-core/src/lighting/parser` the parser
/// needs, under the paths they have in the player (`crate::lighting::…`),
/// so each compiles as it is. See `lighting.rs`.
#[allow(dead_code)]
pub mod lighting;

/// The player's config as written (`crates/mtrack-core/src/config/*`): the parts the web UI
/// edits and is sent, under the paths they have in the player
/// (`crate::config::…`). See `config.rs`.
#[allow(dead_code)]
pub mod config;

/// An audio sample format (`crates/mtrack-core/src/audio/format.rs`).
#[path = "../../mtrack-core/src/audio/format.rs"]
#[allow(dead_code)]
pub mod audio_format;

/// The range a track's gain may be set in (`crates/mtrack-core/src/audio/track_gains.rs`).
#[path = "../../mtrack-core/src/audio/track_gains.rs"]
#[allow(dead_code)]
pub mod track_gains;

/// What the audio output is doing (`src/audio/output_status.rs`).
#[path = "../../../src/audio/output_status.rs"]
pub mod output_status;

/// The hardware and controllers as status reports them
/// (`src/player/hardware_status.rs`).
#[path = "../../../src/player/hardware_status.rs"]
mod hardware_status;

/// The audio and MIDI devices and the trigger calibration as the web UI is
/// told of them (`src/device_info.rs`).
#[path = "../../../src/device_info.rs"]
pub mod device_info;

/// A playback position as text (`crates/mtrack-core/src/position.rs`).
#[path = "../../mtrack-core/src/position.rs"]
pub mod position;

/// Why a play started no song (`src/player/play_declined.rs`).
#[path = "../../../src/player/play_declined.rs"]
mod play_declined;

/// A tempo map guessed for a song (`crates/mtrack-core/src/audio/guessed_tempo.rs`).
#[path = "../../mtrack-core/src/audio/guessed_tempo.rs"]
pub mod guessed_tempo;

/// Ambient light's mode (`src/dmx/engine/ambient_mode.rs`).
#[path = "../../../src/dmx/engine/ambient_mode.rs"]
mod ambient_mode;

/// Whose ambient settings are up
/// (`crates/mtrack-core/src/playlist/ambient_source.rs`).
#[path = "../../mtrack-core/src/playlist/ambient_source.rs"]
mod ambient_source;

/// Where a mover points (`crates/mtrack-core/src/lighting/snapshot/pose.rs`).
#[path = "../../mtrack-core/src/lighting/snapshot/pose.rs"]
mod pose;

/// What a file in a song directory is, by its extension
/// (`crates/mtrack-core/src/songs/file_kind.rs`).
#[path = "../../mtrack-core/src/songs/file_kind.rs"]
mod file_kind;

// What the web UI reads from the player (`src/webui/wire`), whose
// TypeScript types are generated here and nowhere else.

/// The Bluetooth pairing's payloads.
#[path = "../../../src/webui/wire/bluetooth.rs"]
pub mod wire_bluetooth;
/// The config API's payloads.
#[path = "../../../src/webui/wire/config.rs"]
pub mod wire_config;
/// The devices API's payloads.
#[path = "../../../src/webui/wire/devices.rs"]
pub mod wire_devices;
/// The fixture test's payloads.
#[path = "../../../src/webui/wire/fixture_test.rs"]
pub mod wire_fixture_test;
/// The fixture type, GDTF and venue listing payloads.
#[path = "../../../src/webui/wire/fixture_types.rs"]
pub mod wire_fixture_types;
/// The websocket's messages.
#[path = "../../../src/webui/wire/messages.rs"]
pub mod wire_messages;
/// The MVR import and export payloads.
#[path = "../../../src/webui/wire/mvr.rs"]
pub mod wire_mvr;
/// The playlist API's payloads.
#[path = "../../../src/webui/wire/playlists.rs"]
pub mod wire_playlists;
/// A song's shows evaluated offline (the 3D view's Preview mode).
#[path = "../../../src/webui/wire/preview.rs"]
pub mod wire_preview;
/// The lighting readiness facts.
#[path = "../../mtrack-core/src/lighting/readiness/report.rs"]
pub mod wire_readiness;
/// The songs API's payloads.
#[path = "../../../src/webui/wire/songs.rs"]
pub mod wire_songs;
/// The status API's payloads.
#[path = "../../../src/webui/wire/status.rs"]
pub mod wire_status;
/// The venue API's payloads.
#[path = "../../../src/webui/wire/venue.rs"]
pub mod wire_venue;

// The player's module paths the included sources name each other by
// (`crate::audio::beat_grid`, `crate::config::Section`, …), so each
// compiles as it is.
pub mod audio {
    pub use crate::audio_format as format;
    pub use crate::{beat_grid, guessed_tempo, output_status, track_gains};
    pub use format::SampleFormat;
}

pub mod dmx {
    pub mod engine {
        pub use crate::ambient_mode::AmbientMode;
    }
}

pub mod player {
    pub use crate::hardware_status::*;
    pub use crate::play_declined::*;
}

pub mod playlist {
    pub use crate::ambient_source::AmbientSource;
}

pub mod state {
    pub use crate::pose::PoseSnapshot;
}

pub mod songs {
    pub use crate::file_kind::{
        AUDIO_EXTENSIONS, FileKind, LIGHTING_EXTENSIONS, MIDI_EXTENSIONS, YAML_EXTENSIONS,
        extension_of, has_exact_extension, has_extension, is_yaml_config,
    };
}

pub mod webui {
    pub mod wire {
        pub use crate::wire_messages as messages;
        pub use crate::wire_songs as songs;
    }
}

/// What the included modules' own unit tests reach for in the player
/// (`crate::util::to_yaml_string`). Those tests are never run here (`[lib]
/// test = false`), but `cargo clippy --all-targets` still compiles them, so
/// the name has to resolve: JSON is YAML enough for a compile.
#[cfg(test)]
mod util {
    pub fn to_yaml_string<T: serde::Serialize>(
        value: &T,
    ) -> Result<String, Box<dyn std::error::Error>> {
        Ok(serde_json::to_string(value)?)
    }
}

use std::path::Path;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsError, JsValue};

pub use beat_grid::BeatGrid;
use lighting::parser::Sources;
pub use lighting::parser::document::{
    CueEffect, Document, DocumentResult, EffectParams, SequenceRef, TempoSection,
};
pub use lighting::parser::edit::{EffectEdit, EffectView};
pub use lighting::parser::layout::Layout;
pub use lighting::parser::palette_edit::{PaletteEdit, PaletteEditResult};
pub use metronome_config::{MetronomeConfig, Subdivision};
pub use patch::{PatchOverlap, PatchOverrun, PatchSpan};
use tempo::TempoMap;
pub use tempo_config::{TempoConfig, TransitionConfig};

/// Reads a value the page handed over. One that is not what its type says
/// (a measure of 1.5 or -1, a bpm that is not a number, a list where an
/// object should be) is an error here, never a trap: the export answers
/// `None`, or [`tempo_validate`] says the value is not a tempo config.
fn read<T: DeserializeOwned>(value: JsValue) -> Option<T> {
    serde_wasm_bindgen::from_value(value).ok()
}

/// Hands a value back to the page. It is serialized here, inside the
/// export, not in wasm-bindgen's conversion of the return value: that
/// conversion cannot fail, so a value that would not serialize could only
/// throw past the wasm frames, skipping their destructors and leaking
/// whatever was alive. An export answering `Option` answers
/// `None` for it, as [`read`] does for a value that will not deserialize.
fn give<T: Tsify + Serialize>(value: &T) -> Option<Ts<T>> {
    Ts::from_rust(value).ok()
}

/// [`give`] for an export that always has an answer: a value that would
/// not serialize is thrown to the page as an error once the export has
/// returned, with nothing left behind in the wasm heap.
fn give_or_throw<T: Tsify + Serialize>(value: &T) -> Result<Ts<T>, JsError> {
    Ts::from_rust(value).map_err(|e| JsError::new(&e.to_string()))
}

/// The magnitudes past which a question is refused rather than asked: no
/// song is longer than [`bounds::MAX_SECS`] (about 31 years), has more than
/// [`bounds::MAX_MEASURES`] bars, or counts beats past [`bounds::MAX_BEAT`];
/// a `tempo:` block's start, measures, beats and transition lengths are
/// held to the same. Past them the player's own functions would walk bar
/// by bar for minutes, or turn a time into a `Duration` that cannot hold
/// it, so the answer is `None` (or the verdict) before they are reached.
pub mod bounds {
    pub const MAX_SECS: f64 = 1.0e9;
    pub const MAX_MEASURES: u32 = 1_000_000;
    pub const MAX_BEAT: f64 = 1.0e6;
    /// The most beats an accent pattern is asked for at once.
    pub const MAX_PATTERN_BEATS: u32 = 64;

    pub fn secs(secs: f64) -> bool {
        secs.is_finite() && secs.abs() <= MAX_SECS
    }

    /// `ms` milliseconds as a time on a song: `None` for a negative one or
    /// one past [`MAX_SECS`].
    pub fn at_ms(ms: f64) -> Option<std::time::Duration> {
        (ms >= 0.0 && secs(ms / 1000.0)).then(|| std::time::Duration::from_secs_f64(ms / 1000.0))
    }

    pub fn beat(beat: f64) -> bool {
        beat.is_finite() && beat.abs() <= MAX_BEAT
    }

    /// Why a tempo config is beyond any song, or `None` when it is within
    /// bounds (which says nothing about whether it makes a map).
    ///
    /// Not the player's validity rule (`tempo::check_bpm` and the rest,
    /// which `TempoConfig::to_tempo_map` walks the fields with), and
    /// deliberately its own walk: it holds other fields (the start, a
    /// change's measure and beat, which the player takes at any size) to
    /// magnitudes, in its own words, and must refuse before
    /// `to_tempo_map` is reached, as past these bounds the player's
    /// functions would walk bar by bar for minutes.
    pub fn tempo_config(config: &crate::TempoConfig) -> Option<String> {
        if let Some(start) = config.start
            && !secs(start)
        {
            return Some(format!("tempo start {start:e} is beyond any song"));
        }
        for change in &config.changes {
            if change.measure > MAX_MEASURES {
                return Some(format!(
                    "tempo change at measure {} is beyond any song",
                    change.measure
                ));
            }
            if change.beat.is_some_and(|b| !beat(b)) {
                return Some(format!(
                    "tempo change at measure {} has a beat beyond any bar",
                    change.measure
                ));
            }
            let length = match change.transition {
                Some(crate::tempo_config::TransitionConfig::Beats(n))
                | Some(crate::tempo_config::TransitionConfig::Measures(n)) => n,
                None => 0.0,
            };
            if !beat(length) {
                return Some(format!(
                    "tempo change at measure {} has a transition beyond any song",
                    change.measure
                ));
            }
        }
        None
    }

    /// Whether a grid's times are all within bounds.
    pub fn grid(grid: &crate::BeatGrid) -> bool {
        grid.beats.iter().all(|b| secs(*b))
    }
}

type BeatGridJs = <BeatGrid as Tsify>::JsType;
type GridQueryJs = <GridQuery as Tsify>::JsType;
type TempoSourceJs = <TempoSource as Tsify>::JsType;
type TempoQueryJs = <TempoQuery as Tsify>::JsType;
type TempoConfigJs = <TempoConfig as Tsify>::JsType;
type MetronomeConfigJs = <MetronomeConfig as Tsify>::JsType;
type PatchSpanJs = <PatchSpan as Tsify>::JsType;
type PatchSpansJs = <PatchSpans as Tsify>::JsType;
type LayoutRequestJs = <LayoutRequest as Tsify>::JsType;
type PassEndsJs = <PassEnds as Tsify>::JsType;
type DocumentJs = <Document as Tsify>::JsType;
type TempoSectionJs = <TempoSection as Tsify>::JsType;
type CueEffectJs = <CueEffect as Tsify>::JsType;
type EffectParamsJs = <EffectParams as Tsify>::JsType;
type EffectEditJs = <EffectEdit as Tsify>::JsType;
type PaletteEditJs = <PaletteEdit as Tsify>::JsType;
type SequenceRefJs = <SequenceRef as Tsify>::JsType;
type ChannelValuesJs = <ChannelValues as Tsify>::JsType;
type TripleJs = <Triple as Tsify>::JsType;
type PlacedListJs = <PlacedList as Tsify>::JsType;
type AimedListJs = <AimedList as Tsify>::JsType;
type VenueRowsJs = <VenueRows as Tsify>::JsType;
type ChannelRowsJs = <ChannelRows as Tsify>::JsType;
type ClaveKindJs = <metronome_config::ClaveKind as Tsify>::JsType;

// ── Beat grid ───────────────────────────────────────────────────────────────

/// How a position snaps to a beat: to the nearest `step` of a beat (1 for
/// whole beats, 0.5 for halves), rolling into the next measure when the
/// rounding leaves this one -- or, `within_bar`, staying at the highest
/// step this measure holds (`BeatGrid::snap`).
#[derive(Deserialize, Tsify, Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub step: f64,
    #[serde(default)]
    #[tsify(optional)]
    pub within_bar: bool,
}

/// A question to a beat grid: where a position is, or what position a time
/// is at; either snapped to a beat on request.
#[derive(Deserialize, Tsify, Clone, Copy, Debug, PartialEq)]
#[serde(untagged)]
pub enum GridQuery {
    /// A measure (1-based; 0 the count-in before bar 1) and a possibly
    /// fractional beat (1-based).
    Position {
        measure: u32,
        beat: f64,
        #[serde(default)]
        #[tsify(optional)]
        snap: Option<Snap>,
    },
    /// A time in seconds: its fractional position, or snapped.
    Time {
        secs: f64,
        #[serde(default)]
        #[tsify(optional)]
        snap: Option<Snap>,
    },
}

/// A position on a beat grid, with everything the UI asks about it.
#[derive(Serialize, Tsify, Clone, Copy, Debug, PartialEq)]
pub struct GridPosition {
    /// The measure, 1-based; 0 for the count-in before bar 1, whose clicks
    /// the click track plays but no section or marker can name.
    pub measure: u32,
    /// The beat within the measure (click within the count-in), 1-based;
    /// fractional for a time query without `snap`.
    pub beat: f64,
    /// The time of the position in seconds.
    pub secs: f64,
    /// How many beats the measure holds (clicks, for the count-in).
    pub beats_in_measure: u32,
    /// The index into `beats` of the whole beat the position is on (the one
    /// a fractional beat is counted from): what the accent levels the
    /// backend sends are indexed by.
    pub beat_index: u32,
}

impl GridQuery {
    /// The grid's answer, by `BeatGrid::point`, `position_at`, `snap`,
    /// `time_of` and `beats_in`; `None` for a position the grid does not
    /// hold (off its end, past its measure's last beat) or a question
    /// beyond [`bounds`].
    pub fn answer(&self, grid: &BeatGrid) -> Option<GridPosition> {
        if !bounds::grid(grid) {
            return None;
        }
        let in_bounds = |snap: Option<Snap>| {
            snap.is_none_or(|s| s.step.is_finite() && s.step > 0.0 && s.step <= bounds::MAX_BEAT)
        };
        let point = match *self {
            GridQuery::Position {
                measure,
                beat,
                snap,
            } => {
                if measure > bounds::MAX_MEASURES || !bounds::beat(beat) || !in_bounds(snap) {
                    return None;
                }
                match snap {
                    None => grid.point(measure as usize, beat)?,
                    Some(snap) => grid.snap(measure as usize, beat, snap.step, snap.within_bar)?,
                }
            }
            GridQuery::Time { secs, snap } => {
                if !bounds::secs(secs) || !in_bounds(snap) {
                    return None;
                }
                match snap {
                    None => grid.position_at(secs)?,
                    Some(snap) => grid.snapped_position_at(secs, snap.step, snap.within_bar)?,
                }
            }
        };
        Some(GridPosition {
            measure: u32::try_from(point.measure).ok()?,
            beat: point.beat,
            secs: grid.time_of(&point)?,
            beats_in_measure: u32::try_from(grid.beats_in(point.measure)?).ok()?,
            beat_index: u32::try_from(point.index).ok()?,
        })
    }
}

/// [`GridQuery::answer`], for the web UI.
#[wasm_bindgen]
pub fn grid_query(grid: BeatGridJs, query: GridQueryJs) -> Option<Ts<GridPosition>> {
    let grid: BeatGrid = read(JsValue::from(grid))?;
    let query: GridQuery = read(JsValue::from(query))?;
    give(&query.answer(&grid)?)
}

// ── Tempo map ───────────────────────────────────────────────────────────────

/// Where a tempo map comes from: a song's `tempo:` block, the beat grid
/// of a song without one (`BeatGrid::to_tempo_map`, the map the player
/// cues such a song's light show against), or a light show's `tempo {}`
/// block as DSL text (the last file-level block, as the parser takes it).
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum TempoSource {
    /// The song's `tempo:` block.
    Config { config: TempoConfig },
    /// The song's beat grid, from click analysis.
    Grid { grid: BeatGrid },
    /// A light show's `tempo { }` block, as written.
    Dsl { dsl: String },
}

impl TempoSource {
    /// The tempo map the source makes, or why it makes none -- including a
    /// source beyond [`bounds`], which is never handed to the player.
    pub fn to_tempo_map(&self) -> Result<TempoMap, String> {
        match self {
            TempoSource::Config { config } => match bounds::tempo_config(config) {
                Some(beyond) => Err(beyond),
                None => config.to_tempo_map(),
            },
            TempoSource::Grid { grid } => {
                if !bounds::grid(grid) {
                    return Err("the beat grid's times are beyond any song".to_string());
                }
                grid.to_tempo_map()
                    .ok_or_else(|| "the beat grid holds no complete measure".to_string())
            }
            TempoSource::Dsl { dsl } => lighting::parser::file_items(dsl, None)
                .map_err(|e| e.to_string())?
                .tempo_map
                .ok_or_else(|| "the source has no tempo block".to_string()),
        }
    }
}

/// A question to a tempo map: what is at a time, where a position is, or
/// where a duration written as the DSL writes one ends.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
#[serde(untagged)]
pub enum TempoQuery {
    /// A time in milliseconds of song time.
    Time { ms: f64 },
    /// A measure (1-based) and a possibly fractional beat (1-based, in the
    /// map's quarter-note units).
    Position { measure: u32, beat: f64 },
    /// Where a duration written as an effect's is (`2beats`, `1measure`,
    /// `500ms`, `1.5s`, a bare number of seconds) ends from a time, as the
    /// parser reads it there (`parse_duration_string`): through the tempo
    /// changes and ramps it runs over.
    Span { from_ms: f64, duration: String },
}

/// A point on a tempo map: its time, its position, and the tempo and
/// signatures in force there.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
pub struct TempoPoint {
    /// Song time in milliseconds.
    pub ms: f64,
    /// The measure, 1-based.
    pub measure: u32,
    /// The beat within the measure, 1-based.
    pub beat: f64,
    /// The position as reports show it: `@3/1.00`.
    pub label: String,
    /// The tempo at that time, in quarter-note beats per minute: inside a
    /// gradual transition, the ramp's value there.
    pub bpm: f64,
    /// The time signature of the bar the point is in, as `[numerator,
    /// denominator]`: what the beat grid counts the bar in. A change
    /// anchored mid-bar governs from the next bar.
    pub sig: (u32, u32),
    /// The time signature the changes up to and including this point have
    /// set: for a marker that changes the metre mid-bar, the metre it sets
    /// (what its accent pads are for), where `sig` is still the bar's.
    pub sig_set: (u32, u32),
}

impl TempoQuery {
    /// The map's answer, by the player's `TempoMap`; `None` when the source
    /// makes no tempo map (see [`tempo_validate`]), the position lies
    /// before measure 1, or the question is beyond [`bounds`]. With no
    /// source at all, only a span in seconds or milliseconds has an answer,
    /// and its bar, beat and tempo are those of a bare clock (bar 1 at 0,
    /// the default tempo and metre).
    pub fn answer(&self, source: Option<&TempoSource>) -> Option<TempoPoint> {
        let map = match source {
            Some(source) => Some(source.to_tempo_map().ok()?),
            None => None,
        };
        let (at, measure, beat, label, sig) = match self {
            TempoQuery::Time { ms } => {
                let map = map.as_ref()?;
                let at = bounds::at_ms(*ms)?;
                let (measure, beat) = map.time_to_measure_beat(at);
                let sig = map.time_signature_at_time(at, 0.0);
                (at, measure, beat, map.position_label(at), sig)
            }
            TempoQuery::Position { measure, beat } => {
                let map = map.as_ref()?;
                if *measure > bounds::MAX_MEASURES || !bounds::beat(*beat) {
                    return None;
                }
                let at = map.measure_to_time_with_offset(*measure, *beat, 0, 0.0)?;
                // The bar the point is in, by its time: a beat past its
                // measure's last (beat 5 of a 4/4 bar) is in the next bar.
                let sig = map.time_signature_at_time(at, 0.0);
                (
                    at,
                    *measure,
                    *beat,
                    tempo::position_label_for(*measure, *beat),
                    sig,
                )
            }
            TempoQuery::Span { from_ms, duration } => {
                let from = bounds::at_ms(*from_ms)?;
                let length =
                    lighting::parser::utils::parse_duration_string(duration, &map, Some(from), 0.0)
                        .ok()?;
                let at = from.saturating_add(length);
                let Some(map) = map.as_ref() else {
                    return Some(TempoPoint::on_a_bare_clock(at));
                };
                let (measure, beat) = map.time_to_measure_beat(at);
                let sig = map.time_signature_at_time(at, 0.0);
                (at, measure, beat, map.position_label(at), sig)
            }
        };
        let map = map.as_ref()?;
        let sig_set = map.time_signature_set_at(at);
        Some(TempoPoint {
            ms: at.as_secs_f64() * 1000.0,
            measure,
            beat,
            label,
            bpm: map.bpm_at_time(at, 0.0),
            sig: (sig.numerator, sig.denominator),
            sig_set: (sig_set.numerator, sig_set.denominator),
        })
    }
}

impl TempoPoint {
    /// A time with no tempo map to place it on: a span in seconds ends
    /// here, on a bare clock at the default tempo and metre.
    fn on_a_bare_clock(at: Duration) -> TempoPoint {
        let sig = tempo::DEFAULT_TIME_SIGNATURE;
        TempoPoint {
            ms: at.as_secs_f64() * 1000.0,
            measure: 1,
            beat: 1.0,
            label: tempo::position_label_for(1, 1.0),
            bpm: tempo::DEFAULT_BPM,
            sig: (sig.numerator, sig.denominator),
            sig_set: (sig.numerator, sig.denominator),
        }
    }
}

/// [`TempoQuery::answer`], for the web UI. `source` may be `null` for a
/// show with no tempo at all, whose spans are in seconds alone.
#[wasm_bindgen]
pub fn tempo_query(source: Option<TempoSourceJs>, query: TempoQueryJs) -> Option<Ts<TempoPoint>> {
    let source: Option<TempoSource> = match source {
        Some(source) => Some(read(JsValue::from(source))?),
        None => None,
    };
    let query: TempoQuery = read(JsValue::from(query))?;
    give(&query.answer(source.as_ref())?)
}

/// The distance between two times on a tempo map: `mtrack-core`'s
/// (`lighting/lengths.rs`, compiled here as it is).
pub use lighting::lengths::TempoDistance;

/// Why a tempo config cannot be saved (`TempoConfig::validate`, the verdict
/// a save gets; a value beyond [`bounds`] or not a tempo config at all is
/// said so), or `None` when it can.
#[wasm_bindgen]
pub fn tempo_validate(config: TempoConfigJs) -> Option<String> {
    match read::<TempoConfig>(JsValue::from(config)) {
        Some(config) => bounds::tempo_config(&config).or_else(|| config.validate().err()),
        None => Some("not a tempo config".to_string()),
    }
}

/// A tempo config put in the order a save requires, and how many changes
/// that cost.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
pub struct NormalizedTempo {
    /// The config with its changes in bar order and each position held
    /// once.
    pub config: TempoConfig,
    /// How many changes were dropped for repeating another's position.
    pub duplicates: u32,
}

/// `TempoConfig::normalized`, for the web UI: the changes in the order
/// `to_tempo_map` requires, the last change at a position winning. `None`
/// for a value that is not a tempo config.
#[wasm_bindgen]
pub fn tempo_normalize(config: TempoConfigJs) -> Option<Ts<NormalizedTempo>> {
    let config: TempoConfig = read(JsValue::from(config))?;
    let (config, duplicates) = config.normalized();
    give(&NormalizedTempo {
        config,
        duplicates: u32::try_from(duplicates).ok()?,
    })
}

/// A time signature as `[numerator, denominator]`.
#[derive(Serialize, Tsify, Clone, Copy, Debug, PartialEq)]
#[serde(transparent)]
pub struct Signature(pub (u32, u32));

/// A `4/4`-style string as `[numerator, denominator]`, by the rule a song's
/// `tempo:` block parses it (`parse_time_signature`); `None` when it is not
/// a signature the player accepts, or not a string.
#[wasm_bindgen]
pub fn signature_parse(raw: Option<String>) -> Option<Ts<Signature>> {
    give(&parse_signature(raw)?)
}

/// What [`signature_parse`] answers, before it is handed to the page.
pub fn parse_signature(raw: Option<String>) -> Option<Signature> {
    tempo_config::parse_time_signature(&raw?)
        .ok()
        .map(|sig| Signature((sig.numerator, sig.denominator)))
}

// ── Light shows ─────────────────────────────────────────────────────────────

/// A `.light` file to lay out, with everything the parser would read off
/// the disk for it: the sources of the files it includes (fetched by the
/// UI), and the song's tempo map for a file with no tempo block.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
pub struct LayoutRequest {
    pub source: String,
    /// The file's path (as the lighting API names it), which its
    /// `include`s resolve against; `None` for a draft that is no file yet.
    #[serde(default)]
    #[tsify(optional)]
    pub path: Option<String>,
    /// The song's tempo map, for a file with no `tempo` block.
    #[serde(default)]
    #[tsify(optional)]
    pub song_tempo: Option<TempoSource>,
    /// The player's lighting layers, bottom to top, which the file's
    /// `layer:`s are checked against; the defaults when left out.
    #[serde(default)]
    #[tsify(optional)]
    pub layers: Option<Vec<String>>,
    /// The included files, by the path [`Document`]'s `includes` resolved
    /// them to.
    #[serde(default)]
    pub includes: Vec<IncludeSource>,
    /// How far the timeline reaches at least: the song's length.
    pub until_ms: f64,
}

/// An included file as the UI fetched it, or why it could not.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
pub struct IncludeSource {
    pub path: String,
    #[serde(default)]
    #[tsify(optional)]
    pub source: Option<String>,
    /// Why the file could not be fetched; the include that names it
    /// reports as the player would, with this where the player has the
    /// file system's reason.
    #[serde(default)]
    #[tsify(optional)]
    pub error: Option<String>,
}

impl LayoutRequest {
    /// The layout, by the player's own parse of the file
    /// (`parser::layout::layout`).
    pub fn answer(&self) -> Layout {
        let mut sources = Sources::none();
        for include in &self.includes {
            match (&include.source, &include.error) {
                (Some(source), _) => sources.add(&include.path, source.clone()),
                (None, Some(error)) => sources.add_missing(&include.path, error.clone()),
                (None, None) => {}
            }
        }
        let external = match self.song_tempo.as_ref().map(TempoSource::to_tempo_map) {
            Some(Ok(map)) => Some(map),
            Some(Err(error)) => {
                return Layout {
                    error: Some(format!("the song's tempo makes no tempo map: {error}")),
                    ..Layout::default()
                };
            }
            None => None,
        };
        let until = bounds::at_ms(self.until_ms).unwrap_or(Duration::ZERO);
        let layers = match self.layers.clone().map(lighting::effects::LayerSet::new) {
            Some(Ok(layers)) => layers,
            Some(Err(error)) => {
                return Layout {
                    error: Some(format!("the player's layers are not a set: {error}")),
                    ..Layout::default()
                };
            }
            None => lighting::effects::LayerSet::default(),
        };
        lighting::parser::layout::layout(
            &layers,
            &self.source,
            self.path.as_deref().map(Path::new),
            external.as_ref(),
            &sources,
            until,
        )
    }
}

/// [`LayoutRequest::answer`], for the web UI: a request that is not one
/// (no source) lays out as an error.
#[wasm_bindgen]
pub fn layout(request: LayoutRequestJs) -> Result<Ts<Layout>, JsError> {
    give_or_throw(&match read::<LayoutRequest>(JsValue::from(request)) {
        Some(request) => request.answer(),
        None => Layout {
            error: Some("the layout request is not one".to_string()),
            ..Layout::default()
        },
    })
}

/// A `.light` file as written (`parser::document::document`): the editing
/// model, read off the one grammar. `path` is the file's path, which its
/// `include`s resolve against.
#[wasm_bindgen]
pub fn document(source: &str, path: Option<String>) -> Result<Ts<DocumentResult>, JsError> {
    give_or_throw(&lighting::parser::document::document(
        source,
        path.as_deref().map(Path::new),
    ))
}

/// The document written back as DSL text (`writer::write`): what a save
/// writes and what the layout reads. `None` for a value that is not a
/// document, or one holding a number that is none (NaN, an infinity).
#[wasm_bindgen]
pub fn document_write(document: DocumentJs) -> Option<String> {
    let document: Document = read(JsValue::from(document))?;
    // A number the grammar has no spelling for is refused, never written.
    document
        .numbers_finite()
        .then(|| lighting::parser::writer::write(&document))
}

/// The document, an edit of the file `source` (empty for a new file),
/// written over it (`writer::write_over`): what a save writes, so the file
/// keeps its own layout wherever the edit did not reach. `path` is the
/// file's, as [`document`] takes it. `None` as for [`document_write`].
#[wasm_bindgen]
pub fn document_write_over(
    source: &str,
    path: Option<String>,
    document: DocumentJs,
) -> Option<String> {
    let document: Document = read(JsValue::from(document))?;
    document.numbers_finite().then(|| {
        lighting::parser::writer::write_over(source, path.as_deref().map(Path::new), &document)
    })
}

/// A `tempo { }` block alone, written as [`document_write`] writes it
/// (`writer::write_tempo`): the `{ dsl }` tempo source of a show whose
/// block is being edited. `None` for a value that is not a tempo block.
#[wasm_bindgen]
pub fn tempo_write(tempo: TempoSectionJs) -> Option<String> {
    let tempo: TempoSection = read(JsValue::from(tempo))?;
    tempo
        .numbers_finite()
        .then(|| lighting::parser::writer::write_tempo(&tempo))
}

/// An effect line with a form's edit made (`CueEffect::edited`): the
/// value written as the grammar wants it, only the edited text changed,
/// a removed parameter's comments kept in place. `None` for a value that
/// is not an effect or an edit.
#[wasm_bindgen]
pub fn effect_edit(effect: CueEffectJs, edit: EffectEditJs) -> Option<Ts<CueEffect>> {
    let effect: CueEffect = read(JsValue::from(effect))?;
    let edit: EffectEdit = read(JsValue::from(edit))?;
    give(&effect.edited(&edit))
}

/// A file's palette with an edit made (`Document::palette_edited`): a slot
/// added, recoloured, renamed (every reference to it in the file with it)
/// or removed (refused, with the uses listed, while something refers to
/// it). A value that is not a document or an edit is refused as `unknown`.
#[wasm_bindgen]
pub fn palette_edit(
    document: DocumentJs,
    edit: PaletteEditJs,
) -> Result<Ts<PaletteEditResult>, JsError> {
    let refused = |slot: &str| PaletteEditResult {
        document: None,
        error: Some(lighting::parser::palette_edit::PaletteEditError {
            code: lighting::parser::palette_edit::PaletteEditCode::Unknown,
            slot: slot.to_string(),
            uses: Vec::new(),
        }),
    };
    let Some(document) = read::<Document>(JsValue::from(document)) else {
        return give_or_throw(&refused(""));
    };
    let Some(edit) = read::<PaletteEdit>(JsValue::from(edit)) else {
        return give_or_throw(&refused(""));
    };
    give_or_throw(&document.palette_edited(&edit))
}

/// An effect's parameters as its form shows them (`EffectParams::view`).
#[wasm_bindgen]
pub fn effect_view(effect: EffectParamsJs) -> Option<Ts<EffectView>> {
    let effect: EffectParams = read(JsValue::from(effect))?;
    give(&effect.view())
}

/// The words an effect line's form offers (`edit::vocabulary`), its layers
/// those the player has (`layers`, bottom to top); the defaults when left
/// out or not a set.
#[wasm_bindgen]
pub fn vocabulary(
    layers: Option<Vec<String>>,
) -> Result<Ts<lighting::parser::edit::Vocabulary>, JsError> {
    let layers = layers
        .and_then(|names| lighting::effects::LayerSet::new(names).ok())
        .unwrap_or_default();
    give_or_throw(&lighting::parser::edit::vocabulary(&layers))
}

/// A colour as the parser reads it (`#rrggbb`, `rgb(r, g, b)`, `cmy(...)`, `cmyk(...)` or a name,
/// quoted or not), as `#rrggbb`; `None` for text that is no colour.
#[wasm_bindgen]
pub fn color_hex(text: &str) -> Option<String> {
    let c = lighting::parser::utils::parse_color_string(text)?;
    Some(format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b))
}

/// A slot of a song's palette as it plays ([`palette_resolve`]): its colour
/// as `#rrggbb`, and where that came from.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
pub struct PlayedSlot {
    pub name: String,
    pub color: String,
    pub source: lighting::parser::ColorSource,
}

/// A song's palette as it plays with an entry over it ([`palette_resolve`]).
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
pub struct PlayedPalette {
    /// In the order the song's shows declare them.
    pub slots: Vec<PlayedSlot>,
    /// Override slots (the song's and the entry's) no show declares.
    pub unknown: Vec<String>,
}

type SongPaletteJs = <wire_songs::SongPalette as Tsify>::JsType;

/// `palette` (a song's declared slots and its own overrides) as a play of
/// it settles it with the playlist entry's overrides `entry` (slot to
/// colour text) laid over it, by the player's rule
/// (`parser::resolve_palette`). Colour text that is no colour colours
/// nothing (the player refuses it at load; only an edit in progress holds
/// it), but still names its slot.
#[wasm_bindgen]
pub fn palette_resolve(palette: SongPaletteJs, entry: JsValue) -> Option<Ts<PlayedPalette>> {
    let palette = read::<wire_songs::SongPalette>(JsValue::from(palette))?;
    let entry = read::<std::collections::BTreeMap<String, String>>(entry).unwrap_or_default();
    let colors = |texts: &mut dyn Iterator<Item = (&String, &String)>| {
        texts
            .filter_map(|(slot, text)| {
                Some((slot.clone(), lighting::parser::parse_override(text)?))
            })
            .collect::<std::collections::HashMap<_, _>>()
    };
    let declared: lighting::parser::Palette = palette
        .slots
        .iter()
        .filter_map(|slot| {
            Some((
                slot.name.clone(),
                lighting::parser::utils::parse_color_string(&slot.color)?,
            ))
        })
        .collect();
    let song = colors(&mut palette.overrides.iter());
    let entry_colors = colors(&mut entry.iter());
    let (slots, _) = lighting::parser::resolve_palette(&declared, &song, Some(&entry_colors));
    // Every override named, a colour or not yet one (an edit in progress),
    // by the player's rule for an override that names no slot.
    let unknown =
        lighting::parser::undeclared_slots(&declared, palette.overrides.keys().chain(entry.keys()));
    give(&PlayedPalette {
        slots: slots
            .into_iter()
            .map(|slot| PlayedSlot {
                name: slot.name,
                color: format!(
                    "#{:02x}{:02x}{:02x}",
                    slot.color.r, slot.color.g, slot.color.b
                ),
                source: slot.source,
            })
            .collect(),
        unknown,
    })
}

/// A text value as the DSL writes it (`edit::quoted`): in quotes, unless it
/// is a `$param` or a `palette.slot`, which stay bare.
#[wasm_bindgen]
pub fn quote_value(text: &str) -> String {
    lighting::parser::edit::quoted(text)
}

/// A written text value without its quotes (`utils::unquoted`).
#[wasm_bindgen]
pub fn unquote_value(text: &str) -> String {
    lighting::parser::utils::unquoted(text.trim()).to_string()
}

/// The name a fixture type's DSL declares (`edit::declared_fixture_type`):
/// what the file is keyed on.
#[wasm_bindgen]
pub fn fixture_type_name(source: &str) -> Option<String> {
    lighting::parser::edit::declared_fixture_type(source)
}

/// The effect a click on a timeline lane adds (`edit::new_effect`).
#[wasm_bindgen]
pub fn effect_new(layer: Option<String>, by_bars: bool) -> Result<Ts<CueEffect>, JsError> {
    give_or_throw(&lighting::parser::edit::new_effect(
        layer.as_deref(),
        by_bars,
    ))
}

/// A sequence reference set to play `count` passes, as its block dragged
/// to a length says (`SequenceRef::with_loop_count`).
#[wasm_bindgen]
pub fn reference_loop(reference: SequenceRefJs, count: f64) -> Option<Ts<SequenceRef>> {
    let reference: SequenceRef = read(JsValue::from(reference))?;
    give(&reference.with_loop_count(count)?)
}

/// The duration an effect dragged to `ms` long from `at_ms` is written as:
/// `mtrack-core`'s [`lighting::lengths::length_name`] on `source`'s map.
pub fn length_name(source: Option<&TempoSource>, at_ms: f64, ms: f64) -> String {
    let map = source.and_then(|s| s.to_tempo_map().ok());
    lighting::lengths::length_name(map.as_ref(), at_ms, ms)
}

/// [`length_name`], for the web UI.
#[wasm_bindgen]
pub fn duration_text(source: Option<TempoSourceJs>, at_ms: f64, ms: f64) -> String {
    let source = source.and_then(|s| read::<TempoSource>(JsValue::from(s)));
    length_name(source.as_ref(), at_ms, ms)
}

/// A length dragged from `at_ms`, snapped to whole measures or beats:
/// `mtrack-core`'s [`lighting::lengths::snapped_length`] on `source`'s map.
/// `None` when the source makes no tempo map or a time is not one.
pub fn snapped_length(
    source: &TempoSource,
    at_ms: f64,
    duration_ms: f64,
    step: Option<f64>,
) -> Option<f64> {
    let map = source.to_tempo_map().ok()?;
    lighting::lengths::snapped_length(&map, at_ms, duration_ms, step)
}

/// [`snapped_length`], for the web UI.
#[wasm_bindgen]
pub fn duration_snap(
    source: TempoSourceJs,
    at_ms: f64,
    duration_ms: f64,
    step: Option<f64>,
) -> Option<f64> {
    let source = read::<TempoSource>(JsValue::from(source))?;
    snapped_length(&source, at_ms, duration_ms, step)
}

/// A song's `tempo:` as a light show's `tempo { }` block
/// (`TempoConfig::to_section`), which times a show as the song's tempo
/// does: what the editor offers when a show takes the song's tempo, or a
/// guess, as its own. `None` for a value that is not a `tempo:` block.
#[wasm_bindgen]
pub fn tempo_section(config: TempoConfigJs) -> Option<Ts<TempoSection>> {
    give(&read::<TempoConfig>(JsValue::from(config))?.to_section())
}

/// A light show's `transition:` value as a song tempo change's
/// transition, as the player reads it (`document::transition`); `None`
/// for `snap` and for text that is not a transition.
#[wasm_bindgen]
pub fn transition_read(text: &str) -> Option<Ts<TransitionConfig>> {
    use tempo::TempoTransition;
    give(&match lighting::parser::document::transition(text)? {
        TempoTransition::Snap => return None,
        TempoTransition::Beats(n, _) => TransitionConfig::Beats(n),
        TempoTransition::Measures(n, _) => TransitionConfig::Measures(n),
    })
}

/// `value` in `from` (`s` or `ms`) written in `to` instead, the same time
/// as the player reads it (`document::time_in`): what a tempo block's
/// start becomes when its unit is switched.
#[wasm_bindgen]
pub fn time_in(value: f64, from: &str, to: &str) -> Option<f64> {
    lighting::parser::document::time_in(value, from, to)
}

/// A sequence reference's `PassLayout::pass_ends`, as the page hands them
/// back.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct PassEnds(pub Vec<f64>);

/// How many whole passes of a sequence reference fit before `until_ms`,
/// from its layout's `pass_ends` (laid by the player to the end of the
/// timeline): the count its block dragged to end there stands for
/// (`layout::passes_by`). `None` for a value that is not a list of times.
#[wasm_bindgen]
pub fn passes_by(pass_ends: PassEndsJs, until_ms: f64) -> Option<u32> {
    let ends: PassEnds = read(JsValue::from(pass_ends))?;
    Some(lighting::parser::layout::passes_by(&ends.0, until_ms))
}

/// What a light show's tempo block says when it says nothing: the
/// player's default tempo and metre (`DEFAULT_BPM`,
/// `DEFAULT_TIME_SIGNATURE`): what the editor's new tempo block starts
/// at.
#[wasm_bindgen]
pub fn tempo_defaults() -> Result<Ts<wire_messages::PlaybackTempo>, JsError> {
    let sig = tempo::DEFAULT_TIME_SIGNATURE;
    give_or_throw(&wire_messages::PlaybackTempo {
        bpm: tempo::DEFAULT_BPM,
        time_signature: (sig.numerator, sig.denominator),
    })
}

/// Why `numerator`/`denominator` is not a light show's time signature, by
/// the parser's own rule (`tempo::SignatureRange::Light`), or nothing when
/// it is. Taken as the page's numbers, so a negative or fractional one is
/// refused by the parser rather than wrapped into a `u32` it takes.
#[wasm_bindgen]
pub fn light_signature_error(numerator: f64, denominator: f64) -> Option<String> {
    tempo::parse_signature_in(
        &format!("{numerator}/{denominator}"),
        tempo::SignatureRange::Light,
    )
    .err()
}

/// How far a MIDI file's beats may miss the click before the tempo editor
/// warns (`MIDI_ALIGNMENT_WARN_MS`).
#[wasm_bindgen]
pub fn midi_alignment_warn_ms() -> f64 {
    tempo::MIDI_ALIGNMENT_WARN_MS
}

/// The MIDI events a config can name, and each field's range: what the
/// trigger editor offers and bounds its inputs by.
#[wasm_bindgen]
pub fn midi_event_shapes() -> Result<Ts<config::MidiEventShapes>, JsError> {
    give_or_throw(&config::MidiEventShapes::new())
}

/// Ambient light's modes, in the order the dashboard offers them.
#[derive(Serialize, Tsify)]
#[serde(transparent)]
pub struct AmbientModes(pub Vec<dmx::engine::AmbientMode>);

/// Every ambient light mode: the dashboard's mode buttons.
#[wasm_bindgen]
pub fn ambient_modes() -> Result<Ts<AmbientModes>, JsError> {
    give_or_throw(&AmbientModes(dmx::engine::AmbientMode::ALL.to_vec()))
}

/// The values each of a config's choices takes: what the config editor's
/// selects offer.
#[wasm_bindgen]
pub fn config_choices() -> Result<Ts<config::ConfigChoices>, JsError> {
    give_or_throw(&config::ConfigChoices::default())
}

// ── Metronome ───────────────────────────────────────────────────────────────

/// Per-beat accent levels: 0 silent, 1 normal, 2 half, 3 accent.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct AccentPattern(pub Vec<u8>);

/// The accent pattern a measure (1-based) of `beats` beats plays, by
/// `MetronomeConfig::accent_pattern_at`: the rule the click renderer applies
/// bar by bar. `None` for a value that is not a metronome config, or a
/// measure or beat count beyond [`bounds`].
#[wasm_bindgen]
pub fn accent_pattern(
    metronome: MetronomeConfigJs,
    measure: u32,
    beats: u32,
) -> Option<Ts<AccentPattern>> {
    if measure > bounds::MAX_MEASURES || beats > bounds::MAX_PATTERN_BEATS {
        return None;
    }
    let metronome: MetronomeConfig = read(JsValue::from(metronome))?;
    give(&AccentPattern(
        metronome.accent_pattern_at(measure, beats as usize),
    ))
}

/// The subdivision a measure (1-based) plays, by
/// `MetronomeConfig::subdivision_at`: the base one, swapped by the last
/// change at or before the measure. `None` for a value that is not a
/// metronome config.
#[wasm_bindgen]
pub fn subdivision_at(metronome: MetronomeConfigJs, measure: u32) -> Option<Ts<Subdivision>> {
    if measure > bounds::MAX_MEASURES {
        return None;
    }
    let metronome: MetronomeConfig = read(JsValue::from(metronome))?;
    give(metronome.subdivision_at(measure).0)
}

/// The built-in synthesized click of each role
/// (`MetronomeSounds::builtin`): what a fresh sound override starts at.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct BuiltinSounds(pub metronome_config::MetronomeSounds);

/// [`BuiltinSounds`], for the web UI.
#[wasm_bindgen]
pub fn metronome_sounds() -> Result<Ts<BuiltinSounds>, JsError> {
    give_or_throw(&BuiltinSounds(metronome_config::MetronomeSounds::builtin()))
}

/// The extensions of the audio files the player reads as tracks, in any
/// case (`songs::AUDIO_EXTENSIONS`): what a file picker for audio accepts.
#[wasm_bindgen]
pub fn audio_extensions() -> Vec<String> {
    songs::AUDIO_EXTENSIONS
        .iter()
        .map(|ext| ext.to_string())
        .collect()
}

/// The extensions of the MIDI files the player finds in a song directory,
/// in any case (`songs::MIDI_EXTENSIONS`): what a file picker for MIDI
/// accepts.
#[wasm_bindgen]
pub fn midi_extensions() -> Vec<String> {
    songs::MIDI_EXTENSIONS
        .iter()
        .map(|ext| ext.to_string())
        .collect()
}

/// What the file `name` is to the player, by its extension in any case
/// (`songs::FileKind::of`). Never `directory`.
#[wasm_bindgen]
pub fn file_kind(name: &str) -> Result<Ts<songs::FileKind>, JsError> {
    give_or_throw(&songs::FileKind::of(std::path::Path::new(name)))
}

/// The samples of a synthesized click at `freq` Hz and `volume`, at
/// `sample_rate` (`synthesize_click`, the click the player renders): what
/// a click's preview plays. `None` for a rate past 384 kHz or a value that
/// is no number.
#[wasm_bindgen]
pub fn click_samples(freq: f64, volume: f64, sample_rate: u32) -> Option<Vec<f32>> {
    (freq.is_finite() && volume.is_finite() && (1..=384_000).contains(&sample_rate))
        .then(|| metronome_config::synthesize_click(freq, volume, sample_rate))
}

/// A clave's half-beat offsets in the first and second measure of its
/// cycle (`ClaveKind::half_beats`).
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
pub struct ClaveHalfBeats {
    pub first: Vec<u32>,
    pub second: Vec<u32>,
}

/// [`ClaveHalfBeats`] of a clave, for the web UI; `None` for a value that
/// is not a clave.
#[wasm_bindgen]
pub fn clave_half_beats(kind: ClaveKindJs) -> Option<Ts<ClaveHalfBeats>> {
    let (first, second) = read::<metronome_config::ClaveKind>(JsValue::from(kind))?.half_beats();
    let offsets = |hits: &[usize]| hits.iter().map(|&h| h as u32).collect();
    give(&ClaveHalfBeats {
        first: offsets(first),
        second: offsets(second),
    })
}

// ── Stage views ─────────────────────────────────────────────────────────────

/// A fixture's channel values as a stage view holds them; a channel left
/// `undefined` is not reported.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
#[tsify(hashmap_as_object)]
pub struct ChannelValues(pub std::collections::HashMap<String, Option<f64>>);

/// Whether a fixture with these channel values is lit, as the engine has
/// it (`channels::is_lit`: the light it emits, any part's brightest emitter
/// times its dimmer, is above 0): what every stage view draws a lit fixture
/// by. `false` for a value that is not channels.
#[wasm_bindgen]
pub fn fixture_lit(channels: ChannelValuesJs) -> bool {
    read::<ChannelValues>(JsValue::from(channels)).is_some_and(|ChannelValues(values)| {
        lighting::channels::is_lit(
            values
                .iter()
                .filter_map(|(name, value)| Some((name.as_str(), (*value)?))),
        )
    })
}

/// The colour a fixture with these channel values shows, red, green and
/// blue each 0 to 1 (`channels::shown_color`: each part that lights it,
/// by `fixture_lit`'s rule, in its emitters' colours at their levels,
/// added, times its dimmer; black exactly where it is dark):
/// what every stage view draws a fixture in. Black for a value that is
/// not channels.
#[wasm_bindgen]
pub fn fixture_color(channels: ChannelValuesJs) -> Result<Ts<Triple>, JsError> {
    let values = read::<ChannelValues>(JsValue::from(channels))
        .map(|ChannelValues(values)| values)
        .unwrap_or_default();
    give_or_throw(&Triple(lighting::channels::shown_color(
        values
            .iter()
            .filter_map(|(name, value)| Some((name.as_str(), (*value)?))),
    )))
}

/// The channels the page handed over, those with a value.
fn channel_values(channels: ChannelValuesJs) -> std::collections::HashMap<String, f64> {
    read::<ChannelValues>(JsValue::from(channels))
        .map(|ChannelValues(values)| {
            values
                .into_iter()
                .filter_map(|(name, value)| Some((name, value?)))
                .collect()
        })
        .unwrap_or_default()
}

/// What a fixture with these channel values shows, strobing at
/// `strobe_hz`, `seconds` into the view's clock (`look::look`): its colour,
/// brightness, strobe half and whether it is lit. Every stage view draws a
/// fixture by it. A value that is not channels is no channels: dark.
#[wasm_bindgen]
pub fn fixture_look(
    channels: ChannelValuesJs,
    strobe_hz: Option<f64>,
    seconds: f64,
) -> Result<Ts<lighting::look::Look>, JsError> {
    give_or_throw(&lighting::look::look(
        &channel_values(channels),
        strobe_hz,
        seconds,
    ))
}

/// What a cell shows (`look::cell_look`): its own channels, its fixture's
/// dimmer when it has none, at the fixture's strobe.
#[wasm_bindgen]
pub fn cell_look(
    fixture: ChannelValuesJs,
    cell: ChannelValuesJs,
    strobe_hz: Option<f64>,
    seconds: f64,
) -> Result<Ts<lighting::look::Look>, JsError> {
    give_or_throw(&lighting::look::cell_look(
        &channel_values(fixture),
        &channel_values(cell),
        strobe_hz,
        seconds,
    ))
}

/// The file name an MVR export of `venue` writes (`export_file_name`):
/// `output` when it is one the export takes, or the venue's own when
/// `output` is `None`; `None` for a name the export refuses.
#[wasm_bindgen]
pub fn mvr_export_name(output: Option<String>, venue: &str) -> Option<String> {
    lighting::mvr_types::export_file_name(output.as_deref(), venue).ok()
}

/// A direction or a rotation in stage space: `[x, y, z]`.
#[derive(Serialize, Deserialize, Tsify, Clone, Copy, Debug, PartialEq)]
#[serde(transparent)]
pub struct Triple(pub [f64; 3]);

/// The direction a fixture mounted at `rotation` (degrees about X, Y, Z)
/// points at rest (`pointing::rest_beam`): what the plan draws its beam
/// along. `None` for a value that is not a rotation.
#[wasm_bindgen]
pub fn rest_beam(rotation: TripleJs) -> Option<Ts<Triple>> {
    let Triple(rotation) = read(JsValue::from(rotation))?;
    give(&Triple(lighting::effects::rest_beam(rotation)))
}

/// A fixture's tags with a group's given to it, by Fit shows' rule
/// (`lighting::fit::with_tags`): each it lacks appended, in order.
#[wasm_bindgen]
pub fn fit_with_tags(have: Vec<String>, add: Vec<String>) -> Vec<String> {
    lighting::fit::with_tags(&have, &add)
}

// ── Arrange and aim ─────────────────────────────────────────────────────────

/// A selection of fixtures, as arranging sees them.
#[derive(Serialize, Deserialize, Tsify, Clone, Debug)]
#[serde(transparent)]
pub struct PlacedList(pub Vec<lighting::arrange::Placed>);

/// A selection of fixtures, as aiming sees them.
#[derive(Serialize, Deserialize, Tsify, Clone, Debug)]
#[serde(transparent)]
pub struct AimedList(pub Vec<lighting::aim::Aimed>);

/// A point on the deck: `[x, y]`.
#[derive(Serialize, Deserialize, Tsify, Clone, Copy, Debug, PartialEq)]
#[serde(transparent)]
pub struct Pair(pub [f64; 2]);

/// `lighting::arrange::dominant_axis`.
#[wasm_bindgen]
pub fn arrange_axis(items: PlacedListJs) -> Option<Ts<lighting::arrange::Axis>> {
    let PlacedList(items) = read(JsValue::from(items))?;
    give(&lighting::arrange::dominant_axis(&items))
}

/// `lighting::arrange::align_on_line`.
#[wasm_bindgen]
pub fn arrange_align(items: PlacedListJs) -> Option<Ts<PlacedList>> {
    let PlacedList(items) = read(JsValue::from(items))?;
    give(&PlacedList(lighting::arrange::align_on_line(&items)))
}

/// `lighting::arrange::space_evenly`.
#[wasm_bindgen]
pub fn arrange_space(items: PlacedListJs) -> Option<Ts<PlacedList>> {
    let PlacedList(items) = read(JsValue::from(items))?;
    give(&PlacedList(lighting::arrange::space_evenly(&items)))
}

/// `lighting::arrange::mirror_across_centre`.
#[wasm_bindgen]
pub fn arrange_mirror(items: PlacedListJs) -> Option<Ts<PlacedList>> {
    let PlacedList(items) = read(JsValue::from(items))?;
    give(&PlacedList(lighting::arrange::mirror_across_centre(&items)))
}

/// `lighting::arrange::mirror_rotation`.
#[wasm_bindgen]
pub fn arrange_mirror_rotation(rotation: TripleJs) -> Option<Ts<Triple>> {
    let Triple(rotation) = read(JsValue::from(rotation))?;
    give(&Triple(lighting::arrange::mirror_rotation(rotation)))
}

/// `lighting::arrange::nudge`.
#[wasm_bindgen]
pub fn arrange_nudge(items: PlacedListJs, dx: f64, dy: f64) -> Option<Ts<PlacedList>> {
    let PlacedList(items) = read(JsValue::from(items))?;
    give(&PlacedList(lighting::arrange::nudge(&items, dx, dy)))
}

/// The named headings' bearings (`lighting::aim::BEARINGS`).
#[wasm_bindgen]
pub fn aim_bearings() -> Result<Ts<lighting::aim::Bearings>, JsError> {
    give_or_throw(&lighting::aim::BEARINGS)
}

/// A mover's two mountings (`lighting::aim::MOVER_MOUNTINGS`).
#[wasm_bindgen]
pub fn aim_mover_mountings() -> Result<Ts<lighting::aim::MoverMountings>, JsError> {
    give_or_throw(&lighting::aim::MOVER_MOUNTINGS)
}

/// `lighting::aim::face_rotation`.
#[wasm_bindgen]
pub fn aim_face_rotation(bearing: f64, tilt_up: f64) -> Option<Ts<Triple>> {
    give(&Triple(lighting::aim::face_rotation(bearing, tilt_up)))
}

/// `lighting::aim::aim_rotation`; `None` too for a fixture at the target.
#[wasm_bindgen]
pub fn aim_rotation(position: TripleJs, target: TripleJs) -> Option<Ts<Triple>> {
    let Triple(position) = read(JsValue::from(position))?;
    let Triple(target) = read(JsValue::from(target))?;
    give(&Triple(lighting::aim::aim_rotation(position, target)?))
}

/// `lighting::aim::deck_footprint`.
#[wasm_bindgen]
pub fn aim_deck_footprint(position: TripleJs, aim: TripleJs) -> Option<Ts<Pair>> {
    let Triple(position) = read(JsValue::from(position))?;
    let Triple(aim) = read(JsValue::from(aim))?;
    give(&Pair(lighting::aim::deck_footprint(position, aim)?))
}

/// `lighting::aim::face`.
#[wasm_bindgen]
pub fn aim_face(
    fixtures: AimedListJs,
    bearing: f64,
    tilt_up: f64,
) -> Option<Ts<lighting::aim::Aiming>> {
    let AimedList(fixtures) = read(JsValue::from(fixtures))?;
    give(&lighting::aim::face(&fixtures, bearing, tilt_up))
}

/// `lighting::aim::aim_at`.
#[wasm_bindgen]
pub fn aim_at(fixtures: AimedListJs, target: TripleJs) -> Option<Ts<lighting::aim::Aiming>> {
    let AimedList(fixtures) = read(JsValue::from(fixtures))?;
    let Triple(target) = read(JsValue::from(target))?;
    give(&lighting::aim::aim_at(&fixtures, target))
}

/// The gRPC metadata a declined play names its reason under
/// (`PLAY_DECLINED_KEY`), the reason a `PlayDeclined`.
#[wasm_bindgen]
pub fn play_declined_key() -> String {
    play_declined::PLAY_DECLINED_KEY.to_string()
}

/// The levels the player's log lines carry, from the most detailed
/// (`tracing::Level`, as a line names its own).
#[wasm_bindgen]
pub fn log_levels() -> Vec<String> {
    use tracing::Level;
    [
        Level::TRACE,
        Level::DEBUG,
        Level::INFO,
        Level::WARN,
        Level::ERROR,
    ]
    .map(|level| level.as_str().to_string())
    .to_vec()
}

/// A fade length as written, as a reader is shown it
/// (`LoopCrossfade::text`: `2 measures`, `4s`); `None` for text that is no
/// length.
#[wasm_bindgen]
pub fn fade_length_text(text: &str) -> Option<String> {
    config::length::parse_length("length", text)
        .ok()
        .map(|length| length.text())
}

/// An entry's `auto_play` written as text, as the player reads it: off,
/// a gap before its song (the config's clock: `2s`, `1.5s`, `500ms`, `2m`;
/// `true` is none), or text it refuses (`2`, a number with no unit).
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AutoPlayReading {
    Off,
    /// The gap, and as a reader is shown it ([`gap_text`], as the
    /// dashboard's next-up line shows it: `1.5s`).
    Gap {
        ms: f64,
        text: String,
    },
    Invalid,
}

/// [`AutoPlayReading`] of `text`, read through the config's own
/// deserializer and `AutoPlayConfig::parse`.
#[wasm_bindgen]
pub fn auto_play_read(text: &str) -> Result<Ts<AutoPlayReading>, JsError> {
    let value = serde_json::Value::String(text.to_string());
    give_or_throw(
        &match serde_json::from_value::<config::AutoPlayConfig>(value).map(|c| c.parse()) {
            Ok(Ok(None)) => AutoPlayReading::Off,
            Ok(Ok(Some(gap))) => {
                let ms = gap.as_secs_f64() * 1000.0;
                AutoPlayReading::Gap {
                    ms,
                    text: gap_text(ms),
                }
            }
            _ => AutoPlayReading::Invalid,
        },
    )
}

/// A gap of `ms` milliseconds as a reader is shown it, as the config's
/// clock writes it (`config::length::clock_text`: `2s`, `1.5s`); empty for
/// a time no song has.
#[wasm_bindgen]
pub fn gap_text(ms: f64) -> String {
    bounds::at_ms(ms)
        .map(config::length::clock_text)
        .unwrap_or_default()
}

// ── Positions ───────────────────────────────────────────────────────────────

/// `secs` as minutes and seconds, `1:15`, to `decimals` places of a
/// second (`position::minutes_seconds`): the one way a time is shown.
#[wasm_bindgen]
pub fn clock(secs: f64, decimals: u32) -> String {
    position::minutes_seconds(secs, decimals)
}

/// A position typed as text, in seconds, as the player reads one
/// (`position::parse_position`: `90`, `90s`, `1:30.5`, `@1:30`); `None`
/// for text that is no position.
#[wasm_bindgen]
pub fn position_parse(text: &str) -> Option<f64> {
    position::parse_position(text).ok().map(|d| d.as_secs_f64())
}

// ── Editor rows ─────────────────────────────────────────────────────────────

/// A venue editor's fixture rows.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct VenueRows(pub Vec<lighting::venue_rows::VenueRow>);

/// The rows that cannot be saved, and why.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct RowProblemList(pub Vec<lighting::venue_rows::RowProblems>);

/// A fixture type editor's channel rows.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct ChannelRows(pub Vec<lighting::venue_rows::ChannelRow>);

/// The channel rows that cannot be saved, and why.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct ChannelProblemList(pub Vec<lighting::venue_rows::ChannelProblems>);

/// What stops each of a venue's fixture rows from saving
/// (`venue_rows::venue_row_problems`, the save's own check); a fixture of
/// a type in `gdtf_types` must name its mode. `None` for a value that is
/// not rows.
#[wasm_bindgen]
pub fn venue_row_problems(
    rows: VenueRowsJs,
    gdtf_types: Vec<String>,
) -> Option<Ts<RowProblemList>> {
    let VenueRows(rows) = read(JsValue::from(rows))?;
    let from_gdtf = |t: &str| gdtf_types.iter().any(|g| g == t);
    give(&RowProblemList(lighting::venue_rows::venue_row_problems(
        &rows, from_gdtf,
    )))
}

/// What stops each of a fixture type's channel rows from saving
/// (`venue_rows::channel_row_problems`). `None` for a value that is not
/// rows.
#[wasm_bindgen]
pub fn channel_row_problems(rows: ChannelRowsJs) -> Option<Ts<ChannelProblemList>> {
    let ChannelRows(rows) = read(JsValue::from(rows))?;
    give(&ChannelProblemList(
        lighting::venue_rows::channel_row_problems(&rows),
    ))
}

// ── Limits ──────────────────────────────────────────────────────────────────

/// The player's fixed limits the UI bounds its inputs by.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
pub struct Limits {
    /// The channels of a DMX universe (`patch::UNIVERSE_SIZE`).
    pub universe_size: u32,
    /// The lowest and highest gain a track is set to, in dB
    /// (`track_gains`); the lowest is silence.
    pub gain_db: (f32, f32),
    /// The largest numerator a song's time signature takes, and its
    /// denominators (`tempo::SONG_MAX_NUMERATOR`, `SONG_DENOMINATORS`).
    pub signature_numerator_max: u32,
    pub signature_denominators: Vec<u32>,
    /// The largest denominator a light show's time signature takes; its
    /// numerator is any (`tempo::LIGHT_MAX_DENOMINATOR`,
    /// [`light_signature_error`]).
    pub light_signature_denominator_max: u32,
    /// The widest beam angle a venue fixture is given, in degrees
    /// (`fixture_data::MAX_BEAM_ANGLE`).
    pub beam_angle_max: f64,
}

/// [`Limits`], for the web UI.
#[wasm_bindgen]
pub fn limits() -> Result<Ts<Limits>, JsError> {
    give_or_throw(&Limits {
        universe_size: patch::UNIVERSE_SIZE,
        gain_db: (track_gains::MIN_GAIN_DB, track_gains::MAX_GAIN_DB),
        signature_numerator_max: tempo::SONG_MAX_NUMERATOR,
        signature_denominators: tempo::SONG_DENOMINATORS.to_vec(),
        light_signature_denominator_max: tempo::LIGHT_MAX_DENOMINATOR,
        beam_angle_max: lighting::fixture_data::MAX_BEAM_ANGLE,
    })
}

/// Where a profile's fixture types and venues are when it does not say
/// (`config::lighting::DEFAULT_FIXTURE_TYPES_DIR`, `DEFAULT_VENUES_DIR`).
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
pub struct LightingDirs {
    pub fixture_types: String,
    pub venues: String,
}

/// [`LightingDirs`], for the web UI: what a profile's empty directory
/// means.
#[wasm_bindgen]
pub fn lighting_default_dirs() -> Result<Ts<LightingDirs>, JsError> {
    give_or_throw(&LightingDirs {
        fixture_types: config::lighting::DEFAULT_FIXTURE_TYPES_DIR.to_string(),
        venues: config::lighting::DEFAULT_VENUES_DIR.to_string(),
    })
}

/// Whether `degrees` is a venue fixture's beam angle
/// (`fixture_data::beam_angle_valid`).
#[wasm_bindgen]
pub fn beam_angle_valid(degrees: f64) -> bool {
    lighting::fixture_data::beam_angle_valid(degrees)
}

/// What a show can ask of a fixture, in the order a fixture's page lists
/// them (`Want::ALL`).
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct Wants(pub Vec<lighting::findings::Want>);

/// [`Wants`], for the web UI.
#[wasm_bindgen]
pub fn wants() -> Result<Ts<Wants>, JsError> {
    give_or_throw(&Wants(lighting::findings::Want::ALL.to_vec()))
}

// ── DMX patch ───────────────────────────────────────────────────────────────

/// The spans of a venue's fixtures, as the UI holds them.
#[derive(Deserialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct PatchSpans(pub Vec<PatchSpan>);

/// The gangs a candidate patch would partially overlap.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct PatchOverlaps(pub Vec<PatchOverlap>);

/// The spans that run past the end of their universe.
#[derive(Serialize, Tsify, Clone, Debug, PartialEq)]
#[serde(transparent)]
pub struct PatchOverruns(pub Vec<PatchOverrun>);

/// `patch::overlaps_with`, for the web UI: the gangs of `spans` a candidate
/// address or mode would partially overlap, by address then name -- the
/// rule the loader and the readiness report apply. A span with the
/// candidate's name is the fixture being moved and is skipped; spans
/// identical to the candidate's gang with it. `None` for a value that is
/// not a list of spans (an address or footprint that is not a whole number
/// in 0..=65535).
#[wasm_bindgen]
pub fn patch_overlaps(spans: PatchSpansJs, candidate: PatchSpanJs) -> Option<Ts<PatchOverlaps>> {
    let spans: PatchSpans = read(JsValue::from(spans))?;
    let candidate: PatchSpan = read(JsValue::from(candidate))?;
    give(&PatchOverlaps(patch::overlaps_with(&spans.0, &candidate)))
}

/// `PatchSpan::last`, for the web UI: the last address a span uses,
/// inclusive; `None` for a zero footprint or a value that is not a span.
#[wasm_bindgen]
pub fn patch_last(span: PatchSpanJs) -> Option<u32> {
    read::<PatchSpan>(JsValue::from(span))?.last()
}

/// `patch::venue_overruns`, for the web UI: every span that runs past
/// address 512, by universe, address, name. `None` for a value that is not
/// a list of spans.
#[wasm_bindgen]
pub fn patch_overruns(spans: PatchSpansJs) -> Option<Ts<PatchOverruns>> {
    let spans: PatchSpans = read(JsValue::from(spans))?;
    give(&PatchOverruns(patch::venue_overruns(&spans.0)))
}
