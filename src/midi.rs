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
use std::{any::Any, error::Error, fmt, sync::Arc};

use midly::live::LiveEvent;
use tokio::sync::mpsc::Sender;

use crate::{config, playsync::PlaybackSync, songs::Song};

pub(crate) mod midir;
pub(crate) mod mock;
pub mod morningstar;
#[cfg(test)]
pub(crate) use mtrack_core::midi::beat_clock;
pub(crate) use mtrack_core::midi::playback;

/// Typed errors for the MIDI subsystem.
#[derive(Debug, thiserror::Error)]
pub enum MidiError {
    #[error("MIDI device not found: {0}")]
    DeviceNotFound(String),

    #[error("MIDI port error: {0}")]
    Port(String),

    #[error("MIDI playback error: {0}")]
    Playback(String),

    #[error(transparent)]
    Other(Box<dyn Error + Send + Sync>),
}

impl From<Box<dyn Error + Send + Sync>> for MidiError {
    fn from(e: Box<dyn Error + Send + Sync>) -> Self {
        MidiError::Other(e)
    }
}

/// A MIDI device that can play MIDI files and listen for inputs.
pub trait Device: Any + fmt::Display + std::marker::Send + std::marker::Sync {
    /// Watches MIDI input for events and sends them to the given sender.
    fn watch_events(&self, sender: Sender<Vec<u8>>) -> Result<(), Box<dyn Error>>;

    /// Stops watching events.
    fn stop_watch_events(&self);

    /// Opens the device afresh in place, keeping a watch going on the fresh
    /// one. A hardware reload of an unchanged MIDI config does this rather
    /// than open a new device, which would restart every MIDI controller.
    /// A device unplugged and plugged back in is heard again only once
    /// opened afresh, and may come back under the same port. Fails if the
    /// device cannot be opened, as when it is gone, for a new one to be
    /// opened instead.
    fn reopen(&self) -> Result<(), Box<dyn Error>>;

    /// The tempo its beat clock holds between songs, if it holds one: what a
    /// device opened in its place carries on with.
    fn held_tempo(&self) -> Option<std::time::Duration> {
        None
    }

    /// Plays the given song through the MIDI interface, starting from a specific time.
    /// The `ready_tx` sender signals that setup is complete. The implementation should
    /// then wait for `clock.elapsed() > Duration::ZERO` as the "go" signal.
    fn play_from(&self, song: Arc<Song>, sync: PlaybackSync) -> Result<(), Box<dyn Error>>;

