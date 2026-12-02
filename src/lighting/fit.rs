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
//! Fitting the shows to the venue, as the running player has it:
//! mtrack-core's ([`mtrack_core::lighting::fit`]) over the DMX engine's
//! loaded lighting system, with what only the machine can say added: olad's
//! port, whether it answered, and the universes it has no output for.

pub use mtrack_core::lighting::fit::*;

use crate::lighting::readiness::Dmx;

/// The fit of the player's running profile: [`gather`] over the engine's
/// lighting system (under its lock only while the venue is read), then
/// olad asked about the universes the venue streams to that have an output,
/// as the readiness report asks it; a universe with none is never streamed
/// to. Blocking (the lock, olad's HTTP): call it off the async worker.
pub fn of_player(player: &crate::player::Player) -> FitReport {
    let dmx = player.dmx_engine();
    let configured = dmx
        .as_ref()
        .map(|d| d.configured_universes())
        .unwrap_or_default();
    let system = dmx
        .as_ref()
        .and_then(|d| d.broadcast_handles().lighting_system);
    let mut report = gather(
        &player.songs(),
        dmx.as_ref().map(|_| Dmx {
            universes: &configured,
            system: system.as_deref(),
        }),
    );
    let Some(dmx) = dmx else {
        return report;
    };
    report.output.ola_http_port = Some(dmx.ola_http_port());
    // The universes the current venue streams to that have an output; a
    // universe with none is never streamed to.
    let to_probe: Vec<u16> = system
        .map(|system| {
            let system = system.lock();
            let used: std::collections::BTreeSet<u16> = system
                .get_current_venue()
                .map(|venue| venue.fixtures().values().map(|f| f.universe()).collect())
                .unwrap_or_default();
            used.into_iter()
                .filter(|u| configured.contains(u))
                .collect()
        })
        .unwrap_or_default();
    if !to_probe.is_empty() {
        let probe = dmx.olad().probe(&to_probe);
        report.output.unpatched = probe.unpatched;
        report.output.reachable = Some(probe.reachable);
    }
    report
}
