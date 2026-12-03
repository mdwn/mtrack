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
//! The player's `crate::lighting` as the light show parser sees it: the
//! effect types it builds and the parser itself, each source compiled as
//! it is in the player. Every `#[path]` here and in the two submodules
//! names a player source; the Makefile reads them for the UI build's
//! dependencies.

pub use crate::{patch, tempo};

#[path = "../../mtrack-core/src/lighting/aim.rs"]
pub mod aim;
#[path = "../../mtrack-core/src/lighting/arrange.rs"]
pub mod arrange;
#[path = "../../mtrack-core/src/lighting/channels.rs"]
pub mod channels;
#[path = "../../mtrack-core/src/lighting/universe.rs"]
mod universe;
pub use universe::{UNIVERSE_SIZE, channel_slot};
pub mod effects;
#[path = "../../mtrack-core/src/lighting/findings.rs"]
pub mod findings;
#[path = "../../mtrack-core/src/lighting/fit/types.rs"]
mod fit_types;
#[path = "../../mtrack-core/src/lighting/fixture_data.rs"]
pub mod fixture_data;
#[path = "../../../src/lighting/fixture_test/types.rs"]
mod fixture_test_types;
#[path = "../../mtrack-core/src/lighting/geometry.rs"]
pub mod geometry;
#[path = "../../mtrack-core/src/lighting/import/report.rs"]
pub mod import_report;
#[path = "../../mtrack-core/src/lighting/lengths.rs"]
pub mod lengths;
#[path = "../../mtrack-core/src/lighting/look.rs"]
pub mod look;
#[path = "../../mtrack-core/src/lighting/mvr_types.rs"]
pub mod mvr_types;
#[path = "../../mtrack-core/src/lighting/names.rs"]
pub mod names;
pub mod parser;
#[path = "../../mtrack-core/src/lighting/preview.rs"]
pub mod preview;
/// The pose a stage view draws a mover at (`lighting::snapshot`).
pub mod snapshot {
    pub use crate::pose::PoseSnapshot;
}
#[path = "../../mtrack-core/src/lighting/stage_model.rs"]
pub mod stage_model;
#[path = "../../mtrack-core/src/lighting/venue_rows.rs"]
pub mod venue_rows;

pub mod fit {
    pub use super::fit_types::*;
}

pub mod fixture_test {
    pub use super::fixture_test_types::*;
}
