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
//! The player's config's operations (`mtrack.yaml`): a part of it set whole, or
//! taken out: where its songs and playlists are, which playlist it starts
//! on, its samples and their triggers, its metronome defaults, its
//! profiles (inline, or the folder they are in), and the hardware it set up
//! before profiles (audio, MIDI, DMX, triggers, controllers, status events).
//!
//! Each works on the text of the player's config, `mtrack.yaml` and changes only the part it is
//! about: the rest of the file, its comments, its order and its spacing,
//! is left as it was written. A part is set whole, as its YAML reads, or
//! taken out; a value the config would not read with is refused, and each
//! checks that the file reads back as the config it meant. Each answers its
//! inverse, which, applied to the result, gives back the text it was applied
//! to. [`checked`] says whether mtrack would take it.

use serde::{Deserialize, Serialize};

use crate::config::Player;

use super::yaml::{part_brought, read_as, set_whole, PartError};
use super::Operation;

/// The the player's config's operations, by name.
pub const OPERATIONS: &[Operation] = &[Operation {
    name: "config.set_part",
    area: "config",
}];

/// A part of the player's config that is set whole ([`ConfigOp::SetPart`]):
/// every key `mtrack.yaml` has.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConfigPart {
    Songs,
    Playlist,
    PlaylistsDir,
    ActivePlaylist,
    Profiles,
    ProfilesDir,
    Samples,
    SamplesFile,
    SampleTriggers,
    MaxSampleVoices,
    Metronome,
    Controller,
    Controllers,
    AudioDevice,
    Audio,
    TrackMappings,
    MidiDevice,
    Midi,
    Dmx,
    Trigger,
    StatusEvents,
}

impl ConfigPart {
    /// Every part, in the order the type declares them.
    pub const ALL: &[ConfigPart] = &[
        ConfigPart::Songs,
        ConfigPart::Playlist,
        ConfigPart::PlaylistsDir,
        ConfigPart::ActivePlaylist,
        ConfigPart::Profiles,
        ConfigPart::ProfilesDir,
        ConfigPart::Samples,
        ConfigPart::SamplesFile,
        ConfigPart::SampleTriggers,
        ConfigPart::MaxSampleVoices,
        ConfigPart::Metronome,
        ConfigPart::Controller,
        ConfigPart::Controllers,
        ConfigPart::AudioDevice,
        ConfigPart::Audio,
        ConfigPart::TrackMappings,
        ConfigPart::MidiDevice,
        ConfigPart::Midi,
        ConfigPart::Dmx,
        ConfigPart::Trigger,
        ConfigPart::StatusEvents,
    ];

    /// Its key in the file.
    pub fn key(self) -> &'static str {
        match self {
            ConfigPart::Songs => "songs",
            ConfigPart::Playlist => "playlist",
            ConfigPart::PlaylistsDir => "playlists_dir",
            ConfigPart::ActivePlaylist => "active_playlist",
            ConfigPart::Profiles => "profiles",
            ConfigPart::ProfilesDir => "profiles_dir",
            ConfigPart::Samples => "samples",
            ConfigPart::SamplesFile => "samples_file",
            ConfigPart::SampleTriggers => "sample_triggers",
            ConfigPart::MaxSampleVoices => "max_sample_voices",
            ConfigPart::Metronome => "metronome",
            ConfigPart::Controller => "controller",
            ConfigPart::Controllers => "controllers",
            ConfigPart::AudioDevice => "audio_device",
            ConfigPart::Audio => "audio",
            ConfigPart::TrackMappings => "track_mappings",
            ConfigPart::MidiDevice => "midi_device",
            ConfigPart::Midi => "midi",
            ConfigPart::Dmx => "dmx",
            ConfigPart::Trigger => "trigger",
            ConfigPart::StatusEvents => "status_events",
        }
    }
}

