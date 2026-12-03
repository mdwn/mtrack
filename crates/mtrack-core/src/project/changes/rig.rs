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
//! The rig's changes, summed up: each hardware profile's routing track by
//! track and its other settings by key, each venue's fixtures by name, the
//! player config's settings by key; and the files nothing else accounts
//! for.

use std::collections::BTreeSet;

use super::snapshot::Snapshot;
use super::{At, Change, What, differing_parts};
use crate::config::Profile;
use crate::edit::config::ConfigPart;
use crate::edit::profile::ProfilePart;

pub(super) fn describe(old: &Snapshot, new: &Snapshot, changes: &mut Vec<Change>) {
    profiles(old, new, changes);
    venues(old, new, changes);
    let keys: Vec<&'static str> = ConfigPart::ALL
        .iter()
        .map(|part| part.key())
        // Each profile's own, above.
        .filter(|key| *key != "profiles")
        .collect();
    let parts = differing_parts(&old.player, &new.player, &keys);
    if !parts.is_empty() {
        changes.push(Change {
            at: At::Config {
                file: new.config_file.clone(),
            },
            what: What::ConfigSettings { parts },
        });
    }
}

fn profiles(old: &Snapshot, new: &Snapshot, changes: &mut Vec<Change>) {
    let mut ids: Vec<&str> = old
        .profiles
        .iter()
        .chain(&new.profiles)
        .map(|p| p.id.as_str())
        .collect();
    ids.sort();
    ids.dedup();
    for id in ids {
        let was = old.profiles.iter().find(|p| p.id == id);
        let now = new.profiles.iter().find(|p| p.id == id);
        let Some(here) = now.or(was) else { continue };
        let at = At::Profile {
            profile: here.key.clone(),
            file: here.file.clone(),
        };
        let mut push = |what| {
            changes.push(Change {
                at: at.clone(),
                what,
            })
        };
        match (was, now) {
            (None, Some(_)) => push(What::ProfileAdded),
            (Some(_), None) => push(What::ProfileRemoved),
            (Some(was), Some(now)) => profile(&was.profile, &now.profile, &mut push),
            (None, None) => {}
        }
    }
}

fn profile(was: &Profile, now: &Profile, push: &mut impl FnMut(What)) {
    let routing = |p: &Profile| {
        p.audio_config()
            .map(|audio| audio.track_mappings().clone())
            .unwrap_or_default()
    };
    let (from, to) = (routing(was), routing(now));
    let mut tracks: Vec<&String> = from.keys().collect();
    tracks.extend(to.keys().filter(|t| !from.contains_key(*t)));
    for track in tracks {
        let (a, b) = (from.get(track), to.get(track));
        if a != b {
            push(What::Routing {
                track: track.clone(),
                from: a.cloned(),
                to: b.cloned(),
            });
        }
    }
    // The rest of each part; the routing is said above.
    let without_routing = |p: &Profile| {
        let mut value = serde_json::to_value(p).unwrap_or_default();
        if let Some(audio) = value.get_mut("audio").and_then(|a| a.as_object_mut()) {
            audio.remove("track_mappings");
        }
        value
    };
    let keys: Vec<&'static str> = ProfilePart::ALL.iter().map(|part| part.key()).collect();
    let parts = differing_parts(&without_routing(was), &without_routing(now), &keys);
    if !parts.is_empty() {
        push(What::ProfileSettings { parts });
    }
}

fn venues(old: &Snapshot, new: &Snapshot, changes: &mut Vec<Change>) {
    let mut names: Vec<&str> = old
        .venues
        .iter()
        .chain(&new.venues)
        .map(|v| v.name.as_str())
        .collect();
    names.sort();
    names.dedup();
    for name in names {
        let was = old.venues.iter().find(|v| v.name == name);
        let now = new.venues.iter().find(|v| v.name == name);
        let Some(here) = now.or(was) else { continue };
        let what = match (was, now) {
            (None, Some(now)) => What::VenueAdded {
                fixtures: now.venue.fixtures().len(),
            },
            (Some(_), None) => What::VenueRemoved,
            (Some(was), Some(now)) => {
                let (from, to) = (was.venue.fixtures(), now.venue.fixtures());
                let sorted = |mut names: Vec<String>| {
                    names.sort();
                    names
                };
                let added = sorted(
                    to.keys()
                        .filter(|f| !from.contains_key(*f))
                        .cloned()
                        .collect(),
                );
                let removed = sorted(
                    from.keys()
                        .filter(|f| !to.contains_key(*f))
                        .cloned()
                        .collect(),
                );
                let changed = sorted(
                    to.iter()
                        .filter(|(f, fixture)| from.get(*f).is_some_and(|was| was != *fixture))
                        .map(|(f, _)| f.clone())
                        .collect(),
                );
                if added.is_empty() && removed.is_empty() && changed.is_empty() {
                    continue;
                }
                What::Fixtures {
                    added,
                    removed,
                    changed,
                }
            }
            (None, None) => continue,
        };
        changes.push(Change {
            at: At::Venue {
                venue: name.to_string(),
                file: here.file.clone(),
            },
            what,
        });
    }
}

/// The files neither state accounts for, by path: added, taken out or
/// with other contents.
pub(super) fn describe_files(old: &Snapshot, new: &Snapshot, changes: &mut Vec<Change>) {
    let accounted: BTreeSet<&String> = old.accounted.iter().chain(&new.accounted).collect();
    let mut paths: Vec<&String> = old
        .manifest
        .files
        .keys()
        .chain(new.manifest.files.keys())
        .filter(|path| !accounted.contains(path))
        .collect();
    paths.sort();
    paths.dedup();
    for path in paths {
        let what = match (old.manifest.files.get(path), new.manifest.files.get(path)) {
            (None, Some(_)) => What::FileAdded,
            (Some(_), None) => What::FileRemoved,
            (Some(a), Some(b)) if a.sha256 != b.sha256 => What::FileReplaced,
            _ => continue,
        };
        changes.push(Change {
            at: At::File { file: path.clone() },
            what,
        });
    }
}
