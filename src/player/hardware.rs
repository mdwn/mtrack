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
use parking_lot::RwLock;
use std::{
    collections::HashMap,
    error::Error,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    thread,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

use crate::samples::SampleEngine;
use crate::trigger::TriggerEngine;
use crate::{audio, config, dmx, midi, samples};

use super::{
    AudioOutputHealth, ClockSource, HardwareState, HardwareStatusSnapshot, Player,
    SongChangeNotifier, StatusEvents, SubsystemStatus,
};

/// How long a terminal failure keeps being retried before init gives up.
///
/// Not zero, and not short. "Present but will not open" covers two situations
/// that are indistinguishable here: a format the interface rejects, which is
/// deterministic, and a device something else still holds, which is not.
/// Everything below `Device::open` collapses into `Box<dyn Error>`, so the cpal
/// variant that would separate them is gone by the time this decides.
///
/// So the window is sized for the transient one. A sound server releasing a USB
/// interface as mtrack starts, or a previous instance shutting down, resolves in
/// seconds; abandoning the device inside that window would turn an ordinary boot
/// race into a permanent misconfiguration report, and lose the self-healing the
/// old perpetual retry gave for free.
///
/// The cost is paid only by a rig that really is misconfigured: it waits this
/// long before coming up degraded, once, at boot. A correctly configured rig
/// never reaches this path at all.
const TERMINAL_GRACE: Duration = Duration::from_secs(30);

/// What a hardware reload did: begun at once, or deferred until the player
/// is idle. A config change's reply says which, or a change deferred under
/// a song reads as one that has taken effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareReload {
    /// The hardware is coming up on the current config.
    Applied,
    /// A song is playing, paused or fading out, or an auto play is waiting:
    /// the reload runs once the player is idle.
    Deferred,
}

impl HardwareReload {
    /// Whether the change has been applied to the running hardware.
    pub fn applied(self) -> bool {
        self == HardwareReload::Applied
    }

    /// What a config change's reply says of the reload, when deferred.
    pub fn message(self) -> Option<&'static str> {
        match self {
            HardwareReload::Applied => None,
            HardwareReload::Deferred => Some(
                "The config was saved. A song is playing or paused, so the hardware \
                 reload waits until the player is idle, and the change takes effect then.",
            ),
        }
    }
}

/// What became of a saved config change on the running hardware: applied,
/// deferred until the player is idle, or not applied because the reload
/// failed. The change itself is saved in all three: every control surface
/// answers it as saved, with the new checksum, and says which of these it
/// was (`applied`, and a `message` when it is not). Errors before the save
/// (a stale checksum, an invalid section) are the surfaces' own to answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigApply {
    /// The hardware is coming up on the saved config.
    Applied,
    /// A song is playing, paused or fading out, or an auto play is waiting:
    /// the reload runs once the player is idle.
    Deferred,
    /// The reload could not run, and the change takes effect at the next
    /// reload or restart.
    Failed(String),
}

impl ConfigApply {
    /// Whether the change has been applied to the running hardware.
    pub fn applied(&self) -> bool {
        *self == ConfigApply::Applied
    }

    /// Which it was, as a reply's `reload` field names it: `applied`,
    /// `deferred` or `failed`.
    pub fn kind(&self) -> &'static str {
        match self {
            ConfigApply::Applied => "applied",
            ConfigApply::Deferred => "deferred",
            ConfigApply::Failed(_) => "failed",
        }
    }

    /// What a config change's reply says of the reload, when it is not
    /// applied.
    pub fn message(&self) -> Option<String> {
        match self {
            ConfigApply::Applied => None,
            ConfigApply::Deferred => HardwareReload::Deferred.message().map(str::to_string),
            ConfigApply::Failed(e) => Some(format!(
                "The config was saved, but the hardware reload failed, so the change takes \
                 effect at the next reload or restart: {e}"
            )),
        }
    }
}

/// What became of a saved config change: its hardware reload, and, when the
/// change moved the songs or playlists, or asks for them to be reloaded (a
/// metronome default), a song reload that failed. Both are carried, so one
/// does not hide the other. The surfaces map it to `applied`, `reload` (the
/// hardware's), `message`, and, from the web UI and MCP, `songs_error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigChange {
    pub hardware: ConfigApply,
    /// Why the songs could not be reloaded, when they could not: the player
    /// keeps the songs, and the song paths, it had.
    pub songs_error: Option<String>,
    /// For a deferred hardware reload, the deferred reload generation it
    /// waits for (see [`DeferredReloads`]): it has started once
    /// `DeferredReloads::started` reaches it.
    pub awaits: Option<u64>,
}

impl From<ConfigApply> for ConfigChange {
    fn from(hardware: ConfigApply) -> Self {
        ConfigChange {
            hardware,
            songs_error: None,
            awaits: None,
        }
    }
}

/// The deferred hardware reloads, counted: each time one starts, or is
/// refused (it cannot start at all), the generation goes up. A config save
/// deferred waits for the generation after the one started when it was
/// deferred, so a surface knows its wait for playback to stop is over once
/// `started` reaches it, whatever it saw in between. What the reload's round
/// then makes of each device is the hardware status's to say, per
/// subsystem, not this.
///
/// The count starts over with the process: a surface holding a generation
/// from before a restart tells by [`process_id`] that the wait is over (the
/// restarted process loaded the saved config).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeferredReloads {
    /// The last generation started or refused.
    pub started: u64,
    /// The recent refusals, oldest first, each with its generation and why:
    /// a save is told of its own, not of one that came after it.
    pub refused: std::collections::VecDeque<(u64, String)>,
}

/// How many refusals [`DeferredReloads`] keeps.
const REFUSALS_KEPT: usize = 8;

/// This process's id, the same for its whole life and another for the next:
/// a deferred reload generation is this process's, and one from another
/// process names nothing still to wait for.
pub fn process_id() -> u64 {
    static ID: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *ID.get_or_init(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or_default();
        nanos ^ (u64::from(std::process::id()) << 32)
    })
}

impl ConfigChange {
    /// Whether the change has been taken up in full: the hardware applied,
    /// and the songs, if they were reloaded, reloaded.
    pub fn applied(&self) -> bool {
        self.hardware.applied() && self.songs_error.is_none()
    }

    /// The hardware reload's kind (see [`ConfigApply::kind`]).
    pub fn kind(&self) -> &'static str {
        self.hardware.kind()
    }

    /// What the reply says, when the change is not taken up in full: the
    /// hardware's, then the songs'.
    pub fn message(&self) -> Option<String> {
        let songs = self.songs_error.as_ref().map(|e| {
            format!(
                "The config was saved, but the songs could not be reloaded, so the player \
                 keeps the songs it had: {e}"
            )
        });
        match (self.hardware.message(), songs) {
            (Some(hardware), Some(songs)) => Some(format!("{hardware} {songs}")),
            (hardware, songs) => hardware.or(songs),
        }
    }
}

/// What to say when a profile maps tracks past the channels its audio device
/// has, or `None` if every mapping fits.
///
/// Checked once the device is open and its real width known, so the mistake
/// is in the journal and on the status page at startup; playback still
/// refuses a song mapped past the device, as a backstop.
fn mappings_past_channels(
    mappings: &HashMap<String, Vec<u16>>,
    channels: u16,
    device: &str,
) -> Option<String> {
    let mut past: Vec<String> = mappings
        .iter()
        .filter_map(|(track, outputs)| {
            let over: Vec<String> = outputs
                .iter()
                .filter(|&&output| output > channels)
                .map(u16::to_string)
                .collect();
            (!over.is_empty()).then(|| format!("{track} -> {}", over.join(", ")))
        })
        .collect();
    if past.is_empty() {
        return None;
    }
    past.sort();
    Some(format!(
        "audio device {device} has {channels} channels, but the profile maps tracks past \
         them ({}); songs using those tracks will not play",
        past.join("; ")
    ))
}

/// How often an unchanged init failure is repeated in the log.
const FAILURE_LOG_INTERVAL: Duration = Duration::from_secs(30);

/// Why [`Player::retry_until_ready`] stopped without a device.
pub(super) enum InitFailure {
    /// A reload or shutdown cancelled this init round. Says nothing about the
    /// device, so nothing is reported to the operator.
    Cancelled,
    /// The device will not come up without someone changing something. Carries
    /// the reason, because a subsystem reported as failed with no explanation
    /// leaves the operator exactly where the perpetual retry did.
    Terminal(String),
}

