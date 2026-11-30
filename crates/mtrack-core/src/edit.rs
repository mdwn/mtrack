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
//! A project's edits, as operations: each one change to a project's files,
//! made by `mtrack-core` and not by whoever asks for it, that says how to
//! take it back. The web UI, a hub, or anything else that edits a project
//! names an operation and its arguments; the operation reads, changes and
//! checks the file as mtrack does.
//!
//! Each area of a project (a light show's file, a song's `song.yaml`, a
//! playlist's file) has its operations in a module of its own, and
//! [`OPERATIONS`] lists every one by name, so that something offering them
//! can see which it offers.

pub mod light_show;
pub mod playlist;
pub mod song;
mod yaml;

use serde::Serialize;

/// An operation, as [`OPERATIONS`] lists it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operation {
    /// Its name: `area.operation`, as it is asked for by.
    pub name: &'static str,
    /// The part of a project it edits.
    pub area: &'static str,
}

/// Every operation there is: each area's, in turn.
pub const OPERATIONS: &[Operation] = &{
    const SHOW: &[Operation] = light_show::OPERATIONS;
    const SONG: &[Operation] = song::OPERATIONS;
    const SET: &[Operation] = playlist::OPERATIONS;
    let mut all = [Operation { name: "", area: "" }; SHOW.len() + SONG.len() + SET.len()];
    let mut i = 0;
    while i < SHOW.len() {
        all[i] = SHOW[i];
        i += 1;
    }
    let mut j = 0;
    while j < SONG.len() {
        all[SHOW.len() + j] = SONG[j];
        j += 1;
    }
    let mut k = 0;
    while k < SET.len() {
        all[SHOW.len() + SONG.len() + k] = SET[k];
        k += 1;
    }
    all
};
