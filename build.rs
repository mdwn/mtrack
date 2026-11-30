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
use std::{env, error::Error, path::PathBuf, process::Command};

/// Check that a pkg-config library is available and print a helpful message if not.
fn check_lib(lib: &str, package_hint: &str) {
    let status = Command::new("pkg-config").args(["--exists", lib]).status();
    match status {
        Ok(s) if s.success() => {}
        _ => {
            println!(
                "cargo:warning=System library '{lib}' not found. \
                 Install it (e.g. `apt install {package_hint}`) or run: ./setup.sh"
            );
        }
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    // Check for required system libraries early so the user gets a clear message
    // instead of cryptic linker errors.
    if Command::new("pkg-config").arg("--version").status().is_ok() {
        if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
            check_lib("alsa", "libasound2-dev");
            check_lib("libudev", "libudev-dev");
            // Only the Bluetooth controller links it (the `ble` feature).
            if env::var_os("CARGO_FEATURE_BLE").is_some() {
                check_lib("dbus-1", "libdbus-1-dev");
            }
        }
        check_lib("openssl", "libssl-dev");
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);

    tonic_prost_build::configure()
        .file_descriptor_set_path(out_dir.join("player_descriptor.bin"))
        // A `Watch` event is one message of a stream, made and sent; its
        // largest case is the playback.
        .type_attribute(
            "player.v1.WatchEvent.event",
            "#[allow(clippy::large_enum_variant)]",
        )
        .compile_protos(&["src/proto/player/v1/player.proto"], &["src/proto"])?;

    // The Bluetooth envelope: messages only, no service.
    tonic_prost_build::configure()
        .build_client(false)
        .build_server(false)
        .compile_protos(&["src/proto/ble/v1/ble.proto"], &["src/proto"])?;

    // Embed git hash.
    let git_hash = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=MTRACK_GIT_HASH={git_hash}");

    // Embed build timestamp (UTC, ISO 8601).
    let build_time = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ");
    println!("cargo:rustc-env=MTRACK_BUILD_TIME={build_time}");

    // Re-run when the proto definition changes.
    println!("cargo:rerun-if-changed=src/proto/player/v1/player.proto");
    println!("cargo:rerun-if-changed=src/proto/ble/v1/ble.proto");

    // Re-run when the commit changes: HEAD (which branch) and the refs (where
    // it points), wherever git keeps them; a worktree's HEAD is its own, its
    // refs the main repository's. Only paths that exist: cargo reruns a build
    // script on every build for one that does not, and this one stamps the
    // time, so the player was rebuilt every time outside a plain checkout (a
    // worktree, a source tarball, a crates.io build).
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
    };
    let common = git(&["rev-parse", "--git-common-dir"]);
    let watched = [
        git(&["rev-parse", "--git-path", "HEAD"]),
        common.as_ref().map(|dir| dir.join("refs")),
        common.as_ref().map(|dir| dir.join("packed-refs")),
    ];
    for path in watched.into_iter().flatten().filter(|path| path.exists()) {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    Ok(())
}
