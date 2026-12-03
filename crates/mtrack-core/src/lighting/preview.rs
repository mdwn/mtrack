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
//! A song's shows evaluated offline (`lighting::evaluate::preview`), in the
//! shape the live `state` message carries ([`StageValues`]): what the web
//! UI's Preview, the gRPC `LightingPreview` and the Nonchord hub's 3D view
//! are sent. Plain data, so the web UI's WebAssembly module compiles it as
//! it is, for its types.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::lighting::snapshot::PoseSnapshot;

/// The stage at one instant, by fixture: what the live `state` message and
/// a preview's evaluation both carry, so the stage views are fed the same
/// shape either way.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify))]
#[cfg_attr(feature = "tsify", tsify(missing_as_null, hashmap_as_object))]
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct StageValues {
    pub fixtures: BTreeMap<String, HashMap<String, u8>>,
    /// Where each mover points.
    pub poses: BTreeMap<String, PoseSnapshot>,
    /// Per-cell bytes by fixture then cell, only for fixtures a per-cell
    /// effect is driving (design §17.4); a fixture absent here shows its
    /// own channels on every cell.
    pub cells: BTreeMap<String, BTreeMap<String, HashMap<String, u8>>>,
    /// The rate each strobing fixture flashes at, in hertz: a map of its
    /// own, not a channel, so the byte maps stay bytes. A fixture that is
    /// not strobing is absent.
    pub strobe_rates: BTreeMap<String, f64>,
}

/// What a song's shows do at each asked time.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Preview {
    pub song: String,
    pub evaluations: Vec<PreviewEvaluation>,
    /// Fixtures no cue in the shows targets: the same at every instant, so
    /// sent once.
    pub untouched: Vec<String>,
    /// Why the current venue does not register, when it does not: what is
    /// evaluated is then an empty rig, which this says.
    pub venue_error: Option<String>,
}

/// The stage at one asked time.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PreviewEvaluation {
    /// Seconds.
    pub time: f64,
    #[serde(flatten)]
    pub frame: StageValues,
    pub active_effects: Vec<PreviewEffect>,
}

/// An effect running at the evaluated time.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PreviewEffect {
    pub id: String,
    /// The logical groups the cue named; `null` when the engine did not
    /// say.
    pub groups: Option<Vec<String>>,
    /// The effect's kind as the engine names it: `Static`, `Move`, ...
    pub kind: String,
    pub layer: String,
    /// Seconds into the effect.
    pub elapsed: f64,
    /// The effect's authored length, seconds.
    pub duration: f64,
    pub fixtures: Vec<String>,
}
