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
//! Every edit of a project's songs, playlists, player config, profiles and
//! lighting files goes through `mtrack_core::edit`'s operations: a song, a
//! playlist or a config is written by `bring`, `set`, `new_file` or `put`,
//! never serialised here, and a venue or a fixture type by `edit::venue`'s
//! and `edit::fixture_type`'s, never spelled here. These tests fail when
//! the player's code serialises YAML, or writes lighting DSL, anywhere but
//! the few places listed, none of which writes a project's file, so a
//! second way of editing those files cannot come back unseen.
//!
//! The lighting test reads string literals for what only a lighting file
//! says (a block's opening line, a fixture's patch, a GDTF or MVR
//! reference, a channel map). A value cannot be turned into DSL here at
//! all: core renders a venue, a fixture or a type only for its own edits.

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
        6,
        "the loaded config as a snapshot and its checksum, the config as served to a client \
         (its secrets hidden), and each profile as written, to see which changed",
    ),
];

/// The player's sources, with what each may say of the lighting DSL and
/// why.
const LIGHTING_ALLOWED: &[(&str, &str, usize, &str)] = &[(
    "src/cli/local.rs",
    "fixture \\\"",
    1,
    "the import-gdtf command's hint, printed, of the venue line that patches the type",
)];

/// What only a venue or a fixture type file says, as a string literal of
/// Rust source spells it, each named by what a literal holding it holds: a
/// venue's or a type's opening line (`venue "x" {` in a format string), a
/// fixture's line, a GDTF or MVR reference, a channel map, movement limits,
/// a strobe curve.
const LIGHTING_DSL: &[&str] = &[
    "venue \\\"…{{",
    "fixture_type \\\"…{{",
    "fixture \\\"",
    "from gdtf(",
    "imported from mvr(",
    "channel_map:",
    "movement {{",
    "strobe_curve: ",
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

/// Each of the player's sources outside its tests, by its name from the
/// crate root, with what it does outside its tests.
fn player_code() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    sources(&root.join("src"), &mut found);
    found.sort();
    found
        .into_iter()
        .filter_map(|path| {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let skipped = name == "src/edit_guard.rs"
                || name.ends_with("/tests.rs")
                || name.contains("/tests/")
                || name.ends_with("_test.rs")
                || name.ends_with("_tests.rs")
                || name.starts_with("src/testutil");
            (!skipped).then(|| {
                let text = std::fs::read_to_string(&path).unwrap();
                (name, outside_tests(&text))
            })
        })
        .collect()
}

/// The string literals of `code`, as written between their quotes (escapes
/// kept), and raw strings too: what a format string or a constant spells.
/// Comments are skipped, so a doc line quoting the DSL is not a write.
fn literals(code: &str) -> Vec<&str> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = code[i..].find('\n').map_or(bytes.len(), |n| i + n);
            }
            // A char literal: '"' must not open a string. An escaped one
            // ('\'', '\n') first, as its third byte may be a quote.
            b'\'' if bytes.get(i + 1) == Some(&b'\\') => {
                i = code[i + 3..].find('\'').map_or(bytes.len(), |n| i + 4 + n);
            }
            b'\'' if bytes.get(i + 2) == Some(&b'\'') => i += 3,
            b'r' if matches!(bytes.get(i + 1), Some(b'#') | Some(b'"'))
                && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_') =>
            {
                let hashes = code[i + 1..].bytes().take_while(|b| *b == b'#').count();
                let open = i + 1 + hashes;
                if bytes.get(open) != Some(&b'"') {
                    i += 1;
                    continue;
                }
                let close = format!("\"{}", "#".repeat(hashes));
                let end = code[open + 1..]
                    .find(&close)
                    .map_or(bytes.len(), |n| open + 1 + n);
                out.push(&code[open + 1..end]);
                i = end + close.len();
            }
            b'"' => {
                let mut j = i + 1;
                while j < bytes.len() && bytes[j] != b'"' {
                    j += if bytes[j] == b'\\' { 2 } else { 1 };
                }
                out.push(&code[i + 1..j.min(bytes.len())]);
                i = j + 1;
            }
            _ => i += 1,
        }
    }
    out
}

#[test]
fn literals_are_read_as_rust_writes_them() {
    let code = "let a = \"venue \\\"x\\\" {{\"; // \"fixture \\\"no\"\nlet b = '\"'; let c = r#\"from gdtf(\"x\")\"#;";
    assert_eq!(literals(code), ["venue \\\"x\\\" {{", "from gdtf(\"x\")"]);
    // An escaped char literal, then one holding a quote: neither opens a
    // string.
    let code = "let d = ['\\'','\"']; let e = \"from gdtf(\";";
    assert_eq!(literals(code), ["from gdtf("]);
}

#[test]
fn nothing_but_mtrack_core_writes_a_projects_lighting_files() {
    let mut wrong = Vec::new();
    for (name, code) in player_code() {
        let said = literals(&code);
        for pattern in LIGHTING_DSL {
            let holds = |literal: &str| pattern.split('…').all(|part| literal.contains(part));
            let count = said.iter().filter(|l| holds(l)).count();
            let allowed = LIGHTING_ALLOWED
                .iter()
                .find(|(file, p, _, _)| *file == name && p == pattern)
                .map_or(0, |(_, _, n, _)| *n);
            if count > allowed {
                wrong.push(format!(
                    "{name}: a literal saying {pattern} {count} times, {allowed} allowed"
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "lighting DSL spelled outside mtrack-core's operations (decision 0402 of the \
         mtrack hub: a project's venues and fixture types are edited through \
         mtrack_core::edit). Write through edit::venue or edit::fixture_type, or, if this \
         writes no project file, list it in src/edit_guard.rs with why:\n{}",
        wrong.join("\n")
    );
}

#[test]
fn nothing_but_mtrack_core_writes_a_projects_songs_playlists_or_config() {
    let mut wrong = Vec::new();
    for (name, code) in player_code() {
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
