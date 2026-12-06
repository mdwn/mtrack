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
//! A project's edits, as operations: each one change to a project's files,
//! made by `mtrack-core` and not by whoever asks for it, that says how to
//! take it back. The web UI, a hub, or anything else that edits a project
//! names an operation and its arguments; the operation reads, changes and
//! checks the file as mtrack does.
//!
//! Each area of a project (a light show's file, a song's `song.yaml`, a
//! playlist's file, the player's config, a hardware profile, a venue, a
//! fixture type, the GDTF and MVR exchange) has its operations in a module of its own, and
//! [`OPERATIONS`] lists every one by name, so that something offering them
//! can see which it offers.
//!
//! [`replace`] is the one edit of text as text, old for new, which any of
//! those files' whole-text saves then takes.

pub mod config;
pub mod exchange;
pub mod fixture_type;
pub mod light_show;
pub mod looks;
pub mod playlist;
pub mod profile;
pub mod replace;
pub mod song;
pub mod venue;
mod yaml;

use serde::Serialize;

/// An operation, as [`OPERATIONS`] lists it.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Operation {
    /// Its name: `area.operation`, as it is asked for by.
    pub name: &'static str,
    /// The part of a project it edits.
    pub area: &'static str,
}

/// Every area's operations, in turn.
const AREAS: &[&[Operation]] = &[
    light_show::OPERATIONS,
    song::OPERATIONS,
    playlist::OPERATIONS,
    config::OPERATIONS,
    profile::OPERATIONS,
    venue::OPERATIONS,
    fixture_type::OPERATIONS,
    exchange::OPERATIONS,
];

/// How many operations the areas have together.
const fn count(areas: &[&[Operation]]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < areas.len() {
        n += areas[i].len();
        i += 1;
    }
    n
}

/// Every operation there is: each area's, in turn.
pub const OPERATIONS: &[Operation] = &{
    let mut all = [Operation { name: "", area: "" }; count(AREAS)];
    let mut at = 0;
    let mut i = 0;
    while i < AREAS.len() {
        let mut j = 0;
        while j < AREAS[i].len() {
            all[at] = AREAS[i][j];
            at += 1;
            j += 1;
        }
        i += 1;
    }
    all
};

#[cfg(test)]
mod parts_test {
    use std::collections::BTreeSet;

