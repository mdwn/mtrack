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

/// What a source does outside its tests: without the bodies of the test
/// modules written in it (`#[cfg(test)] mod tests { … }`, to the `}` that
/// closes it at the start of a line). A module declared there and written in
/// a file of its own (`mod tests;`) cuts nothing: its file is read, or
/// skipped by its name, on its own.
fn outside_tests(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("#[cfg(test)]\nmod ") {
        let line_end = rest[at..]
            .find('\n')
            .map(|i| at + i + 1)
            .and_then(|i| rest[i..].find('\n').map(|j| i + j))
            .unwrap_or(rest.len());
        if rest[..line_end].trim_end().ends_with('{') {
            out.push_str(&rest[..at]);
            rest = rest[line_end..]
                .find("\n}\n")
                .map_or("", |close| &rest[line_end + close + 3..]);
        } else {
            out.push_str(&rest[..line_end]);
            rest = &rest[line_end..];
        }
    }
    out.push_str(rest);
    out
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
fn only_inline_test_modules_are_left_out() {
    let text = "#[cfg(test)]\nmod tests;\nfn a() {}\n#[cfg(test)]\nmod inline {\n    fn b() {}\n}\nfn c() {}\n";
    assert_eq!(
        outside_tests(text),
        "#[cfg(test)]\nmod tests;\nfn a() {}\nfn c() {}\n"
    );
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
        let code = code.as_str();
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