    /// Emits an event.
    fn emit(&self, midi_event: Option<LiveEvent<'static>>) -> Result<(), Box<dyn Error>>;

    /// Sends raw SysEx bytes to the MIDI output.
    fn emit_sysex(&self, bytes: &[u8]) -> Result<(), Box<dyn Error>>;

    #[cfg(test)]
    fn to_mock(&self) -> Result<Arc<mock::Device>, Box<dyn Error>>;
}

pub use midir::MidiDeviceInfo;

/// Lists MIDI devices as simple info structs for the web UI.
pub fn list_device_info() -> Result<Vec<MidiDeviceInfo>, Box<dyn Error>> {
    midir::list_device_info()
}

/// Lists devices known to midir.
pub fn list_devices() -> Result<Vec<Box<dyn Device>>, Box<dyn Error>> {
    midir::list()
}

/// Gets a device with the given name.
pub fn get_device(config: Option<config::Midi>) -> Result<Option<Arc<dyn Device>>, Box<dyn Error>> {
    get_device_holding(config, None)
}

/// [`get_device`], its beat clock holding `held` until a song sets another
/// tempo.
pub fn get_device_holding(
    config: Option<config::Midi>,
    held: Option<std::time::Duration>,
) -> Result<Option<Arc<dyn Device>>, Box<dyn Error>> {
    let config = match config {
        Some(config) => config,
        None => return Ok(None),
    };

    let device = config.device();
    if device.starts_with("mock") {
        return Ok(Some(Arc::new(mock::Device::get(device))));
    };

    Ok(Some(Arc::new(midir::Reopenable::open_holding(
        config, held,
    )?)))
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn list_devices_does_not_panic() {
        // Exercises list_devices; on systems without a MIDI subsystem it may
        // return an error, but it must not panic.
        let _result = list_devices();
    }

    #[test]
    fn get_device_none_config_returns_none() {
        let result = get_device(None).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn get_device_mock_returns_some() {
        let config = config::Midi::new("mock-midi", None);
        let result = get_device(Some(config)).unwrap();
        assert!(result.is_some());
        assert!(format!("{}", result.unwrap()).contains("mock-midi"));
    }

    #[test]
    fn mock_device_display() {
        let device = mock::Device::get("mock-test");
        assert!(format!("{}", device).contains("mock-test"));
        assert!(format!("{}", device).contains("Mock"));
    }

    #[test]
    fn mock_device_emit_none_is_ok() {
        let device = mock::Device::get("mock-test");
        let midi_device: &dyn Device = &device;
        assert!(midi_device.emit(None).is_ok());
    }

    #[test]
    fn mock_device_emit_some_stores_event() {
        let device = mock::Device::get("mock-test");
        let event = LiveEvent::Midi {
            channel: 0.into(),
            message: midly::MidiMessage::NoteOn {
                key: midly::num::u7::new(60),
                vel: midly::num::u7::new(100),
            },
        };
        let midi_device: &dyn Device = &device;
        assert!(midi_device.emit(Some(event)).is_ok());
        let emitted = device.get_emitted_event();
        assert!(emitted.is_some());
        let bytes = emitted.unwrap();
        assert_eq!(bytes[0], 0x90); // NoteOn channel 0
        assert_eq!(bytes[1], 60);
        assert_eq!(bytes[2], 100);
    }

    #[test]
    fn mock_device_reset_emitted_event() {
        let device = mock::Device::get("mock-test");
        let event = LiveEvent::Midi {
            channel: 0.into(),
            message: midly::MidiMessage::NoteOn {
                key: midly::num::u7::new(60),
                vel: midly::num::u7::new(100),
            },
        };
        let midi_device: &dyn Device = &device;
        midi_device.emit(Some(event)).unwrap();
        assert!(device.get_emitted_event().is_some());
        device.reset_emitted_event();
        assert!(device.get_emitted_event().is_none());
    }

    #[test]
    fn mock_device_to_mock() {
        let device = mock::Device::get("mock-test");
        let midi_device: &dyn Device = &device;
        let mock = midi_device.to_mock();
        assert!(mock.is_ok());
    }

    #[test]
    fn mock_device_to_string_contains_mock() {
        let device = mock::Device::get("my-device");
        let s = format!("{}", device);
        assert!(s.contains("my-device"));
        assert!(s.contains("Mock"));
    }

    #[tokio::test]
    async fn mock_device_watch_and_stop() {
        let device = mock::Device::get("mock-test");
        let (tx, mut rx) = tokio::sync::mpsc::channel(10);
        let midi_device: &dyn Device = &device;
        midi_device.watch_events(tx).unwrap();

        // Send a mock event
        device.mock_event(&[0x90, 60, 100]);

        // Should receive it
        let received = rx.recv().await.unwrap();
        assert_eq!(received, vec![0x90, 60, 100]);

        // A stopped watch hears no more, and the device can be watched afresh.
        midi_device.stop_watch_events();
        assert_eq!(rx.recv().await, None);
        let (tx, mut rx) = tokio::sync::mpsc::channel(10);
        midi_device.watch_events(tx).unwrap();
        device.mock_event(&[0x80, 60, 0]);
        assert_eq!(rx.recv().await.unwrap(), vec![0x80, 60, 0]);
        midi_device.stop_watch_events();
    }

    #[tokio::test]
    async fn mock_device_watch_events_already_watching() {
        let device = mock::Device::get("mock-test");
        let (tx1, _rx1) = tokio::sync::mpsc::channel(10);
        let (tx2, _rx2) = tokio::sync::mpsc::channel(10);
        let midi_device: &dyn Device = &device;
        midi_device.watch_events(tx1).unwrap();

        // Second call should fail
        let result = midi_device.watch_events(tx2);
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("Already watching"));

        // Clean up
        midi_device.stop_watch_events();
    }
}
