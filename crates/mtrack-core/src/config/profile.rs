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
use std::collections::HashMap;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::audio::Audio;
use super::controller::Controller;
use super::dmx::Dmx;
use super::midi::Midi;
use super::notification::NotificationConfig;
use super::trigger::TriggerConfig;

/// Audio configuration with track mappings.
///
/// Uses `IndexMap` so insertion order is preserved through serialize/deserialize
/// round-trips — important for the web UI config editor.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify))]
#[cfg_attr(feature = "tsify", tsify(missing_as_null, hashmap_as_object))]
#[derive(Deserialize, Serialize, Clone)]
pub struct AudioConfig {
    #[serde(flatten)]
    audio: Audio,
    /// Output channel routing per track. May be empty for a profile that is
    /// still being set up; playback requires at least one mapping and fails
    /// with a descriptive error otherwise.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(feature = "tsify", tsify(type = "Record<string, number[]>"))]
    track_mappings: IndexMap<String, Vec<u16>>,
    /// Per-output-track gain in dB. Tracks without an entry play at unity.
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    #[cfg_attr(feature = "tsify", tsify(type = "Record<string, number>"))]
    track_gains: IndexMap<String, f32>,
}

impl AudioConfig {
    /// Creates a new AudioConfig.
    pub fn new(audio: Audio, track_mappings: IndexMap<String, Vec<u16>>) -> Self {
        AudioConfig {
            audio,
            track_mappings,
            track_gains: IndexMap::new(),
        }
    }

    /// Replaces the device settings, leaving track mappings and gains intact.
    pub fn set_audio(&mut self, audio: Audio) {
        self.audio = audio;
    }

    /// Returns the per-track gains in dB.
    pub fn track_gains(&self) -> &IndexMap<String, f32> {
        &self.track_gains
    }

    /// Replaces the per-track gains.
    pub fn set_track_gains(&mut self, track_gains: IndexMap<String, f32>) {
        self.track_gains = track_gains;
    }

    pub fn audio(&self) -> &Audio {
        &self.audio
    }

    /// The track mappings: each track name and the output channels it is
    /// sent to, in the order written.
    pub fn track_mappings(&self) -> &IndexMap<String, Vec<u16>> {
        &self.track_mappings
    }

    /// Validates the audio configuration within a profile.
    pub fn validate(&self, errors: &mut Vec<String>) {
        if let Err(audio_errors) = self.audio.validate() {
            errors.extend(audio_errors);
        }
        for (name, channels) in &self.track_mappings {
            for &ch in channels {
                if ch == 0 {
                    errors.push(format!(
                        "track_mappings '{}': channel 0 is invalid (channels are 1-indexed)",
                        name
                    ));
                }
            }
        }
        for (name, &db) in &self.track_gains {
            if !db.is_finite() {
                errors.push(format!(
                    "track_gains '{}': gain must be a finite number",
                    name
                ));
            } else if !(crate::audio::track_gains::MIN_GAIN_DB
                ..=crate::audio::track_gains::MAX_GAIN_DB)
                .contains(&db)
            {
                errors.push(format!(
                    "track_gains '{}': gain {} dB out of range [{}, {}]",
                    name,
                    db,
                    crate::audio::track_gains::MIN_GAIN_DB,
                    crate::audio::track_gains::MAX_GAIN_DB
                ));
            }
        }
    }

    /// Returns the track mappings as a HashMap (for runtime use where order doesn't matter).
    pub fn track_mappings_hash(&self) -> HashMap<String, Vec<u16>> {
        self.track_mappings
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }
}

/// A unified hardware profile representing one complete host configuration.
/// Profiles are tried in list order; the first one whose hostname matches (or has
/// no constraint) is used.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Deserialize, Serialize, Clone)]
pub struct Profile {
    /// Identifies this config file as a hardware profile.
    #[serde(default = "default_hardware_profile_kind")]
    kind: super::kind::ConfigKind,

    /// Optional hostname restriction.
    #[serde(default)]
    hostname: Option<String>,

