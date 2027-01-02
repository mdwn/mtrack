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
//! A paired rig following its hub, in the running player. On start, every
//! [`EVERY`], and whenever the delivery moves, the rig tells the hub where
//! it stands, asks it which revision to be on (the target) and which is
//! newest, fetches into its arrivals the target when it does not play it,
//! else the newest, and takes the target once it has it whole, waiting for
//! a song to end as any take does. It never takes the newest for being
//! newest.
//!
//! It fetches only while the player is idle: a fetch under way when a song
//! starts is dropped, and carried on part-way through the file it was at once
//! the song has ended. Songs and arrivals are on the same disk, often an SD
//! card, and an arrival is never worth a song's going silent. What someone at
//! the rig asks for (`mtrack hub pull`) is fetched when they ask.
//!
//! The report goes first, and nothing is fetched or taken in a round whose
//! report the hub did not take: a take, an undo or Not now at the rig
//! moves the rig's target at the hub, and a target asked for before the hub
//! heard of it would carry out what the rig's people had just declined.
//! Not now holds the rig back from the target it was said of until the hub
//! names another, for a hub that does not move the target on it; so does a
//! version taken at the rig from another source, which the hub can't name.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::protocol::Newest;
use super::sync::{Fetched, Rig, SyncError};
use crate::deliver::arrival;
use crate::deliver::record::{By, Delivered, Where};
use crate::deliver::state::{StateDir, read_json, write_json};
use crate::player::{Player, TakeReply};

/// How often a paired rig asks its hub, when nothing else makes it.
pub const EVERY: Duration = Duration::from_secs(5 * 60);

/// How long after a round that failed (the hub out of reach, a fetch cut
/// short) the next is tried: the first wait, doubled after each failure
/// in a row up to [`EVERY`]. A network back within a minute is used within
/// a minute, not at the next five-minute round.
const RETRY_FIRST: Duration = Duration::from_secs(30);

/// The wait before the next round, after `failed` failed rounds in a row.
fn wait_after(failed: u32) -> Duration {
    if failed == 0 {
        return EVERY;
    }
    RETRY_FIRST
        .saturating_mul(1 << (failed - 1).min(16))
        .min(EVERY)
}

/// How often the project's pairing is read for a new one. `mtrack hub pair` is
/// another process, so its file is all the player hears of it by.
const PAIRING_EVERY: Duration = if cfg!(test) {
    Duration::from_millis(20)
} else {
    Duration::from_secs(2)
};

/// How often the hub is told how far a fetch has come.
const PROGRESS_EVERY: Duration = Duration::from_secs(30);

/// How often a fetch under way looks whether a song has started.
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// How long the player is idle before a fetch that waited begins: a song
/// started straight after another finds none begun.
const IDLE_FOR: Duration = Duration::from_secs(5);

/// What one round did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Round {
    /// The revision fetched into the arrivals folder, by its number.
    pub fetched: Option<u64>,
    /// The target asked of the player, by its number, and whether the take
    /// waits for a song.
    pub took: Option<(u64, bool)>,
    /// Whether there is something to fetch once the player is idle.
    pub waits: bool,
}

/// Follows the hub the project at `config` is paired with, for as long as
/// the player runs. Pairing it, or pairing it with another, while the player
/// runs is taken up at once.
pub fn start(player: Arc<Player>, config: PathBuf) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let changed = player.delivery_changed();
        let mut said: Option<String> = None;
        let mut failed = 0u32;
        loop {
            let pairing = Pairing::read(&config);
            let outcome = match Rig::paired(&config) {
                Ok(Some(rig)) => round(&rig, &player).await.map(Some),
                Ok(None) => Ok(None),
                Err(e) => Err(e),
            };
            let waits = matches!(&outcome, Ok(Some(round)) if round.waits);
            // A hub out of reach says so once, not every round.
            match outcome {
                Err(e) => {
                    failed = failed.saturating_add(1);
                    let e = e.to_string();
                    if said.as_ref() != Some(&e) {
                        tracing::warn!("Following the hub: {e}");
                    }
                    said = Some(e);
                }
                Ok(_) => {
                    said = None;
                    failed = 0;
                }
            }
            tokio::select! {
                () = tokio::time::sleep(wait_after(failed)) => {}
                () = changed.notified() => {}
                () = pairing.replaced(&config) => failed = 0,
                () = idle(&player), if waits => {}
            }
        }
    })
}