/// Whether a device constructor's error could still succeed on a later attempt.
///
/// Implemented per error type rather than by string matching, so the answer
/// lives with the code that knows it.
pub(super) trait Retryable {
    /// Whether this failure will still be a failure however long we wait.
    fn is_terminal(&self) -> bool;
}

impl Retryable for audio::AudioError {
    fn is_terminal(&self) -> bool {
        audio::AudioError::is_terminal(self)
    }
}

/// MIDI and DMX constructors report as strings and are all treated as
/// retryable, which is the behaviour they had before this trait existed.
///
/// Both are genuinely worth classifying — a MIDI port that is present and
/// refuses to open is the same shape of problem as the audio case — but doing
/// it needs typed errors from those subsystems, and guessing from message text
/// is how a transient failure gets abandoned by accident.
impl Retryable for String {
    fn is_terminal(&self) -> bool {
        false
    }
}

impl Player {
    /// Asynchronously discovers and initializes all hardware devices.
    ///
    /// Retries each device perpetually until found or cancelled. Devices are
    /// written to `HardwareState` as they become available, so playback can
    /// use whatever hardware is ready. Respects dependency ordering:
    ///   Phase 1: Audio + DMX (parallel)
    ///   Phase 2: MIDI, Sample engine (needs Audio) — parallel
    ///   Phase 3: Trigger engine (needs Sample engine), status reporting
    /// `cancel` is captured by the *spawner*, not read here.
    ///
    /// Reading `init_cancel` inside the task takes effect at first poll, which
    /// is after the spawning function returned — so a reload landing in that
    /// window installs its replacement token and the older round then picks
    /// *that* one up. Both rounds would hold an uncancelled token, both would
    /// pass every `install_if_current`, and both would install: two audio
    /// opens, two trigger engines, and whichever finished last winning, with
    /// the other's input stream stranded. The guard is only ever as good as
    /// the token the round is holding.
    ///
    /// The MIDI device a reload took down waits in the hardware state's
    /// `midi_handoff`, kept if the profile's MIDI config is the same.
    pub(super) async fn init_hardware_async(
        self: &Arc<Self>,
        config: config::Player,
        base_path: Option<PathBuf>,
        cancel: CancellationToken,
    ) {
        let hostname = config::resolve_hostname();
        info!(hostname = %hostname, "Resolved hostname for hardware profiles");

        let profiles = config.profiles(&hostname);
        let profile = match profiles.first() {
            Some(p) => (*p).clone(),
            None => {
                info!("No matching hardware profile found; starting with no hardware");
                // Nor any MIDI device: one handed over is let go.
                if !install_if_current(&self.hardware, &cancel, |hw| {
                    hw.hostname = Some(hostname);
                    hw.midi_handoff = None;
                }) {
                    return;
                }
                // With no profile there are no controllers either: those a
                // profile removed by this reload stop, as they would have
                // had it named another.
                if cancel.is_cancelled() {
                    return;
                }
                self.start_controllers(Vec::new());
                // Re-checked under the lock for the same reason as the tail.
                if !install_if_current(&self.hardware, &cancel, |_| {}) {
                    return;
                }
                self.init_done_tx.send_modify(|v| *v = true);
                return;
            }
        };

        // Store the active profile name and hostname.
        if !install_if_current(&self.hardware, &cancel, |hw| {
            hw.profile_name = Some(profile.hostname().unwrap_or("default").to_string());
            hw.profile_file = profile.source_file().map(String::from);
            hw.hostname = Some(hostname);
        }) {
            return;
        }

        info!(
            hostname = profile.hostname().unwrap_or("default"),
            device = profile
                .audio_config()
                .map(|ac| ac.audio().device())
                .unwrap_or("none"),
            "Using hardware profile"
        );

        // Phase 1: Audio + DMX in parallel (independent subsystems).
        let audio_config = profile.audio_config().cloned();
        let dmx_config = profile.dmx().cloned();
        let bp = base_path.clone();
        let cancel1 = cancel.clone();
        let cancel2 = cancel.clone();

        let (audio_result, dmx_result) = tokio::join!(
            async {
                if let Some(audio_config) = audio_config {
                    let outcome = Self::retry_until_ready("audio device", cancel1, move || {
                        match audio::get_device(Some(audio_config.audio().clone())) {
                            Ok(device) => {
                                info!(
                                    device = audio_config.audio().device(),
                                    "Audio device initialized"
                                );
                                let mappings = audio_config.track_mappings_hash();
                                // Said now, not at the first song: playback
                                // refuses such a song, and nobody should learn
                                // that on stage. The device is kept.
                                let overflow = device.channels().and_then(|channels| {
                                    mappings_past_channels(
                                        &mappings,
                                        channels,
                                        audio_config.audio().device(),
                                    )
                                });
                                if let Some(why) = &overflow {
                                    error!("{why}");
                                }
                                Ok((
                                    device.clone(),
                                    mappings,
                                    audio_config.audio().clone(),
                                    overflow,
                                ))
                            }
                            Err(e) => Err(e),
                        }
                    })
                    .await;
                    self.record_init_outcome("audio", outcome, &cancel)
                } else {
                    info!("Audio not configured in profile; proceeding without audio");
                    None
                }
            },
            async {
                if let Some(dmx_config) = dmx_config {
                    let bp = bp.clone();
                    // Its wait for olad ends with the round: the next round
                    // waits for this one to finish (`spawn_after`).
                    let stop = cancel2.clone();
                    let outcome = Self::retry_until_ready("dmx engine", cancel2, move || {
                        dmx::create_engine_until(Some(&dmx_config), bp.as_deref(), &|| {
                            stop.is_cancelled()
                        })
                        .map_err(|e| e.to_string())
                    })
                    .await;
                    self.record_init_outcome("dmx", outcome, &cancel).flatten()
                } else {
                    info!("DMX not configured in profile; proceeding without DMX");
                    None
                }
            }
        );

        if cancel.is_cancelled() {
            return;
        }

        // Write Phase 1 results to hardware state.
        let (device, mappings, resolved_audio) = match audio_result {
            Some((device, mappings, resolved_audio, overflow)) => {
                let clock_source = match device.sample_counter().zip(device.sample_rate()) {
                    Some((counter, rate)) => ClockSource::Audio {
                        sample_counter: counter,
                        sample_rate: rate,
                    },
                    None => ClockSource::Wall,
                };

                // Build the shared track gains from the profile config and
                // install them into the device mixer so the audio callback
                // can read them lock-free. Rebuilt on every (re)load from
                // the persisted config, so gains survive restarts.
                let track_gains = Arc::new(crate::audio::track_gains::TrackGains::from_config(
                    &mappings,
                    profile.audio_config().map(|ac| ac.track_gains()),
                ));
                if let Some(mixer) = device.mixer() {
                    mixer.set_track_gains(track_gains.clone());
                }

                // Player-wide metronome defaults (master volume, click
                // sounds) for songs that don't override them.
                device.set_metronome_defaults(config.metronome().cloned());

                let installed = install_if_current(&self.hardware, &cancel, |hw| {
                    hw.device = Some(device.clone());
                    if let Some(why) = overflow {
                        hw.init_warnings.insert("audio".to_string(), why);
                    }
                    hw.mappings = Some(Arc::new(mappings.clone()));
                    hw.track_gains = Some(track_gains);
                    hw.clock_source = clock_source;
                });
                if !installed {
                    return;
                }
                // The rebuilt gains come from the profile, and may differ
                // from the ones a remote screen last read.
                self.bump_gains_revision();
                (Some(device), Some(mappings), Some(resolved_audio))
            }
            None => (None, None, None),
        };

        if let Some(ref dmx_engine) = dmx_result {
            if !install_if_current(&self.hardware, &cancel, |hw| {
                hw.dmx_engine = Some(dmx_engine.clone());
            }) {
                return;
            }
            // Wire the broadcast channel if one has been set.
            if let Some(ref tx) = *self.broadcast_tx.lock() {
                dmx_engine.set_broadcast_tx(tx.clone());
            }
            // A new engine has its own lighting system: the stage stream's
            // layout is to be read again.
            self.bump_stage_layout();
            // Start the state sampler if a sender was provided. The cancel
            // token ensures this sampler stops when hardware is reloaded.
            if let Some(ref state_tx) = *self.state_tx.lock() {
                let effect_engine = dmx_engine.effect_engine();
                crate::state::start_sampler_cancellable(
                    effect_engine,
                    Some(dmx_engine.test_overlay()),
                    state_tx.clone(),
                    cancel.clone(),
                );
            }
        }

        if cancel.is_cancelled() {
            return;
        }

        // Phase 2: MIDI + Sample engine (needs Audio) — parallel.
        let midi_config = profile.midi().cloned();
        let midi_fingerprint = midi_config
            .as_ref()
            .and_then(|c| crate::util::to_yaml_string(c).ok());
        let cancel3 = cancel.clone();
        // Looked at, not taken: a reload cancelling this round before it
        // installs leaves the device for the next one. One of another config
        // is let go before a new device opens.
        let mut previous_midi = None;
        if !install_if_current(&self.hardware, &cancel, |hw| match &hw.midi_handoff {
            Some((previous, _)) if midi_fingerprint.as_ref() == Some(previous) => {
                previous_midi = hw.midi_handoff.clone();
            }
            _ => hw.midi_handoff = None,
        }) {
            return;
        }

        let (midi_result, sample_engine) = tokio::join!(
            async {
                if let Some(midi_config) = midi_config {
                    // The device a reload took down, if its config is the
                    // same: a new one would restart every MIDI controller,
                    // which a save of anything else has no call to. It is
                    // opened afresh in place all the same, as one unplugged
                    // and plugged back in is heard again only then; if it
                    // cannot be, it is gone, and a new one is opened.
                    // A device opened anew goes on with the tempo the one it
                    // replaces held between songs, read once a reopen has
                    // stopped its clock: a schedule still running sets its
                    // tempo as it ends.
                    let previous_device = previous_midi.as_ref().map(|(_, device)| device.clone());
                    let kept = match previous_midi {
                        Some((previous, device))
                            if midi_fingerprint.as_ref() == Some(&previous) =>
                        {
                            let reopening = device.clone();
                            match tokio::task::spawn_blocking(move || {
                                reopening.reopen().map_err(|e| e.to_string())
                            })
                            .await
                            {
                                Ok(Ok(())) => Some(device),
                                Ok(Err(e)) => {
                                    info!(error = %e, "MIDI device could not be reopened; opening it anew");
                                    None
                                }
                                Err(e) => {
                                    warn!(error = %e, "Reopening the MIDI device panicked; opening it anew");
                                    None
                                }
                            }
                        }
                        _ => None,
                    };
                    if kept.is_some() {
                        return kept;
                    }
                    let held = previous_device.and_then(|device| device.held_tempo());
                    let outcome = Self::retry_until_ready("midi device", cancel3, move || {
                        midi::get_device_holding(Some(midi_config.clone()), held)
                            .map_err(|e| e.to_string())
                    })
                    .await;
                    self.record_init_outcome("midi", outcome, &cancel).flatten()
                } else {
                    info!("MIDI not configured in profile; proceeding without MIDI");
                    None
                }
            },
            async {
                // Sample engine init is synchronous and doesn't need retries.
                init_sample_engine(
                    &device,
                    &mappings,
                    resolved_audio.as_ref(),
                    &config,
                    &profile,
                    base_path.as_deref(),
                )
            }
        );

        // Write Phase 2 results. The device handed over is kept now, or
        // was not wanted: it is let go either way.
        if !install_if_current(&self.hardware, &cancel, |hw| {
            hw.midi_handoff = None;
            if let Some(ref midi_device) = midi_result {
                hw.midi_device = Some(midi_device.clone());
                hw.midi_config = midi_fingerprint.clone();
            }
        }) {
            return;
        }
        if let Some(ref se) = sample_engine
            && !install_if_current(&self.hardware, &cancel, |hw| {
                hw.sample_engine = Some(se.clone());
            })
        {
            return;
        }

        // Phase 3: Trigger engine (needs sample engine) + post-init wiring.
        //
        // Checked before constructing as well as before installing: this opens
        // a cpal input stream, and a round that is already dead should not take
        // the device from the round that replaced it even briefly.
        if cancel.is_cancelled() {
            return;
        }
        let trigger_engine = match init_trigger_engine(&profile, &sample_engine) {
            Ok(te) => te,
            Err(e) => {
                warn!(error = %e, "Failed to initialize trigger engine");
                None
            }
        };
        if let Some(ref te) = trigger_engine
            && !install_if_current(&self.hardware, &cancel, |hw| {
                hw.trigger_engine = Some(te.clone());
            })
        {
            // Dropping it here closes the input stream it just opened.
            return;
        }

        // Nothing past here belongs to a round that has been replaced: starting
        // controllers would restart the successor's, and announcing init_done
        // would let playback past the "still initializing" gate against a rig
        // this round no longer owns.
        if cancel.is_cancelled() {
            return;
        }

        // Start controllers now that all hardware is ready.
        self.start_controllers(profile.controllers().to_vec());

        // MIDI post-init: emit initial track event + start status reporting.
        // This runs after start_controllers so that song change notifiers
        // (e.g. Morningstar) are registered before the first song fires.
        if midi_result.is_some() {
            if let Some(song) = self.get_playlist().current() {
                self.emit_song_change(&song);
            }

            let status_events = match StatusEvents::new(
                profile
                    .status_events()
                    .cloned()
                    .or_else(|| config.status_events()),
            ) {
                Ok(se) => se,
                Err(e) => {
                    warn!(error = %e, "Failed to create status events");
                    None
                }
            };

            if let Some(status_events) = status_events {
                self.report_status(status_events, cancel.clone());
            }
        }

        // Under the hardware lock, like every other write in this function: a
        // bare check leaves a window in which the round is cancelled, the
        // successor sets init_done false, and this then sets it back to true —
        // opening the "still initializing" gate for a rig this round no longer
        // owns.
        if !install_if_current(&self.hardware, &cancel, |_| {}) {
            return;
        }
        self.init_done_tx.send_modify(|v| *v = true);
        info!("Hardware initialization complete");
        // Nothing is playing yet: ambient light, at once.
        self.idle_ambient(false);
    }

