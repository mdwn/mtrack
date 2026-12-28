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
//! A delivery, in the running player ([`crate::deliver`]): what has arrived
//! and what the rig plays, a take asked for, and the take itself. A take
//! asked for while a song plays, is paused or fades out, or while an auto
//! play waits, waits for the player to be idle, as a deferred hardware
//! reload does, and can be cancelled until then. A take made, an undo or a
//! swap reloads the songs, and the config when its files changed. Each
//! move, and Not now, tells [`super::Player::delivery_changed`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tracing::{info, warn};

use crate::deliver::blocking;
use crate::deliver::record::By;
use crate::deliver::state::StateDir;
use crate::deliver::take::{self, Copy, DeliverError, Status, Swapped, Taken};

/// A take asked for, waiting for the player to be idle.
#[derive(Clone, Debug)]
pub(crate) struct WaitingTake {
    by: By,
    version: u64,
}

/// What became of a take asked of the player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TakeReply {
    /// Made.
    Taken(Taken),
    /// Waiting for the player to be idle: `version` is taken then.
    Waits { version: u64 },
}

/// How long a read of the delivery waits for a command working on the
/// project before it says so.
const STATUS_WAIT: Duration = Duration::from_secs(2);

/// The project's lock, waited for on the blocking pool, with a take cut
/// short finished under it.
async fn locked(config: &std::path::Path) -> Result<crate::deliver::state::Lock, DeliverError> {
    let state = StateDir::of_config(config);
    blocking(move || take::lock(&state)).await
}

impl super::Player {
    /// The player config of the project deliveries are taken into: the one
    /// the player runs.
    fn delivery_config(&self) -> Result<PathBuf, DeliverError> {
        self.config_store()
            .map(|store| store.path().to_path_buf())
            .ok_or_else(|| {
                DeliverError::Refused(
                    "This player runs without a project directory, so it takes nothing."
                        .to_string(),
                )
            })
    }

    /// Whether the player is busy as a deferred hardware reload counts it:
    /// a song playing, paused or fading out, or an auto play waiting.
    fn busy(&self, join: &Option<super::PlayHandles>) -> bool {
        let transport = self.transport.lock();
        join.is_some()
            || transport.auto_play.waiting.is_some()
            || transport.is_paused()
            || transport.fading_out().is_some()
    }

    /// Whether a song plays, is paused or fades out, or one waits to start by
    /// itself: when nothing big is to be written to the disk songs play from.
    pub async fn is_busy(&self) -> bool {
        let join = self.join.lock().await;
        self.busy(&join)
    }

    /// Says which version waits for the player to be idle before any more of
    /// it is fetched, or that none does.
    pub fn set_fetch_waits(&self, version: Option<u64>) {
        *self.fetch_waits.lock() = version;
    }

    /// The song playing, when the player is busy.
    async fn playing_song(&self) -> Option<String> {
        let join = self.join.lock().await;
        self.busy(&join)
            .then(|| {
                self.get_playlist()
                    .current()
                    .map(|song| song.name().to_string())
            })
            .flatten()
    }

