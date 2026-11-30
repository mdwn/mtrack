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

// The glb reader behind the MVR view's scenery bounds must never panic on
// arbitrary bytes.
// Run with: cargo +nightly fuzz run glb_bounds
#![no_main]

use libfuzzer_sys::fuzz_target;
use mtrack::lighting::import::scene_view::glb_corners;

fuzz_target!(|data: &[u8]| {
    let _ = glb_corners(data);
});