    /// Unwraps an init outcome, recording a terminal failure so status can
    /// report it.
    ///
    /// A subsystem that gave up must say why. Without the reason it reads as
    /// "not connected", which is indistinguishable from "not configured" and
    /// leaves the operator exactly where the perpetual retry did — except now
    /// it is quiet about it too.
    /// Records a subsystem's init outcome, ignoring it if this round has been
    /// cancelled.
    ///
    /// Cancellation is only checked at the bottom of `retry_until_ready`'s
    /// loop, after the constructor has run, so a round cancelled while a device
    /// open was in flight can still come back with a terminal failure. Writing
    /// that unguarded put a dead round's reason into the state its successor
    /// had just cleared — reporting a subsystem as failed, with an error
    /// describing a device the new config may not even mention, until some
    /// later reload cleared it.
    fn record_init_outcome<T>(
        &self,
        subsystem: &str,
        outcome: Result<T, InitFailure>,
        cancel: &CancellationToken,
    ) -> Option<T> {
        match outcome {
            Ok(value) => Some(value),
            Err(InitFailure::Cancelled) => None,
            Err(InitFailure::Terminal(why)) => {
                install_if_current(&self.hardware, cancel, |hw| {
                    hw.init_errors.insert(subsystem.to_string(), why);
                });
                None
            }
        }
    }

    /// Retries a device constructor until it succeeds, gives up, or the
    /// cancellation token is triggered. Device construction runs in a
    /// blocking task since hardware discovery does blocking I/O.
    ///
    /// Retrying forever is right for a device that has not appeared yet and
    /// wrong for one that has appeared and refuses its configuration. Because
    /// subsystems are joined by phase, the second case used to hold the whole
    /// rig uninitialised: no MIDI, no samples, no triggers, and `init_done`
    /// never firing — so a misconfigured device took away the web UI that is
    /// how you would fix it.
    pub(super) async fn retry_until_ready<T, E, F>(
        name: &str,
        cancel: CancellationToken,
        constructor: F,
    ) -> Result<T, InitFailure>
    where
        T: Send + 'static,
        E: std::fmt::Display + Retryable + Send + Sync + 'static,
        F: Fn() -> Result<T, E> + Send + Sync + 'static,
    {
        Self::retry_until_ready_with_grace(name, cancel, TERMINAL_GRACE, constructor).await
    }

