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

// Distilling a fixture type and a rig out of any description the parser
// accepts must never panic, nor run away however its geometries reference
// one another.
// Run with: cargo +nightly fuzz run gdtf_distill
#![no_main]

use std::collections::HashSet;

use libfuzzer_sys::fuzz_target;
use mtrack::lighting::gdtf::{distill, distill_rig, parse_description};

fuzz_target!(|data: &str| {
    let Ok(description) = parse_description(data) else {
        return;
    };
    let models: HashSet<String> = description
        .models
        .iter()
        .filter_map(|m| m.file.as_ref().map(|f| f.to_ascii_lowercase()))
        .collect();
    for mode in &description.modes {
        let _ = distill(&description, &mode.name, "Fuzzed");
        let _ = distill_rig(&description, &mode.name, &models);
    }
});
