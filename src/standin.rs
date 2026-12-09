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
//! Servers that stand in for the places a rig fetches a show from, on a
//! port of this machine: [`layout`], a reference server for the static
//! layout `mtrack publish` writes, and (in tests) [`hub`], the mtrack hub.

#[cfg(all(test, feature = "hub"))]
pub mod hub;
pub mod layout;