    /// [`Self::retry_until_ready`] with the grace window supplied, so tests can
    /// exercise giving up without spending the real one on every run.
    pub(super) async fn retry_until_ready_with_grace<T, E, F>(
        name: &str,
        cancel: CancellationToken,
        terminal_grace: Duration,
        constructor: F,
    ) -> Result<T, InitFailure>
    where
        T: Send + 'static,
        E: std::fmt::Display + Retryable + Send + Sync + 'static,
        F: Fn() -> Result<T, E> + Send + Sync + 'static,
    {
        let name = name.to_string();
        let constructor = Arc::new(constructor);
        let mut terminal_since: Option<std::time::Instant> = None;
        let mut last_logged: Option<(String, std::time::Instant)> = None;

        loop {
            let ctor = constructor.clone();
            let result = tokio::task::spawn_blocking(move || ctor()).await;

            match result {
                Ok(Ok(value)) => return Ok(value),
                Ok(Err(e)) => {
                    // Repeats are rate-limited. The same line at 2Hz for the
                    // length of a set buries everything else in the journal
                    // someone reads afterwards, and says nothing the first one
                    // did not. A changed message is always logged.
                    let message = e.to_string();
                    let stale = last_logged.as_ref().is_none_or(|(previous, at)| {
                        previous != &message || at.elapsed() >= FAILURE_LOG_INTERVAL
                    });
                    if stale {
                        warn!("Could not get {name}: {message}");
                        last_logged = Some((message.clone(), std::time::Instant::now()));
                    }

                    if e.is_terminal() {
                        // Not abandoned on the first attempt: a device can be
                        // briefly unopenable at boot while udev and ALSA finish
                        // with it, and giving up instantly would turn that race
                        // into a permanent misconfiguration report.
                        let since = *terminal_since.get_or_insert_with(std::time::Instant::now);
                        if since.elapsed() >= terminal_grace {
                            error!(
                                "Giving up on {name}: {message}. This will not succeed on its own, \
                                 so the rest of the rig is starting without it."
                            );
                            return Err(InitFailure::Terminal(message));
                        }
                    } else {
                        // The situation changed, so the grace window starts over
                        // if it turns terminal again.
                        terminal_since = None;
                    }
                }
                Err(e) => {
                    // Counts toward giving up, like any other failure that will
                    // not resolve itself. A constructor that panics is likely to
                    // panic again, and leaving this path outside the grace
                    // window let a repeatedly-panicking device hold the whole
                    // rig hostage — the exact hazard this function now exists to
                    // prevent, reachable by the one route that skipped it.
                    error!("Device init task panicked for {name}: {e}");
                    let since = *terminal_since.get_or_insert_with(std::time::Instant::now);
                    if since.elapsed() >= terminal_grace {
                        error!(
                            "Giving up on {name}: its constructor keeps panicking. The rest of \
                             the rig is starting without it."
                        );
                        return Err(InitFailure::Terminal(format!(
                            "device initialization panicked: {e}"
                        )));
                    }
                }
            }

            tokio::select! {
                _ = cancel.cancelled() => {
                    info!("Hardware init cancelled for {name}");
                    return Err(InitFailure::Cancelled);
                }
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            }
        }
    }

    /// Reinitializes all hardware devices from the current config.
    ///
    /// Cancels any in-flight init, resets hardware to empty, and spawns a new
    /// async init round. Returns immediately — does not wait for devices to be
    /// found.
    ///
    /// While a song plays, is paused, or an auto play waits out its gap, the
    /// reload is deferred rather than refused, and runs once the player is
    /// idle. The callers check for playback before saving a config, but a
    /// play can still land between that check and this reload: refusing it
    /// then left the save acknowledged and the rig running the old config
    /// until something else reloaded it (#578). A song still fading out, as
    /// a looping song ends or after a loop break, holds it too: the reset
    /// would cut the fade short. Returns which it did, for a config change's
    /// reply to say.
    pub async fn reload_hardware(self: &Arc<Self>) -> Result<HardwareReload, Box<dyn Error>> {
        Ok(self.reload_hardware_awaiting().await?.0)
    }

