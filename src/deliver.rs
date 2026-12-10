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
//! How a version of a project reaches a rig, from any source: the source
//! only fills a landing folder beside the project (`.mtrack/arrivals/next`),
//! the rig says what has arrived, and nothing the player reads changes until
//! someone takes it. A take applies a whole arrival, one that loads with the
//! player's own loader, when no song is playing ([`take`]); it keeps any unit
//! changed on the rig and sets the arrival's copy aside, and it can be
//! undone with no network. The folder's contract, for whatever fills it, is
//! `docs/src/deployment/delivering.md`.
//!
//! The moves are journaled ([`apply`]), so a take cut short is finished by
//! the next mtrack command or by the player before it reads the project.
//! What a rig keeps is in `.mtrack` ([`state`]). The hub's pull
//! (`crate::hub`) puts its versions in place through the same moves and
//! the same record. [`pull`] fills the folder from a published show (the
//! static layout, `docs/src/deployment/publishing.md`).

pub mod apply;
pub mod arrival;
pub mod changes;
pub mod hashes;
pub mod migrate;
pub mod pull;
pub mod record;
pub mod state;
pub mod take;
pub mod units;
pub mod words;

use std::path::Path;

/// Runs `work` on the blocking pool: every delivery step waits for locks,
/// and reads and moves files, which must not hold up the async runtime a
/// player runs on.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, take::DeliverError> + Send + 'static,
) -> Result<T, take::DeliverError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| take::DeliverError::Io(std::io::Error::other(e.to_string())))?
}

/// Readies the project whose player config is at `config_path` for the
/// player to read: a rig's state from before deliveries is moved into
/// `.mtrack`, and a take cut short is finished, so the player does not start
/// on a project part-way between two versions when that can be helped. True
/// when a take was finished. An error is one still unfinished; the caller
/// decides whether to start anyway. Nothing is made for a project that has
/// neither.
pub fn ready(config_path: &Path) -> Result<bool, take::DeliverError> {
    let state = state::StateDir::of_config(config_path);
    if !apply::pending(&state) && !state.project().join(migrate::OLD_DIR).is_dir() {
        return Ok(false);
    }
    let pending = apply::pending(&state);
    drop(take::lock(&state)?);
    Ok(pending)
}
