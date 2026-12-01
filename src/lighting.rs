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

pub use mtrack_core::lighting::{
    UNIVERSE_SIZE, channel_slot, channels, distill, effects, engine, export, files, findings,
    fixture_data, fixture_patch, gdtf, geometry, import, library, lint, mvr, mvr_types, names,
    parser, patch, project_files, stage_model, system, timeline, types, venue_patch, venue_rows,
    writes,
};

pub mod analyze;
pub mod asset_store;
pub mod brightness_changes;
#[cfg(test)]
mod consistency_tests;
pub mod diff;
#[cfg(test)]
mod engine_tests;
pub mod evaluate;
pub mod fit;
pub mod fixture_test;
#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod layering_tests;
#[cfg(test)]
mod parser_tests;
pub mod readiness;
pub mod render;
// Tempo lives at the crate root (shared with the metronome and song config);
// re-exported so `lighting::tempo::…` paths resolve.
pub use crate::tempo;
pub mod validation;
#[cfg(test)]
mod visual_consistency_tests;

pub use effects::EffectInstance;
pub use engine::EffectEngine;