    /// [`Player::reload_hardware`], with the deferred reload generation a
    /// deferral waits for, taken under the join lock a deferred reload
    /// starts under, so it is never one already started.
    async fn reload_hardware_awaiting(
        self: &Arc<Self>,
    ) -> Result<(HardwareReload, Option<u64>), Box<dyn Error>> {
        let store = self.config_store().ok_or("No config store available")?;

        // Held until this reload has spawned its round, so a concurrent reload
        // cannot read a newer config, spawn, and then be cancelled by an older
        // one that had already read its own.
        let _reload_guard = self.reload_lock.clone().lock_owned().await;

        let config = store.read_config().await;

        // Held through the reset and the spawn, so a song cannot start on the
        // hardware this tears down: a start checks the hardware is ready under
        // this lock, and finds it not ready once this lets go. Taken after the
        // reload lock, never before it, as the deferred reload takes them too.
        let join = self.join.lock().await;
        // An auto play waiting counts as playing: the reset would leave the
        // hardware initializing when its gap ends, and its start would fail.
        // So does a paused song: a show in progress, its lights held, which
        // must resume at once. A position cued by a seek while stopped is
        // not: nothing plays, and nothing is held.
        let (playing, fading, ending) = {
            let transport = self.transport.lock();
            (
                join.is_some() || transport.auto_play.waiting.is_some() || transport.is_paused(),
                transport.fading_out(),
                transport.ending.fading.is_some(),
            )
        };
        if playing || fading.is_some() {
            self.hardware_reload_pending.store(true, Ordering::Relaxed);
            // An ending runs the reload once its fade is over. A loop break's
            // fade outlasting the song it moved to has nothing that would,
            // with the player idle: a timer does.
            if let (false, Some(left), false) = (playing, fading, ending) {
                let player = self.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(left).await;
                    player.reload_deferred_hardware();
                });
            }
            info!("Hardware reload deferred until playback ends");
            let awaits = self.deferred_reloads.lock().started + 1;
            return Ok((HardwareReload::Deferred, Some(awaits)));
        }
        // This reload covers one deferred before it: the deferral is over,
        // and the next generation has started. The reload is applying from
        // here: a device not present retries in the round, perhaps for good,
        // and the hardware status shows that per subsystem.
        if self.hardware_reload_pending.swap(false, Ordering::Relaxed) {
            self.deferred_reloads.lock().started += 1;
        }

        // Cancel the previous init round and take the replacement token here,
        // so the round spawned below carries it from the start.
        let cancel = {
            let mut guard = self.init_cancel.lock();
            guard.cancel();
            *guard = CancellationToken::new();
            guard.clone()
        };

        // Reset hardware to empty.
        //
        // Song-change notifiers are deliberately carried over: they are
        // registered by the controllers, and a reload no longer necessarily
        // restarts those. Clearing them here while the controller that owns
        // them keeps running left `emit_song_change` iterating an empty list
        // for the rest of the process — a Morningstar pedalboard would simply
        // stop receiving song changes, with nothing logged. They are cleared
        // by `Controller::update` instead, at the point the controllers
        // that own them are actually torn down.
        //
        // The MIDI device is left for the new round, which keeps it if the
        // MIDI config is the same. With none installed, the round cancelled
        // here had not got that far, and the one it was left for still waits.
        {
            let mut hw = self.hardware.write();
            let notifiers = std::mem::take(&mut hw.song_change_notifiers);
            let midi_handoff = hw
                .midi_config
                .take()
                .zip(hw.midi_device.take())
                .or_else(|| hw.midi_handoff.take());
            *hw = HardwareState {
                device: None,
                mappings: None,
                track_gains: None,
                midi_device: None,
                midi_config: None,
                midi_handoff,
                dmx_engine: None,
                sample_engine: None,
                trigger_engine: None,
                clock_source: ClockSource::Wall,
                song_change_notifiers: notifiers,
                profile_name: None,
                profile_file: None,
                hostname: None,
                init_errors: HashMap::new(),
                init_warnings: HashMap::new(),
            };
        }
        self.init_done_tx.send_modify(|v| *v = false);
        // The DMX engine is gone, and its venue with it, until the new round
        // installs one.
        self.bump_stage_layout();

        // Spawn new async init, handing it the token captured above rather
        // than letting it read the shared cell when it is first polled.
        let init_player = self.clone();
        let bp = self.base_path.clone();
        spawn_after(&self.init_round, async move {
            init_player.init_hardware_async(config, bp, cancel).await;
        });
        drop(join);

        info!("Hardware reload initiated");
        Ok((HardwareReload::Applied, None))
    }

    /// Whether a hardware reload a config change asked for is deferred
    /// until the player is idle.
    #[cfg(test)]
    pub(crate) fn hardware_reload_pending(&self) -> bool {
        self.hardware_reload_pending.load(Ordering::Relaxed)
    }

    /// The deferred hardware reloads started or refused so far, for the
    /// status (see [`DeferredReloads`]).
    pub fn deferred_reloads(&self) -> DeferredReloads {
        self.deferred_reloads.lock().clone()
    }

    /// Applies a config change already saved to the config store to the
    /// running hardware: the one path every control surface takes after a
    /// save, so they agree on what a save while a song plays does. The
    /// change is saved whatever the player is doing, and the hardware
    /// reload waits for the player to be idle (see
    /// [`Player::reload_hardware`]). The controllers are restarted only by
    /// a change to them, so a surface's own transport survives a change
    /// made over it.
    pub async fn apply_config_change(self: &Arc<Self>) -> ConfigChange {
        // A change to where songs or playlists live is taken up at once, as
        // a song edit's reload would take it up. Where they live was checked
        // before the save ([`crate::player::SongSources::prepare`]); a reload that fails all
        // the same (a scan error) leaves the player, and every surface's song
        // paths, as they were, and the reply carries it beside the
        // hardware's outcome.
        //
        // A change to the lighting layers is taken up the same way: the
        // songs' light shows hold their layers as positions in the set, so
        // they are parsed again against the new one. (The DMX engine takes
        // the set up when the hardware reload below rebuilds it.)
        let new_layers = match self.config_store() {
            Some(store) => Some(store.read_config().await.layer_set()),
            None => None,
        };
        let layers_changed = new_layers
            .as_ref()
            .is_some_and(|new| new != self.layers().as_ref());
        let old_layers = self.layers();
        if let Some(new) = new_layers.filter(|_| layers_changed) {
            info!("The lighting layers changed: reloading the songs");
            self.set_layers(new);
        }
        let songs_error = match self.resolve_song_sources().await {
            Some(sources) if layers_changed || Some(&sources) != self.song_sources().as_ref() => {
                info!("The songs or playlists moved: reloading them");
                // A config changed outside the whole-config save (a hand
                // edit, read in by a profile save) has had no check: the
                // same one, which makes the songs directory where startup
                // would, runs here, and a location it refuses is not
                // reloaded from.
                let prepared = match self.config_store() {
                    Some(store) => {
                        let config = store.read_config().await;
                        let player = self.clone();
                        tokio::task::spawn_blocking(move || player.prepare_song_sources(&config))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                            .map(|_| ())
                    }
                    None => Ok(()),
                };
                let reloaded = match prepared {
                    Ok(()) => self.reload_songs().await.map_err(|e| e.to_string()),
                    Err(e) => Err(format!("the songs or playlists cannot be used: {e}")),
                };
                reloaded.err().inspect(|e| {
                    warn!("Reloading songs after a config change failed: {}", e);
                    // The songs kept were parsed against the layers as they
                    // were, which is what the player's set says (what the
                    // layer check names their shows' layers by); the next
                    // change takes the new set up again.
                    if layers_changed {
                        self.set_layers((*old_layers).clone());
                    }
                })
            }
            _ => None,
        };
        // Flattened at once: `Box<dyn Error>` is not Send, and the surfaces
        // await this.
        let (hardware, awaits) = match self
            .reload_hardware_awaiting()
            .await
            .map_err(|e| e.to_string())
        {
            Ok((HardwareReload::Applied, _)) => (ConfigApply::Applied, None),
            Ok((HardwareReload::Deferred, awaits)) => (ConfigApply::Deferred, awaits),
            Err(e) => {
                warn!("Hardware reload after a config change failed: {}", e);
                (ConfigApply::Failed(e), None)
            }
        };
        ConfigChange {
            hardware,
            songs_error,
            awaits,
        }
    }

    /// Runs a hardware reload deferred by playback, if one is pending, now
    /// that the player may be idle. Called wherever a song stops, a pause or
    /// an auto play is called off, or a song's fade-out is over; the reload
    /// looks again under the join lock, and defers once more if the player
    /// is not idle after all — a song a loop break moves to, or one started
    /// in the meantime.
    pub(super) fn reload_deferred_hardware(&self) {
        if !self.hardware_reload_pending.load(Ordering::Relaxed) {
            return;
        }
        // On a task of its own: callers hold the join lock the reload takes.
        // The clone shares all of this player's state, so the reload is this
        // player's.
        let player = Arc::new(self.clone());
        tokio::spawn(async move {
            if !player.hardware_reload_pending.load(Ordering::Relaxed) {
                return;
            }
            info!("Playback has ended: running the deferred hardware reload");
            if let Err(e) = player.reload_hardware().await.map_err(|e| e.to_string()) {
                warn!("Deferred hardware reload failed: {}", e);
                // Nothing will make it run now: the generation is over,
                // refused, and the status says why. Under the reload and join
                // locks a deferral and a start are made under, so a deferral
                // in between is not wiped, and one already covered is not
                // counted twice.
                let _reload = player.reload_lock.clone().lock_owned().await;
                let _join = player.join.lock().await;
                if player
                    .hardware_reload_pending
                    .swap(false, Ordering::Relaxed)
                {
                    let mut reloads = player.deferred_reloads.lock();
                    reloads.started += 1;
                    let generation = reloads.started;
                    reloads.refused.push_back((generation, e));
                    while reloads.refused.len() > REFUSALS_KEPT {
                        reloads.refused.pop_front();
                    }
                }
            }
        });
    }

    /// Whether the audio device this player holds open is the one `name` names.
    ///
    /// Asked before probing a device from the web UI. The held device will
    /// refuse a second open, so probing it reports a failure for the one device
    /// that is demonstrably working — its live health is the better answer and
    /// is already in [`Self::hardware_status`].
    pub fn holds_audio_device(&self, name: &str) -> bool {
        self.hardware
            .read()
            .device
            .as_ref()
            .is_some_and(|d| d.matches_name(name))
    }

    /// Returns a snapshot of all hardware subsystem statuses.
    pub fn hardware_status(&self) -> HardwareStatusSnapshot {
        let init_done = *self.init_done_tx.borrow();
        let hw = self.hardware.read();

        let status_for =
            |subsystem: &str, present: bool, name: Option<String>| -> SubsystemStatus {
                if present {
                    return SubsystemStatus {
                        status: "connected".to_string(),
                        name,
                        error: hw.init_warnings.get(subsystem).cloned(),
                    };
                }
                // Checked before `init_done`, because a subsystem that gave up is
                // reportable immediately — waiting for the rest of the rig to
                // finish coming up before admitting it would show "initializing"
                // for something that has already stopped trying.
                if let Some(why) = hw.init_errors.get(subsystem) {
                    return SubsystemStatus {
                        status: "failed".to_string(),
                        name: None,
                        error: Some(why.clone()),
                    };
                }
                if !init_done {
                    SubsystemStatus {
                        status: "initializing".to_string(),
                        name: None,
                        error: None,
                    }
                } else {
                    SubsystemStatus {
                        status: "not_connected".to_string(),
                        name: None,
                        error: None,
                    }
                }
            };

        let liveness_window = hw
            .device
            .as_ref()
            .map(|d| d.liveness_window())
            .unwrap_or(audio::health::LIVENESS_WINDOW);
        let audio_output = hw.device.as_ref().and_then(|d| d.output_health()).map(|h| {
            let as_ms = |d: Option<Duration>| d.map(|d| d.as_millis() as u64);
            AudioOutputHealth {
                status: h.status(liveness_window),
                callback_alive: h.callback_alive(liveness_window),
                writing_signal: h.writing_signal(audio::health::SIGNAL_WINDOW),
                since_last_callback_ms: as_ms(h.since_last_callback),
                since_last_signal_ms: as_ms(h.since_last_signal),
                callbacks: h.callbacks,
                recoveries: h.recoveries,
                underruns: h.underruns,
                last_error: h.last_error.clone(),
            }
        });

        HardwareStatusSnapshot {
            init_done,
            hostname: hw.hostname.clone(),
            profile: hw.profile_name.clone(),
            profile_file: hw.profile_file.clone(),
            audio: status_for(
                "audio",
                hw.device.is_some(),
                hw.device.as_ref().map(|d| d.to_string()),
            ),
            audio_output,
            midi: status_for(
                "midi",
                hw.midi_device.is_some(),
                hw.midi_device.as_ref().map(|d| d.to_string()),
            ),
            dmx: status_for(
                "dmx",
                hw.dmx_engine.is_some(),
                hw.dmx_engine.as_ref().map(|_| "DMX Engine".to_string()),
            ),
            trigger: status_for(
                "trigger",
                hw.trigger_engine.is_some(),
                hw.trigger_engine
                    .as_ref()
                    .map(|_| "Trigger Engine".to_string()),
            ),
            lighting_venue: super::LightingVenueStatus::from_registration(
                hw.dmx_engine
                    .as_ref()
                    .and_then(|d| d.venue_registration())
                    .as_ref(),
            ),
            test_output: hw.dmx_engine.as_ref().and_then(|d| d.test_output_status()),
        }
    }

    /// Starts controllers from the given config. Called at startup and on reload.
    /// Requires `Arc<Player>` because controllers hold a reference to the player.
    pub fn start_controllers(self: &Arc<Self>, config: Vec<config::Controller>) {
        self.start_controllers_inner(config, false);
    }

    /// Starts controllers, restarting them even if their config is unchanged.
    ///
    /// "Restart controllers" means restart them. Skipping on an unchanged
    /// fingerprint would make that button a no-op that still reports success —
    /// and it is precisely the button reached for when a driver failed to bind
    /// at boot, where the config is unchanged and the controllers are dead.
    pub fn restart_controllers_forced(self: &Arc<Self>, config: Vec<config::Controller>) {
        self.start_controllers_inner(config, true);
    }

    fn start_controllers_inner(self: &Arc<Self>, config: Vec<config::Controller>, force: bool) {
        // Restarting a controller tears down the transport a caller may be
        // speaking on: a config change requested over gRPC or MCP would drop
        // that client's own connection mid-response. Since a hardware reload
        // runs this every time, restarting only the controllers whose config
        // changed is what makes it safe for those paths to reload at all.
        // Held throughout, so two starts cannot both bind the same ports.
        let mut current = self.controller.lock();
        let controller = current.get_or_insert_with(|| {
            crate::controller::Controller::new(Vec::new(), Arc::clone(self))
        });
        if !controller.update(config, Arc::clone(self), force) {
            info!("Controllers unchanged; leaving them running");
            return;
        }
        if controller.statuses().is_empty() {
            info!("No controllers configured");
            return;
        }
        // A controller that failed to start is started again by the next
        // call. Controllers restarted *before* an init round has installed
        // its devices -- say, from "restart controllers" during a reload --
        // leave the MIDI driver with no device, and the init round's own
        // call then heals it.
        let failed: Vec<String> = controller
            .statuses()
            .into_iter()
            .filter(|s| s.status == "error")
            .map(|s| s.kind)
            .collect();
        if !failed.is_empty() {
            warn!(
                failed = ?failed,
                "Some controllers did not start; they will be retried on the next reload"
            );
        }
        info!("Controllers started");
    }

    /// Drops the song-change notifiers the MIDI controllers registered, as
    /// they are restarted: the replacements register their own.
    pub(crate) fn clear_song_change_notifiers(&self) {
        self.hardware.write().song_change_notifiers.clear();
    }

    /// Reloads controllers from the current config store.
    /// Requires `Arc<Player>` because controllers hold a reference to the player.
    pub async fn reload_controllers(self: &Arc<Self>) -> Result<(), Box<dyn Error>> {
        let config = self
            .config_store()
            .ok_or("No config store available")?
            .read_config()
            .await;

        let hostname = config::resolve_hostname();
        let controllers = config
            .profiles(&hostname)
            .first()
            .map(|p| p.controllers().to_vec())
            .unwrap_or_default();

        // Forced: this is only reached from the operator's explicit "restart
        // controllers", which means "do it", not "do it if you think something
        // changed". A config change leaves it to the hardware reload.
        self.restart_controllers_forced(controllers);
        Ok(())
    }

    /// Returns the status of all active controllers.
    pub fn controller_statuses(&self) -> Vec<crate::controller::ControllerStatus> {
        match self.controller.lock().as_ref() {
            Some(controller) => controller.statuses(),
            None => vec![],
        }
    }

    /// The Bluetooth controller's pairing, for the web API to open the
    /// pairing window and list or forget paired phones. `None` unless a
    /// Bluetooth controller is configured and has been started; its
    /// operations say so when it is not running, as when the radio is
    /// blocked.
    pub fn ble_handle(&self) -> Option<crate::controller::ble::BleHandle> {
        self.controller.lock().as_ref()?.ble_handle()
    }

    /// Where the `index`th controller's listener is bound, for a test to
    /// reach one started on port 0.
    #[cfg(test)]
    pub(crate) fn controller_bound_addr(&self, index: usize) -> crate::controller::BoundAddr {
        self.controller
            .lock()
            .as_ref()
            .expect("controllers started")
            .bound_addr(index)
    }

    /// Makes `controller` the player's, for a test of what reaches the
    /// running controllers.
    #[cfg(test)]
    pub(crate) fn install_controller(&self, controller: crate::controller::Controller) {
        *self.controller.lock() = Some(controller);
    }

    /// The tasks of the running controllers.
    #[cfg(test)]
    pub(crate) fn controller_tasks(&self) -> Vec<tokio::task::AbortHandle> {
        match self.controller.lock().as_ref() {
            Some(controller) => controller.tasks(),
            None => vec![],
        }
    }

    /// Shuts down all active controllers. Called during process shutdown.
    pub fn shutdown_controllers(&self) {
        if let Some(controller) = self.controller.lock().take() {
            controller.shutdown();
        }
    }

    /// Adds a notifier that will be called on every song change.
    pub fn add_song_change_notifier(&self, notifier: Arc<dyn SongChangeNotifier>) {
        self.hardware.write().song_change_notifiers.push(notifier);
    }

    /// Reports status as MIDI events, until `cancel` -- the init round's --
    /// is cancelled. The loop holds the round's MIDI device: one left running
    /// past a hardware reload kept it open, and each reload added another
    /// loop beside it, all of them emitting.
    pub(super) fn report_status(
        &self,
        status_events: StatusEvents,
        cancel: CancellationToken,
    ) -> Option<tokio::task::JoinHandle<()>> {
        let _enter = self.span.enter();
        info!("Reporting status");

        let midi_device = match self.hardware.read().midi_device.clone() {
            Some(device) => device,
            None => {
                warn!("MIDI device not present for status reporting; skipping");
                return None;
            }
        };
        let join = self.join.clone();
        let transport = self.transport.clone();

        Some(tokio::spawn(async move {
            while !cancel.is_cancelled() {
                {
                    let join = join.lock().await;
                    // Cancelled while it waited for the lock: the round's
                    // successor reports from here on.
                    if cancel.is_cancelled() {
                        break;
                    }

                    let auto_play_waiting = transport.lock().auto_play.waiting.is_some();
                    let emit_result: Result<(), Box<dyn Error>> = status_events
                        .current(join.is_some(), auto_play_waiting)
                        .iter()
                        .try_for_each(|event| midi_device.emit(Some(*event)));

                    if let Err(err) = emit_result {
                        error!(err = err.as_ref(), "error emitting status event")
                    }
                }

                // Cancelled while the status shows, the off events still go
                // out, so nothing is left lit that no loop turns off.
                let cancelled = tokio::select! {
                    _ = cancel.cancelled() => true,
                    _ = tokio::time::sleep(Duration::from_secs(1)) => false,
                };

                {
                    let status_event_emit_result: Result<(), Box<dyn Error>> = status_events
                        .off_events
                        .iter()
                        .try_for_each(|event| midi_device.emit(Some(*event)));

                    if let Err(err) = status_event_emit_result {
                        error!(err = err.as_ref(), "error emitting off status event");
                    }
                }

                if cancelled {
                    break;
                }
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(250)) => {}
                }
            }
        }))
    }
}

