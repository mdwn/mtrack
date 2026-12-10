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
//! `delivered.json`: the version a rig last took, file by file, and who took
//! it from where. What a rig's files are compared with to tell which units
//! were changed on the rig since ([`super::take`]).

use std::collections::BTreeMap;

use mtrack_core::project::{FileEntry, Manifest};
use serde::{Deserialize, Serialize};

use super::state::{StateDir, read_json, remove_file, write_json};

/// The format this build writes and reads.
pub const FORMAT: u32 = 1;

/// Where a change, or a take, was made. mtrack has no user accounts, so
/// this is a place and, for a phone or a terminal, a name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Where {
    /// The web page.
    Web,
    /// The phone app, over Bluetooth or Wi-Fi.
    Phone,
    /// mtrack's MCP.
    Mcp,
    /// The command line.
    Terminal,
    /// A file changed with no mtrack edit: seen by its hash alone.
    ByHand,
    /// The hub, carrying out a Take pressed there.
    Hub,
}

impl Where {
    /// Its name in JSON and on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Where::Web => "web",
            Where::Phone => "phone",
            Where::Mcp => "mcp",
            Where::Terminal => "terminal",
            Where::ByHand => "by_hand",
            Where::Hub => "hub",
        }
    }
}

impl std::str::FromStr for Where {
    type Err = String;

    fn from_str(name: &str) -> Result<Where, String> {
        [
            Where::Web,
            Where::Phone,
            Where::Mcp,
            Where::Terminal,
            Where::ByHand,
            Where::Hub,
        ]
        .into_iter()
        .find(|place| place.as_str() == name)
        .ok_or_else(|| format!("{name} is not a place a change is made"))
    }
}

/// Where something was done, and the name of the device or user it came
/// from when there is one (a phone's name, a terminal's Unix user).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct By {
    #[serde(rename = "where")]
    pub place: Where,
    #[serde(default)]
    pub device: Option<String>,
}

impl By {
    pub fn new(place: Where) -> By {
        By {
            place,
            device: None,
        }
    }

    /// The command line, named by the Unix user running it.
    pub fn terminal() -> By {
        By {
            place: Where::Terminal,
            device: std::env::var("USER")
                .or_else(|_| std::env::var("LOGNAME"))
                .ok()
                .filter(|user| !user.is_empty()),
        }
    }
}

/// The version a rig last took.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delivered {
    pub format: u32,
    /// Its number. None for the files a rig had before its first take,
    /// which an undo of that take goes back to.
    pub version: Option<u64>,
    /// Where it came from, as it is said: "the hub", a host, a folder.
    #[serde(default)]
    pub source: Option<String>,
    /// The source's own name for the version, when it has one (the hub's
    /// revision id).
    #[serde(default)]
    pub source_id: Option<String>,
    /// When it was taken (RFC 3339), and where.
    #[serde(default)]
    pub taken_at: Option<String>,
    #[serde(default)]
    pub taken: Option<By>,
    /// Its files. None when they are not known: the next take is then a
    /// first take ([`super::take`]).
    pub files: Option<BTreeMap<String, FileEntry>>,
}

impl Delivered {
    /// A version whose files are `manifest`.
    pub fn of(version: Option<u64>, manifest: &Manifest) -> Delivered {
        Delivered {
            format: FORMAT,
            version,
            source: None,
            source_id: None,
            taken_at: None,
            taken: None,
            files: Some(manifest.files.clone()),
        }
    }

    /// Its files as a manifest, when they are known.
    pub fn manifest(&self) -> Option<Manifest> {
        self.files.clone().map(|files| Manifest { files })
    }
}

/// The time now, as delivered records and changes write it.
pub fn now() -> String {
    jiff::Timestamp::now().to_string()
}

impl StateDir {
    /// The version last taken, if any.
    pub fn delivered_record(&self) -> std::io::Result<Option<Delivered>> {
        read_json(&self.delivered())
    }

    /// Records the version taken, or that none was (`None`).
    pub fn set_delivered(&self, record: Option<&Delivered>) -> std::io::Result<()> {
        match record {
            Some(record) => write_json(&self.delivered(), record, false),
            None => remove_file(&self.delivered()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let state = StateDir::of(dir.path());
        let mut record = Delivered::of(Some(15), &Manifest::default());
        record.taken = Some(By {
            place: Where::Phone,
            device: Some("Moose's iPhone".into()),
        });
        state.set_delivered(Some(&record)).unwrap();
        assert_eq!(state.delivered_record().unwrap(), Some(record));
        let text = std::fs::read_to_string(state.delivered()).unwrap();
        assert!(text.contains("\"where\": \"phone\""), "{text}");
        state.set_delivered(None).unwrap();
        assert_eq!(state.delivered_record().unwrap(), None);
    }

    #[test]
    fn a_change_by_hand_is_named_as_the_status_names_it() {
        assert_eq!(
            serde_json::to_string(&Where::ByHand).unwrap(),
            format!("\"{}\"", Where::ByHand.as_str())
        );
    }
}
