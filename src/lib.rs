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

pub mod audio;
pub mod build_info;
pub mod calibrate;
pub mod cli;
pub(crate) mod clock;
pub mod config;
pub mod controller;
pub mod deliver;
pub mod device_info;
pub mod dmx;
#[cfg(test)]
mod docs_tests;
#[cfg(feature = "hub")]
pub mod hub;
pub mod lighting;
pub mod logging;
pub mod midi;
pub mod notification;
pub mod player;
pub mod playsync;
pub mod proto;
pub mod samples;
pub mod section_loop;
pub mod songs;
pub mod standin;
pub mod state;
#[cfg(test)]
pub mod testutil;
pub(crate) mod thread_priority;
pub mod trigger;
pub mod tui;
pub mod verify;
pub use mtrack_core::{playlist, position, song_cache, tempo, util};
pub mod webui;

#[cfg(test)]
mod edit_guard;
