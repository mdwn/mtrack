// Copyright (C) 2027 Michael Wilson <mike@mdwn.dev>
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
//! What a rig and the mtrack hub say to each other: JSON over HTTPS, under
//! [`API`]. Every request to the hub but pairing carries the rig's token as
//! a bearer token. A file's `PUT` goes where the hub says, which may be
//! storage of its own; the token goes with it only when that is the hub.
//!
//! | Request | Does |
//! | --- | --- |
//! | `POST pairings` | Starts a pairing: a code for a person to enter in the hub. |
//! | `POST pairings/token` | Asks whether the code was entered; the rig's token once it was. |
//! | `GET project` | The project this rig is paired to, the revision it is to be on, and the newest. |
//! | `GET revisions/{id}/manifest` | A revision's files. |
//! | `POST blobs/missing` | Which of these files the hub lacks, and where to send each. |
//! | `PUT` (the URL given) | One file's bytes, or one part's. |
//! | `POST blobs/{sha256}/sent` | Every part of the file has been sent: 204 once the hub has it, 202 while it is still reading it, to be asked again. |
//! | `POST revisions` | A new revision: a manifest whose files the hub now has. |
//! | `GET blobs/{sha256}` | One file's bytes. |
//! | `PUT rig` | Where this rig stands: the revision it plays, what has arrived, what it kept, its last take. |
//!
//! Pairing is the OAuth device authorization grant (RFC 8628) in shape: the
//! rig polls while a person approves.
//!
//! Here, and not with the player's client, so that the client and a hub
//! share one definition: these are only the messages, with no network code.

use std::collections::BTreeMap;

use super::Manifest;
use serde::{Deserialize, Serialize};

/// The path every request is under, after the hub's address.
pub const API: &str = "/api/rig/v1";

/// `POST pairings`: what the rig calls itself, for the person approving.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairingRequest {
    pub rig_name: String,
}

/// A pairing under way.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PairingStarted {
    /// What the rig asks for its token with. Never shown.
    pub device_code: String,
    /// What a person enters in the hub.
    pub user_code: String,
    /// Where they enter it.
    pub verification_uri: String,
    /// Seconds until the code is no good.
    pub expires_in: u64,
    /// Seconds to leave between asks.
    pub interval: u64,
}

/// `POST pairings/token`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TokenRequest {
    pub device_code: String,
}

/// Something with an id and a name a person gave it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// A pairing a person approved.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Paired {
    /// The rig's token: for this rig and this project only.
    pub token: String,
    pub rig: Named,
    pub project: Named,
}

/// What the hub says when it refuses. `error` is one of the words below or
/// any other; `message` is for a person.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// `pairings/token`: nobody has entered the code yet.
pub const AUTHORIZATION_PENDING: &str = "authorization_pending";
/// `pairings/token`: asked too often; leave longer between asks.
pub const SLOW_DOWN: &str = "slow_down";
/// `pairings/token`: the code ran out.
pub const EXPIRED_TOKEN: &str = "expired_token";
/// `pairings/token`: the person refused.
pub const ACCESS_DENIED: &str = "access_denied";
/// `revisions`: the project moved on from the revision this one was made
/// from.
pub const NOT_CURRENT: &str = "not_current";
/// `revisions`: the project would not load.
pub const INVALID_PROJECT: &str = "invalid_project";

/// One saved state of a project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub id: String,
    /// Counted from 1 in the order they were saved.
    pub number: u64,
}

/// `GET project`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProjectState {
    pub project: Named,
    /// The revision this rig is to be on, its target: the one whoever
    /// decides for the rig last took for it. A rig takes it by itself once
    /// it has it whole and nothing plays. None for a project nothing has
    /// been uploaded to.
    pub revision: Option<Revision>,
    /// The project's newest revision, which a rig fetches into its
    /// arrivals as soon as it can and never takes for being newest. Absent
    /// from a hub that predates it; a rig then reads it as `revision`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<Newest>,
}

/// `GET project`'s newest revision, with who sent it and when, for the rig
/// to say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Newest {
    pub id: String,
    pub number: u64,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<String>,
    /// A person's name, as the hub shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_by: Option<String>,
}

impl Newest {
    pub fn revision(&self) -> Revision {
        Revision {
            id: self.id.clone(),
            number: self.number,
        }
    }
}

impl From<&Revision> for Newest {
    /// A revision with nothing said of who sent it.
    fn from(revision: &Revision) -> Newest {
        Newest {
            id: revision.id.clone(),
            number: revision.number,
            sent_at: None,
            sent_by: None,
        }
    }
}

impl ProjectState {
    /// The newest revision, as the hub names it or, from a hub that does
    /// not, the target.
    pub fn newest(&self) -> Option<Newest> {
        self.newest
            .clone()
            .or_else(|| self.revision.as_ref().map(Newest::from))
    }

