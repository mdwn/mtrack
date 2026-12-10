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
//! A rig's side of the mtrack hub: pairing with it, uploading the project
//! this rig holds, and following it: fetching its revisions into the
//! arrivals folder and taking the one the rig is to be on
//! ([`follow`]), as the delivery takes anything that arrives
//! ([`crate::deliver`]). The `hub` feature, a default one; there is no UI
//! for pairing yet, only the hidden `mtrack hub` subcommands.
//!
//! A project is its files ([`mtrack_core::project::Manifest`]). The hub holds
//! each file once, by its SHA-256, and a revision is a manifest. Uploading
//! sends the files the hub lacks and then the manifest; fetching brings the
//! files the rig lacks into `.mtrack/arrivals/next`, checked by hash as they
//! come, and nothing the player reads changes until a take. A take keeps a
//! song changed on the rig, and can be undone with no network. The hub is
//! told where the rig stands after every fetch, take, undo and swap
//! ([`sync::Rig::report_of`]).

pub mod client;
pub mod follow;
pub mod protocol;
pub mod state;
pub mod sync;

/// The hub a rig pairs with unless it is told another.
pub const DEFAULT_HUB: &str = "https://hub.nonchord.com";