/// Which pairing a project has, by its token: each pairing has its own. None
/// when it is not paired, or its file can't be read.
#[derive(PartialEq, Eq)]
struct Pairing(Option<String>);

impl Pairing {
    fn read(config: &Path) -> Pairing {
        let credentials = super::state::credentials(&StateDir::of_config(config));
        Pairing(credentials.ok().flatten().map(|it| it.token))
    }

    /// Waits until the project at `config` has another pairing than this one.
    /// Losing it is not one: there is no hub to follow.
    async fn replaced(&self, config: &Path) {
        loop {
            tokio::time::sleep(PAIRING_EVERY).await;
            let now = Pairing::read(config);
            if now.0.is_some() && now != *self {
                return;
            }
        }
    }
}

/// The revision to fetch: the target when the rig does not play it and
/// does not hold back from it, else the newest when the rig does not play
/// that. `plays` is the hub revision the rig plays, if any. Whether it is
/// the target.
fn wanted(
    target: Option<&Newest>,
    newest: Option<Newest>,
    plays: Option<&String>,
    held: &[Option<String>],
) -> (Option<Newest>, bool) {
    if let Some(target) = target
        && Some(&target.id) != plays
        && !held.contains(&Some(target.id.clone()))
    {
        return (Some(target.clone()), true);
    }
    (newest.filter(|newest| Some(&newest.id) != plays), false)
}

/// What a following rig keeps between rounds, in `.mtrack/hub/follow.json`.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Between {
    /// When the rig last asked the hub (RFC 3339).
    #[serde(default)]
    asked_at: Option<String>,
    /// A target the rig does not carry out: the one the hub named when the
    /// rig's people took a version from another source at the rig, or undid
    /// the target back to one, which the hub can't name and so can't follow. Held until the hub names
    /// another.
    #[serde(default)]
    held: Option<String>,
}

/// The target the rig holds back from for a version its people took from
/// another source, or undid back to, as [`Between::held`] says, kept up to date with what
/// the hub names now, `target`.
fn held_back(
    state: &StateDir,
    record: Option<&Delivered>,
    target: Option<&String>,
) -> Result<Option<String>, SyncError> {
    let path = state.hub().join("follow.json");
    let mut between: Between = read_json(&path)?.unwrap_or_default();
    let since = |at: &String| {
        let at = at.parse::<jiff::Timestamp>().ok();
        match between.asked_at.as_ref().and_then(|t| t.parse().ok()) {
            Some(asked) => at.is_some_and(|at| at > asked),
            None => true,
        }
    };
    let taken_here_from_elsewhere = record.is_some_and(|record| {
        record.source.as_deref() != Some(super::state::SOURCE)
            && record
                .taken
                .as_ref()
                .is_some_and(|by| by.place != Where::Hub)
            && record.taken_at.as_ref().is_some_and(since)
    });
    // An undo puts back the earlier record whole, its time included, so an
    // undo off the target back to a version from elsewhere shows instead as
    // the target being what the next undo would go back to.
    let undid_target = || -> std::io::Result<bool> {
        let elsewhere = record.is_some_and(|record| {
            record.source.as_deref() != Some(super::state::SOURCE)
                && record
                    .taken
                    .as_ref()
                    .is_some_and(|by| by.place != Where::Hub)
        });
        Ok(elsewhere
            && target.is_some()
            && crate::deliver::apply::undoable(state)?
                .and_then(|previous| previous.record)
                .and_then(|record| record.source_id)
                .as_ref()
                == target)
    };
    if taken_here_from_elsewhere || undid_target()? {
        between.held = target.cloned();
    } else if between.held.as_ref() != target {
        between.held = None;
    }
    between.asked_at = Some(crate::deliver::record::now());
    write_json(&path, &between, false)?;
    Ok(between.held)
}

