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
//! Where a song's tracks come out on a machine: each of its audio tracks with
//! the output channels a hardware profile's `track_mappings` send it to, and
//! so which of them are silent there, for whatever shows a song against a
//! machine it is not playing on (the Nonchord hub's rigs). The one rule of
//! whether a track plays ([`is_routed`]), which `mtrack verify` and the
//! warning a song logs as it starts ask too.
//!
//! It reads a song's config and a profile, not audio, so it answers for a
//! song and a machine that are not loaded. The tracks are the song's audio
//! tracks; the metronome and pilot tracks mtrack generates are not among
//! them.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::config::{Profile, Song};

/// Whether a track whose `track_mappings` entry is `channels` (`None` with
/// none) plays: it is sent to at least one output channel. A track with no
/// entry, or with an empty one, is silent.
pub fn is_routed(channels: Option<&[u16]>) -> bool {
    channels.is_some_and(|channels| !channels.is_empty())
}

/// A song's audio track, and where a profile sends it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct RoutedTrack {
    /// The track's name, as the song names it and `track_mappings` must.
    pub name: String,
    /// The audio file it is read from, as the song writes it.
    pub file: String,
    /// The channel of that file, 1 and up, as the song writes it (`None`
    /// for a mono file's track that does not say).
    pub file_channel: Option<u16>,
    /// The output channels it is sent to, 1 and up; empty when it is silent.
    pub channels: Vec<u16>,
}

impl RoutedTrack {
    /// Whether it is heard nowhere on the machine.
    pub fn is_silent(&self) -> bool {
        self.channels.is_empty()
    }
}

/// Where a song's tracks come out on the machine a profile is for.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Routing {
    /// Whether the profile plays audio at all. A profile without an `audio`
    /// section plays none, and every track is silent on it.
    pub audio: bool,
    /// Each of the song's audio tracks, in the song's order.
    pub tracks: Vec<RoutedTrack>,
}

impl Routing {
    /// The tracks heard nowhere, in the song's order.
    pub fn silent(&self) -> impl Iterator<Item = &RoutedTrack> {
        self.tracks.iter().filter(|track| track.is_silent())
    }
}

/// Where `song`'s audio tracks come out on the machine `profile` is for.
pub fn of_song(song: &Song, profile: &Profile) -> Routing {
    let mappings = profile.audio_config().map(|audio| audio.track_mappings());
    Routing {
        audio: mappings.is_some(),
        tracks: song
            .tracks()
            .iter()
            .map(|track| {
                let channels = mappings
                    .and_then(|mappings| mappings.get(track.name()))
                    .map(Vec::as_slice);
                RoutedTrack {
                    name: track.name().to_string(),
                    file: track.file().to_string(),
                    file_channel: track.file_channel(),
                    channels: if is_routed(channels) {
                        channels.unwrap_or_default().to_vec()
                    } else {
                        vec![]
                    },
                }
            })
            .collect(),
    }
}

/// Every track name one of `profiles` sends somewhere ([`is_routed`]),
/// sorted: the names a new song's tracks are best given, so that they play
/// (`edit::song::propose`).
pub fn routed_names<'a>(profiles: impl IntoIterator<Item = &'a Profile>) -> BTreeSet<String> {
    profiles
        .into_iter()
        .filter_map(Profile::audio_config)
        .flat_map(|audio| audio.track_mappings())
        .filter(|(_, channels)| is_routed(Some(channels)))
        .map(|(name, _)| name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(yaml: &str) -> Profile {
        crate::edit::profile::read(yaml).unwrap()
    }

    fn song(yaml: &str) -> Song {
        crate::edit::song::read(yaml).unwrap()
    }

    const SONG: &str = "name: Paper Moon\ntracks:\n  - name: click\n    file: click.wav\n  - name: keys-l\n    file: keys.wav\n    file_channel: 1\n  - name: keys-r\n    file: keys.wav\n    file_channel: 2\n  - name: bass\n    file: bass.wav\n";

    #[test]
    fn a_track_mapped_to_channels_plays_and_the_rest_are_silent() {
        let festival = profile(
            "kind: hardware_profile\naudio:\n  device: UMC\n  track_mappings:\n    click: [1]\n    bass: [3, 4]\n    keys-l: []\n",
        );
        let routing = of_song(&song(SONG), &festival);
        assert!(routing.audio);
        let heard: Vec<(&str, &[u16])> = routing
            .tracks
            .iter()
            .map(|t| (t.name.as_str(), t.channels.as_slice()))
            .collect();
        assert_eq!(
            heard,
            [
                ("click", &[1u16][..]),
                ("keys-l", &[][..]),
                ("keys-r", &[][..]),
                ("bass", &[3u16, 4][..]),
            ]
        );
        let silent: Vec<&str> = routing.silent().map(|t| t.name.as_str()).collect();
        assert_eq!(silent, ["keys-l", "keys-r"]);
        assert_eq!(routing.tracks[1].file, "keys.wav");
        assert_eq!(routing.tracks[1].file_channel, Some(1));
    }

    #[test]
    fn a_profile_with_no_audio_leaves_every_track_silent() {
        let lights_only = profile("kind: hardware_profile\nhostname: desk\n");
        let routing = of_song(&song(SONG), &lights_only);
        assert!(!routing.audio);
        assert_eq!(routing.silent().count(), 4);
    }

    #[test]
    fn the_routed_names_are_every_profiles_and_not_an_empty_entry() {
        let club = profile(
            "kind: hardware_profile\naudio:\n  device: a\n  track_mappings:\n    click: [1]\n    keys: []\n",
        );
        let festival = profile(
            "kind: hardware_profile\naudio:\n  device: b\n  track_mappings:\n    bass: [2]\n    click: [1]\n",
        );
        let none = profile("kind: hardware_profile\n");
        assert_eq!(
            routed_names([&club, &festival, &none]),
            BTreeSet::from(["bass".to_string(), "click".to_string()])
        );
    }

    #[test]
    fn routed_means_some_channel() {
        assert!(is_routed(Some(&[1])));
        assert!(!is_routed(Some(&[])));
        assert!(!is_routed(None));
    }
}
