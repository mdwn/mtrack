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
//! The lighting readiness, as the running player has it: mtrack-core's
//! ([`mtrack_core::lighting::readiness`]) over the DMX engine's loaded
//! lighting system, with what only the machine can say added, whether olad
//! has an output patched for each universe the venue uses.

pub use mtrack_core::lighting::readiness::*;

use std::sync::Arc;

use crate::dmx::engine::Engine;

/// [`VenueFacts::collect`] for the engine's lighting system, on the blocking
/// pool.
///
/// The lighting-system mutex is shared with the effects loop thread, so
/// taking it belongs off the async worker. An engine with no lighting system
/// (or no engine at all) yields empty facts.
pub async fn facts_from_engine(
    dmx: Option<Arc<Engine>>,
    names: Vec<String>,
) -> Result<VenueFacts, tokio::task::JoinError> {
    let configured = dmx.as_ref().map(|d| d.configured_universes());
    let layers = dmx.as_ref().map(|d| d.layers()).unwrap_or_default();
    let facts = match dmx.and_then(|dmx| dmx.broadcast_handles().lighting_system) {
        Some(system) => {
            tokio::task::spawn_blocking(move || {
                let mut guard = system.lock();
                VenueFacts::collect(&mut guard, &names, configured.as_deref())
            })
            .await?
        }
        None => VenueFacts::default(),
    };
    Ok(VenueFacts { layers, ..facts })
}

/// The readiness of the player's running profile: [`gather`] over the
/// engine's lighting system (taken under its lock for as long as that
/// takes), then olad asked about the universes the venue streams to, when
/// there are any, else about everything configured. A universe with no
/// output configured is never streamed to, so asking olad about it would
/// only repeat the `unconfigured` finding; nothing to ask means no answer,
/// not a reachable olad. Blocking (the lock, olad's HTTP): call it off the
/// async worker.
pub fn of_player(player: &crate::player::Player) -> Readiness {
    let dmx = player.dmx_engine();
    let configured = dmx
        .as_ref()
        .map(|d| d.configured_universes())
        .unwrap_or_default();
    let songs = player.songs();
    let mut report = {
        let system = dmx
            .as_ref()
            .and_then(|d| d.broadcast_handles().lighting_system);
        let mut guard = system.as_ref().map(|system| system.lock());
        gather(
            &songs,
            dmx.as_ref().map(|_| Dmx {
                universes: &configured,
                system: guard.as_deref_mut(),
            }),
        )
    };
    let to_probe: Vec<u16> = if report.output.universes.is_empty() {
        configured.clone()
    } else {
        report
            .output
            .universes
            .iter()
            .copied()
            .filter(|u| configured.contains(u))
            .collect()
    };
    if let Some(dmx) = &dmx
        && !to_probe.is_empty()
    {
        let probed = dmx.olad().probe(&to_probe);
        report.output.olad = Some(OladPatch {
            reachable: probed.reachable,
            unpatched: probed.unpatched,
        });
        report.checks = report.verdicts();
    }
    report
}
