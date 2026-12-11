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
//! What a rig keeps about its deliveries, in `.mtrack` in the project's
//! directory: a name the project's own manifest leaves out, inside the one
//! directory a packaged player may write to.
//!
//! | Path | Holds |
//! | --- | --- |
//! | `arrivals/next/` | One version waiting to be taken, never read by the player. |
//! | `arrivals/set-aside/v<n>/` | The copies of units a take or a swap did not put in place. |
//! | `arrivals/not-now.json` | Not now, said of what has arrived ([`super::arrival::NotNow`]). |
//! | `delivered.json` | The version last taken, file by file ([`super::record`]). |
//! | `changes.json` | Which unit was changed on the rig, where and when ([`super::changes`]). |
//! | `hashes.json` | The hashes of files already read, by what they are on disk. |
//! | `previous/` | What the last take replaced, to undo it. |
//! | `displaced/`, `swap/` | Files a take or a swap under way has taken out of the project. |
//! | `journal.json` | A take's moves, while they are being made. |
//! | `lock` | Held while a command works on the project. |
//! | `player` | Held by a running player. |
//! | `hub/` | The hub's pairing (the `hub` feature). |

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Serialize, de::DeserializeOwned};

/// The directory's name.
pub const DIR: &str = ".mtrack";

/// How long a command waits for another to let go of the project.
pub const LOCK_WAIT: Duration = Duration::from_secs(30);

/// What a command that waited [`LOCK_WAIT`] for the lock says.
pub const LOCK_HELD: &str = "Another mtrack command is working on this project.";

/// A rig's `.mtrack` directory.
#[derive(Clone, Debug)]
pub struct StateDir {
    project: PathBuf,
    dir: PathBuf,
}

/// Held for as long as a command works on the project; dropping it lets the
/// next one in.
pub struct Lock(#[allow(dead_code)] File);

/// Held by a running player for its whole life, so a command can tell that
/// one is running.
pub struct PlayerMark(#[allow(dead_code)] File);

impl StateDir {
    /// The state directory of the project in `project`. Nothing is made
    /// until something is written.
    pub fn of(project: &Path) -> StateDir {
        StateDir {
            project: project.to_path_buf(),
            dir: project.join(DIR),
        }
    }

    /// The state directory of the project whose player config is at
    /// `config_path`.
    pub fn of_config(config_path: &Path) -> StateDir {
        StateDir::of(&mtrack_core::util::project_dir_of(config_path))
    }

    /// The project's directory.
    pub fn project(&self) -> &Path {
        &self.project
    }

    /// The state directory itself.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn arrivals(&self) -> PathBuf {
        self.dir.join("arrivals")
    }

    /// Where an arrival's files are, as the project would hold them.
    pub fn next(&self) -> PathBuf {
        self.arrivals().join("next")
    }

    /// The copies set aside from version `version`.
    pub fn set_aside(&self, version: u64) -> PathBuf {
        self.arrivals()
            .join("set-aside")
            .join(format!("v{version}"))
    }

    pub fn displaced(&self) -> PathBuf {
        self.dir.join("displaced")
    }

    pub fn swap(&self) -> PathBuf {
        self.dir.join("swap")
    }

    pub fn previous(&self) -> PathBuf {
        self.dir.join("previous")
    }

    pub fn journal(&self) -> PathBuf {
        self.dir.join("journal.json")
    }

    pub fn delivered(&self) -> PathBuf {
        self.dir.join("delivered.json")
    }

    pub fn changes(&self) -> PathBuf {
        self.dir.join("changes.json")
    }

    pub fn hashes(&self) -> PathBuf {
        self.dir.join("hashes.json")
    }

    /// The hub's own files: its pairing and what a pull fetches.
    pub fn hub(&self) -> PathBuf {
        self.dir.join("hub")
    }

    /// Where a hub pull fetched files before they were put in place, as
    /// mtrack did before the hub filled the arrivals folder: read only to
    /// finish such a pull cut short.
    pub fn hub_staging(&self) -> PathBuf {
        self.hub().join("staging")
    }

    /// Where a pull fetches each file to before it is put in `next/`.
    pub fn pulling(&self) -> PathBuf {
        self.arrivals().join("pulling")
    }

    /// The rig's own settings for the sources it pulls from: their headers.
    pub fn sources(&self) -> PathBuf {
        self.dir.join("sources.json")
    }

    /// Takes the lock, waiting up to `wait` for another command to let it
    /// go; after that, the error says another one is working ([`LOCK_HELD`]).
    pub fn lock_waiting(&self, wait: Duration) -> std::io::Result<Lock> {
        self.lock_named("lock", wait)
    }

    /// Takes the lock a pull holds while it fills `next/`, which is not the
    /// project's: a take, an undo or a status goes on meanwhile. Waits as
    /// [`Self::lock_waiting`] does.
    pub fn pull_lock(&self, wait: Duration) -> std::io::Result<Lock> {
        self.lock_named("pull.lock", wait)
    }

    fn lock_named(&self, name: &str, wait: Duration) -> std::io::Result<Lock> {
        std::fs::create_dir_all(&self.dir)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(name))?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Lock(file)),
                Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        LOCK_HELD,
                    ));
                }
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        }
    }

    /// Takes the lock, waiting [`LOCK_WAIT`] at most.
    pub fn lock(&self) -> std::io::Result<Lock> {
        self.lock_waiting(LOCK_WAIT)
    }

    /// Marks the project as having a player running on it, for as long as
    /// the mark is held. None when another player holds it already.
    pub fn mark_player(&self) -> std::io::Result<Option<PlayerMark>> {
        std::fs::create_dir_all(&self.dir)?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("player"))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(PlayerMark(file))),
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        }
    }

    /// Whether a player is running on this project: one holds its mark.
    /// Read without writing, so a user who may not write the project can
    /// still ask.
    pub fn player_running(&self) -> bool {
        let Ok(file) = File::open(self.dir.join("player")) else {
            return false;
        };
        match file.try_lock_shared() {
            Ok(()) => false,
            Err(std::fs::TryLockError::WouldBlock) => true,
            Err(std::fs::TryLockError::Error(_)) => false,
        }
    }
}