    /// Where the rig stands: what it plays, what has arrived, what a take
    /// waits for.
    pub async fn delivery_status(&self) -> Result<Status, DeliverError> {
        let config = self.delivery_config()?;
        // A read only: it finishes no take cut short, which is the next
        // command's or the next start's to do, never a read's under a song.
        // None when a command holds the project longer than a read waits (a
        // take checking a large arrival): what was last read stands until
        // it lets go.
        let read = blocking(move || {
            let state = StateDir::of_config(&config);
            match state.lock_waiting(STATUS_WAIT) {
                Ok(_lock) => take::status(&state).map(Some),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e.into()),
            }
        })
        .await?;
        let mut status =
            match read {
                Some(status) => {
                    *self.last_delivery.lock() = Some(status.clone());
                    status
                }
                None => self.last_delivery.lock().clone().ok_or_else(|| {
                    DeliverError::Again(crate::deliver::state::LOCK_HELD.to_string())
                })?,
            };
        status.waits_for_song = self.waiting_take.lock().is_some();
        status.fetch_waits = *self.fetch_waits.lock();
        status.playing = self.playing_song().await;
        if status.refused.is_none() {
            status.refused = self.take_refused.lock().clone();
        }
        Ok(status)
    }

    /// Told whenever the delivery moves: a take made, asked for, refused
    /// or cancelled, an undo, a swap, or Not now.
    pub fn delivery_changed(&self) -> Arc<tokio::sync::Notify> {
        self.delivery_changed.clone()
    }

    /// Takes what has arrived, as `by`: now, when the player is idle, or
    /// once it is. Whether it is whole and loads is checked first, so a
    /// take that waits is one that can be made.
    pub async fn take(self: &Arc<Self>, by: By) -> Result<TakeReply, DeliverError> {
        self.take_of(by, None).await
    }

    /// [`Self::take`], of `version` alone: refused when another has arrived
    /// in its place.
    pub async fn take_version(
        self: &Arc<Self>,
        by: By,
        version: u64,
    ) -> Result<TakeReply, DeliverError> {
        self.take_of(by, Some(version)).await
    }

    async fn take_of(
        self: &Arc<Self>,
        by: By,
        version: Option<u64>,
    ) -> Result<TakeReply, DeliverError> {
        let reply = self.take_now_or_later(by, version).await;
        if reply.is_ok() {
            self.delivery_changed.notify_one();
        }
        reply
    }

    async fn take_now_or_later(
        self: &Arc<Self>,
        by: By,
        version: Option<u64>,
    ) -> Result<TakeReply, DeliverError> {
        let config = self.delivery_config()?;
        // The project's lock first, and the join lock only then: a play or
        // a stop waits on the join lock, and must not wait out another
        // command's hold on the project.
        let lock = locked(&config).await?;
        let checked = config.clone();
        let (lock, plan) = blocking(move || {
            let plan = take::plan(&StateDir::of_config(&checked), &checked)?;
            Ok((lock, plan))
        })
        .await?;
        if let Some(version) = version
            && plan.version != version
        {
            return Err(take::not_in_place(version, &plan));
        }
        self.take_refused.lock().take();
        let join = self.join.lock().await;
        if self.busy(&join) {
            info!(
                version = plan.version,
                "A take waits for the player to be idle"
            );
            *self.waiting_take.lock() = Some(WaitingTake {
                by,
                version: plan.version,
            });
            return Ok(TakeReply::Waits {
                version: plan.version,
            });
        }
        let version = plan.version;
        let taken = blocking(move || {
            let _lock = lock;
            take::take_version_locked(&StateDir::of_config(&config), &config, &by, version)
        })
        .await;
        drop(join);
        let taken = taken?;
        self.reload_after_delivery().await;
        Ok(TakeReply::Taken(taken))
    }

    /// Cancels a waiting take, as `by`: the version it waited to take, when
    /// one was waiting. Said at the rig, it counts as Not now for that
    /// version.
    pub async fn cancel_take(&self, by: By) -> Option<u64> {
        let cancelled = self
            .waiting_take
            .lock()
            .take()
            .map(|waiting| waiting.version);
        if let Some(version) = cancelled {
            self.say_not_now(by, version).await;
        }
        cancelled
    }

    /// Not now, said by `by` of `version`, which has arrived: the rig stays
    /// on what it plays, and a source that moves rigs is told
    /// ([`crate::deliver::arrival::NotNow`]). A take of it that waits for a
    /// song is called off. Whether `version` is what has arrived.
    pub async fn not_now(&self, by: By, version: u64) -> Result<bool, DeliverError> {
        let config = self.delivery_config()?;
        {
            let mut waiting = self.waiting_take.lock();
            if waiting.as_ref().is_some_and(|w| w.version == version) {
                waiting.take();
            }
        }
        let said = blocking(move || {
            Ok(crate::deliver::arrival::set_not_now(
                &StateDir::of_config(&config),
                version,
                &by,
            )?)
        })
        .await?;
        if said {
            self.delivery_changed.notify_one();
        }
        Ok(said)
    }

    /// [`Self::not_now`] for a cancel, which has nothing to refuse with.
    async fn say_not_now(&self, by: By, version: u64) {
        if let Err(e) = self.not_now(by, version).await {
            warn!("The cancel was not recorded as Not now: {e}");
        }
        self.delivery_changed.notify_one();
    }

    /// Makes a waiting take, if one waits, now that the player may be
    /// idle. Called wherever a deferred hardware reload is looked at again;
    /// a player still busy keeps it waiting.
    pub(super) fn take_waiting(&self) {
        if self.waiting_take.lock().is_none() {
            return;
        }
        // On a task of its own: callers hold the join lock the take takes.
        let player = Arc::new(self.clone());
        tokio::spawn(async move {
            let refused = |e: DeliverError| {
                warn!("The waiting take could not be made: {e}");
                *player.take_refused.lock() = Some(e.to_string());
            };
            let config = match player.delivery_config() {
                Ok(config) => config,
                Err(e) => return refused(e),
            };
            // As for a take asked for: the project's lock, then the join
            // lock.
            let lock = match locked(&config).await {
                Ok(lock) => lock,
                Err(e) => {
                    player.waiting_take.lock().take();
                    return refused(e);
                }
            };
            let join = player.join.lock().await;
            if player.busy(&join) {
                return;
            }
            let Some(waiting) = player.waiting_take.lock().take() else {
                return;
            };
            info!(
                version = waiting.version,
                "The player is idle: making the waiting take"
            );
            let taken = blocking(move || {
                let _lock = lock;
                take::take_version_locked(
                    &StateDir::of_config(&config),
                    &config,
                    &waiting.by,
                    waiting.version,
                )
            })
            .await;
            drop(join);
            match taken {
                Ok(_) => player.reload_after_delivery().await,
                Err(e) => refused(e),
            }
            player.delivery_changed.notify_one();
        });
    }

    /// Undoes the last take: the version it is back to, when it is one.
    pub async fn undo_take(self: &Arc<Self>) -> Result<Option<u64>, DeliverError> {
        let config = self.delivery_config()?;
        let lock = locked(&config).await?;
        let join = self.join.lock().await;
        let back = blocking(move || {
            let _lock = lock;
            take::undo_locked(&StateDir::of_config(&config))
        })
        .await;
        drop(join);
        let back = back?;
        self.reload_after_delivery().await;
        self.delivery_changed.notify_one();
        Ok(back)
    }

    /// Puts `unit`'s set-aside copy in place ([`take::swap`]).
    pub async fn use_set_aside(
        self: &Arc<Self>,
        unit: String,
        to: Copy,
    ) -> Result<Swapped, DeliverError> {
        let config = self.delivery_config()?;
        let lock = locked(&config).await?;
        let join = self.join.lock().await;
        let swapped = blocking(move || {
            let _lock = lock;
            take::swap_locked(&StateDir::of_config(&config), &config, &unit, to)
        })
        .await;
        drop(join);
        let swapped = swapped?;
        self.reload_after_delivery().await;
        self.delivery_changed.notify_one();
        Ok(swapped)
    }

    /// Takes up a project whose files a take, an undo or a swap moved: the
    /// config read again, and applied when it changed; then the songs and
    /// playlists. A reload that fails leaves the player as it was, and says
    /// so in the log.
    async fn reload_after_delivery(self: &Arc<Self>) {
        if let Some(store) = self.config_store() {
            let before = store.read_yaml().await.map(|(_, checksum)| checksum).ok();
            match store.reload_from_disk().await {
                Ok(()) => {
                    let after = store.read_yaml().await.map(|(_, checksum)| checksum).ok();
                    if before != after {
                        info!("The config changed with the take: applying it");
                        self.apply_config_change().await;
                    }
                }
                Err(e) => warn!("The config could not be read again after a take: {e}"),
            }
        }
        if let Err(e) = self.reload_songs().await {
            warn!("The songs could not be reloaded after a take: {e}");
        }
    }
}