    /// Audio configuration (optional if absent from profile).
    #[serde(default)]
    audio: Option<AudioConfig>,

    /// MIDI configuration (optional if absent from profile).
    #[serde(default)]
    midi: Option<Midi>,

    /// DMX configuration (optional if absent from profile).
    #[serde(default)]
    dmx: Option<Dmx>,

    /// Audio trigger configuration (optional).
    #[serde(default)]
    trigger: Option<TriggerConfig>,

    /// Controllers associated with this profile. `null` reads as none, so a
    /// whole-profile update can clear the list the way it clears any other
    /// section (see [`Profile::from_update`]).
    #[serde(default, deserialize_with = "null_as_empty")]
    controllers: Vec<Controller>,

    /// Notification audio configuration (global overrides).
    #[serde(default)]
    notifications: Option<NotificationConfig>,

    /// Status events — MIDI events emitted on player state changes.
    #[serde(default)]
    status_events: Option<super::statusevents::StatusEvents>,

    /// The file in `profiles_dir` this profile was loaded from, as its file
    /// name (`stage.yml`): none for an inline profile, or a name that is not
    /// UTF-8. Not part of the file.
    #[serde(skip)]
    source_file: Option<String>,
}

/// A list that may be written as `null`, read as empty.
fn null_as_empty<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(deserializer)?.unwrap_or_default())
}

/// Whether a profile naming the hostname `hostname` is one the host `host`
/// may play: a profile naming a hostname is that host's alone, and one
/// naming none is any host's.
pub fn is_for_host(hostname: Option<&str>, host: &str) -> bool {
    hostname.is_none_or(|h| h == host)
}

/// The profile the host `host` plays, by its place among profiles given in
/// the order the player tries them (as [`super::Player::all_profiles`] has
/// them), each by the hostname it names: the first that is for the host
/// ([`is_for_host`]), so a profile naming no hostname plays wherever no
/// profile before it is the host's. None when no profile is for it, and the
/// host plays nothing.
pub fn profile_for_host<'a>(
    hostnames: impl IntoIterator<Item = Option<&'a str>>,
    host: &str,
) -> Option<usize> {
    hostnames.into_iter().position(|h| is_for_host(h, host))
}

impl Profile {
    /// The profile a whole-profile update means: `body` laid over `current`.
    ///
    /// A section `body` does not mention keeps its current value; a section
    /// it sets to `null` is removed. Deserializing `body` on its own would
    /// read every section it leaves out as absent, so a client that sent the
    /// sections it was editing -- adding a controller, say -- would wipe the
    /// rest: `trigger`, `status_events` and `notifications` would come back
    /// as `~` and the audio trigger silently stop.
    pub fn from_update(
        current: Option<&Profile>,
        body: serde_json::Value,
    ) -> Result<Profile, serde_json::Error> {
        let (Some(current), serde_json::Value::Object(sections)) = (current, &body) else {
            return serde_json::from_value(body);
        };
        let serde_json::Value::Object(mut merged) = serde_json::to_value(current)? else {
            return serde_json::from_value(body);
        };
        for (key, value) in sections {
            merged.insert(key.clone(), value.clone());
        }
        serde_json::from_value(serde_json::Value::Object(merged))
    }