/// The JSON at `path`, or None when there is no file.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> std::io::Result<Option<T>> {
    let text = match std::fs::read(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    serde_json::from_slice(&text).map(Some).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{}: {e}", path.display()),
        )
    })
}

/// Puts `dir`'s entries on the disk: the renames into and out of it, which
/// syncing a file does not. Without it the power going can undo a rename
/// that was made, though the file's contents were synced. Windows has no
/// way to sync a directory, and nothing to do.
pub fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Writes `value` to `path` whole or not at all: to a file beside it, synced
/// and renamed over it, and the rename synced. `private` makes it readable
/// by its owner alone.
pub fn write_json<T: Serialize>(path: &Path, value: &T, private: bool) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_vec_pretty(value).map_err(std::io::Error::other)?;
    let staged = path.with_extension("json.new");
    let mut options = File::options();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut file = options.open(&staged)?;
    file.write_all(&text)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&staged, path)?;
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => sync_dir(parent),
        _ => sync_dir(Path::new(".")),
    }
}

/// Removes the file at `path`; one that is not there is no error.
pub fn remove_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Removes `dir` and all in it; one that is not there is no error.
pub fn remove_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_there_until_it_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        assert!(
            read_json::<serde_json::Value>(&state.delivered())
                .unwrap()
                .is_none()
        );
        assert!(!dir.path().join(DIR).exists());
    }

    #[test]
    fn a_command_waits_for_the_lock_and_then_says_another_holds_it() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        let held = state.lock().unwrap();
        let started = Instant::now();
        let refused = state
            .lock_waiting(Duration::from_millis(300))
            .err()
            .unwrap();
        assert!(started.elapsed() >= Duration::from_millis(300));
        assert_eq!(refused.kind(), std::io::ErrorKind::WouldBlock);
        assert_eq!(refused.to_string(), LOCK_HELD);
        drop(held);
        assert!(state.lock_waiting(Duration::ZERO).is_ok());
    }

    #[test]
    fn a_running_player_is_seen_by_its_mark() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        assert!(!state.player_running());
        let mark = state.mark_player().unwrap().unwrap();
        assert!(state.player_running());
        assert!(
            state.mark_player().unwrap().is_none(),
            "one player at a time"
        );
        drop(mark);
        assert!(!state.player_running());
    }

    #[test]
    fn the_state_directory_is_not_part_of_the_project() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mtrack.yaml"), "songs: songs\n").unwrap();
        write_json(&StateDir::of(dir.path()).delivered(), &1, false).unwrap();
        let manifest = mtrack_core::project::Manifest::of_dir(dir.path()).unwrap();
        assert_eq!(manifest.files.keys().collect::<Vec<_>>(), ["mtrack.yaml"]);
    }
}
