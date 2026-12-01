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
use std::{
    collections::HashMap,
    fmt,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use tracing::{Level, info, span};

use crate::songs::Song;

/// A mock device. Doesn't actually play anything.
#[derive(Clone)]
pub struct Device {
    name: String,
    /// The plays running. A play let go of (a pause, a stop) can still be
    /// stopping on its own thread when the next one starts, so each counts
    /// itself out rather than clearing one flag the next has set.
    playing: Arc<AtomicUsize>,
}

impl Device {
    /// Gets the given mock device.
    pub fn get(name: &str) -> Device {
        Device {
            name: name.to_string(),
            playing: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Returns true if the device is currently playing.
    #[cfg(test)]
    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed) > 0
    }
}

impl crate::audio::Device for Device {
    fn matches_name(&self, name: &str) -> bool {
        name.trim().eq_ignore_ascii_case(self.name.trim())
    }

    /// A mock device that will sleep for the remaining song duration after start_time.
    fn play_from(
        &self,
        song: Arc<Song>,
        _: &HashMap<String, Vec<u16>>,
        sync: crate::playsync::PlaybackSync,
    ) -> Result<(), crate::audio::AudioError> {
        let span = span!(Level::INFO, "play song (mock)");
        let _enter = span.enter();

        let remaining_duration = song.duration().saturating_sub(sync.start_time);
        info!(
            device = self.name,
            song = song.name(),
            duration = song.duration_string(),
            start_time = format!("{:?}", sync.start_time),
            "Playing song."
        );

        self.playing.fetch_add(1, Ordering::Relaxed);
        // Counted out as soon as this play knows it is stopping, so a test
        // can check `is_playing` right after a stop.
        crate::playsync::mock_play(sync, remaining_duration, || {
            self.playing.fetch_sub(1, Ordering::Relaxed);
        })
        .map_err(crate::audio::AudioError::Playback)
    }

    #[cfg(test)]
    fn to_mock(&self) -> Result<Arc<Device>, crate::audio::AudioError> {
        Ok(Arc::new(self.clone()))
    }
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (Mock)", self.name,)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_includes_name_and_mock() {
        let device = Device::get("TestDevice");
        let display = format!("{}", device);
        assert_eq!(display, "TestDevice (Mock)");
    }

    #[test]
    fn get_creates_device_not_playing() {
        let device = Device::get("test");
        assert!(!device.is_playing());
    }

    #[test]
    fn clone_shares_is_playing_state() {
        let device = Device::get("test");
        let cloned = device.clone();
        assert!(!cloned.is_playing());
    }

    #[test]
    fn play_from_zero_duration_completes() {
        use crate::audio::Device as DeviceTrait;
        use crate::clock::PlaybackClock;
        use crate::playsync::{CancelHandle, PlaybackSync};
        use crate::songs::Song;
        use std::time::Duration;

        let device = Device::get("mock-zero");
        // new_for_test creates a song with Duration::ZERO
        let song = Arc::new(Song::new_for_test("zero-song", &["t1"]));
        let mappings = std::collections::HashMap::new();
        let cancel_handle = CancelHandle::new();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let clock = PlaybackClock::wall();

        let device_clone = device.clone();
        let cancel_clone = cancel_handle.clone();
        let clock_clone = clock.clone();

        let handle = std::thread::spawn(move || {
            // play_from may return an error due to the mock's internal mpsc
            // channel timing, but the key is that it doesn't panic.
            let _ = device_clone.play_from(
                song,
                &mappings,
                PlaybackSync {
                    cancel_handle: cancel_clone,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock: clock_clone,
                    start_time: Duration::from_millis(0),
                    loop_control: crate::playsync::LoopControl::new(),
                },
            );
        });

        ready_rx.recv().expect("ready signal");
        clock.start();

        // Wait for completion
        handle.join().expect("thread should not panic");
        assert!(
            !device.is_playing(),
            "device should not be playing after zero-duration song"
        );
    }

    /// A play let go of finishes stopping on its own thread, which can be
    /// after the next play has started: it counts itself out, and leaves the
    /// next playing. One flag, cleared by the play stopping, read as stopped
    /// a song that was playing (`test_grpc_pause_resume_and_stop`, under a
    /// loaded runner).
    #[test]
    fn a_play_that_stops_under_the_next_leaves_it_playing() {
        use crate::audio::Device as DeviceTrait;
        use crate::clock::PlaybackClock;
        use crate::playsync::{CancelHandle, PlaybackSync};
        use crate::songs::Song;
        use std::time::Duration;

        let device = Device::get("mock-overlap");
        let play = |cancel: &CancelHandle| {
            let (device, cancel) = (device.clone(), cancel.clone());
            let (ready_tx, ready_rx) = std::sync::mpsc::channel();
            let clock = PlaybackClock::wall();
            let started = clock.clone();
            let handle = std::thread::spawn(move || {
                let _ = device.play_from(
                    Arc::new(Song::new_for_test_lasting(
                        "long",
                        &["t1"],
                        Duration::from_secs(30),
                    )),
                    &std::collections::HashMap::new(),
                    PlaybackSync {
                        cancel_handle: cancel,
                        ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                        clock,
                        start_time: Duration::ZERO,
                        loop_control: crate::playsync::LoopControl::new(),
                    },
                );
            });
            ready_rx.recv().expect("ready signal");
            started.start();
            handle
        };

        let (first, second) = (CancelHandle::new(), CancelHandle::new());
        let first_play = play(&first);
        // The next play starts before the first has stopped.
        let second_play = play(&second);
        first.cancel();
        first_play.join().expect("the first play stops");
        assert!(device.is_playing(), "the second play is still playing");

        second.cancel();
        second_play.join().expect("the second play stops");
        assert!(!device.is_playing());
    }

    #[test]
    fn play_from_with_start_time_offset() {
        use crate::audio::Device as DeviceTrait;
        use crate::clock::PlaybackClock;
        use crate::playsync::{CancelHandle, PlaybackSync};
        use crate::songs::Song;
        use std::time::Duration;

        let device = Device::get("mock-offset");
        // new_for_test creates zero-duration song; start_time > duration => saturating_sub → 0
        let song = Arc::new(Song::new_for_test("offset-song", &["t1"]));
        let mappings = std::collections::HashMap::new();
        let cancel_handle = CancelHandle::new();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let clock = PlaybackClock::wall();

        let device_clone = device.clone();
        let cancel_clone = cancel_handle.clone();
        let clock_clone = clock.clone();

        let handle = std::thread::spawn(move || {
            let _ = device_clone.play_from(
                song,
                &mappings,
                PlaybackSync {
                    cancel_handle: cancel_clone,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock: clock_clone,
                    start_time: Duration::from_secs(1), // Start offset > duration → remaining = 0
                    loop_control: crate::playsync::LoopControl::new(),
                },
            );
        });

        ready_rx.recv().expect("ready signal");
        clock.start();
        handle.join().expect("thread should not panic");
        assert!(!device.is_playing());
    }

    #[test]
    fn play_from_cancel_before_barrier() {
        use crate::audio::Device as DeviceTrait;
        use crate::clock::PlaybackClock;
        use crate::playsync::{CancelHandle, PlaybackSync};
        use crate::songs::Song;
        use std::time::Duration;

        let device = Device::get("mock-precancel");
        let song = Arc::new(Song::new_for_test("song", &["t1"]));
        let mappings = std::collections::HashMap::new();
        let cancel_handle = CancelHandle::new();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let clock = PlaybackClock::wall();

        // Cancel before starting
        cancel_handle.cancel();

        let device_clone = device.clone();
        let cancel_clone = cancel_handle.clone();
        let clock_clone = clock.clone();

        let handle = std::thread::spawn(move || {
            let _ = device_clone.play_from(
                song,
                &mappings,
                PlaybackSync {
                    cancel_handle: cancel_clone,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock: clock_clone,
                    start_time: Duration::from_millis(0),
                    loop_control: crate::playsync::LoopControl::new(),
                },
            );
        });

        ready_rx.recv().expect("ready signal");
        // Notify to unblock the wait
        cancel_handle.notify();

        handle.join().expect("thread should not panic");
        assert!(!device.is_playing());
    }
}
