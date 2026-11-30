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
//! MIDI through midir: the device ([`device`]), a song's notes played on it
//! ([`notes`]), and its beat clock ([`beat_clock`]).

mod beat_clock;
mod device;
mod notes;
#[cfg(test)]
mod tests;

use std::error::Error;

pub use device::{MidiDeviceInfo, Reopenable, list, list_device_info};
#[cfg(test)]
use {beat_clock::*, device::*, notes::*};

/// Trait abstracting MIDI output so we can test without hardware.
pub(crate) trait MidiSender: Send {
    fn send(&mut self, bytes: &[u8]) -> Result<(), Box<dyn Error>>;
}

/// Consecutive failed sends that mean the port is gone rather than a
/// glitch: past this, the playback fails.
const PORT_GONE_AFTER: u32 = 3;

/// A song's sends through a port, watched. The first failure of a run is
/// logged where the operator sees it (it was debug, so a port gone
/// mid-song failed silently while the audio and lights played on); a port
/// that keeps failing cancels the playback as failed, so the other outputs
/// stop with it rather than play the song out without its MIDI.
pub(crate) struct PortWatch<'a> {
    inner: &'a mut dyn MidiSender,
    cancel: &'a crate::playsync::CancelHandle,
    what: &'static str,
    failing: u32,
}

impl<'a> PortWatch<'a> {
    pub(crate) fn new(
        inner: &'a mut dyn MidiSender,
        cancel: &'a crate::playsync::CancelHandle,
        what: &'static str,
    ) -> PortWatch<'a> {
        PortWatch {
            inner,
            cancel,
            what,
            failing: 0,
        }
    }

    /// Whether the port failed enough sends in a row to fail the playback.
    pub(crate) fn gave_up(&self) -> bool {
        self.failing >= PORT_GONE_AFTER
    }
}

impl MidiSender for PortWatch<'_> {
    fn send(&mut self, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
        let result = self.inner.send(bytes);
        match &result {
            Ok(()) => self.failing = 0,
            Err(e) => {
                self.failing += 1;
                if self.failing == 1 {
                    tracing::error!(output = self.what, err = %e, "MIDI send failed");
                }
                if self.failing == PORT_GONE_AFTER {
                    tracing::error!(
                        output = self.what,
                        "MIDI port failed {PORT_GONE_AFTER} sends in a row; stopping the song"
                    );
                    self.cancel.cancel_due_to_failure();
                }
            }
        }
        result
    }
}

/// Real midir implementation.
impl MidiSender for midir::MidiOutputConnection {
    fn send(&mut self, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
        midir::MidiOutputConnection::send(self, bytes)?;
        Ok(())
    }
}

#[cfg(test)]
mod port_watch_test {
    use super::*;

    /// A port whose sends go as scripted: `true` fails.
    struct Port(std::collections::VecDeque<bool>);

    impl MidiSender for Port {
        fn send(&mut self, _: &[u8]) -> Result<(), Box<dyn Error>> {
            match self.0.pop_front() {
                Some(true) => Err("port gone".into()),
                _ => Ok(()),
            }
        }
    }

    #[test]
    fn a_glitch_plays_on_and_a_port_gone_stops_the_song() {
        let cancel = crate::playsync::CancelHandle::new();
        // Two failures, a send that goes, then failures for good.
        let mut port = Port([true, true, false, true, true, true, true].into());
        let mut watch = PortWatch::new(&mut port, &cancel, "notes");
        for _ in 0..5 {
            let _ = watch.send(&[0x90]);
        }
        assert!(
            !cancel.is_cancelled(),
            "a glitch the port recovers from is no stop"
        );
        assert!(!watch.gave_up());
        let _ = watch.send(&[0x90]);
        assert!(watch.gave_up(), "three failures in a row");
        assert!(cancel.cancelled_due_to_failure());
    }
}
