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
//! `docs/src/deployment/publishing.md`, run: a show published, served,
//! copied and pulled by the commands and recipes the page gives, with the
//! `mtrack` binary as a rig runs it.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use mtrack::standin::layout::LayoutServer;

const PAGE: &str = include_str!("../docs/src/deployment/publishing.md");

/// The page's block marked `<!-- tested: name -->`, in `language`.
fn recipe(name: &str, language: &str) -> String {
    let marker = format!("<!-- tested: {name} -->\n```{language}\n");
    let start = PAGE
        .find(&marker)
        .unwrap_or_else(|| panic!("the page has no recipe {name}"))
        + marker.len();
    let end = PAGE[start..].find("```").unwrap() + start;
    PAGE[start..end].to_string()
}

fn write(root: &Path, path: &str, contents: &[u8]) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
}

/// Version `version` of a show: Neon's files differ from every other
/// version's in length as well as bytes (rsync passes over a file of the
/// same length written in the same second).
fn show(root: &Path, version: u64) {
    show_of(root, version, 300_000);
}

fn show_of(root: &Path, version: u64, notes: u64) {
    write(root, "mtrack.yaml", b"songs: songs\n");
    write(
        root,
        "songs/Hold On/song.yaml",
        b"kind: song\nname: Hold On\n",
    );
    write(
        root,
        "songs/Neon/song.yaml",
        format!(
            "kind: song\nname: Neon\n# v{version}{}\n",
            "+".repeat(version as usize)
        )
        .as_bytes(),
    );
    let noise: Vec<u8> = (0..notes + version)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 11) as u8 ^ version as u8)
        .collect();
    write(root, "songs/Neon/notes.bin", &noise);
}

fn mtrack(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mtrack"))
        .args(args)
        .env_remove("MTRACK_PATH")
        .env_remove("MTRACK_PULL_HEADERS")
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

fn said(output: &Output) -> String {
    format!(
        "exit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn path(dir: &Path) -> &str {
    dir.to_str().unwrap()
}

/// Every file of `dir` but the rig's own state, with its bytes.
fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut walk = vec![dir.to_path_buf()];
    while let Some(at) = walk.pop() {
        for entry in std::fs::read_dir(&at).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if entry.file_type().unwrap().is_dir() {
                walk.push(entry.path());
            } else {
                found.push((
                    entry.path().strip_prefix(dir).unwrap().to_path_buf(),
                    std::fs::read(entry.path()).unwrap(),
                ));
            }
        }
    }
    found.sort();
    found
}

fn plays(rig: &Path) -> serde_json::Value {
    let output = mtrack(&["status", "--json", path(rig)]);
    assert_eq!(code(&output), 0, "{}", said(&output));
    serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()["plays"].clone()
}

#[test]
fn a_show_published_pulled_from_its_folder_and_taken_is_the_same_byte_for_byte() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let published = root.path().join("published");
    let rig = root.path().join("rig");
    std::fs::create_dir_all(&rig).unwrap();
    show(&project, 1);

    let output = mtrack(&["publish", path(&project), path(&published)]);
    assert_eq!(code(&output), 0, "{}", said(&output));
    let again = mtrack(&["publish", path(&project), path(&published)]);
    assert_eq!(code(&again), 3, "{}", said(&again));
    let inside = mtrack(&["publish", path(&project), path(&project.join("out"))]);
    assert_eq!(code(&inside), 4, "{}", said(&inside));
    assert!(!project.join("out").exists());

    let pulled = mtrack(&["pull", "--json", "--from", path(&published), path(&rig)]);
    assert_eq!(code(&pulled), 0, "{}", said(&pulled));
    let json: serde_json::Value = serde_json::from_slice(&pulled.stdout).unwrap();
    assert_eq!(json["version"], 1);
    assert_eq!(json["status"]["arrived"]["whole"], true);
    assert_eq!(files(&rig), vec![], "nothing that plays changed");

    let taken = mtrack(&["take", path(&rig)]);
    assert_eq!(code(&taken), 0, "{}", said(&taken));
    assert_eq!(files(&rig), files(&project));

    let already = mtrack(&["pull", "--from", path(&published), path(&rig)]);
    assert_eq!(code(&already), 3, "{}", said(&already));

    show(&project, 2);
    let output = mtrack(&[
        "publish",
        "--prune-keep",
        "1",
        path(&project),
        path(&published),
    ]);
    assert_eq!(code(&output), 0, "{}", said(&output));
    assert!(!published.join("manifests/1.json").exists());
    let pulled = mtrack(&["pull", "--from", path(&published), path(&rig)]);
    assert_eq!(code(&pulled), 0, "{}", said(&pulled));
    assert!(
        String::from_utf8_lossy(&pulled.stdout).starts_with("v2 has arrived. From "),
        "{}",
        said(&pulled)
    );
    assert_eq!(code(&mtrack(&["take", path(&rig)])), 0);
    assert_eq!(files(&rig), files(&project));
}

