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

//! The rsync recipes of the docs' Delivering page, run as the page gives
//! them against a project in a temporary directory, with the `mtrack` this
//! build made; and `rsync --inplace`, which the page forbids, shown to
//! change the project in a way the rig then reports.
//!
//! The recipe for another machine runs with an `ssh` that runs its command
//! here, which is what `rsync` reaches the rig through too.

use std::path::{Path, PathBuf};
use std::process::Command;

const PAGE: &str = include_str!("../docs/src/deployment/delivering.md");

/// The shell block after `<!-- tested: <name> -->` on the page.
fn recipe(name: &str) -> String {
    let marker = format!("<!-- tested: {name} -->\n```sh\n");
    let start = PAGE
        .find(&marker)
        .unwrap_or_else(|| panic!("the page has no recipe {name}"))
        + marker.len();
    let end = PAGE[start..].find("```").unwrap() + start;
    PAGE[start..end].to_string()
}

fn write(root: &Path, path: &str, contents: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, contents).unwrap();
}

fn read(root: &Path, path: &str) -> String {
    std::fs::read_to_string(root.join(path)).unwrap()
}

fn song(name: &str, note: &str) -> String {
    format!("kind: song\nname: {name}\n# {note}\n")
}

/// Neon at `version`. Each version's file is a length of its own: rsync
/// passes over a file of the same length and time, and two versions
/// written in the same second would have the same time.
fn neon(version: u64) -> String {
    song(
        "Neon",
        &format!("v{version}{}", "+".repeat(version as usize)),
    )
}

/// A show at `version`: two songs, Neon saying which version it is.
fn show(root: &Path, version: u64) {
    write(root, "mtrack.yaml", "songs: songs\n");
    write(root, "songs/Hold On/song.yaml", &song("Hold On", "v14"));
    write(root, "songs/Neon/song.yaml", &neon(version));
}

/// A directory with `mtrack` (this build's) and, for the recipe from
/// another machine, an `ssh` that runs its command here.
fn bin_dir(root: &Path) -> PathBuf {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_mtrack"), bin.join("mtrack")).unwrap();
        let ssh = bin.join("ssh");
        std::fs::write(
            &ssh,
            "#!/bin/sh\n# The host goes; the command runs here.\nshift\nexec sh -c \"$*\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    bin
}

/// Runs `script` with `bash -eu`, `bin` first on the path and `vars` set.
fn run(script: &str, bin: &Path, vars: &[(&str, &Path)], version: u64) -> std::process::Output {
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let mut command = Command::new("bash");
    command
        .arg("-euc")
        .arg(script)
        .env("PATH", path)
        .env("VERSION", version.to_string())
        .env_remove("MTRACK_PATH");
    for (name, value) in vars {
        command.env(name, value);
    }
    let output = command.output().expect("bash runs");
    assert!(
        output.status.success(),
        "{script}\nexit {:?}\nstdout: {}\nstderr: {}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn status(project: &Path) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_mtrack"))
        .args(["status", "--json"])
        .arg(project)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

/// Delivers v14 and then v15 to a rig by `recipe`, with `extra` set.
fn delivers_by(recipe_name: &str, extra: &[(&str, &Path)]) {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    show(&project, 14);
    let bin = bin_dir(root.path());
    let script = recipe(recipe_name);

    // The version the rig has, delivered first, as a rig's first take is.
    let v14 = root.path().join("v14");
    show(&v14, 14);
    let mut vars: Vec<(&str, &Path)> = vec![("PROJECT", &project), ("SHOW", &v14)];
    vars.extend_from_slice(extra);
    run(&script, &bin, &vars, 14);
    assert_eq!(status(&project)["plays"], 14);

    let v15 = root.path().join("v15");
    show(&v15, 15);
    vars[1] = ("SHOW", &v15);
    let output = run(&script, &bin, &vars, 15);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("This rig plays v15."),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_eq!(read(&project, "songs/Neon/song.yaml"), neon(15));
    let status = status(&project);
    assert_eq!(status["plays"], 15);
    assert_eq!(status["changed_here"], serde_json::json!([]));
    assert_eq!(status["arrived"], serde_json::Value::Null);
    assert_eq!(status["undo"]["back_to"], 14);
}

#[cfg(unix)]
#[test]
fn the_recipe_on_the_rig_delivers_a_version() {
    delivers_by("delivering-on-the-rig", &[]);
}

#[cfg(unix)]
#[test]
fn the_recipe_from_another_machine_delivers_a_version() {
    delivers_by(
        "delivering-from-another-machine",
        &[("RIG", Path::new("rig.invalid"))],
    );
}

#[cfg(unix)]
#[test]
fn a_copy_in_place_into_the_arrivals_folder_changes_the_project_and_is_reported() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    show(&project, 14);
    let bin = bin_dir(root.path());
    let v14 = root.path().join("v14");
    show(&v14, 14);
    run(
        &recipe("delivering-on-the-rig"),
        &bin,
        &[("PROJECT", &project), ("SHOW", &v14)],
        14,
    );

    let v15 = root.path().join("v15");
    show(&v15, 15);
    run(
        "mtrack arrivals open \"$PROJECT\"\n\
         rsync -a --inplace \"$SHOW/\" \"$PROJECT/.mtrack/arrivals/next/\"\n",
        &bin,
        &[("PROJECT", &project), ("SHOW", &v15)],
        15,
    );
    assert_eq!(
        read(&project, "songs/Neon/song.yaml"),
        neon(15),
        "written through the link, the live file changed"
    );
    let status = status(&project);
    assert_eq!(status["plays"], 14, "nothing was taken");
    assert_eq!(
        status["changed_here"],
        serde_json::json!([{
            "unit": "songs/Neon",
            "where": "by_hand",
            "device": null,
            "at": status["changed_here"][0]["at"],
        }])
    );
    assert_eq!(
        status["arrived"],
        serde_json::Value::Null,
        "nor did anything arrive"
    );
}

#[cfg(unix)]
#[test]
fn a_take_of_a_partial_arrival_exits_3_and_one_that_does_not_load_exits_4() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    show(&project, 14);
    let mtrack = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mtrack"))
            .args(args)
            .arg(&project)
            .output()
            .unwrap()
    };
    // The rig takes the version it has, v14, first.
    let next = project.join(".mtrack/arrivals/next");
    show(&next, 14);
    write(&next, ".arrival.json", r#"{"format": 1, "version": 14}"#);
    assert_eq!(mtrack(&["take"]).status.code(), Some(0));

    show(&next, 15);
    write(
        &next,
        ".arrival.json",
        r#"{"format": 1, "version": 15, "files": {"songs/Neon/click.flac": {"sha256": "0000000000000000000000000000000000000000000000000000000000000000", "size": 9}}}"#,
    );
    let partial = mtrack(&["take", "--json"]);
    assert_eq!(partial.status.code(), Some(3));
    let said: serde_json::Value = serde_json::from_slice(&partial.stdout).unwrap();
    assert_eq!(said["error"]["kind"], "nothing");

    write(&next, ".arrival.json", r#"{"format": 1, "version": 15}"#);
    write(&next, "mtrack.yaml", "songs: [not, a, path]\n");
    let broken = mtrack(&["take"]);
    assert_eq!(broken.status.code(), Some(4));
    assert!(
        String::from_utf8_lossy(&broken.stderr).starts_with("v15 can't be taken: "),
        "{}",
        String::from_utf8_lossy(&broken.stderr)
    );
    assert_eq!(read(&project, "songs/Neon/song.yaml"), neon(14));
    assert_eq!(read(&project, "mtrack.yaml"), "songs: songs\n");
}
