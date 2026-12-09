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
//! The hashes of files already read, so that saying where a rig stands
//! does not read a whole show each time. A file is known by what it is on
//! disk (its device and inode, where there are such) with its length and
//! the time it was last written: the same three, the same bytes. A file
//! linked into the arrivals folder is the same file, and is not read again.

use std::collections::BTreeMap;
use std::path::Path;

use mtrack_core::project::{FileEntry, Manifest, ScanError, hash_file};
use serde::{Deserialize, Serialize};

use super::state::{StateDir, read_json, write_json};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Known {
    size: u64,
    /// When the file was last written, in nanoseconds since the epoch.
    written: i128,
    sha256: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    files: BTreeMap<String, Known>,
}

/// How many more files than one scan saw the cache may hold before it is
/// cut to that scan's.
const SLACK: usize = 1000;

/// The key and stamp of the file at `path`: what it is on disk, and its
/// length and last write.
fn identify(path: &Path) -> std::io::Result<(String, u64, i128)> {
    let metadata = std::fs::metadata(path)?;
    let written = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_nanos() as i128);
    #[cfg(unix)]
    let key = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", metadata.dev(), metadata.ino())
    };
    #[cfg(not(unix))]
    let key = std::path::absolute(path)?.to_string_lossy().into_owned();
    Ok((key, metadata.len(), written))
}

/// The manifest of the project or folder in `dir` ([`Manifest::of_dir`]),
/// reading only the files whose hash is not known already, and keeping
/// what it read in `state`'s cache. A cache that cannot be written is only
/// a cost: the manifest is right whether or not it is kept.
pub fn manifest_of(state: &StateDir, dir: &Path) -> Result<Manifest, ScanError> {
    let mut cache: Cache = read_json(&state.hashes())
        .ok()
        .flatten()
        .unwrap_or_default();
    let mut seen = BTreeMap::new();
    let mut read_any = false;
    let manifest = Manifest::of_dir_using(dir, &mut |path| {
        let (key, size, written) = identify(path)?;
        if let Some(known) = cache.files.get(&key)
            && known.size == size
            && known.written == written
        {
            seen.insert(key, known.clone());
            return Ok(FileEntry {
                sha256: known.sha256.clone(),
                size,
            });
        }
        let entry = hash_file(path)?;
        read_any = true;
        // Written while it was read: not kept, as the stamp may not be the
        // bytes'.
        if identify(path).is_ok_and(|(_, s, w)| s == size && w == written) {
            seen.insert(
                key,
                Known {
                    size,
                    written,
                    sha256: entry.sha256.clone(),
                },
            );
        }
        Ok(entry)
    })?;
    let grown = cache.files.len() > seen.len() + SLACK;
    if read_any || grown {
        if grown {
            cache.files.clear();
        }
        cache.files.extend(seen);
        if let Err(e) = write_json(&state.hashes(), &cache, false) {
            tracing::debug!("The file hashes were not kept: {e}");
        }
    }
    Ok(manifest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_again_only_when_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        std::fs::write(dir.path().join("a.txt"), "one").unwrap();
        let first = manifest_of(&state, dir.path()).unwrap();
        assert_eq!(first, Manifest::of_dir(dir.path()).unwrap());
        // Kept: a cached hash is used as it is.
        let mut cache: Cache = read_json(&state.hashes()).unwrap().unwrap();
        for known in cache.files.values_mut() {
            known.sha256 = "0".repeat(64);
        }
        write_json(&state.hashes(), &cache, false).unwrap();
        let cached = manifest_of(&state, dir.path()).unwrap();
        assert_eq!(cached.files["a.txt"].sha256, "0".repeat(64));
        // Written: read again.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(dir.path().join("a.txt"), "two").unwrap();
        assert_eq!(
            manifest_of(&state, dir.path()).unwrap(),
            Manifest::of_dir(dir.path()).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_is_known_by_what_it_links_to() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        std::fs::write(dir.path().join("a.txt"), "one").unwrap();
        manifest_of(&state, dir.path()).unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::hard_link(dir.path().join("a.txt"), other.path().join("a.txt")).unwrap();
        let mut cache: Cache = read_json(&state.hashes()).unwrap().unwrap();
        for known in cache.files.values_mut() {
            known.sha256 = "1".repeat(64);
        }
        write_json(&state.hashes(), &cache, false).unwrap();
        assert_eq!(
            manifest_of(&state, other.path()).unwrap().files["a.txt"].sha256,
            "1".repeat(64)
        );
    }
}