    /// The target, with who sent it and when if it is the newest.
    pub fn target(&self) -> Option<Newest> {
        let target = self.revision.as_ref()?;
        Some(
            self.newest
                .clone()
                .filter(|newest| newest.id == target.id)
                .unwrap_or_else(|| Newest::from(target)),
        )
    }
}

/// `POST blobs/missing`: the hashes of files a rig is about to name in a
/// revision.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MissingRequest {
    pub sha256: Vec<String>,
    /// How long each file is, by its hash. A rig that says so can send a file
    /// in parts ([`Upload::parts`]); a hub that does not know the field
    /// ignores it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sizes: BTreeMap<String, u64>,
}

/// Where to send a file the hub lacks: a `PUT` of its bytes to `url` with
/// `headers`. The URL is the hub's to choose, and need not be on the hub.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Upload {
    pub sha256: String,
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// The parts of the file that have not come, each with an address of its
    /// own, to be sent in place of the `PUT` to `url`; then the hub is told
    /// (`POST blobs/{sha256}/sent`). Empty when all have come and the hub has
    /// yet to be told. Their addresses are good for a while: asked for again,
    /// the hub gives new ones, for what is left. Only for a file whose length
    /// the rig said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<UploadPart>>,
}

/// A part of a file: a `PUT` to `url` of its `size` bytes from `at` on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UploadPart {
    pub at: u64,
    pub size: u64,
    pub url: String,
}

/// The answer to [`MissingRequest`].
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MissingResponse {
    pub missing: Vec<Upload>,
}

/// `POST revisions`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewRevision {
    /// The revision this one was made from: the one the rig was on. The hub
    /// refuses ([`NOT_CURRENT`]) when that is no longer the project's
    /// current one, so one rig's upload cannot silently undo another's.
    pub base: Option<String>,
    pub manifest: Manifest,
}

/// `PUT rig`: where the rig stands, sent after every fetch, take, undo and
/// swap, and when it asks `GET project`.
///
/// Every field but `revision` is optional both ways: a hub that predates
/// one ignores it, and a rig that predates it sends none. A rig that sends
/// `waits_for_song` sends a whole report, so from such a rig an absent
/// `arrived`, `taken`, `playing` or `declined` means there is none, and an
/// empty `kept` that nothing is kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RigReport {
    /// The revision whose files the rig plays, as it took them. None when
    /// what it plays is not one of the hub's (nothing taken, or taken from
    /// another source).
    pub revision: Option<String>,
    /// The host this rig's player picks its hardware profile by
    /// ([`crate::config::resolve_hostname`]: `MTRACK_HOSTNAME`, else the
    /// machine's hostname), so the hub can tell which of a project's
    /// profiles the rig plays ([`crate::config::profile::profile_for_host`]).
    /// Absent from a rig that predates it; a hub that predates it ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// The hub's revision in the rig's arrivals folder, as far as it has
    /// arrived. Absent when nothing from the hub is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrived: Option<ArrivedReport>,
    /// The units the rig plays as changed on the rig, rather than as the
    /// revision it took has them: kept by a take, or changed since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<Vec<KeptReport>>,
    /// When and where the revision the rig plays was taken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub taken: Option<TakenReport>,
    /// Whether a take waits for the song playing to end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits_for_song: Option<bool>,
    /// The song playing, paused or fading out, by its name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playing: Option<String>,
    /// "Not now" pressed at the rig for the revision in its arrivals, or a
    /// take of it that waited for a song cancelled there: the rig's own
    /// move, which keeps it on `revision`. Sent until the rig is told
    /// another target, or takes something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declined: Option<DeclinedReport>,
}

/// `PUT rig`'s `arrived`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArrivedReport {
    /// The revision's id.
    pub revision: String,
    /// Whether every file is there at its length. Its hashes are checked
    /// when it is taken.
    pub whole: bool,
    pub have_bytes: u64,
    pub total_bytes: u64,
}

/// Where something was done on the rig, as `PUT rig` says it: `where` is
/// one of [`WHERE`], and `device` the name of the phone it came from (as
/// the app says it) or the Unix user of a terminal, when there is one.
pub const WHERE: &[&str] = &["web", "phone", "terminal", "mcp", "by_hand", "hub"];

/// `PUT rig`'s `kept`: a unit changed on the rig.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptReport {
    /// The unit's path: a song's folder, or a file of its own.
    pub unit: String,
    /// How a person names it: a song by its folder's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// One of [`WHERE`] but `hub`.
    #[serde(rename = "where")]
    pub place: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// When (RFC 3339). Absent for a unit removed by hand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
}

