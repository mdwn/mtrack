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

// A published show's project.json and manifest, as a pull reads them from a
// source it does not trust, must never panic, and what they accept must
// name only paths inside the project and only well-formed hashes. The input
// is the two files, split at the first zero byte.
// Run with: cargo +nightly fuzz run layout
#![no_main]

use libfuzzer_sys::fuzz_target;
use mtrack_core::project::layout::{Published, VersionManifest};
use mtrack_core::project::valid_path;

fuzz_target!(|data: &[u8]| {
    let (project, manifest) = match data.iter().position(|&b| b == 0) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &[][..]),
    };
    let Ok(published) = Published::read(project) else {
        return;
    };
    assert!(published.version > 0);
    assert!(valid_path(&published.manifest).is_ok());
    if let Ok(listed) = VersionManifest::read(manifest, &published) {
        assert_eq!(listed.version, published.version);
        for (path, entry) in &listed.files {
            assert!(valid_path(path).is_ok());
            assert_eq!(entry.sha256.len(), 64);
        }
    }
});
