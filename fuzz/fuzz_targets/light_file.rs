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

// The .light, .fixture and .venue parsers must never panic on arbitrary
// text, however deeply it nests: past the stack they can afford, they
// refuse it as an error.
// Run with: cargo +nightly fuzz run light_file
#![no_main]

use libfuzzer_sys::fuzz_target;
use mtrack::lighting::parser::{parse_fixture_types, parse_light_shows, parse_venues};

fuzz_target!(|data: &str| {
    let _ = parse_light_shows(data);
    let _ = parse_fixture_types(data);
    let _ = parse_venues(data);
});
