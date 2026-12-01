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
    error::Error,
    fmt,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use midly::live::LiveEvent;
use tokio::sync::mpsc::Sender;
use tracing::{Level, info, span};

use crate::songs::Song;

/// The watch on a mock device: its sender, if one is on, and the signal
/// that one has started.
type Watch = (Mutex<Option<Sender<Vec<u8>>>>, Condvar);

/// A mock device. Doesn't actually play anything.
#[derive(Clone)]
pub struct Device {
    name: String,
    /// The watch on now, if any: its sender, which a mock event is handed
    /// to. A stop drops it, closing the watch. No thread stands between a
    /// mock event and the watch, so a stopped watch's cannot take one.
    watch: Arc<Watch>,
    /// How many watches it has taken, for a test to wait on one.
    watches: Arc<AtomicUsize>,
    emit_called: Arc<Mutex<Option<Vec<u8>>>>,
    sysex_called: Arc<Mutex<Option<Vec<u8>>>>,
    /// Whether a test has unplugged it, so it cannot be reopened.
    unplugged: Arc<AtomicBool>,
}

impl Device {
    /// Gets the given mock device.
    pub fn get(name: &str) -> Device {
        Device {
            name: name.to_string(),
            watch: Arc::new((Mutex::new(None), Condvar::new())),
            watches: Arc::new(AtomicUsize::new(0)),
            emit_called: Arc::new(Mutex::new(None)),
            sysex_called: Arc::new(Mutex::new(None)),
            unplugged: Arc::new(AtomicBool::new(false)),
        }
    }

    #[cfg(test)]
    /// Unplugs the device: it can no longer be reopened, and a song it is
    /// asked to play fails, as a port gone at a song's start does.
    pub fn unplug(&self) {
        self.unplugged.store(true, Ordering::Relaxed);
    }

    #[cfg(test)]
    /// How many watches it has taken.
    pub fn watches(&self) -> usize {
        self.watches.load(Ordering::Relaxed)
    }

    #[cfg(test)]
    /// Sends the mock event through to the watch on now.
    pub fn mock_event(&self, event: &[u8]) {
        // As a watcher would hear it: wait for one, forever if none comes.
        let (watch, started) = &*self.watch;
        let sender = started
            .wait_while(watch.lock().expect("unable to get watch lock"), |w| {
                w.is_none()
            })
            .expect("unable to get watch lock")
            .clone()
            .expect("a watch");
        let mut event = event.to_vec();
        loop {
            match sender.try_send(event) {
                Ok(()) => return,
                Err(tokio::sync::mpsc::error::TrySendError::Full(back)) => {
                    event = back;
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                    panic!("error sending event")
                }
            }
        }
    }

    #[cfg(test)]
    /// Gets the last event emitted.
    pub fn get_emitted_event(&self) -> Option<Vec<u8>> {
        let emit_called = self
            .emit_called
            .lock()
            .expect("unable to get emit called lock");
        emit_called.as_ref().map(|event| event.to_vec())
    }

    #[cfg(test)]
    /// Resets the last emitted event to none.
    pub fn reset_emitted_event(&self) {
        let mut emit_called = self
            .emit_called
            .lock()
            .expect("unable to get emit called lock");
        *emit_called = None;
    }

    #[cfg(test)]
    /// Gets the last SysEx bytes emitted.
    pub fn get_emitted_sysex(&self) -> Option<Vec<u8>> {
        let sysex = self.sysex_called.lock().expect("unable to get sysex lock");
        sysex.clone()
    }

    #[cfg(test)]
    /// Resets the last emitted SysEx to none.
    pub fn reset_emitted_sysex(&self) {
        let mut sysex = self.sysex_called.lock().expect("unable to get sysex lock");
        *sysex = None;
    }
}

impl super::Device for Device {
    /// Watches MIDI input for events and sends them to the given sender.
    fn watch_events(&self, sender: Sender<Vec<u8>>) -> Result<(), Box<dyn Error>> {
        let (watch, started) = &*self.watch;
        let mut watch = watch.lock().expect("unable to get watch lock");
        // A stopped watch may be followed by another, as a restarted MIDI
        // controller watches the device its predecessor did.
        if watch.is_some() {
            return Err("Already watching events.".into());
        }
        *watch = Some(sender);
        self.watches.fetch_add(1, Ordering::Relaxed);
        started.notify_all();
        Ok(())
    }

    /// Stops watching events.
    fn stop_watch_events(&self) {
        self.watch
            .0
            .lock()
            .expect("unable to get watch lock")
            .take();
    }

    /// Nothing to open afresh, unless unplugged.
    fn reopen(&self) -> Result<(), Box<dyn Error>> {
        if self.unplugged.load(Ordering::Relaxed) {
            return Err(format!("no device found with name {}", self.name).into());
        }
        Ok(())
    }

    /// Plays the given song through the MIDI interface, starting from a specific time.
    fn play_from(
        &self,
        song: Arc<Song>,
        sync: crate::playsync::PlaybackSync,
    ) -> Result<(), Box<dyn Error>> {
        let span = span!(Level::INFO, "play song (mock)");
        let _enter = span.enter();

        let remaining_duration = song.duration().saturating_sub(sync.start_time);
        info!(
            device = self.name,
            song = song.name(),
            duration = song.duration_string(),
            start_time = ?sync.start_time,
            "Playing song."
        );

        if self.unplugged.load(Ordering::Relaxed) {
            return Err(format!("{} is unplugged", self.name).into());
        }
        Ok(crate::playsync::mock_play(sync, remaining_duration, || {})?)
    }

    /// Emits an event.
    fn emit(&self, midi_event: Option<LiveEvent<'static>>) -> Result<(), Box<dyn Error>> {
        if let Some(midi_event) = midi_event {
            let mut emit_called = self
                .emit_called
                .lock()
                .expect("unable to get emit called lock");

            let mut buf: Vec<u8> = Vec::with_capacity(8);
            midi_event.write(&mut buf)?;
            *emit_called = Some(buf);
        }

        Ok(())
    }

    /// Sends raw SysEx bytes.
    fn emit_sysex(&self, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
        let mut sysex = self.sysex_called.lock().expect("unable to get sysex lock");
        *sysex = Some(bytes.to_vec());
        Ok(())
    }

    #[cfg(test)]
    fn to_mock(&self) -> Result<Arc<Device>, Box<dyn Error>> {
        Ok(Arc::new(self.clone()))
    }
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (Mock)", self.name,)
    }
}