/// Initializes the sample engine if the audio device supports mixing and source input.
pub(super) fn init_sample_engine(
    device: &Option<Arc<dyn audio::Device>>,
    mappings: &Option<HashMap<String, Vec<u16>>>,
    resolved_audio: Option<&config::Audio>,
    config: &config::Player,
    profile: &config::Profile,
    base_path: Option<&Path>,
) -> Option<Arc<RwLock<SampleEngine>>> {
    let (mixer, source_tx) = device
        .as_ref()
        .and_then(|d| d.mixer().zip(d.source_sender()))?;

    let max_voices = config.max_sample_voices();
    let buffer_size = resolved_audio.map(|a| a.buffer_size()).unwrap_or(1024);
    let track_mappings = mappings.as_ref().cloned().unwrap_or_default();
    let mut engine = SampleEngine::new(mixer, source_tx, max_voices, buffer_size, track_mappings);

    // Load global samples config if available
    if let Some(base_path) = base_path {
        match config.samples_config(base_path) {
            Ok(mut samples_config) => {
                // Add MIDI triggers from profile's trigger config
                if let Some(trigger_config) = profile.trigger() {
                    samples_config.add_triggers(trigger_config.midi_triggers());
                }
                if let Err(e) = engine.load_global_config(&samples_config, base_path) {
                    warn!(error = %e, "Failed to load global samples config");
                }
            }
            Err(e) => {
                warn!(error = %e, "Failed to parse samples config");
            }
        }
    }

    Some(Arc::new(RwLock::new(engine)))
}

