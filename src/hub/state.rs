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
//! What a rig keeps about the hub, in `.mtrack/hub` in the project's
//! directory ([`crate::deliver::state`]): its pairing in `rig.json`, and
//! the files a pull fetches in `staging/` until they are put in place. The
//! version the project's files are at is the delivery record's
//! (`.mtrack/delivered.json`), whichever source it came from.

use mtrack_core::project::Manifest;
use serde::{Deserialize, Serialize};

use super::protocol::{Named, Revision};
use crate::deliver::record::{By, Delivered, FORMAT};
use crate::deliver::state::{StateDir, read_json, remove_dir, write_json};

/// How the hub is named as a source.
pub const SOURCE: &str = crate::deliver::words::HUB;

/// The hub this rig is paired with.
#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub hub: String,
    pub token: String,
    pub rig: Named,
    pub project: Named,
}

// By hand, to leave the token out of anything printed.
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("hub", &self.hub)
            .field("rig", &self.rig)
            .field("project", &self.project)
            .finish_non_exhaustive()
    }
}

/// The hub's pairing for the project of `state`, if it is paired.
pub fn credentials(state: &StateDir) -> std::io::Result<Option<Credentials>> {
    read_json(&state.hub().join("rig.json"))
}

/// Saves the rig's token, readable by its owner alone.
pub fn set_credentials(state: &StateDir, credentials: &Credentials) -> std::io::Result<()> {
    write_json(&state.hub().join("rig.json"), credentials, true)
}

/// The hub's revision a delivery record names, when it is one of the hub's.
pub fn revision(record: &Delivered) -> Option<Revision> {
    Some(Revision {
        id: record.source_id.clone()?,
        number: record.version?,
    })
}

/// A record of the project's files, `manifest`, as the hub's `revision`:
/// taken as `taken` (a pull), or not taken at all (an upload).
pub fn record(revision: &Revision, manifest: &Manifest, taken: Option<By>) -> Delivered {
    Delivered {
        format: FORMAT,
        version: Some(revision.number),
        source: Some(SOURCE.to_string()),
        source_id: Some(revision.id.clone()),
        taken_at: taken.as_ref().map(|_| crate::deliver::record::now()),
        taken,
        files: Some(manifest.files.clone()),
    }
}

/// Forgets everything about deliveries but the pairing: the version the
/// files are recorded as, the undo, and anything a pull left half-fetched.
/// For a project paired anew, which is not the one those were about.
pub fn forget_sync(state: &StateDir) -> std::io::Result<()> {
    state.set_delivered(None)?;
    for dir in [state.hub_staging(), state.displaced(), state.previous()] {
        remove_dir(&dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn credentials_for_test() -> Credentials {
        Credentials {
            hub: "https://hub.example".into(),
            token: "secret".into(),
            rig: Named {
                id: "r1".into(),
                name: "Stage left".into(),
            },
            project: Named {
                id: "p1".into(),
                name: "The show".into(),
            },
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_token_is_its_owners_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        set_credentials(&state, &credentials_for_test()).unwrap();
        let mode = std::fs::metadata(state.hub().join("rig.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(credentials(&state).unwrap().unwrap().token, "secret");
    }

    #[test]
    fn the_token_is_not_printed() {
        let printed = format!("{:?}", credentials_for_test());
        assert!(!printed.contains("secret"), "{printed}");
    }
}