/// One round: report, ask, fetch, take, report.
pub async fn round(rig: &Rig, player: &Arc<Player>) -> Result<Round, SyncError> {
    let state = rig.state();
    let status = player.delivery_status().await?;
    rig.report_status(&status).await?;
    let remote = rig.client().project().await?;
    let newest = remote.newest();
    let target = remote.target();

    // Not now holds while the hub still names that target; once it names
    // another, the rig's people have been heard (or overruled).
    let mut declined = arrival::not_now(state)?.and_then(|said| said.source_id);
    if declined.is_some() && target.as_ref().map(|t| &t.id) != declined.as_ref() {
        arrival::clear_not_now(state)?;
        declined = None;
    }
    let record = state.delivered_record()?;
    let held = held_back(state, record.as_ref(), target.as_ref().map(|t| &t.id))?;
    let plays = record.and_then(|record| record.source_id);
    let (want, is_target) = wanted(target.as_ref(), newest, plays.as_ref(), &[declined, held]);

    let mut done = Round::default();
    let Some(want) = want else {
        player.set_fetch_waits(None);
        return Ok(done);
    };
    // A take waiting for a song is of what has arrived: nothing replaces it
    // until it is made or cancelled.
    if status.waits_for_song {
        return Ok(done);
    }
    let fetched = if whole_in_arrivals(state, &want.id) {
        Some(Ok(Fetched::There))
    } else {
        fetch_while_idle(rig, player, &want).await
    };
    let Some(fetched) = fetched else {
        player.set_fetch_waits(Some(want.number));
        done.waits = true;
        tell(rig, player).await;
        return Ok(done);
    };
    player.set_fetch_waits(None);
    match fetched {
        Ok(Fetched::Arrived(_)) => done.fetched = Some(want.number),
        Ok(Fetched::OtherWaits(source)) => {
            tracing::info!(
                "v{} waits at the hub: what arrived from {source} is there until it is taken \
                 or cleared",
                want.number
            );
            return Ok(done);
        }
        Ok(Fetched::There | Fetched::Plays) => {}
        Err(e) => {
            tell(rig, player).await;
            return Err(e);
        }
    }

    if is_target && whole_in_arrivals(state, &want.id) {
        match player.take_version(By::new(Where::Hub), want.number).await {
            Ok(TakeReply::Taken(_)) => done.took = Some((want.number, false)),
            Ok(TakeReply::Waits { .. }) => done.took = Some((want.number, true)),
            // Refused (it does not load, say): the next round tries again,
            // and a version sent to fix it replaces it.
            Err(e) => tracing::warn!("The hub's v{} was not taken: {e}", want.number),
        }
    } else if done.fetched.is_some() {
        tell(rig, player).await;
    }
    Ok(done)
}

/// Whether the arrivals folder holds the revision `id` whole.
fn whole_in_arrivals(state: &StateDir, id: &str) -> bool {
    arrival::read(state).is_ok_and(|there| {
        there.is_some_and(|there| there.whole && there.marker.source_id.as_deref() == Some(id))
    })
}

/// Returns once the player has been idle for [`IDLE_FOR`].
async fn idle(player: &Player) {
    let mut since = tokio::time::Instant::now();
    while since.elapsed() < IDLE_FOR {
        tokio::time::sleep(LOOK_EVERY).await;
        if player.is_busy().await {
            since = tokio::time::Instant::now();
        }
    }
}

/// Returns once the player is busy.
async fn busy(player: &Player) {
    while !player.is_busy().await {
        tokio::time::sleep(LOOK_EVERY).await;
    }
}

/// Fetches `want`, telling the hub how far it has come every
/// [`PROGRESS_EVERY`]. None when the player is busy, or was before it had
/// all come: what came is kept, for the next fetch to carry on from.
async fn fetch_while_idle(
    rig: &Rig,
    player: &Arc<Player>,
    want: &Newest,
) -> Option<Result<Fetched, SyncError>> {
    if player.is_busy().await {
        return None;
    }
    player.set_fetch_waits(None);
    let mut progress = |_, _| {};
    let fetch = rig.fetch(want, false, &mut progress);
    tokio::pin!(fetch);
    let busy = busy(player);
    tokio::pin!(busy);
    let mut ticks = tokio::time::interval(PROGRESS_EVERY);
    ticks.tick().await;
    loop {
        tokio::select! {
            biased;
            fetched = &mut fetch => return Some(fetched),
            () = &mut busy => return None,
            _ = ticks.tick() => tell(rig, player).await,
        }
    }
}

/// Tells the hub where the rig stands, as the player says. Best effort:
/// the next round tells it again.
async fn tell(rig: &Rig, player: &Arc<Player>) {
    let told = async {
        let status = player.delivery_status().await?;
        rig.report_status(&status).await
    }
    .await;
    if let Err(e) = told {
        tracing::debug!("The hub was not told where this rig stands: {e}");
    }
}

#[cfg(test)]
mod tests;