    /// The sections populated in `self` that `after` leaves empty.
    pub fn cleared_sections(&self, after: &Profile) -> Vec<&'static str> {
        [
            ("audio", self.audio.is_some() && after.audio.is_none()),
            ("midi", self.midi.is_some() && after.midi.is_none()),
            ("dmx", self.dmx.is_some() && after.dmx.is_none()),
            ("trigger", self.trigger.is_some() && after.trigger.is_none()),
            (
                "controllers",
                !self.controllers.is_empty() && after.controllers.is_empty(),
            ),
            (
                "notifications",
                self.notifications.is_some() && after.notifications.is_none(),
            ),
            (
                "status_events",
                self.status_events.is_some() && after.status_events.is_none(),
            ),
        ]
        .into_iter()
        .filter_map(|(name, cleared)| cleared.then_some(name))
        .collect()
    }

    /// Creates a new Profile.
    pub fn new(
        hostname: Option<String>,
        audio: Option<AudioConfig>,
        midi: Option<Midi>,
        dmx: Option<Dmx>,
    ) -> Self {
        Profile {
            kind: super::kind::ConfigKind::HardwareProfile,
            hostname,
            audio,
            midi,
            dmx,
            trigger: None,
            controllers: Vec::new(),
            notifications: None,
            status_events: None,
            source_file: None,
        }
    }

    /// The file in `profiles_dir` this profile was loaded from, if it was.
    pub fn source_file(&self) -> Option<&str> {
        self.source_file.as_deref()
    }

    /// Records the file this profile was loaded from.
    pub fn set_source_file(&mut self, file: Option<String>) {
        self.source_file = file;
    }

    pub fn hostname(&self) -> Option<&str> {
        self.hostname.as_deref()
    }

    /// Whether the host `host` may play this profile ([`is_for_host`]).
    pub fn is_for_host(&self, host: &str) -> bool {
        is_for_host(self.hostname(), host)
    }

    pub fn audio_config(&self) -> Option<&AudioConfig> {
        self.audio.as_ref()
    }

    pub fn audio_config_mut(&mut self) -> Option<&mut AudioConfig> {
        self.audio.as_mut()
    }

    pub fn midi(&self) -> Option<&Midi> {
        self.midi.as_ref()
    }

    /// Replaces the MIDI configuration.
    pub fn set_midi(&mut self, midi: Option<Midi>) {
        self.midi = midi;
    }

    pub fn dmx(&self) -> Option<&Dmx> {
        self.dmx.as_ref()
    }

    /// Replaces the DMX configuration.
    pub fn set_dmx(&mut self, dmx: Option<Dmx>) {
        self.dmx = dmx;
    }

    /// Replaces the audio device settings, keeping this profile's track
    /// mappings and gains.
    ///
    /// A profile's `audio` is an [`AudioConfig`]: the device settings plus the
    /// routing and gains that belong to this machine. An update carries only
    /// the device settings, so overwriting wholesale would silently wipe the
    /// routing -- which is the difference between a rig that plays and one that
    /// is silent. Clearing audio entirely (`None`) does discard them, because
    /// there is then no audio config to hold them.
    pub fn set_audio(&mut self, audio: Option<Audio>) {
        match (audio, self.audio.as_mut()) {
            (Some(audio), Some(existing)) => existing.set_audio(audio),
            (Some(audio), None) => {
                self.audio = Some(AudioConfig::new(audio, IndexMap::new()));
            }
            (None, _) => self.audio = None,
        }
    }

    pub fn dmx_mut(&mut self) -> Option<&mut Dmx> {
        self.dmx.as_mut()
    }

    pub fn trigger(&self) -> Option<&TriggerConfig> {
        self.trigger.as_ref()
    }

    /// Sets the trigger configuration (used during legacy config normalization).
    pub(super) fn set_trigger(&mut self, trigger: Option<TriggerConfig>) {
        self.trigger = trigger;
    }

    pub(super) fn controllers_mut(&mut self) -> std::slice::IterMut<'_, Controller> {
        self.controllers.iter_mut()
    }

    pub fn controllers(&self) -> &[Controller] {
        &self.controllers
    }

    /// Hides its MCP bearer tokens ([`super::controller::HIDDEN_TOKEN`]),
    /// for serving it to a client.
    pub fn hide_tokens(&mut self) {
        super::controller::hide_tokens(self.controllers.iter_mut());
    }

    /// Puts back the tokens a client returned hidden, from `current`.
    pub fn restore_tokens(&mut self, current: Option<&Profile>) -> Result<(), String> {
        super::controller::restore_tokens(
            self.controllers.iter_mut(),
            current.into_iter().flat_map(|p| p.controllers.iter()),
        )
    }

    /// Sets the controllers (used during legacy config normalization).
    pub fn set_controllers(&mut self, controllers: Vec<Controller>) {
        self.controllers = controllers;
    }

    pub fn notifications(&self) -> Option<&NotificationConfig> {
        self.notifications.as_ref()
    }

    pub fn status_events(&self) -> Option<&super::statusevents::StatusEvents> {
        self.status_events.as_ref()
    }

    /// Sets the status events (used during legacy config normalization).
    pub(super) fn set_status_events(
        &mut self,
        status_events: Option<super::statusevents::StatusEvents>,
    ) {
        self.status_events = status_events;
    }

    /// Validates the profile configuration for semantic issues.
    pub fn validate(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();

        if let Some(ref audio_config) = self.audio {
            audio_config.validate(&mut errors);
        }
        if let Some(ref midi) = self.midi
            && let Err(midi_errors) = midi.validate()
        {
            errors.extend(midi_errors);
        }
        if let Some(ref dmx) = self.dmx
            && let Err(dmx_errors) = dmx.validate()
        {
            errors.extend(dmx_errors);
        }
        // A profile has one MIDI device, and a MIDI controller watches it
        // whole: a second could only fail to.
        let midi_controllers = self
            .controllers
            .iter()
            .filter(|c| matches!(c, Controller::Midi(_)))
            .count();
        if midi_controllers > 1 {
            errors.push(format!(
                "controllers: {midi_controllers} MIDI controllers, but only one can watch the \
                 MIDI device; put their events in one"
            ));
        }

        // A machine has one Bluetooth adapter, which one controller serves.
        let ble_controllers = self
            .controllers
            .iter()
            .filter(|c| matches!(c, Controller::Ble(_)))
            .count();
        if ble_controllers > 1 {
            errors.push(format!(
                "controllers: {ble_controllers} Bluetooth controllers, but there is one \
                 Bluetooth adapter to serve; keep one"
            ));
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

fn default_hardware_profile_kind() -> super::kind::ConfigKind {
    super::kind::ConfigKind::HardwareProfile
}

/// Filters profiles by hostname. Returns profiles that either have no hostname
/// constraint or whose hostname matches the given value.
#[cfg(test)]
fn filter_by_hostname<'a, P, F>(profiles: &'a [P], hostname: &str, get_hostname: F) -> Vec<&'a P>
where
    F: Fn(&'a P) -> Option<&'a str>,
{
    profiles
        .iter()
        .filter(|p| match get_hostname(p) {
            Some(h) => h == hostname,
            None => true,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use config::{Config, File, FileFormat};

    use super::*;

    #[test]
    fn a_host_plays_the_first_profile_that_is_for_it() {
        let profiles = [Some("pi-a"), None, Some("pi-b")];
        assert_eq!(profile_for_host(profiles, "pi-a"), Some(0));
        // A profile with no hostname is any host's: pi-b reaches it before
        // its own, so it plays that one.
        assert_eq!(profile_for_host(profiles, "pi-b"), Some(1));
        assert_eq!(profile_for_host(profiles, "laptop"), Some(1));
        assert_eq!(
            profile_for_host([Some("pi-a"), Some("pi-b")], "pi-b"),
            Some(1)
        );
        assert_eq!(
            profile_for_host([Some("pi-a"), Some("pi-b")], "laptop"),
            None
        );
        assert_eq!(profile_for_host([], "pi-a"), None);
        // A hostname is matched as written, case and all.
        assert_eq!(profile_for_host([Some("Pi-A")], "pi-a"), None);
    }

    fn rig_with_trigger() -> Profile {
        serde_json::from_value(serde_json::json!({
            "hostname": "rig",
            "audio": {"device": "dev", "track_mappings": {"click": [1]}},
            "trigger": {"device": "dev", "inputs": [
                {"kind": "audio", "channel": 12, "sample": "kick"}
            ]},
            "status_events": {"off_events": [], "idling_events": [], "playing_events": []},
            "controllers": [{"kind": "grpc"}],
        }))
        .unwrap()
    }

    /// An update naming only the controllers keeps every other section.
    #[test]
    fn an_update_keeps_the_sections_it_leaves_out() {
        let current = rig_with_trigger();
        let updated = Profile::from_update(
            Some(&current),
            serde_json::json!({"controllers": [{"kind": "grpc"}, {"kind": "mcp", "port": 43237}]}),
        )
        .unwrap();
        assert_eq!(updated.controllers().len(), 2);
        assert!(updated.trigger().is_some(), "the trigger was dropped");
        assert!(updated.status_events().is_some());
        assert_eq!(updated.hostname(), Some("rig"));
        assert!(current.cleared_sections(&updated).is_empty());
    }

    #[test]
    fn an_update_removes_a_section_set_to_null() {
        let current = rig_with_trigger();
        let updated = Profile::from_update(
            Some(&current),
            serde_json::json!({"trigger": null, "controllers": null}),
        )
        .unwrap();
        assert!(updated.trigger().is_none());
        assert!(updated.controllers().is_empty());
        assert!(updated.audio_config().is_some());
        assert_eq!(
            current.cleared_sections(&updated),
            vec!["trigger", "controllers"]
        );
    }

    #[test]
    fn a_new_profile_is_the_body_alone() {
        let created = Profile::from_update(None, serde_json::json!({"hostname": "new"})).unwrap();
        assert_eq!(created.hostname(), Some("new"));
        assert!(created.trigger().is_none());
    }

    #[test]
    fn test_track_gains_round_trip() {
        let yaml = r#"
            audio:
              device: mock-device
              track_mappings:
                click: [1]
                keys: [2, 3]
              track_gains:
                click: -6.0
                keys: 2.5
        "#;
        let profile: Profile = Config::builder()
            .add_source(File::from_str(yaml, FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();

        let audio_config = profile.audio_config().unwrap();
        assert_eq!(audio_config.track_gains()["click"], -6.0);
        assert_eq!(audio_config.track_gains()["keys"], 2.5);

        // Round-trips through serialization.
        let serialized = crate::util::to_yaml_string(&profile).unwrap();
        assert!(serialized.contains("track_gains"));
        let reparsed: Profile = Config::builder()
            .add_source(File::from_str(&serialized, FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();
        assert_eq!(
            reparsed.audio_config().unwrap().track_gains()["click"],
            -6.0
        );
    }

    #[test]
    fn test_track_gains_absent_and_omitted() {
        let yaml = r#"
            audio:
              device: mock-device
              track_mappings:
                click: [1]
        "#;
        let profile: Profile = Config::builder()
            .add_source(File::from_str(yaml, FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();

        assert!(profile.audio_config().unwrap().track_gains().is_empty());
        // Empty map is omitted on serialize to keep configs clean.
        let serialized = crate::util::to_yaml_string(&profile).unwrap();
        assert!(!serialized.contains("track_gains"));
    }

    #[test]
    fn test_track_mappings_absent_and_omitted() {
        // A profile mid-setup may have an audio device but no mappings yet;
        // this must parse rather than fail with "missing field track_mappings".
        let yaml = r#"
            audio:
              device: mock-device
        "#;
        let profile: Profile = Config::builder()
            .add_source(File::from_str(yaml, FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();

        let audio_config = profile.audio_config().unwrap();
        assert!(audio_config.track_mappings().is_empty());

        let mut errors = Vec::new();
        audio_config.validate(&mut errors);
        assert!(
            errors.is_empty(),
            "empty mappings should validate: {errors:?}"
        );

        // Empty map is omitted on serialize to keep configs clean.
        let serialized = crate::util::to_yaml_string(&profile).unwrap();
        assert!(!serialized.contains("track_mappings"));
    }

    #[test]
    fn test_missing_device_parses_and_fails_validation() {
        // A missing device must surface as a readable validation error,
        // not a serde "missing field" parse failure.
        let yaml = r#"
            audio:
              track_mappings:
                click: [1]
        "#;
        let profile: Profile = Config::builder()
            .add_source(File::from_str(yaml, FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();

        let errors = profile.validate().unwrap_err();
        assert!(
            errors.iter().any(|e| e.contains("audio device")),
            "expected audio device error, got {errors:?}"
        );
    }

    /// Only one MIDI controller can watch the profile's MIDI device: a
    /// second was accepted, and failed to on every reload.
    #[test]
    fn a_second_midi_controller_fails_validation() {
        let midi = || {
            Controller::Midi(crate::config::MidiController::new(
                super::super::midi::note_on(16, 0, 127),
                super::super::midi::note_on(16, 1, 127),
                super::super::midi::note_on(16, 2, 127),
                super::super::midi::note_on(16, 3, 127),
                super::super::midi::note_on(16, 4, 127),
                super::super::midi::note_on(16, 5, 127),
            ))
        };
        let mut profile = Profile::new(None, None, None, None);
        profile.set_controllers(vec![midi()]);
        assert!(profile.validate().is_ok());

        profile.set_controllers(vec![midi(), midi()]);
        let errors = profile.validate().unwrap_err();
        assert!(
            errors.iter().any(|e| e.contains("only one can watch")),
            "expected a duplicate MIDI controller error, got {errors:?}"
        );
    }

    /// There is one Bluetooth adapter, so a second Bluetooth controller is
    /// refused when the config is saved.
    #[test]
    fn a_second_ble_controller_fails_validation() {
        let ble = |name| Controller::Ble(crate::config::BleController::new(name));
        let mut profile = Profile::new(None, None, None, None);
        profile.set_controllers(vec![ble(Some("one"))]);
        assert!(profile.validate().is_ok());

        profile.set_controllers(vec![ble(Some("one")), ble(None)]);
        let errors = profile.validate().unwrap_err();
        assert!(
            errors.iter().any(|e| e.contains("one Bluetooth adapter")),
            "expected a duplicate Bluetooth controller error, got {errors:?}"
        );
    }

    #[test]
    fn test_track_gains_validation() {
        let mut track_mappings = IndexMap::new();
        track_mappings.insert("click".to_string(), vec![1u16]);
        let audio = Audio::new("mock-device");
        let mut audio_config = AudioConfig::new(audio, track_mappings);

        audio_config.set_track_gains(IndexMap::from([("click".to_string(), -120.0f32)]));
        let mut errors = Vec::new();
        audio_config.validate(&mut errors);
        assert!(
            errors.iter().any(|e| e.contains("track_gains 'click'")),
            "expected out-of-range error, got {:?}",
            errors
        );

        audio_config.set_track_gains(IndexMap::from([("click".to_string(), f32::NAN)]));
        let mut errors = Vec::new();
        audio_config.validate(&mut errors);
        assert!(
            errors.iter().any(|e| e.contains("finite")),
            "expected non-finite error, got {:?}",
            errors
        );

        audio_config.set_track_gains(IndexMap::from([("click".to_string(), -6.0f32)]));
        let mut errors = Vec::new();
        audio_config.validate(&mut errors);
        assert!(errors.is_empty(), "expected no errors, got {:?}", errors);
    }

    #[test]
    fn test_profile_deserialize() {
        let yaml = r#"
            hostname: pi-a
            audio:
              device: mock-device
              sample_rate: 48000
              track_mappings:
                drums:
                  - 1
                synth:
                  - 2
            midi:
              device: mock-midi
            dmx:
              universes:
                - universe: 1
                  name: light-show
            controllers:
              - kind: grpc
                port: 43234
              - kind: osc
        "#;

        let profile: Profile = Config::builder()
            .add_source(File::from_str(yaml, FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();

        assert_eq!(profile.hostname(), Some("pi-a"));
        let audio_config = profile.audio_config().unwrap();
        assert_eq!(audio_config.audio().device(), "mock-device");
        assert_eq!(audio_config.audio().sample_rate(), 48000);
        assert_eq!(
            audio_config.track_mappings().get("drums"),
            Some(&vec![1u16])
        );
        assert_eq!(
            audio_config.track_mappings().get("synth"),
            Some(&vec![2u16])
        );
        assert!(profile.midi().is_some());
        assert_eq!(profile.midi().unwrap().device(), "mock-midi");
        assert!(profile.dmx().is_some());
        assert_eq!(profile.controllers().len(), 2);
    }

    #[test]
    fn test_profile_without_audio() {
        let yaml = r#"
            hostname: lighting-node
            midi:
              device: mock-midi
            dmx:
              universes:
                - universe: 1
                  name: light-show
        "#;

        let profile: Profile = Config::builder()
            .add_source(File::from_str(yaml, FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize()
            .unwrap();

        assert_eq!(profile.hostname(), Some("lighting-node"));
        assert!(profile.audio_config().is_none());
        assert!(profile.midi().is_some());
        assert!(profile.dmx().is_some());
    }

    #[test]
    fn test_profile_with_all_subsystems() {
        let audio = Audio::new("test-device");
        let track_mappings = IndexMap::from([("drums".to_string(), vec![1, 2])]);
        let audio_config = AudioConfig::new(audio, track_mappings);
        let midi = Some(Midi::new("midi-device", None));
        let dmx = Some(Dmx::new(None, None, None, vec![], None));

        let profile = Profile::new(Some("pi-a".to_string()), Some(audio_config), midi, dmx);

        assert_eq!(profile.hostname(), Some("pi-a"));
        assert!(profile.audio_config().is_some());
        assert!(profile.midi().is_some());
        assert!(profile.dmx().is_some());
    }

    #[test]
    fn test_profile_without_midi_dmx() {
        let audio = Audio::new("test-device");
        let track_mappings = IndexMap::from([("drums".to_string(), vec![1])]);
        let audio_config = AudioConfig::new(audio, track_mappings);

        let profile = Profile::new(None, Some(audio_config), None, None);

        assert_eq!(profile.hostname(), None);
        assert!(profile.audio_config().is_some());
        assert!(profile.midi().is_none());
        assert!(profile.dmx().is_none());
    }

    #[test]
    fn test_filter_by_hostname() {
        let profiles = vec![
            Profile::new(
                Some("pi-a".to_string()),
                Some(AudioConfig::new(
                    Audio::new("device-a"),
                    IndexMap::from([("drums".to_string(), vec![1])]),
                )),
                None,
                None,
            ),
            Profile::new(
                Some("pi-b".to_string()),
                Some(AudioConfig::new(
                    Audio::new("device-b"),
                    IndexMap::from([("drums".to_string(), vec![11])]),
                )),
                None,
                None,
            ),
            Profile::new(
                None,
                Some(AudioConfig::new(
                    Audio::new("fallback"),
                    IndexMap::from([("drums".to_string(), vec![1])]),
                )),
                None,
                None,
            ),
        ];

        // pi-a matches hostname-specific + wildcard
        let filtered = filter_by_hostname(&profiles, "pi-a", |p| p.hostname());
        assert_eq!(filtered.len(), 2);
        assert_eq!(
            filtered[0].audio_config().unwrap().audio().device(),
            "device-a"
        );
        assert_eq!(
            filtered[1].audio_config().unwrap().audio().device(),
            "fallback"
        );

        // pi-b matches hostname-specific + wildcard
        let filtered = filter_by_hostname(&profiles, "pi-b", |p| p.hostname());
        assert_eq!(filtered.len(), 2);
        assert_eq!(
            filtered[0].audio_config().unwrap().audio().device(),
            "device-b"
        );
        assert_eq!(
            filtered[1].audio_config().unwrap().audio().device(),
            "fallback"
        );

        // unknown host only matches wildcard
        let filtered = filter_by_hostname(&profiles, "pi-c", |p| p.hostname());
        assert_eq!(filtered.len(), 1);
        assert_eq!(
            filtered[0].audio_config().unwrap().audio().device(),
            "fallback"
        );
    }
}
