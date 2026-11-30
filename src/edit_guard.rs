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
//! Every edit of a project's songs, playlists, player config and profiles
//! goes through `mtrack_core::edit`'s operations: a song, a playlist or a
//! config is written by `bring`, `set`, `new_file` or `put`, never
//! serialised here. This test fails when the player's code serialises YAML
//! anywhere but the few places listed, none of which writes a project's
//! file, so a second way of editing those files cannot come back unseen.

/// The player's sources, with what each may serialise as YAML and why.
const ALLOWED: &[(&str, &str, usize, &str)] = &[
    (
        "src/controller.rs",
        "to_yaml_string(",
        2,
        "a controller's settings as a fingerprint, to see whether they changed",
    ),
    (
        "src/player/hardware.rs",
        "to_yaml_string(",
        2,
        "a controller's settings as a fingerprint, to see whether they changed",
    ),
    (
        "src/config/store.rs",
        "to_yaml_string(",
        5,
        "the loaded config as a snapshot and its checksum, and each profile as written, to see which changed",
    ),
    (
        "src/controller/grpc.rs",
        "to_yaml_string(",
        1,
        "the config as an update's response",
    ),
    (
        "src/controller/grpc/songs.rs",
        "YamlEmitter::new(",
        1,
        "a song's part as the file writes it, handed to mtrack-core's song::set to put",
    ),
];

/// What a source does outside its tests.
fn outside_tests(text: &str) -> &str {
    let cut = ["#[cfg(test)]\nmod tests", "#[cfg(test)]\nmod "]
        .iter()
        .filter_map(|marker| text.find(marker))
        .min();
    &text[..cut.unwrap_or(text.len())]
}

fn sources(dir: &std::path::Path, into: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, into);
        } else if path.extension().is_some_and(|e| e == "rs") {
            into.push(path);
        }
    }
}

#[test]
fn nothing_but_mtrack_core_writes_a_projects_songs_playlists_or_config() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    sources(&root.join("src"), &mut found);
    let mut wrong = Vec::new();
    for path in found {
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if name == "src/edit_guard.rs"
            || name.ends_with("/tests.rs")
            || name.contains("/tests/")
            || name.ends_with("_test.rs")
        {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let code = outside_tests(&text);
        for pattern in ["to_yaml_string(", "YamlEmitter::new("] {
            let count = code.matches(pattern).count();
            let allowed = ALLOWED
                .iter()
                .find(|(file, p, _, _)| *file == name && *p == pattern)
                .map_or(0, |(_, _, n, _)| *n);
            if count > allowed {
                wrong.push(format!(
                    "{name}: {pattern} {count} times, {allowed} allowed"
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "YAML serialised outside mtrack-core's operations (decision 0402 of the \
         mtrack hub: a project's songs, playlists and config are edited through \
         mtrack_core::edit). Write through bring, set, new_file or put, or, if this \
         writes no project file, list it in src/edit_guard.rs with why:\n{}",
        wrong.join("\n")
    );
}
