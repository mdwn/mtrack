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
//! playlist's file, the player's config, a hardware profile) has its
//! operations in a module of its own, and
//! [`OPERATIONS`] lists every one by name, so that something offering them
//! can see which it offers.

pub mod config;
pub mod light_show;
pub mod playlist;
pub mod profile;
pub mod song;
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

/// Every operation there is: each area's, in turn.
pub const OPERATIONS: &[Operation] = &{
    const SHOW: &[Operation] = light_show::OPERATIONS;
    const SONG: &[Operation] = song::OPERATIONS;
    const SET: &[Operation] = playlist::OPERATIONS;
    const RIG: &[Operation] = config::OPERATIONS;
    const PROFILE: &[Operation] = profile::OPERATIONS;
    let mut all = [Operation { name: "", area: "" };
        SHOW.len() + SONG.len() + SET.len() + RIG.len() + PROFILE.len()];
    let mut i = 0;
    while i < SHOW.len() {
        all[i] = SHOW[i];
        i += 1;
    }
    let mut j = 0;
    while j < SONG.len() {
        all[SHOW.len() + j] = SONG[j];
        j += 1;
    }
    let mut k = 0;
    while k < SET.len() {
        all[SHOW.len() + SONG.len() + k] = SET[k];
        k += 1;
    }
    let mut l = 0;
    while l < RIG.len() {
        all[SHOW.len() + SONG.len() + SET.len() + l] = RIG[l];
        l += 1;
    }
    let mut m = 0;
    while m < PROFILE.len() {
        all[SHOW.len() + SONG.len() + SET.len() + RIG.len() + m] = PROFILE[m];
        m += 1;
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
}