/// One edit of the player's config, `mtrack.yaml`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ConfigOp {
    /// The part `part` made `value`, as its YAML reads (JSON here), or taken
    /// out (`null`). `text` and `before`, an inverse's, put it back as
    /// written and where it was, the comments above it with it.
    SetPart {
        part: ConfigPart,
        value: Option<serde_json::Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<String>,
        /// How many lines `before`'s part was below it (or, with no
        /// `before`, how many below the part above it): an inverse's, so that
        /// what it puts back is where it was among the file's comments.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<usize>,
    },
}

impl ConfigOp {
    /// Its name, as [`OPERATIONS`] lists it.
    pub fn name(&self) -> &'static str {
        match self {
            ConfigOp::SetPart { .. } => "config.set_part",
        }
    }
}

/// What applying an operation did.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    /// The operation that takes it back, applied to the text as it now is.
    pub inverse: ConfigOp,
}

/// Why an operation could not be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OpError {
    #[error("the file does not read as the player's config: {0}")]
    Unreadable(String),
    #[error("it would not read with that {0}: {1}")]
    NotASetting(&'static str, String),
    #[error("its {0} could not be written: {1}")]
    Unwritable(&'static str, String),
    #[error("its {0} is written in a way this edit would not read back as it meant")]
    NotAsMeant(&'static str),
}

/// Applies `op` to `text`, the player's config, `mtrack.yaml`, and answers its inverse. `text` is
/// left as it was when the operation is refused.
pub fn apply(text: &mut String, op: &ConfigOp) -> Result<Applied, OpError> {
    let ConfigOp::SetPart {
        part,
        value,
        text: given,
        before,
        gap,
    } = op;
    let key = part.key();
    let done = set_whole::<Player>(
        text,
        key,
        value.as_ref(),
        given.as_ref(),
        before.as_deref(),
        *gap,
    )
    .map_err(|e| match e {
        PartError::Unreadable(e) => OpError::Unreadable(e),
        PartError::NotASetting(e) => OpError::NotASetting(key, e),
        PartError::Unwritable(e) => OpError::Unwritable(key, e),
        PartError::NotAsMeant => OpError::NotAsMeant(key),
    })?;
    *text = done.text;
    Ok(Applied {
        inverse: ConfigOp::SetPart {
            part: *part,
            value: done.old,
            text: done.old_text,
            before: done.next,
            gap: done.gap,
        },
    })
}

/// `text`, the player's config's file, brought to say `to`, by this module's operations:
/// each part that differs set whole, or taken out, so the rest of the file,
/// its comments and all, stays as written. What a service that makes a new
/// config from an old one writes, so that nothing but these operations
/// edits it. Refused when what it makes does not read back as `to`.
pub fn bring(text: &str, to: &Player) -> Result<String, OpError> {
    let mut text = text.to_string();
    let unwritable = |e: serde_json::Error| OpError::Unwritable("config", e.to_string());
    let was = serde_json::to_value(read(&text)?).map_err(unwritable)?;
    let want = serde_json::to_value(to).map_err(unwritable)?;
    let none = serde_json::Map::new();
    let (was, wanted) = (
        was.as_object().unwrap_or(&none),
        want.as_object().unwrap_or(&none),
    );
    let mut keys: Vec<&String> = was.keys().chain(wanted.keys()).collect();
    keys.sort();
    keys.dedup();
    for key in keys {
        if key == "kind" || was.get(key) == wanted.get(key) {
            continue;
        }
        let value = match wanted.get(key).filter(|v| !v.is_null()).cloned() {
            // What it reads as unwritten is taken out, not written.
            Some(value) if value == default_of(&want, key) => None,
            value => value,
        };
        // A map written a key a line keeps the keys it keeps as written.
        let given = value
            .as_ref()
            .and_then(|value| part_brought(&text, key, was.get(key)?, value));
        let part: ConfigPart = serde_json::from_value(serde_json::Value::String(key.clone()))
            .map_err(|_| OpError::NotAsMeant("config"))?;
        apply(
            &mut text,
            &ConfigOp::SetPart {
                part,
                text: given,
                value,
                before: None,
                gap: None,
            },
        )?;
    }
    if serde_json::to_value(read(&text)?).map_err(unwritable)? != want {
        return Err(OpError::NotAsMeant("config"));
    }
    Ok(text)
}

/// What `whole` (as JSON) has for `key` when its file does not write it.
fn default_of(whole: &serde_json::Value, key: &str) -> serde_json::Value {
    let mut without = whole.clone();
    if let Some(fields) = without.as_object_mut() {
        fields.remove(key);
    }
    serde_json::from_value::<Player>(without)
        .ok()
        .and_then(|read| serde_json::to_value(read).ok())
        .and_then(|read| read.get(key).cloned())
        .unwrap_or(serde_json::Value::Null)
}

/// A new file of the player's config that says `value`, as mtrack writes one: what a
/// service that makes one where there was none writes. Refused when it does
/// not read back as `value`.
pub fn new_file(value: &Player) -> Result<String, OpError> {
    let text = crate::util::to_yaml_string(value)
        .map_err(|e| OpError::Unwritable("config", e.to_string()))?;
    let text = text.strip_prefix("---\n").unwrap_or(&text).to_string();
    let text = if text.ends_with('\n') {
        text
    } else {
        format!("{text}\n")
    };
    let back = read(&text)?;
    let unwritable = |e: serde_json::Error| OpError::Unwritable("config", e.to_string());
    if serde_json::to_value(back).map_err(unwritable)?
        != serde_json::to_value(value).map_err(unwritable)?
    {
        return Err(OpError::NotAsMeant("config"));
    }
    Ok(text)
}

/// `text` put as the player's config's whole file, as a text editor saves it: the text,
/// when mtrack would take it ([`checked`]), else what is wrong with it.
pub fn put(text: &str) -> Result<String, Vec<String>> {
    checked(text).map(|_| text.to_string())
}

/// `text` read as the player's config, as mtrack reads one, unchecked.
pub fn read(text: &str) -> Result<Player, OpError> {
    read_as(text).map_err(OpError::Unreadable)
}

/// The player's config `text` is, when mtrack would take it: read as mtrack
/// reads one, and checked as it checks one. What is wrong with it, when it
/// would not. Its profiles in a folder of their own are read where it is,
/// not here.
pub fn checked(text: &str) -> Result<Player, Vec<String>> {
    let read = read(text).map_err(|e| vec![e.to_string()])?;
    read.validate()?;
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "# The rig.\nsongs: songs\n# kept\nplaylists_dir: playlists\n";

    fn round_trip(text: &str, op: ConfigOp) -> String {
        let mut edited = text.to_string();
        let applied = apply(&mut edited, &op).unwrap_or_else(|e| panic!("{op:?}: {e}"));
        let mut back = edited.clone();
        apply(&mut back, &applied.inverse).unwrap_or_else(|e| panic!("{:?}: {e}", applied.inverse));
        assert_eq!(back, text, "{op:?}, taken back by {:?}", applied.inverse);
        edited
    }

    #[test]
    fn brought_to_another_it_changes_only_what_differs() {
        let files: Vec<String> = ["../../examples/mtrack.yaml".to_string()].to_vec();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            let read = super::read(&text).unwrap();
            assert_eq!(bring(&text, &read).unwrap(), text, "{path}");
            let mut value = serde_json::to_value(&read).unwrap();
            {
                let v = &mut value;
                v["max_sample_voices"] = serde_json::json!(8);
                v["active_playlist"] = serde_json::json!("Another");
            }
            let to: Player = serde_json::from_value(value).unwrap();
            let edited = bring(&text, &to).unwrap();
            assert_eq!(
                serde_json::to_value(super::read(&edited).unwrap()).unwrap(),
                serde_json::to_value(&to).unwrap(),
                "{path}"
            );
            // Every comment it had, it has.
            for line in text.lines().filter(|l| l.trim_start().starts_with('#')) {
                assert!(edited.contains(line), "{path}: {line:?}");
            }
        }
    }

    #[test]
    fn the_catalogue_names_its_operation() {
        let op = ConfigOp::SetPart {
            part: ConfigPart::ActivePlaylist,
            value: None,
            text: None,
            before: None,
            gap: None,
        };
        assert!(OPERATIONS.iter().any(|o| o.name == op.name()));
    }

    #[test]
    fn each_part_is_set_read_back_and_taken_out_as_it_was() {
        for (part, value) in [
            (
                ConfigPart::ActivePlaylist,
                serde_json::json!("Brimming Horn"),
            ),
            (ConfigPart::MaxSampleVoices, serde_json::json!(16)),
            (ConfigPart::ProfilesDir, serde_json::json!("profiles")),
            (
                ConfigPart::Samples,
                serde_json::json!({ "kick": { "file": "samples/kick.wav" } }),
            ),
        ] {
            let edited = round_trip(
                TEXT,
                ConfigOp::SetPart {
                    part,
                    value: Some(value.clone()),
                    text: None,
                    before: None,
                    gap: None,
                },
            );
            // Read back as mtrack reads the value, its defaults filled in.
            let mut meant = serde_json::to_value(read(TEXT).unwrap()).unwrap();
            meant[part.key()] = value;
            let meant: Player = serde_json::from_value(meant).unwrap();
            assert_eq!(
                serde_json::to_value(read(&edited).unwrap()).unwrap()[part.key()],
                serde_json::to_value(meant).unwrap()[part.key()],
                "{part:?}"
            );
            assert!(edited.contains("# kept"), "{edited}");
            round_trip(
                &edited,
                ConfigOp::SetPart {
                    part,
                    value: None,
                    text: None,
                    before: None,
                    gap: None,
                },
            );
        }
    }

    #[test]
    fn a_value_it_would_not_read_with_is_refused_and_the_text_kept() {
        let mut text = TEXT.to_string();
        let refused = apply(
            &mut text,
            &ConfigOp::SetPart {
                part: ConfigPart::MaxSampleVoices,
                value: Some(serde_json::json!("many")),
                text: None,
                before: None,
                gap: None,
            },
        );
        assert!(
            matches!(refused, Err(OpError::NotASetting(..))),
            "{refused:?}"
        );
        assert_eq!(text, TEXT);
    }

    #[test]
    fn every_part_of_the_examples_is_taken_out_and_put_back_and_set_to_itself() {
        let files: Vec<String> = ["../../examples/mtrack.yaml"]
            .iter()
            .map(|p| p.to_string())
            .collect();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            let read = serde_json::to_value(read(&text).unwrap()).unwrap();
            for part in ConfigPart::ALL {
                let written = text
                    .lines()
                    .any(|l| l.starts_with(&format!("{}:", part.key())));
                if !written {
                    continue;
                }
                let out = ConfigOp::SetPart {
                    part: *part,
                    value: None,
                    text: None,
                    before: None,
                    gap: None,
                };
                // A part the config cannot be without is refused, the text
                // as it was; any other is taken out and put back.
                let mut tried = text.clone();
                match apply(&mut tried, &out) {
                    Err(OpError::NotASetting(..)) => assert_eq!(tried, text),
                    _ => {
                        round_trip(&text, out);
                    }
                }
                let value = read[part.key()].clone();
                let mut edited = text.clone();
                apply(
                    &mut edited,
                    &ConfigOp::SetPart {
                        part: *part,
                        value: Some(value),
                        text: None,
                        before: None,
                        gap: None,
                    },
                )
                .unwrap_or_else(|e| panic!("{path}: {part:?}: {e}"));
                assert_eq!(
                    serde_json::to_value(super::read(&edited).unwrap()).unwrap(),
                    read,
                    "{path}: {part:?} set to itself reads as it did"
                );
            }
        }
    }
}