#[test]
fn a_project_json_naming_a_missing_manifest_exits_75_and_changes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let published = root.path().join("published");
    let rig = root.path().join("rig");
    std::fs::create_dir_all(&rig).unwrap();
    show(&project, 1);
    assert_eq!(
        code(&mtrack(&["publish", path(&project), path(&published)])),
        0
    );
    std::fs::remove_file(published.join("manifests/1.json")).unwrap();
    let pulled = mtrack(&["pull", "--from", path(&published), path(&rig)]);
    assert_eq!(code(&pulled), 75, "{}", said(&pulled));
    assert_eq!(files(&rig), vec![]);
    assert!(!rig.join(".mtrack/arrivals").exists(), "nothing arrived");

    let nothing = root.path().join("nothing");
    std::fs::create_dir_all(&nothing).unwrap();
    let refused = mtrack(&["pull", "--from", path(&nothing), path(&rig)]);
    assert_eq!(code(&refused), 4, "{}", said(&refused));
}

#[test]
fn a_layout_written_by_the_pages_python_publisher_is_pulled_and_taken() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let published = root.path().join("published");
    let rig = root.path().join("rig");
    std::fs::create_dir_all(&rig).unwrap();
    show(&project, 3);
    let script = root.path().join("publish.py");
    std::fs::write(&script, recipe("publish-with-python", "python")).unwrap();
    let ran = Command::new("python3")
        .arg(&script)
        .args([path(&project), path(&published), "3"])
        .output()
        .expect("python3 runs");
    assert_eq!(code(&ran), 0, "{}", said(&ran));

    let pulled = mtrack(&["pull", "--from", path(&published), path(&rig)]);
    assert_eq!(code(&pulled), 0, "{}", said(&pulled));
    let taken = mtrack(&["take", path(&rig)]);
    assert_eq!(code(&taken), 0, "{}", said(&taken));
    assert_eq!(files(&rig), files(&project));
    assert_eq!(plays(&rig), 3);
}

/// The page's two-step copy, run against the reference server while a rig
/// pulls and takes in a loop: a rig never meets a broken version, only one
/// that has arrived (0), one it has (3), or one not all there yet (75).
/// The loop starts once the first version is served: before it, there is
/// no show there, which is refused (4).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn the_two_step_copy_never_shows_a_pulling_rig_a_broken_version() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let published = root.path().join("published");
    let served = root.path().join("served");
    let rig = root.path().join("rig");
    for dir in [&served, &rig] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let server = LayoutServer::serve(&served).await.unwrap();
    let url = server.url.clone();
    const VERSIONS: u64 = 8;

    let publish = {
        let (project, published, served) = (project.clone(), published.clone(), served.clone());
        move |version: u64| {
            let script = recipe("publish-copy-two-step", "sh");
            // Large enough that a copy takes a while, for a pull to meet one
            // part-way.
            show_of(&project, version, 1_000_000);
            let output = mtrack(&["publish", path(&project), path(&published)]);
            assert_eq!(code(&output), 0, "{}", said(&output));
            let copied = Command::new("bash")
                .arg("-euc")
                .arg(&script)
                .env("PUBLISHED", &published)
                .env("DEST", &served)
                .output()
                .unwrap();
            assert_eq!(code(&copied), 0, "{script}\n{}", said(&copied));
        }
    };
    publish(1);
    let publisher = tokio::task::spawn_blocking(move || {
        for version in 2..=VERSIONS {
            publish(version);
        }
    });
    let rig_loop = {
        let rig = rig.clone();
        tokio::task::spawn_blocking(move || {
            let mut codes = Vec::new();
            let mut last = false;
            loop {
                last = last || publisher_done();
                let pulled = mtrack(&["pull", "--from", &url, path(&rig)]);
                codes.push(("pull", code(&pulled), said(&pulled)));
                if code(&pulled) == 0 {
                    let taken = mtrack(&["take", path(&rig)]);
                    codes.push(("take", code(&taken), said(&taken)));
                }
                if last && code(&pulled) == 3 {
                    return codes;
                }
                if codes.len() > 2_000 {
                    return codes;
                }
            }
        })
    };
    publisher.await.unwrap();
    PUBLISHED.store(true, std::sync::atomic::Ordering::SeqCst);
    let codes = rig_loop.await.unwrap();
    for (command, code, said) in &codes {
        let allowed: &[i32] = if *command == "pull" {
            &[0, 3, 75]
        } else {
            &[0]
        };
        assert!(allowed.contains(code), "{command}: {said}");
    }
    assert!(
        codes
            .iter()
            .filter(|(command, _, _)| *command == "take")
            .count()
            >= 1,
        "the rig took at least one version"
    );
    assert_eq!(
        plays(&rig),
        VERSIONS,
        "{:#?}",
        &codes[codes.len().saturating_sub(6)..]
    );
    assert_eq!(files(&rig), files(&project));
}

static PUBLISHED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn publisher_done() -> bool {
    PUBLISHED.load(std::sync::atomic::Ordering::SeqCst)
}