/// Spawns a hardware init round to run once the round before it, the task in
/// `slot`, has finished, and puts it in `slot` for the next.
///
/// A cancelled round stops at its next check, but a device it was opening by
/// then -- the trigger engine's cpal input, say -- stays open until the round
/// drops it on its way out. A round run alongside it opened the same device
/// and was refused it as busy, and went on without it (#603). Rounds run one
/// after another, each opening nothing until its predecessor has let go.
pub(super) fn spawn_after(
    slot: &parking_lot::Mutex<Option<tokio::task::JoinHandle<()>>>,
    round: impl std::future::Future<Output = ()> + Send + 'static,
) {
    let mut slot = slot.lock();
    let previous = slot.take();
    *slot = Some(tokio::spawn(async move {
        if let Some(previous) = previous {
            // A panic in the previous round has let go of its devices as well.
            let _ = previous.await;
        }
        round.await;
    }));
}

/// Initializes the trigger engine if configured and sample engine is available.
/// Unlike audio/MIDI devices, triggers are non-essential — fail immediately
/// rather than retrying indefinitely.
/// Applies `install` to the hardware state, but only if `cancel` says this init
/// round is still the current one. Returns whether it did.
///
/// The cancellation check happens *while holding the write lock*, and that is
/// what makes it correct. `reload_hardware` cancels the in-flight round and
/// then resets the state, so either this round takes the lock first and the
/// reset clears what it wrote, or it takes the lock afterwards and sees the
/// cancellation. Checking before acquiring the lock leaves a window as long as
/// whatever runs in between — for the trigger engine that is a cpal device
/// open, which is not short. A round cancelled inside that window used to
/// install its input stream into the state its successor had just cleared,
/// leaving a trigger engine live and firing with no configuration anywhere
/// describing it, and nothing short of a restart able to remove it (#380).
///
/// A free function rather than a method so the invariant can be tested without
/// standing up a whole player.
fn install_if_current(
    hardware: &parking_lot::RwLock<HardwareState>,
    cancel: &CancellationToken,
    install: impl FnOnce(&mut HardwareState),
) -> bool {
    let mut hw = hardware.write();
    if cancel.is_cancelled() {
        return false;
    }
    install(&mut hw);
    true
}

pub(super) fn init_trigger_engine(
    profile: &config::Profile,
    sample_engine: &Option<Arc<RwLock<SampleEngine>>>,
) -> Result<Option<Arc<TriggerEngine>>, Box<dyn Error>> {
    let (trigger_config, sample_engine) = match (
        profile.trigger().filter(|t| t.has_audio_inputs()),
        sample_engine,
    ) {
        (Some(tc), Some(se)) => (tc, se),
        _ => return Ok(None),
    };

    match TriggerEngine::new(trigger_config) {
        Ok(engine) => {
            let engine: Arc<TriggerEngine> = Arc::new(engine);

            // Spawn a forwarding thread: reads TriggerActions and dispatches
            // to the sample engine. When the TriggerEngine drops, the sender
            // closes and the receiver returns Err, ending the thread.
            let receiver = engine.subscribe();
            let dropped = engine.dropped_events();
            let se = sample_engine.clone();
            thread::Builder::new()
                .name("trigger-fwd".to_string())
                .spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        while let Ok(action) = receiver.recv() {
                            // The input callback counts what it could not
                            // send; it is told here, off the callback.
                            let lost = dropped.swap(0, std::sync::atomic::Ordering::Relaxed);
                            if lost > 0 {
                                error!(lost, "Trigger events dropped (channel full)");
                            }
                            match action {
                                samples::TriggerAction::Trigger(event) => {
                                    let engine = se.read();
                                    engine.trigger(&event);
                                }
                                samples::TriggerAction::Release { group } => {
                                    let engine = se.read();
                                    engine.release(&group);
                                }
                            }
                        }
                    }));
                    if result.is_err() {
                        error!("Trigger forwarding thread panicked");
                    }
                    info!("Trigger forwarding thread exiting");
                })?;

            Ok(Some(engine))
        }
        Err(e) => {
            warn!(error = %e, "Failed to initialize trigger engine, continuing without triggers");
            Ok(None)
        }
    }
}

#[cfg(test)]
mod test {

