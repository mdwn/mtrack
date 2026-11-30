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

//! The link to olad, kept up while the player runs. olad restarting must not
//! leave the rig dark or frozen: the link remembers each universe's latest
//! frame, tries to reconnect on a timer of its own (a held look sends no
//! frames to wake it), and once back sends every universe's latest frame,
//! not only the one that happened to arrive.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use ola::DmxBuffer;
use parking_lot::Mutex;
use tracing::{error, info, warn};

use super::DmxMessage;
use crate::dmx::ola_client::OlaClient;

/// How long between attempts to reconnect to olad, and so how often the
/// link wakes while no frames come.
pub(super) const RETRY: Duration = Duration::from_secs(5);

pub(super) struct OlaLink {
    client: Arc<Mutex<Box<dyn OlaClient>>>,
    /// Each universe's latest frame, sent or not.
    latest: BTreeMap<u32, DmxBuffer>,
    /// When the link was last tried, while it is down.
    down_since_attempt: Option<Instant>,
}

impl OlaLink {
    pub(super) fn new(client: Arc<Mutex<Box<dyn OlaClient>>>) -> OlaLink {
        OlaLink {
            client,
            latest: BTreeMap::new(),
            down_since_attempt: None,
        }
    }

    /// A universe's new frame: sent, or kept for when the link is back.
    pub(super) fn frame(&mut self, message: DmxMessage, now: Instant) {
        self.latest.insert(message.universe, message.buffer);
        match self.down_since_attempt {
            Some(_) => self.retry(now),
            None => {
                let buffer = &self.latest[&message.universe];
                let sent = self.client.lock().send_dmx(message.universe, buffer);
                if let Err(err) = sent {
                    error!("Lost connection to OLA: {}", err);
                    self.down_since_attempt = Some(now);
                }
            }
        }
    }

    /// No frame came for a while: a link that is down is tried again.
    pub(super) fn idle(&mut self, now: Instant) {
        if self.down_since_attempt.is_some() {
            self.retry(now);
        }
    }

    fn retry(&mut self, now: Instant) {
        let Some(last) = self.down_since_attempt else {
            return;
        };
        if now.duration_since(last) < RETRY {
            return;
        }
        self.down_since_attempt = Some(now);
        let mut client = self.client.lock();
        if let Err(err) = client.reconnect() {
            warn!("Failed to reconnect to OLA: {}", err);
            return;
        }
        info!("Reconnected to OLA; sending every universe's latest frame");
        for (universe, buffer) in &self.latest {
            if let Err(err) = client.send_dmx(*universe, buffer) {
                error!("Lost connection to OLA: {}", err);
                return;
            }
        }
        self.down_since_attempt = None;
    }
}

#[cfg(test)]
mod test {
    use std::error::Error;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// An olad that can go away and come back.
    struct Olad {
        up: Arc<AtomicBool>,
        connected: bool,
        sent: Arc<Mutex<Vec<(u32, u8)>>>,
    }

    impl OlaClient for Olad {
        fn send_dmx(&mut self, universe: u32, buffer: &DmxBuffer) -> Result<(), Box<dyn Error>> {
            if !self.connected || !self.up.load(Ordering::SeqCst) {
                self.connected = false;
                return Err("olad is gone".into());
            }
            self.sent.lock().push((universe, buffer[0]));
            Ok(())
        }

        fn reconnect(&mut self) -> Result<(), Box<dyn Error>> {
            self.connected = self.up.load(Ordering::SeqCst);
            if self.connected {
                Ok(())
            } else {
                Err("olad is not there".into())
            }
        }
    }

    fn frame(universe: u32, first: u8) -> DmxMessage {
        let mut buffer = DmxBuffer::new();
        buffer.set_channel(0, first);
        DmxMessage { universe, buffer }
    }

    #[test]
    fn a_held_look_is_sent_again_once_olad_is_back() {
        let up = Arc::new(AtomicBool::new(true));
        let sent = Arc::new(Mutex::new(Vec::new()));
        let olad = Olad {
            up: up.clone(),
            connected: true,
            sent: sent.clone(),
        };
        let mut link = OlaLink::new(Arc::new(Mutex::new(Box::new(olad))));
        let start = Instant::now();
        link.frame(frame(1, 10), start);
        link.frame(frame(2, 20), start);
        assert_eq!(*sent.lock(), vec![(1, 10), (2, 20)]);

        // olad restarts; the look changes on universe 1 while it is gone,
        // then holds: no frame comes again.
        up.store(false, Ordering::SeqCst);
        link.frame(frame(1, 11), start);
        up.store(true, Ordering::SeqCst);
        sent.lock().clear();
        link.idle(start + RETRY / 2);
        assert!(sent.lock().is_empty(), "not before the retry is due");

        // Idle, the link reconnects on its own and sends both universes'
        // latest frames, the one that changed while it was gone included.
        link.idle(start + RETRY);
        assert_eq!(*sent.lock(), vec![(1, 11), (2, 20)]);
        sent.lock().clear();
        link.frame(frame(2, 21), start + RETRY);
        assert_eq!(*sent.lock(), vec![(2, 21)], "and the link is up again");
    }
}
