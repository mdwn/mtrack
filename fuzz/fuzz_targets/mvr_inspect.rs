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

// Inspecting an MVR (the scene view and the import plan, which writes
// nothing) must never panic on arbitrary bytes.
// Run with: cargo +nightly fuzz run mvr_inspect
#![no_main]

use std::path::PathBuf;
use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use mtrack::lighting::import::{MvrImportOptions, inspect_mvr_bytes, scene_view::scene_view};

/// An empty project for the plan to resolve against.
static PROJECT: LazyLock<PathBuf> = LazyLock::new(|| {
    let dir = std::env::temp_dir().join(format!("mtrack-fuzz-mvr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temporary project");
    dir
});

fuzz_target!(|data: &[u8]| {
    let _ = scene_view(data);
    let _ = inspect_mvr_bytes(data, "fuzz.mvr", &MvrImportOptions::default(), &PROJECT);
});