    /// The fields `T`'s derived `Deserialize` reads, as serde names them:
    /// asked of the derive itself, so the list is never written out again.
    fn struct_fields<T: serde::de::DeserializeOwned>() -> BTreeSet<&'static str> {
        struct Fields(Option<&'static [&'static str]>);
        impl<'de> serde::Deserializer<'de> for &mut Fields {
            type Error = serde::de::value::Error;
            fn deserialize_struct<V: serde::de::Visitor<'de>>(
                self,
                _: &'static str,
                fields: &'static [&'static str],
                _: V,
            ) -> Result<V::Value, Self::Error> {
                self.0 = Some(fields);
                Err(serde::de::Error::custom("asked"))
            }
            fn deserialize_any<V: serde::de::Visitor<'de>>(
                self,
                _: V,
            ) -> Result<V::Value, Self::Error> {
                Err(serde::de::Error::custom("not a struct"))
            }
            serde::forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
                bytes byte_buf option unit unit_struct newtype_struct seq tuple
                tuple_struct map enum identifier ignored_any
            }
        }
        let mut fields = Fields(None);
        let _ = T::deserialize(&mut fields);
        fields.0.expect("a struct").iter().copied().collect()
    }

    /// Each part enum names every key its file's struct has (but those a
    /// part does not cover, named here with why), and each part's key is
    /// its name as serde writes it: a new field without a part made every
    /// save that changed it fail as not meant.
    #[test]
    fn every_part_enum_matches_its_files_fields() {
        fn keys<P: Copy + Into<&'static str> + serde::Serialize>(
            all: &[P],
        ) -> BTreeSet<&'static str> {
            all.iter()
                .map(|&part| {
                    let key: &'static str = part.into();
                    assert_eq!(serde_json::to_value(part).unwrap(), key);
                    key
                })
                .collect()
        }
        assert_eq!(
            keys(super::config::ConfigPart::ALL),
            struct_fields::<crate::config::Player>()
        );
        // `kind` is the file's tag, which no save sets.
        assert_eq!(
            keys(super::profile::ProfilePart::ALL),
            &struct_fields::<crate::config::Profile>() - &BTreeSet::from(["kind"])
        );
        // A song's sections, tracks, tempo map and palette have operations
        // of their own; `kind` is the file's tag, which no save sets.
        assert_eq!(
            keys(super::song::SongPart::ALL),
            &struct_fields::<crate::config::Song>()
                - &BTreeSet::from(["sections", "tracks", "tempo", "palette", "kind"])
        );
    }

    /// A plain value changed at the top of a file, through each file's
    /// `bring`, keeps the comment on its line, as one inside a part does.
    #[test]
    fn a_top_level_value_brought_keeps_its_comment() {
        use super::{config, song};
        let config_text = "songs: songs  # the library\n";
        let mut to: crate::config::Player = super::yaml::read_as(config_text).unwrap();
        to.set_songs("tracks");
        assert_eq!(
            config::bring(config_text, &to).unwrap(),
            "songs: tracks  # the library\n"
        );
        let song_text = "name: Old  # working title\ntracks: []\n";
        assert_eq!(
            song::set(song_text, "name", Some(serde_json::json!("New")), None).unwrap(),
            "name: New  # working title\ntracks: []\n"
        );
    }

    /// A part read as written ([`super::song::part_text`] and the config's
    /// and a profile's) is the text an edit's inverse carries for it: its
    /// lines from its key on, a comment on them and all, and nothing of the
    /// part after it. `None` when the file does not write it.
    #[test]
    fn a_part_as_written_is_what_its_inverse_carries() {
        use super::{config, profile, song};
        let song_text =
            "name: Song\n# The click.\nmetronome:\n  volume: 0.5  # quiet\n\ntracks: []";
        let applied = |mut text: String, op: &song::SongOp| song::apply(&mut text, op).unwrap();
        let inverse = applied(
            song_text.to_string(),
            &song::SongOp::SetPart {
                part: song::SongPart::Metronome,
                value: Some(serde_json::json!({"volume": 0.25})),
                text: None,
                before: None,
                gap: None,
            },
        )
        .inverse;
        let song::SongOp::SetPart { text: carried, .. } = inverse else {
            panic!("{inverse:?}");
        };
        let read = song::part_text(song_text, song::SongPart::Metronome);
        assert_eq!(read, carried);
        assert_eq!(
            read.as_deref(),
            Some("metronome:\n  volume: 0.5  # quiet\n")
        );
        // The file's last part, its last line with no line break.
        assert_eq!(
            song::part_text(song_text, song::SongPart::Name).as_deref(),
            Some("name: Song\n")
        );
        assert_eq!(song::part_text(song_text, song::SongPart::Samples), None);

        let config_text = "songs: songs\nmetronome:\n  # Loud.\n  volume: 1.0\n";
        let mut edited = config_text.to_string();
        let config::ConfigOp::SetPart { text: carried, .. } = config::apply(
            &mut edited,
            &config::ConfigOp::SetPart {
                part: config::ConfigPart::Metronome,
                value: None,
                text: None,
                before: None,
                gap: None,
            },
        )
        .unwrap()
        .inverse;
        assert_eq!(
            config::part_text(config_text, config::ConfigPart::Metronome),
            carried
        );

        let profile_text = "dmx:\n  universes: []  # none yet\nhostname: pi\n";
        let mut edited = profile_text.to_string();
        let profile::ProfileOp::SetPart { text: carried, .. } = profile::apply(
            &mut edited,
            &profile::ProfileOp::SetPart {
                part: profile::ProfilePart::Hostname,
                value: Some(serde_json::json!("other")),
                text: None,
                before: None,
                gap: None,
            },
        )
        .unwrap()
        .inverse;
        assert_eq!(
            profile::part_text(profile_text, profile::ProfilePart::Hostname),
            carried
        );
        assert_eq!(
            profile::part_text(profile_text, profile::ProfilePart::Dmx).as_deref(),
            Some("dmx:\n  universes: []  # none yet\n")
        );
    }
}
