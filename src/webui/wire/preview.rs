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

//! The light show payloads: the show files, the
//! groups a cue can target, a show's validation, and a song's shows
//! evaluated offline (`EvaluateSongLighting`, the 3D view's Preview
//! mode) in the shape the live `state` message has.

use serde::Serialize;

pub use crate::lighting::preview::{Preview, PreviewEffect, PreviewEvaluation};

/// One `.light` file found under the songs directory.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LightFileInfo {
    pub name: String,
    /// Relative to the songs directory.
    pub path: String,
}

/// `ListLightingGroups`: the groups a cue can target.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LightingGroups {
    pub groups: Vec<LightingGroup>,
    /// The player's lighting layers, bottom to top: the names a cue's
    /// `layer:` may take, and the lanes the timeline draws.
    pub layers: Vec<String>,
    /// `false` without a DMX engine: the names come from the config, and
    /// no group lists its fixtures.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved: Option<bool>,
}

#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LightingGroup {
    pub name: String,
    /// The fixtures it resolves to now.
    pub fixtures: Vec<String>,
}

/// `ValidateLightShow`: whether a show parses, and why not.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LightingValidation {
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub errors: Option<Vec<String>>,
}