    /// A round starts only once the round before it has finished, even when
    /// the earlier one is still busy with a device it was opening (#603).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_init_round_waits_for_the_one_before_it() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let slot = parking_lot::Mutex::new(None);
        let first_done = Arc::new(AtomicBool::new(false));
        let second_saw = Arc::new(parking_lot::Mutex::new(None));
        super::spawn_after(&slot, {
            let first_done = first_done.clone();
            async move {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                first_done.store(true, Ordering::SeqCst);
            }
        });
        super::spawn_after(&slot, {
            let first_done = first_done.clone();
            let second_saw = second_saw.clone();
            async move {
                *second_saw.lock() = Some(first_done.load(Ordering::SeqCst));
            }
        });
        let last = slot.lock().take().unwrap();
        last.await.unwrap();
        assert_eq!(
            *second_saw.lock(),
            Some(true),
            "the second round ran alongside the first"
        );
    }

    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn mappings_past_the_device_are_named() {
        let mut mappings = HashMap::new();
        mappings.insert("click".to_string(), vec![1]);
        mappings.insert("bass".to_string(), vec![8, 9]);
        mappings.insert("keys".to_string(), vec![12]);
        assert_eq!(mappings_past_channels(&mappings, 12, "dev"), None);
        let why = mappings_past_channels(&mappings, 8, "alsa:plughw:CARD=Headphones,DEV=0")
            .expect("bass and keys are past 8");
        assert!(why.contains("has 8 channels"), "{why}");
        assert!(why.contains("bass -> 9; keys -> 12"), "{why}");
        assert!(!why.contains("click"), "{why}");
    }

    /// A failure nobody has classified. Stands in for MIDI and DMX, whose
    /// errors are all retryable today.
    struct Transient;
    impl std::fmt::Display for Transient {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "not here yet")
        }
    }
    impl Retryable for Transient {
        fn is_terminal(&self) -> bool {
            false
        }
    }

    struct Terminal;
    impl std::fmt::Display for Terminal {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "found but could not be opened")
        }
    }
    impl Retryable for Terminal {
        fn is_terminal(&self) -> bool {
            true
        }
    }

    const SHORT_GRACE: Duration = Duration::from_millis(200);

    fn empty_hardware() -> parking_lot::RwLock<HardwareState> {
        parking_lot::RwLock::new(HardwareState {
            device: None,
            mappings: None,
            track_gains: None,
            midi_device: None,
            midi_config: None,
            midi_handoff: None,
            dmx_engine: None,
            sample_engine: None,
            trigger_engine: None,
            clock_source: ClockSource::Wall,
            song_change_notifiers: Vec::new(),
            profile_name: None,
            profile_file: None,
            hostname: None,
            init_errors: std::collections::HashMap::new(),
            init_warnings: std::collections::HashMap::new(),
        })
    }

    /// Restarting controllers on every reload would drop the connection of the
    /// very client that asked for the change.
    ///
    /// The web UI escapes this because the web server is not a controller; a
    /// gRPC client is not so lucky, which is why its config mutations did not
    /// reload at all. Leaving unchanged controllers alone is what makes those
    /// paths able to reload.
    #[test]
    fn unchanged_controllers_are_left_running() {
        let a = config::Controller::Grpc(config::GrpcController::new(7654));
        let b = config::Controller::Grpc(config::GrpcController::new(7654));
        let different = config::Controller::Grpc(config::GrpcController::new(7655));

        let fingerprint = |c: &config::Controller| crate::util::to_yaml_string(c).ok();
        assert_eq!(
            fingerprint(&a),
            fingerprint(&b),
            "the same controller config must compare equal, or every reload restarts them"
        );
        assert_ne!(
            fingerprint(&a),
            fingerprint(&different),
            "a changed port must compare different, or a real change would be ignored"
        );
    }

    /// #380: a cancelled init round must not install anything.
    ///
    /// It used to. `init_hardware_async` checked cancellation, then opened a
    /// cpal input stream for the trigger engine, then wrote it in — and a
    /// reload landing inside that window had already cleared the state the
    /// write then landed in. The engine stayed live and firing, described by no
    /// configuration and reachable by no UI, until mtrack was restarted.
    #[test]
    fn a_cancelled_round_installs_nothing() {
        let hardware = empty_hardware();
        let cancel = CancellationToken::new();
        cancel.cancel();

        let installed = install_if_current(&hardware, &cancel, |hw| {
            hw.profile_name = Some("from the round that was replaced".to_string());
        });

        assert!(!installed, "a cancelled round reported that it installed");
        assert_eq!(
            hardware.read().profile_name,
            None,
            "a cancelled round wrote into the state its successor had cleared"
        );
    }

    /// The actual race, with a real interleaving rather than a token that was
    /// already cancelled on entry.
    ///
    /// A round is current when it starts installing and is not by the time it
    /// gets the lock — which is what happens when a reload lands while the
    /// trigger engine is opening its device. Checking cancellation before
    /// acquiring the lock passes here and then writes anyway; checking it under
    /// the lock is what makes the write impossible.
    #[test]
    fn a_round_cancelled_while_it_waits_for_the_lock_installs_nothing() {
        let hardware = std::sync::Arc::new(empty_hardware());
        let cancel = CancellationToken::new();

        // Held the way `reload_hardware`'s reset holds it.
        let guard = hardware.write();

        let installer = {
            let hardware = hardware.clone();
            let cancel = cancel.clone();
            std::thread::spawn(move || {
                install_if_current(&hardware, &cancel, |hw| {
                    hw.profile_name = Some("from the round that was replaced".to_string());
                })
            })
        };

        // Long enough that a check made *before* acquiring the lock has already
        // passed, and the thread is parked waiting for it.
        std::thread::sleep(Duration::from_millis(100));

        // The reload cancels, then releases the lock it cleared under.
        cancel.cancel();
        drop(guard);

        let installed = installer.join().expect("installer thread");
        assert!(
            !installed,
            "a round cancelled while waiting for the lock reported that it installed"
        );
        assert_eq!(
            hardware.read().profile_name,
            None,
            "a cancelled round installed into the state its successor had cleared"
        );
    }

    /// The other half: the guard must not stop a live round from installing.
    #[test]
    fn a_live_round_installs_normally() {
        let hardware = empty_hardware();
        let cancel = CancellationToken::new();

        let installed = install_if_current(&hardware, &cancel, |hw| {
            hw.profile_name = Some("current".to_string());
        });

        assert!(installed);
        assert_eq!(hardware.read().profile_name.as_deref(), Some("current"));
    }

    /// Cancellation is observed under the lock, so a round cancelled *while*
    /// it was constructing still writes nothing — which is the actual race,
    /// rather than one where the token is already cancelled on entry.
    #[test]
    fn cancellation_during_the_slow_work_is_still_caught() {
        let hardware = empty_hardware();
        let cancel = CancellationToken::new();

        // Stands in for `init_trigger_engine` opening a device: the round was
        // current when it started this work and is not by the time it installs.
        let expensive_result = "an input stream this round no longer owns";
        cancel.cancel();

        let installed = install_if_current(&hardware, &cancel, |hw| {
            hw.profile_name = Some(expensive_result.to_string());
        });

        assert!(!installed);
        assert_eq!(hardware.read().profile_name, None);
    }

    /// The defect this exists to fix: a device that will never open used to
    /// spin forever, and because subsystems are joined by phase, held the whole
    /// rig uninitialised behind it.
    #[tokio::test]
    async fn a_terminal_failure_gives_up_with_its_reason() {
        // Bounded, because without the fix this does not fail — it never
        // returns at all, which is the defect. A hanging test reports nothing.
        let outcome: Result<(), _> = tokio::time::timeout(
            Duration::from_secs(5),
            Player::retry_until_ready_with_grace(
                "test device",
                CancellationToken::new(),
                SHORT_GRACE,
                || Err(Terminal),
            ),
        )
        .await
        .expect("init never gave up on a device that will never open");

        match outcome {
            Err(InitFailure::Terminal(why)) => assert!(
                why.contains("could not be opened"),
                "the reason must survive, or 'failed' tells the operator nothing: {why}"
            ),
            Err(InitFailure::Cancelled) => panic!("gave up for the wrong reason"),
            Ok(()) => panic!("a terminal failure must not report success"),
        }
    }

    /// The behaviour that must survive: a device that has not turned up yet may
    /// still turn up, and waiting is the whole point of the retry.
    #[tokio::test]
    async fn a_transient_failure_keeps_waiting() {
        let cancel = CancellationToken::new();
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();

        let handle = tokio::spawn({
            let cancel = cancel.clone();
            async move {
                Player::retry_until_ready_with_grace::<(), _, _>(
                    "test device",
                    cancel,
                    SHORT_GRACE,
                    move || {
                        counter.fetch_add(1, Ordering::SeqCst);
                        Err(Transient)
                    },
                )
                .await
            }
        });

        // Well past the grace window a terminal failure would have used up.
        tokio::time::sleep(Duration::from_millis(1200)).await;
        assert!(
            !handle.is_finished(),
            "a transient failure must not be abandoned"
        );
        assert!(
            attempts.load(Ordering::SeqCst) > 1,
            "it should still be retrying"
        );

        cancel.cancel();
        assert!(matches!(
            handle.await.expect("task panicked"),
            Err(InitFailure::Cancelled)
        ));
    }

    /// The grace window is why giving up is not instant: a device can be
    /// briefly unopenable at boot while udev and ALSA finish with it.
    #[tokio::test]
    async fn a_terminal_failure_that_clears_inside_the_grace_window_succeeds() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();

        let outcome = Player::retry_until_ready_with_grace(
            "test device",
            CancellationToken::new(),
            Duration::from_secs(30),
            move || {
                if counter.fetch_add(1, Ordering::SeqCst) < 2 {
                    Err(Terminal)
                } else {
                    Ok(())
                }
            },
        )
        .await;

        assert!(
            outcome.is_ok(),
            "a device that opens on a later attempt must be used, not abandoned"
        );
    }

    /// A constructor that panics every time is the same hostage situation as
    /// one that fails every time, and used to be the one route that skipped the
    /// give-up logic entirely.
    #[tokio::test]
    async fn a_constructor_that_keeps_panicking_gives_up() {
        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            // The error type is unconstrained: the closure only ever panics.
            Player::retry_until_ready_with_grace::<(), Transient, _>(
                "test device",
                CancellationToken::new(),
                SHORT_GRACE,
                || panic!("device init exploded"),
            ),
        )
        .await
        .expect("init never gave up on a constructor that always panics");

        assert!(
            matches!(outcome, Err(InitFailure::Terminal(_))),
            "a repeatedly-panicking constructor must not be retried forever"
        );
    }

    /// A subsystem that gave up must say so and say why. Reporting it as
    /// "not connected" would be indistinguishable from "not configured".
    #[tokio::test]
    async fn a_failed_subsystem_is_reported_with_its_reason() {
        let player = crate::player::Player::new_with_devices(
            crate::testutil::player::no_devices(),
            HashMap::new(),
            "all_songs".to_string(),
            None,
        )
        .expect("player");
        player.hardware.write().init_errors.insert(
            "audio".to_string(),
            "'X' was found but could not be opened".to_string(),
        );

        let status = player.hardware_status();
        assert_eq!(status.audio.status, "failed");
        assert_eq!(
            status.audio.error.as_deref(),
            Some("'X' was found but could not be opened")
        );
        // Untouched subsystems must not be tarred with it.
        assert_ne!(status.midi.status, "failed");
        assert!(status.midi.error.is_none());
    }
}
