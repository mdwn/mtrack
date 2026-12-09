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
//! The units a take keeps or replaces whole: a song's folder (one that
//! holds a `song.yaml` or `song.yml`), with everything in it, and every
//! other file on its own (`mtrack.yaml`, a playlist, a light show outside a
//! song). A song is never half the rig's and half an arrival's: an old click
//! against a new tempo map is worse than either whole.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use mtrack_core::project::{FileEntry, Manifest};

/// A unit's files, by their project paths.
pub type Files = BTreeMap<String, FileEntry>;

/// The song folders of a set of manifests, by which each path's unit is
/// told.
pub struct Units {
    songs: BTreeSet<String>,
}

impl Units {
    /// The units of `manifests` together: a folder that holds a song's
    /// config in any of them is a song's in all.
    pub fn of(manifests: &[&Manifest]) -> Units {
        Units::of_paths(
            manifests
                .iter()
                .flat_map(|manifest| manifest.files.keys().map(String::as_str)),
        )
    }

    /// The units of a project's files given by their paths alone.
    pub fn of_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Units {
        let mut songs = BTreeSet::new();
        for path in paths {
            if let Some((folder, name)) = path.rsplit_once('/')
                && mtrack_core::songs::is_song_config_name(Path::new(name))
            {
                songs.insert(folder.to_string());
            }
        }
        Units { songs }
    }

    /// The unit `path` is part of: the nearest song folder above it, or
    /// itself.
    pub fn unit<'a>(&self, path: &'a str) -> &'a str {
        let mut at = path.len();
        while let Some(slash) = path[..at].rfind('/') {
            if self.songs.contains(&path[..slash]) {
                return &path[..slash];
            }
            at = slash;
        }
        path
    }

    /// Whether `unit` is a song's folder.
    pub fn is_song(&self, unit: &str) -> bool {
        self.songs.contains(unit)
    }

    /// `manifest`'s files, by unit.
    pub fn split(&self, manifest: &Manifest) -> BTreeMap<String, Files> {
        let mut units: BTreeMap<String, Files> = BTreeMap::new();
        for (path, entry) in &manifest.files {
            units
                .entry(self.unit(path).to_string())
                .or_default()
                .insert(path.clone(), entry.clone());
        }
        units
    }
}

/// How a unit is named to a person: a song by its folder's name, any other
/// file by its path.
pub fn name(units: &Units, unit: &str) -> String {
    if units.is_song(unit) {
        unit.rsplit('/').next().unwrap_or(unit).to_string()
    } else {
        unit.to_string()
    }
}

/// Names joined as a sentence lists them: "A", "A and B", "A, B and C".
pub fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtrack_core::project::FileEntry;

    fn manifest(paths: &[&str]) -> Manifest {
        Manifest {
            files: paths
                .iter()
                .map(|path| {
                    (
                        path.to_string(),
                        FileEntry {
                            sha256: "0".repeat(64),
                            size: 0,
                        },
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn a_songs_folder_is_one_unit_and_any_other_file_is_its_own() {
        let m = manifest(&[
            "mtrack.yaml",
            "playlists/main.yaml",
            "songs/Hold On/song.yaml",
            "songs/Hold On/click.flac",
            "songs/Hold On/stems/bass.flac",
            "songs/loose.wav",
        ]);
        let units = Units::of(&[&m]);
        assert_eq!(units.unit("songs/Hold On/stems/bass.flac"), "songs/Hold On");
        assert_eq!(units.unit("songs/Hold On/click.flac"), "songs/Hold On");
        assert_eq!(units.unit("playlists/main.yaml"), "playlists/main.yaml");
        assert_eq!(units.unit("songs/loose.wav"), "songs/loose.wav");
        assert_eq!(units.split(&m).len(), 4);
        assert_eq!(name(&units, "songs/Hold On"), "Hold On");
        assert_eq!(name(&units, "mtrack.yaml"), "mtrack.yaml");
    }

    #[test]
    fn a_song_folder_in_one_manifest_is_one_in_all() {
        let rig = manifest(&["songs/Neon/click.flac"]);
        let arrival = manifest(&["songs/Neon/song.yml", "songs/Neon/click.flac"]);
        let units = Units::of(&[&rig, &arrival]);
        assert_eq!(units.unit("songs/Neon/click.flac"), "songs/Neon");
    }

    #[test]
    fn names_are_listed_as_a_sentence_lists_them() {
        let n = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(listed(&n(&["Hold On"])), "Hold On");
        assert_eq!(listed(&n(&["Hold On", "Neon"])), "Hold On and Neon");
        assert_eq!(listed(&n(&["A", "B", "C"])), "A, B and C");
    }
}