/// `PUT rig`'s `taken`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakenReport {
    /// The revision taken; None for a version taken from another source.
    pub revision: Option<String>,
    /// RFC 3339, by the rig's clock.
    pub at: String,
    /// One of [`WHERE`] but `by_hand`: `hub` when the rig carried out the
    /// target it was given, else where at the rig Take was pressed.
    #[serde(rename = "where")]
    pub place: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

/// `PUT rig`'s `declined`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclinedReport {
    /// The revision declined.
    pub revision: String,
    /// RFC 3339.
    pub at: String,
    /// One of [`WHERE`] but `by_hand` and `hub`.
    #[serde(rename = "where")]
    pub place: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rig_and_a_hub_that_know_no_parts_are_understood() {
        let asked: MissingRequest = serde_json::from_str(r#"{"sha256":["aa"]}"#).unwrap();
        assert!(asked.sizes.is_empty());
        assert_eq!(
            serde_json::to_value(&asked).unwrap(),
            serde_json::json!({ "sha256": ["aa"] })
        );
        let whole = serde_json::json!({ "sha256": "aa", "url": "https://hub/aa", "headers": {} });
        let upload: Upload = serde_json::from_value(whole.clone()).unwrap();
        assert_eq!(upload.parts, None);
        assert_eq!(serde_json::to_value(&upload).unwrap(), whole);
    }

    #[test]
    fn a_report_without_a_hostname_reads_as_one_that_says_none() {
        let report: RigReport = serde_json::from_str(r#"{"revision":"r1"}"#).unwrap();
        assert_eq!(report.revision.as_deref(), Some("r1"));
        assert_eq!(report.hostname, None);
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            serde_json::json!({ "revision": "r1" })
        );
    }

    #[test]
    fn a_whole_report_reads_as_it_was_sent() {
        let sent = serde_json::json!({
            "revision": "r15",
            "hostname": "club-rig",
            "arrived": { "revision": "r16", "whole": false, "have_bytes": 130, "total_bytes": 240 },
            "kept": [{
                "unit": "songs/Hold On",
                "name": "Hold On",
                "where": "phone",
                "device": "Moose's iPhone",
                "at": "2026-12-09T16:40:00Z"
            }],
            "taken": { "revision": "r15", "at": "2026-12-09T18:02:00Z", "where": "hub" },
            "waits_for_song": true,
            "playing": "Hold On",
            "declined": { "revision": "r16", "at": "2026-12-09T18:10:00Z", "where": "web" }
        });
        let report: RigReport = serde_json::from_value(sent.clone()).unwrap();
        assert_eq!(report.kept.as_ref().unwrap()[0].place, "phone");
        assert_eq!(report.taken.as_ref().unwrap().place, "hub");
        assert_eq!(serde_json::to_value(&report).unwrap(), sent);
    }

    #[test]
    fn a_hub_that_names_no_newest_has_its_target_as_the_newest() {
        let before: ProjectState = serde_json::from_value(serde_json::json!({
            "project": { "id": "p", "name": "The Lanterns" },
            "revision": { "id": "r15", "number": 15 }
        }))
        .unwrap();
        assert_eq!(before.newest, None);
        let newest = before.newest().unwrap();
        assert_eq!((newest.id.as_str(), newest.number), ("r15", 15));

        let after: ProjectState = serde_json::from_value(serde_json::json!({
            "project": { "id": "p", "name": "The Lanterns" },
            "revision": { "id": "r15", "number": 15 },
            "newest": { "id": "r16", "number": 16, "sent_at": "2026-12-08T17:20:00Z", "sent_by": "Alex" }
        }))
        .unwrap();
        let newest = after.newest().unwrap();
        assert_eq!(newest.revision().number, 16);
        assert_eq!(newest.sent_by.as_deref(), Some("Alex"));
        // The target is said with who sent it only when it is the newest.
        assert_eq!(after.target().unwrap().sent_by, None);
        let mut taken = after.clone();
        taken.revision = Some(newest.revision());
        assert_eq!(taken.target(), Some(newest));
    }

    #[test]
    fn a_hub_that_knows_only_the_revision_reads_a_report_with_a_hostname() {
        /// `RigReport` as a hub built before the hostname has it.
        #[derive(Deserialize)]
        struct Before {
            revision: Option<String>,
        }
        let sent = serde_json::to_string(&RigReport {
            revision: Some("r1".to_string()),
            hostname: Some("stage-left".to_string()),
            ..RigReport::default()
        })
        .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&sent).unwrap(),
            serde_json::json!({ "revision": "r1", "hostname": "stage-left" })
        );
        let read: Before = serde_json::from_str(&sent).unwrap();
        assert_eq!(read.revision.as_deref(), Some("r1"));
    }
}
