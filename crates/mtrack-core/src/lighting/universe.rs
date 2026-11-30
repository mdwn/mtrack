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

//! A DMX universe's channels: the one record of how many there are, and of
//! which channel numbers exist. The player, its engine's wire, the rules
//! the web UI runs (`mtrack-rules-wasm` compiles this file) and the GDTF
//! and MVR readers all take it from here.

/// The channels of a DMX universe, numbered 1 to 512.
pub const UNIVERSE_SIZE: u16 = 512;

/// Where 1-based DMX channel `channel` sits in a universe's frame
/// (0-based), if a universe has it: channel 0 and channels past
/// [`UNIVERSE_SIZE`] are no channel any universe sends.
pub fn channel_slot(channel: u16) -> Option<usize> {
    (1..=UNIVERSE_SIZE)
        .contains(&channel)
        .then(|| usize::from(channel - 1))
}
