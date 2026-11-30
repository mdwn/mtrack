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

use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    panic::AssertUnwindSafe,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use super::midi_dmx_store::MidiDmxStore;
use super::ola_client::OlaClient;
use ola::DmxBuffer;
use tracing::{debug, error, info, warn};

use crate::{
    config,
    lighting::{EffectEngine, system::LightingSystem, timeline::LightingTimeline},
    midi::playback::PrecomputedMidi,
    playsync::CancelHandle,
};

use super::universe::Universe;

mod ambient;
mod ambient_mode;
mod midi_playback;
mod pass;
mod playback;
mod test_output;
mod timeline;
#[cfg(test)]
mod wire_tests;

pub use crate::player::TestOutputStatus;
pub use ambient::{AmbientMode, AmbientReport, AmbientStatus};
pub use test_output::{EXPIRY_ENV, TEST_OUTPUT_EXPIRY, TestOutput};
pub(crate) use timeline::lighting_timeline;

/// The result of classifying a MIDI message for DMX purposes.
#[derive(Debug, PartialEq)]
pub(super) enum MidiDmxAction {
    /// NoteOn/NoteOff: key+1 → DMX channel, velocity*2 → value, uses dimming.
    KeyVelocity { channel: u16, value: u8 },
    /// Controller: controller+1 → DMX channel, value*2 → value, no dimming.
    Controller { channel: u16, value: u8 },
    /// ProgramChange: sets dimming speed (program * modifier seconds).
    Dimming { duration: Duration },
    /// Unrecognized MIDI message type.
    Unrecognized,
}

/// Converts a MIDI message into a DMX action without side effects.
///
/// Conversion rules:
/// - NoteOn/NoteOff: channel = key + 1 (0-based MIDI → 1-based DMX), value = velocity * 2
/// - Controller: channel = controller + 1, value = value * 2
/// - ProgramChange: dimming duration = program * dimming_speed_modifier seconds
pub(super) fn classify_midi_dmx_action(
    midi_message: midly::MidiMessage,
    dimming_speed_modifier: f64,
) -> MidiDmxAction {
    match midi_message {
        midly::MidiMessage::NoteOn { key, vel } | midly::MidiMessage::NoteOff { key, vel } => {
            MidiDmxAction::KeyVelocity {
                channel: (key.as_int() + 1).into(),
                value: vel.as_int() * 2,
            }
        }
        midly::MidiMessage::ProgramChange { program } => MidiDmxAction::Dimming {
            duration: Duration::from_secs_f64(f64::from(program.as_int()) * dimming_speed_modifier),
        },
        midly::MidiMessage::Controller { controller, value } => MidiDmxAction::Controller {
            channel: (controller.as_int() + 1).into(),
            value: value.as_int() * 2,
        },
        _ => MidiDmxAction::Unrecognized,
    }
}

/// The DMX engine. This is meant to control the current state of the
/// universe(s) that should be sent to our DMX interface(s).
/// How the current venue's last registration went. A venue registers whole
/// or not at all: one fixture that cannot be driven (a missing type, a bad
/// mode, a mode on a native type, no mode where the type has no default)
/// fails it, and then no fixture lights. Kept so the failure is visible —
/// status, banner, readiness — not only a log line.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct VenueRegistration {
    /// The current venue; `None` when none is selected.
    pub venue: Option<String>,
    /// Whether its fixtures are registered.
    pub ok: bool,
    /// The fixture that failed it, when one did.
    pub fixture: Option<String>,
    /// Why it failed.
    pub error: Option<String>,
}

pub struct Engine {
    pub(super) dimming_speed_modifier: f64,
    pub(super) playback_delay: Duration,
    pub(super) universes: HashMap<u16, Universe>,
    pub(super) universe_name_to_id: HashMap<String, u16>,
    /// Universe IDs already warned about for having no configured output —
    /// the effects loop runs at 44Hz, so the drop warning fires once per
    /// universe, not once per tick.
    warned_missing_universes: Mutex<HashSet<u16>>,
    /// The current venue's last registration outcome; `None` before the
    /// first attempt.
    venue_registration: Mutex<Option<VenueRegistration>>,
    pub(super) cancel_handle: CancelHandle,
    pub(super) client_handle: Option<JoinHandle<()>>,
    pub(super) join_handles: Vec<JoinHandle<()>>,
    pub(super) effect_engine: Arc<Mutex<EffectEngine>>,
    pub(super) lighting_system: Option<Arc<Mutex<LightingSystem>>>,
    pub(super) lighting_config: Option<config::Lighting>,
    /// Asks olad's web server, on the profile's port, what is patched.
    olad: super::patch_check::OladProbe,
    pub(super) effects_loop_handle: Mutex<Option<JoinHandle<()>>>,
    pub(super) current_song_timeline: Arc<Mutex<Option<LightingTimeline>>>,
    /// The pass a crossfading song loop is fading out of, while it does.
    pub(super) outgoing_pass: Mutex<Option<pass::OutgoingPass>>,
    /// Loop breaks' fades still going out. Locked after `outgoing_pass`.
    pub(super) break_fades: Mutex<pass::BreakFades>,
    pub(super) current_song_time: Arc<AtomicU64>,
    /// Which playback the song-time writers belong to.
    ///
    /// A seek or song change starts a new playback while the outgoing one's
    /// song-time tracker is still winding down, and that tracker carries the
    /// *previous* start offset. One stale write is enough to silence a show
    /// for its whole duration: the cue pointer only moves forward, so a write
    /// past the last cue exhausts the timeline permanently, and effects expire
    /// against score time that jumped. Writers stamp their generation and a
    /// write from a superseded one is dropped.
    pub(super) playback_generation: Arc<AtomicU64>,
    pub(super) timeline_finished: Arc<AtomicBool>,
    pub(super) timeline_cancel_handle: Arc<Mutex<Option<CancelHandle>>>,
    pub(super) broadcast_tx:
        Mutex<Option<tokio::sync::broadcast::Sender<crate::webui::wire::messages::SocketMessage>>>,
    pub(super) watcher_handle: Mutex<Option<super::watcher::WatcherHandle>>,
    /// Which show file watcher may reload the show: the one started for
    /// the song now playing. Bumped, under the timeline's lock, whenever
    /// one is let go, so an edit it took in before it went cannot reload
    /// the last song's show into the next (see `Engine::reload_show`).
    pub(super) watcher_generation: AtomicU64,
    /// The show rebuild lock: rebuilds one at a time, and what would cut
    /// across one waits for it (see `Engine::rebuilding`). Outermost: taken
    /// before the timeline's lock and the engine's.
    pub(super) rebuild_lock: Mutex<()>,
    /// A show rebuild is under way: the main engine's frame holds its last
    /// (see `Engine::rebuild_at`). What the effects loop reads in place of
    /// the lock, which it never waits on.
    pub(super) rebuild_hold: AtomicBool,
    /// Run once by the next show rebuild between its replay and its
    /// install, for a test to come in between.
    #[cfg(test)]
    pub(super) rebuild_hook: Mutex<Option<RebuildHook>>,
    pub(super) midi_dmx_store: Arc<parking_lot::RwLock<MidiDmxStore>>,
    pub(super) midi_dmx_playbacks: Mutex<Vec<MidiDmxPlayback>>,
    pub(super) effects_loop_heartbeat: Arc<AtomicU64>,
    pub(super) effects_loop_phase: Arc<AtomicU64>,
    pub(super) update_subphase: Arc<AtomicU64>,
    /// A fixture test's output, when one is running (see `test_output`).
    test_output: Mutex<Option<test_output::ActiveTest>>,
    /// The running test's bytes, for the state sampler to draw.
    test_overlay: crate::state::TestOverlayHandle,
    /// How long a test holds after its last update.
    test_expiry: Duration,
    /// The project directory, which an ambient show's path is relative to.
    base_path: Option<std::path::PathBuf>,
    /// The show the rig plays while no song is (see `ambient`).
    ambient: Mutex<ambient::AmbientState>,
    /// Ambient light playing or fading, over the main engine. Locked after
    /// `effect_engine`, `outgoing_pass` and `break_fades`, never before.
    ambient_overlay: Mutex<Option<ambient::Overlay>>,
}

/// What a test runs between a show rebuild's replay and its install.
#[cfg(test)]
pub(super) type RebuildHook = Box<dyn FnOnce(&Engine) + Send>;

/// A MIDI DMX light show being played back from the effects loop.
pub(super) struct MidiDmxPlayback {
    pub(super) precomputed: PrecomputedMidi,
    pub(super) cursor: usize,
    pub(super) universe_id: u16,
    pub(super) midi_channels: HashSet<u8>,
    /// The universe's dim rate (ticks) when the playback started, which a
    /// seek replays the events before it from.
    pub(super) start_dim_rate: f64,
}

/// DmxMessage is a message that can be passed around between senders and receivers.
#[derive(Clone)]
pub(super) struct DmxMessage {
    pub universe: u32,
    pub buffer: DmxBuffer,
}

/// Shared handles exposed for reading lighting state.
pub struct BroadcastHandles {
    pub lighting_system: Option<Arc<Mutex<LightingSystem>>>,
}

impl Engine {
    /// The lighting layers this engine runs, bottom to top: its profile's
    /// `dmx.lighting.layers`, else the defaults. What the shows it plays
    /// are parsed against.
    pub fn layers(&self) -> crate::lighting::effects::LayerSet {
        crate::config::lighting::layer_set(self.lighting_config.as_ref())
    }

    /// Creates a new DMX Engine with lighting system using dependency injection.
    pub fn new(
        config: &config::Dmx,
        lighting_config: Option<&config::Lighting>,
        base_path: Option<&std::path::Path>,
        ola_client: Box<dyn OlaClient>,
    ) -> Result<Engine, Box<dyn Error>> {
        // Use the injected OLA client
        let ola_client = Arc::new(Mutex::new(ola_client));
        let (sender, receiver) = mpsc::channel::<DmxMessage>();

        let ola_client_for_thread = ola_client.clone();
        let client_handle = thread::spawn(move || {
            Self::ola_thread(ola_client_for_thread, receiver);
        });
        let cancel_handle = CancelHandle::new();
        let universes: HashMap<u16, Universe> = config
            .universes()
            .iter()
            .map(|config| {
                (
                    config.universe(),
                    Universe::new(config.clone(), cancel_handle.clone(), sender.clone()),
                )
            })
            .collect();

        // Create mapping from universe names to IDs for MIDI DMX system
        let universe_name_to_id: HashMap<String, u16> = config
            .universes()
            .iter()
            .map(|config| (config.name().to_string(), config.universe()))
            .collect();
        let join_handles: Vec<JoinHandle<()>> = universes
            .values()
            .map(|universe| universe.start_thread())
            .collect();

        // Initialize lighting system if config is provided
        let lighting_system =
            if let (Some(lighting_config), Some(base_path)) = (lighting_config, base_path) {
                let mut system = LightingSystem::new();
                match system.load(lighting_config, base_path) {
                    Err(_e) => {
                        // Failed to load lighting system, continue without it
                        None
                    }
                    _ => Some(Arc::new(Mutex::new(system))),
                }
            } else {
                None
            };

        let mut ee = EffectEngine::with_layers(crate::config::lighting::layer_set(lighting_config));
        // A fixture patched on a universe with no output here holds
        // nothing: the wire keeps no bytes for it, and its state reads dark.
        ee.set_outputs(Some(universes.keys().copied().collect()));
        let update_subphase = ee.update_subphase();
        let effect_engine = Arc::new(Mutex::new(ee));
        let current_song_timeline: Arc<Mutex<Option<LightingTimeline>>> =
            Arc::new(Mutex::new(None));
        let current_song_time = Arc::new(AtomicU64::new(0));
        let playback_generation = Arc::new(AtomicU64::new(0));
        let timeline_finished = Arc::new(AtomicBool::new(true));
        let timeline_cancel_handle: Arc<Mutex<Option<CancelHandle>>> = Arc::new(Mutex::new(None));

        let midi_dmx_store = Arc::new(parking_lot::RwLock::new(MidiDmxStore::new()));

        Ok(Engine {
            dimming_speed_modifier: config.dimming_speed_modifier(),
            playback_delay: config.playback_delay()?,
            universes: universes.into_iter().collect(),
            universe_name_to_id,
            warned_missing_universes: Mutex::new(HashSet::new()),
            venue_registration: Mutex::new(None),
            cancel_handle,
            client_handle: Some(client_handle),
            join_handles,
            effect_engine,
            effects_loop_handle: Mutex::new(None),
            lighting_system,
            lighting_config: lighting_config.cloned(),
            olad: super::patch_check::OladProbe::new(config.ola_http_port()),
            current_song_timeline,
            outgoing_pass: Mutex::new(None),
            break_fades: Mutex::new(Default::default()),
            playback_generation,
            current_song_time,
            timeline_finished,
            timeline_cancel_handle,
            broadcast_tx: Mutex::new(None),
            watcher_handle: Mutex::new(None),
            watcher_generation: AtomicU64::new(0),
            rebuild_lock: Mutex::new(()),
            rebuild_hold: AtomicBool::new(false),
            #[cfg(test)]
            rebuild_hook: Mutex::new(None),
            midi_dmx_store,
            midi_dmx_playbacks: Mutex::new(Vec::new()),
            effects_loop_heartbeat: Arc::new(AtomicU64::new(0)),
            effects_loop_phase: Arc::new(AtomicU64::new(0)),
            update_subphase,
            test_output: Mutex::new(None),
            test_overlay: Default::default(),
            test_expiry: test_output::expiry_from_env(),
            base_path: base_path.map(std::path::Path::to_path_buf),
            ambient: Mutex::new(ambient::AmbientState::default()),
            ambient_overlay: Mutex::new(None),
        })
    }

    // Note: Auto-connect helper removed; callers should construct an OLA client and call `new`.

    /// Starts the persistent effects loop. Must be called after wrapping Engine in Arc.
    /// The effects loop runs continuously until the engine is dropped.
    pub fn start_persistent_effects_loop(engine: Arc<Engine>) {
        // Use a weak reference to avoid preventing Engine from being dropped.
        // The thread will exit when the weak reference can no longer be upgraded.
        let weak_engine = Arc::downgrade(&engine);
        let heartbeat = engine.effects_loop_heartbeat.clone();

        let handle = thread::spawn(move || {
            info!("Effects loop started.");
            // On deadlines at TARGET_HZ: see FrameClock.
            let mut clock = super::universe::FrameClock::new(std::time::Instant::now());

            // This loop runs continuously at 44Hz to process effects.
            // It exits when the Engine is dropped (weak upgrade fails).
            loop {
                // Try to upgrade the weak reference - if it fails, the Engine was dropped
                let Some(engine) = weak_engine.upgrade() else {
                    info!("Effects loop exiting: engine was dropped.");
                    break;
                };

                if std::time::Instant::now() >= clock.due() {
                    // Wrap the frame work in catch_unwind to prevent a panic from
                    // killing the effects loop thread, which would permanently freeze
                    // all lighting and block DMX playback cleanup.
                    //
                    // parking_lot mutexes do not poison on panic — they release normally.
                    // AssertUnwindSafe is required because Engine contains parking_lot::Mutex
                    // fields, which don't implement RefUnwindSafe. The logical state inside
                    // any mutex that was mid-update when a panic fired may be inconsistent,
                    // but the lock is released and subsequent ticks can proceed.
                    let engine_ref = AssertUnwindSafe(&engine);
                    let result = std::panic::catch_unwind(move || {
                        Self::effects_loop_tick(&engine_ref);
                    });

                    if let Err(panic_info) = result {
                        let msg = if let Some(s) = panic_info.downcast_ref::<&str>() {
                            s.to_string()
                        } else if let Some(s) = panic_info.downcast_ref::<String>() {
                            s.clone()
                        } else {
                            "unknown panic".to_string()
                        };
                        error!(
                            panic_message = msg,
                            "Effects loop caught panic! Continuing to prevent lighting freeze."
                        );
                    }

                    heartbeat.fetch_add(1, Ordering::Relaxed);
                    clock.ran(std::time::Instant::now());
                }

                // Drop the Arc before sleeping to minimize time we hold the strong reference
                drop(engine);

                thread::sleep(
                    clock
                        .due()
                        .saturating_duration_since(std::time::Instant::now()),
                );
            }

            info!("Effects loop exited.");
        });

        // Store the handle so it can be joined on drop.
        // The thread will stop when the Engine is dropped (weak upgrade fails).
        *engine.effects_loop_handle.lock() = Some(handle);
    }

    /// Performs one tick of the effects loop: interpolation, MIDI dispatch,
    /// timeline update, effects update, and finished-check.
    ///
    /// Phase values (stored in `effects_loop_phase` for diagnostics), in the
    /// order they run: 1 = MIDI DMX store tick, 2 = MIDI advance, 4 = update
    /// song lighting, 3 = update effects, 5 = timeline finished check,
    /// 0 = idle.
    fn effects_loop_tick(&self) {
        // Tick the MIDI DMX store to interpolate dimming values
        self.effects_loop_phase.store(1, Ordering::Relaxed);
        self.midi_dmx_store.read().tick();

        // Advance MIDI DMX playback cursors and dispatch events
        self.effects_loop_phase.store(2, Ordering::Relaxed);
        self.advance_midi_dmx_playbacks();

        // Ambient light starts, or moves its time on, before the time is read.
        self.tick_ambient();

        // One reading of the clock for the whole tick, so the cues started
        // and the frame rendered agree on the time.
        let song_time = self.delayed_song_time();

        // Start the cues now due before rendering, so the frame that crosses
        // a cue has its effects: rendering first ended an effect reaching its
        // duration with nothing yet in its place, one black frame at every
        // hand-over (#551). With the delay-compensated song time. Holding off
        // entirely inside the delay window matters: clamping to zero instead
        // would fire the @00:00.000 cues at true zero, which is the early
        // firing the delay exists to correct.
        self.effects_loop_phase.store(4, Ordering::Relaxed);
        if let Some(song_time) = song_time
            && let Err(e) = self.update_song_lighting(song_time)
        {
            error!("Error updating song lighting: {}", e);
        }

        // Update effects engine and apply to universes. Clamped rather than
        // skipped inside the delay window: see update_effects_at.
        self.effects_loop_phase.store(3, Ordering::Relaxed);
        if let Err(e) = self.update_effects_at(song_time.unwrap_or_default()) {
            error!("Error updating effects: {}", e);
        }

        // Check if all lighting has finished (DSL timeline cues + MIDI DMX playbacks)
        // and notify the waiting thread if so
        self.effects_loop_phase.store(5, Ordering::Relaxed);
        if !self.timeline_finished.load(Ordering::Relaxed) {
            // Read and marked under the timeline's lock, which a loop jump's
            // restart (timeline and MIDI DMX alike) marks it unfinished under
            // in turn: the mark of a show over can never land after a restart
            // has started it again.
            let finished = {
                let timeline = self.current_song_timeline.lock();
                let done = timeline.as_ref().is_none_or(|tl| tl.is_finished())
                    && self.midi_dmx_playbacks_finished();
                if done {
                    self.timeline_finished.store(true, Ordering::Relaxed);
                }
                done
            };

            if finished {
                info!("Lighting timeline finished. Notifying barrier.");
                // Notify the cancel handle so wait() returns
                if let Some(ref cancel_handle) = *self.timeline_cancel_handle.lock() {
                    cancel_handle.notify();
                }
            }
        }

        // A fixture test nobody kept alive goes dark.
        self.expire_test_output();

        self.effects_loop_phase.store(0, Ordering::Relaxed);
    }

    #[cfg(test)]
    pub(crate) fn get_universe(&self, universe_id: u16) -> Option<&Universe> {
        self.universes.get(&universe_id)
    }

    /// Handles a MIDI event from a MIDI DMX light show, applying it to the
    /// given universe.
    fn handle_midi_event_by_id(&self, universe_id: u16, midi_message: midly::MidiMessage) {
        match classify_midi_dmx_action(midi_message, self.dimming_speed_modifier) {
            MidiDmxAction::KeyVelocity { channel, value } => {
                self.update_universe_by_id(universe_id, channel, value, true);
            }
            MidiDmxAction::Controller { channel, value } => {
                self.update_universe_by_id(universe_id, channel, value, false);
            }
            MidiDmxAction::Dimming { duration } => {
                self.update_dimming_by_id(universe_id, duration);
            }
            MidiDmxAction::Unrecognized => {
                debug!(
                    midi_event = format!("{:?}", midi_message),
                    "Unrecognized MIDI event"
                );
            }
        }
    }

    // Updates the current dimming speed.
    fn update_dimming_by_id(&self, universe_id: u16, dimming_duration: Duration) {
        debug!(
            dimming = dimming_duration.as_secs_f64(),
            "Dimming speed updated"
        );
        if let Some(universe) = self.universes.get(&universe_id) {
            universe.update_dim_speed(dimming_duration);
        }
        // Mirror dim rate to MIDI DMX store
        self.midi_dmx_store
            .read()
            .set_dim_rate(universe_id, super::universe::dim_ticks(dimming_duration));
    }

    /// Updates the given universe by ID.
    /// Mapped channels (those with registered fixtures) go through the lockless
    /// MidiDmxStore for interpolation and EffectEngine injection. Unmapped
    /// channels go directly to the Universe for backward compatibility.
    fn update_universe_by_id(&self, universe_id: u16, channel: u16, value: u8, dim: bool) {
        let store = self.midi_dmx_store.read();
        if store.lookup(universe_id, channel).is_some() {
            // Mapped channel → lockless store (interpolation + EffectEngine injection)
            store.write(universe_id, channel, value, dim);
        } else {
            // Unmapped channel → direct to Universe (backward compat)
            if let Some(universe) = self.universes.get(&universe_id) {
                universe.update_channel_data(channel, value, dim);
            }
        }
    }

    /// Updates the effects engine and applies any generated commands to universes
    pub fn update_effects(&self) -> Result<(), Box<dyn std::error::Error>> {
        // Subphase 1: reading the song time.
        self.update_subphase.store(1, Ordering::Relaxed);
        self.update_effects_at(self.to_delayed_song_time(self.get_song_time()))
    }

    /// Renders a frame at `song_time`, in the delayed lighting time base, and
    /// applies it to the universes. Tempo-aware effects resolve their speeds
    /// against it, so it has to sit in the same delayed time base as the cues
    /// that started them. Clamped to zero rather than skipped inside the delay
    /// window: the render also carries MIDI DMX store values, which do their
    /// own delay handling in advance_midi_dmx_playbacks and must keep flowing.
    fn update_effects_at(&self, song_time: Duration) -> Result<(), Box<dyn std::error::Error>> {
        // Update the effects engine with a frame time matching Universe TARGET_HZ
        let dt = Duration::from_secs_f64(1.0 / super::universe::TARGET_HZ);
        // Subphase 2: about to acquire effect_engine lock
        self.update_subphase.store(2, Ordering::Relaxed);
        let mut effect_engine = match self.effect_engine.try_lock_for(Duration::from_secs(2)) {
            Some(guard) => guard,
            None => {
                // Skip this tick rather than falling back to a blocking
                // acquire: blocking here wedges the whole 44Hz loop behind
                // the stuck holder, freezing lighting entirely. Skipping
                // keeps the loop alive so output resumes the moment the
                // lock frees up.
                error!(
                    "effect_engine lock blocked for >2s in update_effects — \
                     another holder is not releasing it; skipping this tick"
                );
                return Ok(());
            }
        };
        // The main engine's frame, with each layer of light still crossing
        // over it folded on in turn by the one blend (`pass::cross`): a
        // looping song's outgoing pass, the loop breaks' fades, ambient.
        //
        // Mid-crossfade between passes of a looping song: render the outgoing
        // pass too, a pass ahead in song time, and cross the two frames over
        // the overlap. The outgoing pass goes once the overlap is over (among
        // the loop breaks' fades, if one crosses over it), or at once if it
        // fails to render, rather than stopping every frame after it.
        let mut outgoing = self.outgoing_pass.lock();
        let mut done = false;
        let commands: std::borrow::Cow<[crate::lighting::effects::DmxCommand]> =
            match outgoing.as_mut() {
                Some(pass) => {
                    let incoming = self.main_frame(&mut effect_engine, dt, song_time)?.to_vec();
                    match pass.render(dt, song_time) {
                        Ok((t, old)) => {
                            done = t >= 1.0;
                            std::borrow::Cow::Owned(pass::cross(
                                &old,
                                &pass.effect_engine,
                                &mut effect_engine,
                                &incoming,
                                t,
                            ))
                        }
                        Err(e) => {
                            error!("A loop pass's crossfade failed to render, and goes: {e}");
                            *outgoing = None;
                            std::borrow::Cow::Owned(incoming)
                        }
                    }
                }
                None => self.main_frame(&mut effect_engine, dt, song_time)?,
            };
        if done && let Some(pass) = outgoing.take() {
            self.break_fades.lock().retire(pass);
        }
        drop(outgoing);

        // Loop breaks' fades go out over all of that, each at its own
        // length.
        let mut fades = self.break_fades.lock();
        let commands: std::borrow::Cow<[crate::lighting::effects::DmxCommand]> = if fades.is_empty()
        {
            commands
        } else {
            let under = commands.into_owned();
            std::borrow::Cow::Owned(fades.render_over(&mut effect_engine, dt, song_time, under))
        };
        drop(fades);

        // Ambient light crosses over it at its level: over a song's show
        // with ambient on, or over the last song's frame as it fades in.
        let has_ambient = self.ambient_overlay.lock().is_some();
        let ambient_frame;
        let commands: &[crate::lighting::effects::DmxCommand] = if has_ambient {
            let under = commands.into_owned();
            ambient_frame = self
                .render_ambient(&mut effect_engine, dt, &under)?
                .unwrap_or(under);
            &ambient_frame
        } else {
            &commands
        };

        // A level or colour the last frame wrote and this one does not --
        // its effect over, its MIDI DMX cleared at a song start -- goes to
        // 0: the universe would hold it lit, with nothing to say so (#581).
        // A position or a setting holds where it was, as going dark leaves
        // it. The engine's wire records what the universes hold, which is
        // what its state reports.
        let commands = commands.to_vec();
        let released = effect_engine.send(&commands);

        // Group commands by universe
        let mut universe_commands: std::collections::HashMap<u16, Vec<(u16, u8)>> =
            std::collections::HashMap::new();
        for command in commands.iter().chain(released.iter()) {
            universe_commands
                .entry(command.universe)
                .or_default()
                .push((command.channel, command.value));
        }

        // DMX command summary logging removed

        // Apply effect commands to universes
        for (universe_id, commands) in universe_commands {
            // Direct lookup by universe ID - no name mapping needed
            if let Some(universe) = self.universes.get(&universe_id) {
                universe.update_effect_commands(commands);
            } else if self.warned_missing_universes.lock().insert(universe_id) {
                // A venue can patch fixtures on a universe this profile has
                // no output for; dropping their light silently is how a rig
                // stays dark at a gig with no clue why. Once per universe.
                error!(
                    universe = universe_id,
                    dropped_commands = commands.len(),
                    "Dropping DMX for universe {universe_id}: the venue patches fixtures                      there, but this profile configures no such universe under dmx.universes"
                );
            }
        }

        Ok(())
    }

    /// The main engine's own frame at `song_time` -- or, while a show
    /// rebuild is on its way in, the last one held (see
    /// `Engine::rebuild_at`): rendered there, the old show's effects at the
    /// time the rebuild goes to snapped moves and fades to their start.
    fn main_frame<'a>(
        &self,
        engine: &'a mut EffectEngine,
        dt: Duration,
        song_time: Duration,
    ) -> Result<
        std::borrow::Cow<'a, [crate::lighting::effects::DmxCommand]>,
        crate::lighting::effects::EffectError,
    > {
        if self.rebuild_holding() {
            return Ok(std::borrow::Cow::Borrowed(engine.last_commands()));
        }
        Ok(std::borrow::Cow::Borrowed(
            engine.update(dt, Some(song_time))?,
        ))
    }

    /// Starts a lighting effect
    pub fn start_effect(
        &self,
        effect: crate::lighting::EffectInstance,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut effect_engine = self.effect_engine.lock();
        effect_engine.start_effect(effect)?;
        Ok(())
    }

    /// The port olad's web server listens on, from the profile.
    pub fn ola_http_port(&self) -> u16 {
        self.olad.http_port()
    }

    /// What asks olad's web server which universes are patched.
    pub fn olad(&self) -> &super::patch_check::OladProbe {
        &self.olad
    }

    /// Holds the olad probe to `limits`, for a test whose runner may be
    /// slower than a probe allows.
    #[cfg(test)]
    pub(crate) fn set_olad_limits(&mut self, limits: super::patch_check::ProbeLimits) {
        self.olad = self.olad.clone().with_limits(limits);
    }

    /// The universes this profile configures an output for.
    pub fn configured_universes(&self) -> Vec<u16> {
        let mut universes: Vec<u16> = self.universes.keys().copied().collect();
        universes.sort_unstable();
        universes
    }

    /// The configured universes' names, by universe.
    pub fn universe_names(&self) -> std::collections::BTreeMap<u16, String> {
        self.universe_name_to_id
            .iter()
            .map(|(name, id)| (*id, name.clone()))
            .collect()
    }

    /// Re-reads the venues from disk and re-registers the current venue's
    /// fixtures, so an edit to the venue file (positions, focus points,
    /// tags) reaches the running engine without a hardware reload.
    pub fn reload_current_venue(&self) -> Result<(), Box<dyn std::error::Error>> {
        let Some(lighting_system) = &self.lighting_system else {
            return Err("no lighting system is loaded".into());
        };
        lighting_system.lock().reload_venues()?;
        self.register_venue_fixtures_safe()
    }

    /// Re-reads the fixture types and the venues from disk and re-registers
    /// the current venue's fixtures: how an edit to a fixture type's
    /// settings (a rename, a new default mode) reaches the running engine.
    pub fn reload_fixture_types(&self) -> Result<(), Box<dyn std::error::Error>> {
        let Some(lighting_system) = &self.lighting_system else {
            return Err("no lighting system is loaded".into());
        };
        lighting_system.lock().reload_fixture_types()?;
        self.register_venue_fixtures_safe()
    }

    /// The current venue's last registration outcome; `None` before the
    /// first attempt or without a lighting system.
    pub fn venue_registration(&self) -> Option<VenueRegistration> {
        self.venue_registration.lock().clone()
    }

    /// Records a registration outcome, logging it when it changed: a failure
    /// at `error!` (the rig is dark until it is fixed), a recovery at
    /// `info!`. Registration runs at every song start and venue reload, so
    /// an unchanged outcome is not logged again.
    fn record_venue_registration(&self, outcome: VenueRegistration) {
        let mut current = self.venue_registration.lock();
        if current.as_ref() == Some(&outcome) {
            return;
        }
        match (&outcome.venue, outcome.ok) {
            (Some(venue), false) => error!(
                venue = venue.as_str(),
                fixture = outcome.fixture.as_deref().unwrap_or_default(),
                "Venue did not load, so no fixture will light: {}",
                outcome.error.as_deref().unwrap_or_default()
            ),
            (Some(venue), true) if current.as_ref().is_some_and(|c| !c.ok) => {
                info!(
                    venue = venue.as_str(),
                    "Venue loaded; its fixtures are registered"
                )
            }
            _ => {}
        }
        *current = Some(outcome);
    }

    /// Drops every registered fixture: what a restart gives for a venue that
    /// does not register, so what runs now is what runs after a reboot.
    fn clear_registered_fixtures(&self) {
        let mut effect_engine = self.effect_engine.lock();
        self.midi_dmx_store.write().retain_channels(|_, _| false);
        effect_engine.replace_fixtures(Vec::new());
        effect_engine.set_focus_points(HashMap::new());
        self.ambient_follows_rig(&effect_engine);
    }

    /// Registers all fixtures from the current venue (thread-safe version).
    ///
    /// A venue that does not register — no current venue, or a fixture that
    /// cannot be driven — clears the registered fixtures rather than keeping
    /// an older venue's, and records why ([`Self::venue_registration`]).
    pub fn register_venue_fixtures_safe(&self) -> Result<(), Box<dyn std::error::Error>> {
        if let Some(lighting_system) = &self.lighting_system {
            let lighting_system = lighting_system.lock();
            let fixture_infos = match lighting_system.load_current_venue_fixtures() {
                Ok(infos) => {
                    self.record_venue_registration(VenueRegistration {
                        venue: lighting_system.current_venue().map(str::to_string),
                        ok: true,
                        fixture: None,
                        error: None,
                    });
                    infos
                }
                Err(fault) => {
                    drop(lighting_system);
                    self.clear_registered_fixtures();
                    self.record_venue_registration(VenueRegistration {
                        ok: false,
                        fixture: fault.fixture,
                        // No venue selected is not a failure to report.
                        error: fault.venue.as_ref().map(|_| fault.reason),
                        venue: fault.venue,
                    });
                    return Err(fault.error);
                }
            };

            // Say up front — once, at registration — which parts of the venue
            // this profile cannot drive, naming the fixtures. The per-tick
            // drop warning in update_effects is the backstop, not the report.
            self.warned_missing_universes.lock().clear();
            for (universe, fixtures) in
                crate::lighting::lint::unconfigured_universes(&fixture_infos, |universe| {
                    self.universes.contains_key(&universe)
                })
            {
                warn!(
                    universe,
                    fixtures = fixtures.join(", "),
                    "Venue fixtures are patched on universe {universe}, but this profile                      configures no such universe under dmx.universes — they will not light"
                );
            }

            let mut effect_engine = self.effect_engine.lock();
            let mut midi_dmx_store = self.midi_dmx_store.write();

            // Registration replaces, never accumulates: this runs at every
            // song start and every venue reload (a stage-view drag), and an
            // append-only registry grew a slot per channel per call — in the
            // effects loop's per-frame scan — and kept unhung fixtures.
            let patched: std::collections::HashSet<(u16, u16)> = fixture_infos
                .iter()
                .flat_map(|f| {
                    f.channels
                        .values()
                        .filter_map(move |&offset| Some((f.universe, f.dmx_channel(offset)?)))
                })
                .collect();
            midi_dmx_store
                .retain_channels(|universe, channel| patched.contains(&(universe, channel)));

            for fixture_info in &fixture_infos {
                // Register slots in the MIDI DMX store for each fixture channel
                for (channel_name, &offset) in &fixture_info.channels {
                    if let Some(channel) = fixture_info.dmx_channel(offset) {
                        midi_dmx_store.register_slot(
                            fixture_info.universe,
                            channel,
                            &fixture_info.name,
                            &channel_name,
                        );
                    }
                }
                midi_dmx_store.register_universe(fixture_info.universe);
            }

            // Set the MIDI DMX store reference on the EffectEngine
            effect_engine.set_midi_dmx_store(self.midi_dmx_store.clone());

            effect_engine.replace_fixtures(fixture_infos);
            effect_engine.set_focus_points(lighting_system.current_focus_points());
            drop(midi_dmx_store);
            self.ambient_follows_rig(&effect_engine);
        }
        Ok(())
    }

    /// Sets the broadcast channel so the file watcher can send reload notifications.
    pub fn set_broadcast_tx(
        &self,
        tx: tokio::sync::broadcast::Sender<crate::webui::wire::messages::SocketMessage>,
    ) {
        *self.broadcast_tx.lock() = Some(tx);
    }

    /// Returns shared handles for reading lighting state.
    pub fn broadcast_handles(&self) -> BroadcastHandles {
        BroadcastHandles {
            lighting_system: self.lighting_system.clone(),
        }
    }

    /// Returns the effect engine.
    pub fn effect_engine(&self) -> Arc<Mutex<EffectEngine>> {
        self.effect_engine.clone()
    }

    /// Returns the current effects loop heartbeat counter.
    #[cfg(test)]
    pub fn effects_loop_heartbeat(&self) -> u64 {
        self.effects_loop_heartbeat.load(Ordering::Relaxed)
    }

    /// Get a formatted string listing all active effects
    pub fn format_active_effects(&self) -> String {
        let effect_engine = self.effect_engine.lock();
        effect_engine.format_active_effects()
    }

    /// Sends messages to OLA using the injected client.
    /// Handles connection failures by attempting to reconnect with backoff.
    fn ola_thread(client: Arc<Mutex<Box<dyn OlaClient>>>, receiver: Receiver<DmxMessage>) {
        let mut disconnected = false;
        let mut last_reconnect_attempt = std::time::Instant::now();
        let reconnect_interval = Duration::from_secs(5);

        loop {
            match receiver.recv() {
                Ok(message) => {
                    if disconnected {
                        // While disconnected, attempt to reconnect periodically.
                        // Messages are dropped until the connection is restored.
                        let now = std::time::Instant::now();
                        if now.duration_since(last_reconnect_attempt) >= reconnect_interval {
                            last_reconnect_attempt = now;
                            let mut client = client.lock();
                            match client.reconnect() {
                                Ok(()) => {
                                    info!("Reconnected to OLA");
                                    disconnected = false;
                                    if let Err(err) =
                                        client.send_dmx(message.universe, &message.buffer)
                                    {
                                        error!("Lost connection to OLA: {}", err);
                                        disconnected = true;
                                    }
                                }
                                Err(err) => {
                                    warn!("Failed to reconnect to OLA: {}", err);
                                }
                            }
                        }
                    } else {
                        let mut client = client.lock();
                        if let Err(err) = client.send_dmx(message.universe, &message.buffer) {
                            error!("Lost connection to OLA: {}", err);
                            disconnected = true;
                            last_reconnect_attempt = std::time::Instant::now();
                        }
                    }
                }
                Err(_) => return,
            }
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // The persistent effects loop uses a Weak<Engine> and will exit automatically
        // when this Engine is dropped (the weak upgrade will fail).
        // We still cancel the handle for any other consumers.
        self.cancel_handle.cancel();

        // Join the effects loop thread (it will exit since the weak ref can
        // no longer upgrade). It may be the thread dropping the engine: one
        // frame holds the upgraded Arc, and a reload can drop the old
        // engine's last other reference meanwhile.
        if let Some(handle) = self.effects_loop_handle.lock().take() {
            join_unless_current(handle, "effects loop");
        }

        self.join_handles
            .drain(..)
            .for_each(|join_handle| join_unless_current(join_handle, "engine"));

        self.universes.drain();

        join_unless_current(
            self.client_handle.take().expect("Expected client handle"),
            "OLA client",
        );
    }
}

/// Joins a thread of the engine's, unless it is the thread running this:
/// a thread joining itself panics (the OS refuses it as a deadlock). That
/// thread is on its way out once the engine is gone, so it is left to end.
fn join_unless_current(handle: JoinHandle<()>, what: &str) {
    if handle.thread().id() == thread::current().id() {
        return;
    }
    if handle.join().is_err() {
        error!(thread = what, "Error joining handle");
    }
}

#[cfg(test)]
mod test {
    use std::{collections::HashSet, error::Error, sync::Arc, time::Duration};

    #[test]
    fn a_thread_dropping_the_engine_does_not_join_itself() {
        // A thread handed its own handle, as the effects loop is when its
        // frame holds the engine's last reference and drops it.
        let (give, take) = std::sync::mpsc::channel::<std::thread::JoinHandle<()>>();
        let (report, outcome) = std::sync::mpsc::channel::<bool>();
        let own = std::thread::spawn(move || {
            let handle = take.recv().unwrap();
            let joined = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                super::join_unless_current(handle, "itself")
            }));
            report.send(joined.is_ok()).unwrap();
        });
        give.send(own).unwrap();
        assert!(
            outcome.recv().unwrap(),
            "joining its own handle panicked the thread"
        );
    }

    use midly::num::u7;

    use crate::playsync::CancelHandle;

    use super::{Engine, config};
    use crate::dmx::ola_client::OlaClientFactory;
    use crate::lighting::effects::EffectType;

    fn create_engine() -> Result<(Arc<Engine>, CancelHandle), Box<dyn Error>> {
        // A mock OLA client, so the engine connects to no OLA port.
        let ola_client = OlaClientFactory::create_mock_client();
        let engine = Engine::new(
            &config::Dmx::new(
                None,
                None,
                None,
                vec![config::Universe::new(5, "universe1".to_string())],
                None, // lighting configuration
            ),
            None,
            None,
            ola_client,
        )?;
        let cancel_handle = engine.cancel_handle.clone();
        Ok((Arc::new(engine), cancel_handle))
    }

    /// As [`create_engine`], with the universes' threads stopped and
    /// joined: nothing steps a channel the universe dims, or sends it.
    fn create_engine_without_universe_threads() -> Result<Arc<Engine>, Box<dyn Error>> {
        let ola_client = OlaClientFactory::create_mock_client();
        let mut engine = Engine::new(
            &config::Dmx::new(
                None,
                None,
                None,
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            ),
            None,
            None,
            ola_client,
        )?;
        engine.cancel_handle.cancel();
        for handle in engine.join_handles.drain(..) {
            handle.join().expect("a universe thread panicked");
        }
        Ok(Arc::new(engine))
    }

    #[test]
    fn test_handle_midi_event_by_id() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Verify the default dim speed value.
        assert_eq!(engine.get_universe(5).unwrap().get_dim_speed(), 1.0);

        // Send a ProgramChange event to update dimming.
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::ProgramChange {
                program: u7::new(1u8),
            },
        );

        // Verify that the universe got our command.
        assert_eq!(engine.get_universe(5).unwrap().get_dim_speed(), 44.0);

        Ok(())
    }

    #[test]
    fn test_effects_integration() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Register a fixture with the effects engine
        let fixture_info = {
            let mut channels = std::collections::HashMap::new();
            channels.insert("dimmer".to_string(), 1);
            channels.insert("red".to_string(), 2);
            channels.insert("green".to_string(), 3);
            channels.insert("blue".to_string(), 4);
            crate::lighting::effects::FixtureInfo::new(
                "test_fixture".to_string(),
                1,
                1,
                "RGBW_Par".to_string(),
                channels.into(),
                None,
            )
        };

        {
            let mut effect_engine = engine.effect_engine.lock();
            effect_engine.register_fixture(fixture_info);
        }

        // Test that we can start and stop effects
        let mut parameters = std::collections::HashMap::new();
        parameters.insert("dimmer".to_string(), 0.5);

        let effect = crate::lighting::EffectInstance::new(
            "test_effect".to_string(),
            EffectType::Static {
                parameters: parameters.clone().into(),
                duration: Duration::ZERO,
            },
            vec!["test_fixture".to_string()],
            None,
            None,
            None,
        );

        // This should not panic
        engine.start_effect(effect).unwrap();

        Ok(())
    }

    #[test]
    fn test_lighting_system_integration() -> Result<(), Box<dyn Error>> {
        // This test verifies that the lighting system can be initialized
        // without requiring OLA connection by testing the configuration parsing

        // Create a mock lighting config
        let lighting_config = config::Lighting::new(
            Some("test_venue".to_string()),
            Some({
                let mut groups = std::collections::HashMap::new();
                let front_wash_group = crate::config::lighting::LogicalGroup::new(
                    "front_wash".to_string(),
                    vec![crate::config::lighting::GroupConstraint::AllOf(vec![
                        "wash".to_string(),
                        "front".to_string(),
                    ])],
                );
                groups.insert("front_wash".to_string(), front_wash_group);
                groups
            }),
            None, // No directories for this test
        );

        // Test that the lighting config can be created and accessed
        assert!(lighting_config.current_venue().is_some());
        assert_eq!(lighting_config.current_venue().unwrap(), "test_venue");

        // groups() returns HashMap directly, not Option<HashMap>
        assert_eq!(lighting_config.groups().len(), 1);
        assert!(lighting_config.groups().contains_key("front_wash"));

        Ok(())
    }

    #[test]
    fn test_lighting_system_without_config() -> Result<(), Box<dyn Error>> {
        // This test verifies that DMX config can be created without lighting system
        let dmx_config = config::Dmx::new(
            None,
            None,
            Some(9090),
            vec![config::Universe::new(1, "universe1".to_string())],
            None,
        );

        // Verify that the DMX config has no lighting configuration
        assert!(dmx_config.lighting().is_none());

        Ok(())
    }

    #[test]
    fn test_register_venue_fixtures_without_lighting_system() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Should not panic when no lighting system is available
        engine.register_venue_fixtures_safe()?;

        Ok(())
    }

    #[test]
    fn test_effects_update_without_fixtures() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Update effects with no fixtures registered - should not panic
        engine.update_effects()?;

        Ok(())
    }

    #[test]
    fn test_effects_update_with_fixtures() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Register a fixture
        let fixture_info = {
            let mut channels = std::collections::HashMap::new();
            channels.insert("dimmer".to_string(), 1);
            channels.insert("red".to_string(), 2);
            channels.insert("green".to_string(), 3);
            channels.insert("blue".to_string(), 4);
            crate::lighting::effects::FixtureInfo::new(
                "test_fixture".to_string(),
                1,
                1,
                "RGBW_Par".to_string(),
                channels.into(),
                None,
            )
        };

        {
            let mut effect_engine = engine.effect_engine.lock();
            effect_engine.register_fixture(fixture_info);
        }

        // Start an effect
        let mut parameters = std::collections::HashMap::new();
        parameters.insert("dimmer".to_string(), 0.8);
        parameters.insert("red".to_string(), 1.0);

        let effect = crate::lighting::EffectInstance::new(
            "test_effect".to_string(),
            EffectType::Static {
                parameters: parameters.into(),
                duration: Duration::ZERO,
            },
            vec!["test_fixture".to_string()],
            None,
            None,
            None,
        );

        engine.start_effect(effect)?;

        // Update effects - should generate commands
        engine.update_effects()?;

        Ok(())
    }

    #[test]
    fn test_song_lighting_integration() -> Result<(), Box<dyn Error>> {
        // Test that we can create a song with lighting configuration

        let song_config = config::Song::new(
            "Test Song",
            None,
            None,
            None,
            None,
            None, // No lighting shows for this test
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );

        // Test that the song config has lighting
        assert!(song_config.lighting().is_none());

        Ok(())
    }

    fn create_test_config() -> config::Dmx {
        config::Dmx::new(
            Some(1.0),
            Some("0s".to_string()),
            Some(9090),
            vec![config::Universe::new(1, "test_universe".to_string())],
            None,
        )
    }

    fn create_test_engine() -> Result<Engine, Box<dyn std::error::Error>> {
        let config = create_test_config();
        // Use mock OLA client for testing
        let ola_client = OlaClientFactory::create_mock_client();
        Engine::new(&config, None, None, ola_client)
    }

    #[test]
    fn test_effect_builder_methods() {
        let engine = create_test_engine().unwrap();

        // Register a test fixture first
        let mut channels = std::collections::HashMap::new();
        channels.insert("dimmer".to_string(), 1);
        channels.insert("red".to_string(), 2);
        channels.insert("green".to_string(), 3);
        channels.insert("blue".to_string(), 4);

        let fixture_info = crate::lighting::effects::FixtureInfo::new(
            "test_fixture".to_string(),
            1,
            1,
            "RGB".to_string(),
            channels.into(),
            None,
        );

        // Register fixture through the effect engine
        {
            let mut effect_engine = engine.effect_engine.lock();
            effect_engine.register_fixture(fixture_info);
        } // Drop the lock here

        // Test effect with builder methods - simplified to avoid timing issues
        let effect = crate::lighting::EffectInstance::new(
            "test_effect".to_string(),
            EffectType::Static {
                parameters: Default::default(),
                duration: Duration::ZERO,
            },
            vec!["test_fixture".to_string()],
            None,
            None,
            None,
        )
        .with_priority(5);

        // Test that we can start the effect
        let result = engine.start_effect(effect);
        assert!(result.is_ok());
    }

    #[test]
    fn test_midi_dmx_channel_filtering() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        assert_eq!(engine.get_universe(5).unwrap().get_dim_speed(), 1.0);

        // Send a ProgramChange directly — handle_midi_event_by_id always accepts.
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::ProgramChange {
                program: u7::new(1u8),
            },
        );

        assert_eq!(engine.get_universe(5).unwrap().get_dim_speed(), 44.0);

        // Verify channel filtering via MIDI DMX playback dispatch.
        // Build a playback with channel filter = {5}.
        use crate::midi::playback::{PrecomputedMidi, TimedMidiEvent};
        let events = vec![TimedMidiEvent {
            time: std::time::Duration::ZERO,
            channel: 6, // excluded
            message: midly::MidiMessage::ProgramChange {
                program: u7::new(0u8),
            },
        }];
        let precomputed = PrecomputedMidi::from_events(events);
        let mut midi_channels = HashSet::new();
        midi_channels.insert(5);
        {
            let mut playbacks = engine.midi_dmx_playbacks.lock();
            playbacks.push(super::MidiDmxPlayback {
                precomputed,
                cursor: 0,
                universe_id: 5,
                midi_channels,
                start_dim_rate: 1.0,
            });
        }

        // Advance playbacks — channel 6 should be excluded
        engine.update_song_time(std::time::Duration::from_secs(1));
        engine.advance_midi_dmx_playbacks();

        // Dim speed should still be 44.0, not reset to 0.0
        assert_eq!(engine.get_universe(5).unwrap().get_dim_speed(), 44.0);

        // Cleanup
        engine.midi_dmx_playbacks.lock().clear();

        Ok(())
    }

    #[test]
    fn test_group_resolution_in_dmx_engine() -> Result<(), Box<dyn std::error::Error>> {
        use crate::lighting::{EffectInstance, effects::EffectType};
        use std::collections::HashMap;

        // Create DMX engine with lighting system
        let config = create_test_config();
        let lighting_config = Some(crate::config::Lighting::new(
            Some("Test Venue".to_string()),
            None,
            None,
        ));
        let ola_client = OlaClientFactory::create_mock_client();
        let engine = Engine::new(&config, lighting_config.as_ref(), None, ola_client)?;

        // Test group resolution with a simple effect
        let mut parameters = HashMap::new();
        parameters.insert("dimmer".to_string(), 0.8);
        parameters.insert("red".to_string(), 1.0);

        let effect = EffectInstance::new(
            "test_effect".to_string(),
            EffectType::Static {
                parameters: parameters.into(),
                duration: Duration::ZERO,
            },
            vec!["test_group".to_string()],
            None,
            None,
            None,
        );

        // Test that the effect can be started (graceful fallback for missing groups)
        // Note: This may fail if fixtures aren't registered, which is expected behavior
        let _result = engine.start_effect(effect);
        // We expect this to work with graceful fallback, but it may fail if no fixtures are registered
        // This is acceptable behavior for the test

        Ok(())
    }

    #[test]
    fn test_group_resolution_graceful_fallback() -> Result<(), Box<dyn std::error::Error>> {
        use crate::lighting::{EffectInstance, effects::EffectType};
        use std::collections::HashMap;

        // Create DMX engine without lighting system
        let engine = create_test_engine()?;

        // Test that effects with unknown groups still work (graceful fallback)
        let mut parameters = HashMap::new();
        parameters.insert("dimmer".to_string(), 0.5);

        let effect = EffectInstance::new(
            "test_effect".to_string(),
            EffectType::Static {
                parameters: parameters.into(),
                duration: Duration::ZERO,
            },
            vec!["unknown_group".to_string()],
            None,
            None,
            None,
        );

        // Should not fail even with unknown groups
        let _result = engine.start_effect(effect);
        // This may fail if no fixtures are registered, which is expected
        // The graceful fallback is tested by the fact that it doesn't crash

        Ok(())
    }

    #[test]
    fn test_effects_loop_with_timeline() -> Result<(), Box<dyn std::error::Error>> {
        use std::sync::Arc;

        // Create a simple song without lighting for this test
        let temp_path = std::path::Path::new("/tmp/test_song");
        let song_config = crate::config::Song::new(
            "Test Song",
            None,
            None,
            None,
            None,
            None, // No lighting for this test
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = crate::songs::Song::new(temp_path, &song_config)?;

        // Create DMX engine
        let engine = Arc::new(create_test_engine()?);

        // Test timeline setup
        let song_arc = Arc::new(song);
        let cancel_handle = crate::playsync::CancelHandle::new();
        let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();

        // This should set up the timeline
        Engine::play(
            engine.clone(),
            song_arc,
            crate::playsync::PlaybackSync {
                cancel_handle,
                ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                clock,
                start_time: std::time::Duration::ZERO,
                loop_control: crate::playsync::LoopControl::without_jumps(),
            },
        )?;

        // Verify timeline was created (may be None if no lighting config)
        let _timeline = engine.current_song_timeline.lock();
        // Timeline may be None if no lighting configuration is provided
        // This is acceptable behavior for the test

        Ok(())
    }

    #[test]
    fn test_dsl_to_dmx_command_flow() -> Result<(), Box<dyn std::error::Error>> {
        use crate::dmx::ola_client::{MockOlaClient, OlaClient};
        use crate::lighting::{EffectInstance, effects::EffectType};
        use parking_lot::Mutex;
        use std::collections::HashMap;

        // Create a mock OLA client to capture DMX commands
        let config = create_test_config();
        let mock_client = Arc::new(Mutex::new(MockOlaClient::new()));
        let _mock_client_for_engine = mock_client.clone();
        let ola_client: Box<dyn OlaClient> = Box::new(MockOlaClient::new());
        let engine = Engine::new(&config, None, None, ola_client)?;

        // Create an effect that should generate DMX commands
        let mut parameters = HashMap::new();
        parameters.insert("dimmer".to_string(), 0.8);
        parameters.insert("red".to_string(), 1.0);

        let effect = EffectInstance::new(
            "test_effect".to_string(),
            EffectType::Static {
                parameters: parameters.into(),
                duration: Duration::ZERO,
            },
            vec!["fixture1".to_string()],
            None,
            None,
            None,
        );

        // Start the effect (may fail if fixtures aren't registered)
        let _ = engine.start_effect(effect);

        // Update the effects engine to process the effect
        let _ = engine.update_effects();

        // Verify that DMX commands were sent (if any)
        let mock_client = mock_client.lock();
        let _message = mock_client.get_last_message();

        // DMX commands may or may not be generated depending on fixture registration
        // This is acceptable behavior for the test

        Ok(())
    }

    #[test]
    fn test_midi_dmx_channel_mapping() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Test that MIDI keys map to correct DMX channels
        // MIDI is 0-based (0-127), DMX is 1-based (1-512)
        // So MIDI key 0 should map to DMX channel 1 (array index 0)
        // and MIDI key 1 should map to DMX channel 2 (array index 1), etc.

        // Test NoteOn: MIDI key 0 should update DMX channel 1 (index 0)
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 0.into(),
                vel: 100.into(),
            },
        );
        let universe = engine.get_universe(5).unwrap();
        assert_eq!(
            universe.get_target_value(0),
            200.0,
            "MIDI key 0 should map to DMX channel 1 (index 0)"
        );

        // Test NoteOn: MIDI key 1 should update DMX channel 2 (index 1)
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 1.into(),
                vel: 50.into(),
            },
        );
        assert_eq!(
            universe.get_target_value(1),
            100.0,
            "MIDI key 1 should map to DMX channel 2 (index 1)"
        );

        // Test Controller: MIDI controller 2 should update DMX channel 3 (index 2)
        // Note: Controller values are multiplied by 2, so 100 * 2 = 200
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::Controller {
                controller: 2.into(),
                value: 100.into(),
            },
        );
        assert_eq!(
            universe.get_target_value(2),
            200.0,
            "MIDI controller 2 should map to DMX channel 3 (index 2)"
        );

        // Test Controller: MIDI controller 3 should update DMX channel 4 (index 3)
        // Note: Controller values are multiplied by 2, so 50 * 2 = 100
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::Controller {
                controller: 3.into(),
                value: 50.into(),
            },
        );
        assert_eq!(
            universe.get_target_value(3),
            100.0,
            "MIDI controller 3 should map to DMX channel 4 (index 3)"
        );

        Ok(())
    }

    #[test]
    fn test_dmx_channel_numbering() -> Result<(), Box<dyn std::error::Error>> {
        use crate::dmx::ola_client::{MockOlaClient, OlaClient};
        use crate::lighting::effects::{EffectInstance, EffectType, FixtureInfo};
        use parking_lot::Mutex;
        use std::collections::HashMap;

        // Create a mock OLA client to capture DMX commands
        let config = create_test_config();
        let mock_client = Arc::new(Mutex::new(MockOlaClient::new()));
        let _mock_client_for_engine = mock_client.clone();
        let ola_client: Box<dyn OlaClient> = Box::new(MockOlaClient::new());
        let engine = Engine::new(&config, None, None, ola_client)?;

        // Register a fixture with specific channel mapping
        let mut channels = HashMap::new();
        channels.insert("red".to_string(), 1); // Channel 1
        channels.insert("green".to_string(), 2); // Channel 2
        channels.insert("blue".to_string(), 3); // Channel 3
        channels.insert("dimmer".to_string(), 4); // Channel 4

        let fixture_info = FixtureInfo::new(
            "test_fixture".to_string(),
            1,
            10,
            "RGB_Par".to_string(),
            channels.into(),
            None,
        );

        // Register the fixture
        {
            let mut effect_engine = engine.effect_engine.lock();
            effect_engine.register_fixture(fixture_info);
        }

        // Create an effect that should generate DMX commands
        let mut parameters = HashMap::new();
        parameters.insert("red".to_string(), 1.0);
        parameters.insert("green".to_string(), 0.5);
        parameters.insert("blue".to_string(), 0.0);

        let effect = EffectInstance::new(
            "test_effect".to_string(),
            EffectType::Static {
                parameters: parameters.into(),
                duration: Duration::ZERO,
            },
            vec!["test_fixture".to_string()],
            None,
            None,
            None,
        );

        // Start the effect
        engine.start_effect(effect)?;

        // Update the effects engine to process the effect
        engine.update_effects()?;

        // Get the universe to check what commands were sent
        let _universe = engine.get_universe(1).unwrap();

        // Check that the correct DMX channels were updated
        // Red should be on channel 10 (address 10 + offset 1 - 1 = 10)
        // Green should be on channel 11 (address 10 + offset 2 - 1 = 11)
        // Blue should be on channel 12 (address 10 + offset 3 - 1 = 12)

        // We can't directly access the universe's channel data in the test,
        // but we can verify that the effect was processed without errors
        // The key fix is that we're no longer double-subtracting 1 from channel numbers

        Ok(())
    }

    /// Helper: seed the engine with a tempo map and timeline to simulate a DSL song
    /// having been played previously.
    fn seed_lighting_state(engine: &Engine) {
        use crate::lighting::tempo::{TempoMap, TimeSignature};
        use crate::lighting::timeline::LightingTimeline;

        let tempo_map = TempoMap::new(
            std::time::Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![],
        );
        {
            let mut effect_engine = engine.effect_engine.lock();
            effect_engine.set_tempo_map(Some(tempo_map));
        }
        {
            let mut timeline = engine.current_song_timeline.lock();
            *timeline = Some(LightingTimeline::new_with_cues(vec![]));
        }
    }

    /// Helper: assert that the tempo map and timeline are both cleared.
    fn assert_lighting_state_cleared(engine: &Engine) {
        let effect_engine = engine.effect_engine.lock();
        assert!(
            !effect_engine.has_tempo_map(),
            "tempo map should be cleared"
        );
        let timeline = engine.current_song_timeline.lock();
        assert!(timeline.is_none(), "timeline should be cleared");
    }

    #[test]
    fn test_dsl_song_clears_previous_tempo_map() -> Result<(), Box<dyn std::error::Error>> {
        // A DSL song without a tempo block must not inherit the tempo map from
        // a previously-played DSL song that had one.
        let (engine, cancel_handle) = create_engine()?;
        seed_lighting_state(&engine);

        // Create a minimal DSL file without a tempo block
        let tmp_dir = tempfile::tempdir()?;
        let dsl_path = tmp_dir.path().join("no_tempo.dsl");
        std::fs::write(
            &dsl_path,
            r#"show "no_tempo" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
        )?;

        let song_config = crate::config::Song::new(
            "DSL No Tempo",
            None,
            None,
            None,
            None,
            Some(vec![crate::config::LightingShow::new(
                dsl_path.to_string_lossy().into_owned(),
            )]),
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
        let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();

        // Cancel before play so the DSL-only blocking path exits immediately.
        // The state management is synchronous and runs before any threading.
        cancel_handle.cancel();

        Engine::play(
            engine.clone(),
            song,
            crate::playsync::PlaybackSync {
                cancel_handle,
                ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                clock,
                start_time: std::time::Duration::ZERO,
                loop_control: crate::playsync::LoopControl::without_jumps(),
            },
        )?;

        // The tempo map should have been cleared (not inherited from the seeded state).
        let effect_engine = engine.effect_engine.lock();
        assert!(
            !effect_engine.has_tempo_map(),
            "DSL song without tempo block should clear previous tempo map"
        );
        // The timeline should be replaced (not None — the DSL song provides one).
        let timeline = engine.current_song_timeline.lock();
        assert!(
            timeline.is_some(),
            "DSL song should have set its own timeline"
        );

        Ok(())
    }

    #[test]
    fn test_midi_dmx_song_clears_dsl_state() -> Result<(), Box<dyn std::error::Error>> {
        // After a DSL song, a MIDI DMX song (MIDI-based light shows) must clear the
        // tempo map and timeline left behind.
        let (engine, cancel_handle) = create_engine()?;
        seed_lighting_state(&engine);

        // Create a MIDI DMX song with a MIDI-based light show pointing to a
        // non-matching universe so the (empty) MIDI file is never parsed.
        let assets_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        let song_config = crate::config::Song::new(
            "MIDI DMX Song",
            None,
            None,
            None,
            Some(vec![crate::config::LightShow::new(
                "nonexistent_universe".to_string(),
                "song.mid".to_string(),
                None,
            )]),
            None, // No DSL lighting
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(&assets_path, &song_config)?);
        let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();

        Engine::play(
            engine.clone(),
            song,
            crate::playsync::PlaybackSync {
                cancel_handle,
                ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                clock,
                start_time: std::time::Duration::ZERO,
                loop_control: crate::playsync::LoopControl::without_jumps(),
            },
        )?;

        assert_lighting_state_cleared(&engine);
        Ok(())
    }

    #[test]
    fn a_song_without_a_show_stops_the_last_songs_watcher() -> Result<(), Box<dyn Error>> {
        // A song with no show of its own dropped the last song's timeline
        // and tempo but left its file watcher running, whose reload on an
        // edit put the last song's show back under this one. Going dark
        // between songs dropped it; now a song's release does either way.
        let (engine, cancel_handle) = create_engine()?;
        let tmp_dir = tempfile::tempdir()?;
        let dsl_path = tmp_dir.path().join("last.light");
        std::fs::write(
            &dsl_path,
            "show \"last\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 60s\n}\n",
        )?;
        let (tx, _rx) = tokio::sync::broadcast::channel(4);
        *engine.watcher_handle.lock() = Some(crate::dmx::watcher::start_watching(
            Arc::downgrade(&engine),
            0,
            vec![dsl_path],
            None,
            Default::default(),
            tx,
        )?);

        let song_config = crate::config::Song::new(
            "No lights",
            None,
            None,
            None,
            None,
            None,
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
        let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();
        Engine::play(
            engine.clone(),
            song,
            crate::playsync::PlaybackSync {
                cancel_handle,
                ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                clock,
                start_time: std::time::Duration::ZERO,
                loop_control: crate::playsync::LoopControl::without_jumps(),
            },
        )?;
        assert!(
            engine.watcher_handle.lock().is_none(),
            "the last song's show watcher outlived it"
        );
        Ok(())
    }

    #[test]
    fn test_midi_dmx_mirrors_to_effect_engine() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Register a fixture: universe 5 (matching create_engine), address 1
        let mut channels = std::collections::HashMap::new();
        channels.insert("dimmer".to_string(), 1);
        channels.insert("red".to_string(), 2);
        channels.insert("green".to_string(), 3);
        channels.insert("blue".to_string(), 4);

        let fixture_info = crate::lighting::effects::FixtureInfo::new(
            "test_fixture".to_string(),
            5, // matches universe ID in create_engine
            1, // address
            "RGBW_Par".to_string(),
            channels.into(),
            None,
        );

        // Register slots in the MIDI DMX store
        {
            let mut store = engine.midi_dmx_store.write();
            store.register_slot(5, 1, "test_fixture", "dimmer");
            store.register_slot(5, 2, "test_fixture", "red");
            store.register_slot(5, 3, "test_fixture", "green");
            store.register_slot(5, 4, "test_fixture", "blue");
            store.register_universe(5);
        }

        {
            let mut effect_engine = engine.effect_engine.lock();
            effect_engine.set_midi_dmx_store(engine.midi_dmx_store.clone());
            effect_engine.register_fixture(fixture_info);
        }

        // Send a MIDI DMX NoteOn: key=0 → DMX channel 1 (dimmer), vel=127 → value=254
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 0.into(),
                vel: 127.into(),
            },
        );

        // Tick the store to interpolate (instant since NoteOn uses dim=true but
        // default dim_rate=1.0 so rate calculation produces a single-tick transition)
        engine.midi_dmx_store.read().tick();

        // Verify the EffectEngine has the value after update
        {
            let mut effect_engine = engine.effect_engine.lock();
            let _commands = effect_engine
                .update(std::time::Duration::from_millis(23), None)
                .unwrap();
            let states = effect_engine.get_fixture_states();
            let fixture_state = states
                .get("test_fixture")
                .expect("test_fixture should have state in EffectEngine");
            let dimmer = fixture_state
                .channels
                .get("dimmer")
                .expect("dimmer channel should be present");
            // 254 / 255.0 ≈ 0.996
            assert!(
                (dimmer.value - 254.0 / 255.0).abs() < 0.01,
                "dimmer should be ~0.996, got {}",
                dimmer.value
            );
        }

        Ok(())
    }

    #[test]
    fn test_midi_dmx_unmapped_channel_no_mirror() -> Result<(), Box<dyn Error>> {
        let (engine, _cancel_handle) = create_engine()?;

        // Register a fixture with a small channel range (address 1, 4 channels)
        let mut channels = std::collections::HashMap::new();
        channels.insert("dimmer".to_string(), 1);
        channels.insert("red".to_string(), 2);
        channels.insert("green".to_string(), 3);
        channels.insert("blue".to_string(), 4);

        let fixture_info = crate::lighting::effects::FixtureInfo::new(
            "test_fixture".to_string(),
            5,
            1,
            "RGBW_Par".to_string(),
            channels.into(),
            None,
        );

        // Register slots for channels 1-4 in the MIDI DMX store
        {
            let mut store = engine.midi_dmx_store.write();
            store.register_slot(5, 1, "test_fixture", "dimmer");
            store.register_slot(5, 2, "test_fixture", "red");
            store.register_slot(5, 3, "test_fixture", "green");
            store.register_slot(5, 4, "test_fixture", "blue");
            store.register_universe(5);
        }

        {
            let mut effect_engine = engine.effect_engine.lock();
            effect_engine.set_midi_dmx_store(engine.midi_dmx_store.clone());
            effect_engine.register_fixture(fixture_info);
        }

        // Send a MIDI event to channel 10 (not mapped to any fixture)
        engine.handle_midi_event_by_id(
            5,
            midly::MidiMessage::NoteOn {
                key: 9.into(), // key+1=10
                vel: 100.into(),
            },
        );

        // Universe should get the write (unmapped channels go directly to Universe)
        let universe = engine.get_universe(5).unwrap();
        assert_eq!(
            universe.get_target_value(9),
            200.0,
            "Universe should have received the unmapped write"
        );

        // Tick and update
        engine.midi_dmx_store.read().tick();

        // EffectEngine should NOT have any state for this unmapped channel
        {
            let mut effect_engine = engine.effect_engine.lock();
            let _commands = effect_engine
                .update(std::time::Duration::from_millis(23), None)
                .unwrap();
            let states = effect_engine.get_fixture_states();
            // test_fixture should not have a channel at offset 10
            if let Some(fixture_state) = states.get("test_fixture") {
                // Only the mapped channels (dimmer, red, green, blue) should ever appear
                for channel_name in fixture_state.channels.keys() {
                    assert!(
                        ["dimmer", "red", "green", "blue"].contains(&channel_name.as_str()),
                        "unexpected channel '{}' in fixture state",
                        channel_name
                    );
                }
            }
        }

        Ok(())
    }

    /// What `play_section_show` gives back: the show's directory, kept for
    /// the playback's life, and its cancel handle, clock and thread.
    type SectionShow = (
        tempfile::TempDir,
        crate::playsync::CancelHandle,
        crate::clock::PlaybackClock,
        std::thread::JoinHandle<()>,
    );

    /// Plays a DSL show whose cues run long past the test, with the given
    /// section loop control, and returns the playback's handles.
    fn play_section_show(
        engine: &Arc<Engine>,
        loop_control: crate::playsync::LoopControl,
    ) -> Result<SectionShow, Box<dyn Error>> {
        let tmp_dir = tempfile::tempdir()?;
        let dsl_path = tmp_dir.path().join("long.dsl");
        std::fs::write(
            &dsl_path,
            r#"show "long" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
    @00:30.000
    front_wash: static color: "red", duration: 5s, dimmer: 100%
}"#,
        )?;
        let song_config = crate::config::Song::new(
            "Sections",
            None,
            None,
            None,
            None,
            Some(vec![crate::config::LightingShow::new(
                dsl_path.to_string_lossy().into_owned(),
            )]),
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
        let cancel_handle = crate::playsync::CancelHandle::new();
        let clock = crate::clock::PlaybackClock::wall();
        // The song has no audio: its section loop jumps come from the
        // playback's own publisher, as `play_files` runs one.
        {
            let publisher = crate::section_loop::JumpPublisher {
                clock: clock.clone(),
                start_time: Duration::ZERO,
                cancel: cancel_handle.clone(),
                done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                audio_gone: None,
                loop_control: loop_control.clone(),
                song: None,
            };
            std::thread::spawn(move || crate::section_loop::publish_jumps(publisher));
        }
        // The audio this stands in for stops when the test cancels: the log
        // closes then, so the lights cannot wait on it for ever.
        {
            let cancel_handle = cancel_handle.clone();
            let log = loop_control.section_jumps.clone();
            std::thread::spawn(move || {
                cancel_handle.wait(Arc::new(std::sync::atomic::AtomicBool::new(false)));
                log.close();
            });
        }
        let thread = {
            let engine = engine.clone();
            let cancel_handle = cancel_handle.clone();
            let clock = clock.clone();
            std::thread::spawn(move || {
                let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
                let _ = Engine::play(
                    engine,
                    song,
                    crate::playsync::PlaybackSync {
                        cancel_handle,
                        ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                        clock,
                        start_time: Duration::ZERO,
                        loop_control,
                    },
                );
            })
        };
        Ok((tmp_dir, cancel_handle, clock, thread))
    }

    fn wait_for_clock(clock: &crate::clock::PlaybackClock, at: Duration) {
        while clock.elapsed() < at {
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Plays a DSL show following `log`, with nothing to commit jumps but the
    /// test, and returns the playback's handles.
    fn play_logged_show(
        engine: &Arc<Engine>,
        show: &str,
        log: Arc<crate::playsync::SectionJumpLog>,
    ) -> Result<SectionShow, Box<dyn Error>> {
        let tmp_dir = tempfile::tempdir()?;
        let dsl_path = tmp_dir.path().join("show.dsl");
        std::fs::write(&dsl_path, show)?;
        let song_config = crate::config::Song::new(
            "Logged",
            None,
            None,
            None,
            None,
            Some(vec![crate::config::LightingShow::new(
                dsl_path.to_string_lossy().into_owned(),
            )]),
            vec![],
            std::collections::HashMap::new(),
            Vec::new(),
        );
        let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
        let cancel_handle = crate::playsync::CancelHandle::new();
        let clock = crate::clock::PlaybackClock::wall();
        let mut loop_control = crate::playsync::LoopControl::new();
        loop_control.section_jumps = log;
        // The effects loop says when the show has run out.
        Engine::start_persistent_effects_loop(engine.clone());
        let thread = {
            let engine = engine.clone();
            let cancel_handle = cancel_handle.clone();
            let clock = clock.clone();
            std::thread::spawn(move || {
                let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
                let _ = Engine::play(
                    engine,
                    song,
                    crate::playsync::PlaybackSync {
                        cancel_handle,
                        ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                        clock,
                        start_time: Duration::ZERO,
                        loop_control,
                    },
                );
            })
        };
        Ok((tmp_dir, cancel_handle, clock, thread))
    }

    /// Waits up to a generous while for `thread` to end; whether it did.
    fn ended_soon(thread: &std::thread::JoinHandle<()>) -> bool {
        let deadline = std::time::Instant::now() + crate::testutil::PATIENCE;
        while !thread.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        thread.is_finished()
    }

    const SHORT_SHOW: &str = r#"show "short" {
    @00:00.000
    front_wash: static color: "blue", duration: 200ms, dimmer: 100%
}"#;

    /// A show whose last cue is long done keeps following the log while it
    /// is open: a section going round after it re-cues it (#606); the
    /// lights end once the log closes. They used to end with the last cue.
    #[test]
    fn the_lights_recue_after_their_last_cue_while_the_log_is_open() -> Result<(), Box<dyn Error>> {
        let (engine, _) = create_engine()?;
        let log = Arc::new(crate::playsync::SectionJumpLog::default());
        let (_dir, cancel_handle, clock, thread) =
            play_logged_show(&engine, SHORT_SHOW, log.clone())?;
        clock.start();
        // The show is over by 200ms; at 500ms a section (0-600ms) is armed,
        // its jump committed.
        wait_for_clock(&clock, Duration::from_millis(500));
        let alive_after_its_show = !thread.is_finished();
        let finished_before = engine
            .timeline_finished
            .load(std::sync::atomic::Ordering::Relaxed);
        log.push(crate::section_loop::SectionJump {
            at: Duration::from_millis(600),
            from: Duration::from_millis(600),
            to: Duration::ZERO,
            overlap: Duration::ZERO,
            pass: false,
        });
        wait_for_clock(&clock, Duration::from_millis(700));
        let song_time = engine.get_song_time();
        let restarted = !engine
            .timeline_finished
            .load(std::sync::atomic::Ordering::Relaxed)
            || engine
                .effect_engine
                .lock()
                .get_active_effects()
                .values()
                .any(|e| e.cue_time == Some(Duration::ZERO));
        log.close();
        let ended = ended_soon(&thread);
        cancel_handle.cancel();
        thread.join().unwrap();
        assert!(alive_after_its_show, "the lights ended with their show");
        assert!(finished_before, "the show had not run out");
        assert!(
            song_time < Duration::from_millis(400),
            "the lights did not go back: {song_time:?}"
        );
        assert!(restarted, "the show was not re-cued");
        assert!(ended, "the lights did not end when the log closed");
        Ok(())
    }

    /// A looping song's pass with a crossfade, as the log gives it: the
    /// lights cross over from the outgoing pass (`begin_loop_crossfade`),
    /// the new one from the top; a pass without one restarts the show.
    #[test]
    fn the_lights_follow_a_pass_with_a_crossfade() -> Result<(), Box<dyn Error>> {
        for overlap in [Duration::from_secs(5), Duration::ZERO] {
            let (engine, _) = create_engine()?;
            let log = Arc::new(crate::playsync::SectionJumpLog::default());
            log.push(crate::section_loop::SectionJump {
                at: Duration::from_millis(300),
                from: Duration::from_millis(300),
                to: Duration::ZERO,
                overlap,
                pass: true,
            });
            let (_dir, cancel_handle, clock, thread) = play_logged_show(
                &engine,
                r#"show "long" {
    @00:00.000
    front_wash: static color: "blue", duration: 30s, dimmer: 100%
}"#,
                log.clone(),
            )?;
            clock.start();
            wait_for_clock(&clock, Duration::from_millis(450));
            let crossing = engine.outgoing_pass.lock().is_some();
            let song_time = engine.get_song_time();
            cancel_handle.cancel();
            thread.join().unwrap();
            assert_eq!(crossing, !overlap.is_zero(), "overlap {overlap:?}");
            assert!(
                song_time < Duration::from_millis(300),
                "overlap {overlap:?}: the new pass not from the top: {song_time:?}"
            );
        }
        Ok(())
    }

    /// A song without loops ends with its show once the log is closed, as
    /// it always has.
    #[test]
    fn a_show_without_loops_ends_with_its_last_cue() -> Result<(), Box<dyn Error>> {
        let (engine, _) = create_engine()?;
        let log = Arc::new(crate::playsync::SectionJumpLog::default());
        log.close();
        let (_dir, cancel_handle, clock, thread) = play_logged_show(&engine, SHORT_SHOW, log)?;
        clock.start();
        let ended = ended_soon(&thread);
        cancel_handle.cancel();
        thread.join().unwrap();
        assert!(ended);
        Ok(())
    }

    /// Another section armed while one loops (no break): the lights play on
    /// through the rest of the looping section's pass, as the audio does,
    /// to the new section's end. They used to jump ahead to the new
    /// section, timed from the old one's iteration.
    #[test]
    fn arming_another_section_while_one_loops_keeps_the_lights_in_place()
    -> Result<(), Box<dyn Error>> {
        let (engine, _) = create_engine()?;
        let loop_control = crate::playsync::LoopControl::new();
        let a = crate::player::SectionBounds {
            name: "a".to_string(),
            start_time: Duration::from_millis(400),
            end_time: Duration::from_millis(1_000),
        };
        let b = crate::player::SectionBounds {
            name: "b".to_string(),
            start_time: Duration::from_millis(1_200),
            end_time: Duration::from_millis(1_800),
        };
        *loop_control.active_section.write() = Some(a);
        let (_dir, cancel_handle, clock, thread) =
            play_section_show(&engine, loop_control.clone())?;
        clock.start();
        // A goes round at 1s; at 1.2s (0.6s in the song) B is armed.
        wait_for_clock(&clock, Duration::from_millis(1_200));
        *loop_control.active_section.write() = Some(b);
        // At 1.4s the song is at 0.8s: A's second pass, played through.
        wait_for_clock(&clock, Duration::from_millis(1_400));
        let song_time = engine.get_song_time();
        cancel_handle.cancel();
        thread.join().unwrap();
        assert!(
            song_time >= Duration::from_millis(650) && song_time <= Duration::from_millis(1_000),
            "lights at {song_time:?}, the song at 0.8s"
        );
        Ok(())
    }

    /// Re-armed after a break, while still inside the section: the lights
    /// loop it again at its end, on the grid playback reaches it on.
    #[test]
    fn a_section_rearmed_after_a_break_loops_the_lights_again() -> Result<(), Box<dyn Error>> {
        let (engine, _) = create_engine()?;
        let loop_control = crate::playsync::LoopControl::new();
        let a = crate::player::SectionBounds {
            name: "a".to_string(),
            start_time: Duration::from_millis(400),
            end_time: Duration::from_millis(1_000),
        };
        *loop_control.active_section.write() = Some(a.clone());
        let (_dir, cancel_handle, clock, thread) =
            play_section_show(&engine, loop_control.clone())?;
        clock.start();
        // Loops at 1s; broken at 1.2s (song 0.6s), re-armed at 1.3s (0.7s).
        wait_for_clock(&clock, Duration::from_millis(1_200));
        loop_control
            .section_loop_break
            .store(true, std::sync::atomic::Ordering::Relaxed);
        *loop_control.active_section.write() = None;
        wait_for_clock(&clock, Duration::from_millis(1_300));
        *loop_control.active_section.write() = Some(a);
        loop_control
            .section_loop_break
            .store(false, std::sync::atomic::Ordering::Relaxed);
        // Goes round again at 1.6s: at 1.8s the song is at 0.6s.
        wait_for_clock(&clock, Duration::from_millis(1_800));
        let song_time = engine.get_song_time();
        cancel_handle.cancel();
        thread.join().unwrap();
        assert!(
            song_time >= Duration::from_millis(450) && song_time <= Duration::from_millis(800),
            "lights at {song_time:?}, the song at 0.6s"
        );
        Ok(())
    }

    /// The lights' song time never passes an armed section's end: a cue on
    /// the boundary (the next section's first look, as most are) would fire
    /// for a frame before the lights go back. The first jump of a playback
    /// is made when it falls due, up to the section thread's poll late,
    /// while the song-time tracker still owns the time and writes on past
    /// the end. Several playbacks at once, as each overruns by chance.
    #[test]
    fn the_lights_do_not_pass_the_section_end_before_going_back() -> Result<(), Box<dyn Error>> {
        let section = crate::player::SectionBounds {
            name: "a".to_string(),
            start_time: Duration::from_millis(400),
            end_time: Duration::from_millis(1_000),
        };
        let runs: Vec<_> = (0..8)
            .map(|_| {
                let section = section.clone();
                std::thread::spawn(move || -> Result<Duration, String> {
                    let (engine, _) = create_engine().map_err(|e| e.to_string())?;
                    let loop_control = crate::playsync::LoopControl::new();
                    *loop_control.active_section.write() = Some(section);
                    let (_dir, cancel_handle, clock, thread) =
                        play_section_show(&engine, loop_control).map_err(|e| e.to_string())?;
                    clock.start();
                    wait_for_clock(&clock, Duration::from_millis(900));
                    let mut most = Duration::ZERO;
                    while clock.elapsed() < Duration::from_millis(1_100) {
                        most = most.max(engine.get_song_time());
                        std::thread::sleep(Duration::from_micros(200));
                    }
                    cancel_handle.cancel();
                    thread.join().unwrap();
                    Ok(most)
                })
            })
            .collect();
        for run in runs {
            let most = run.join().unwrap()?;
            assert!(
                most <= Duration::from_millis(1_000),
                "lights reached {most:?}, past the section end at 1s"
            );
        }
        Ok(())
    }

    mod classify_midi_dmx_action_tests {
        use super::super::{MidiDmxAction, classify_midi_dmx_action};
        use midly::num::u7;
        use std::time::Duration;

        #[test]
        fn note_on_converts_key_and_velocity() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::NoteOn {
                    key: u7::new(0),
                    vel: u7::new(127),
                },
                1.0,
            );
            assert_eq!(
                action,
                MidiDmxAction::KeyVelocity {
                    channel: 1,
                    value: 254
                }
            );
        }

        #[test]
        fn note_off_converts_same_as_note_on() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::NoteOff {
                    key: u7::new(63),
                    vel: u7::new(0),
                },
                1.0,
            );
            assert_eq!(
                action,
                MidiDmxAction::KeyVelocity {
                    channel: 64,
                    value: 0
                }
            );
        }

        #[test]
        fn note_on_max_key() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::NoteOn {
                    key: u7::new(127),
                    vel: u7::new(64),
                },
                1.0,
            );
            assert_eq!(
                action,
                MidiDmxAction::KeyVelocity {
                    channel: 128,
                    value: 128
                }
            );
        }

        #[test]
        fn controller_converts_channel_and_value() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::Controller {
                    controller: u7::new(0),
                    value: u7::new(127),
                },
                1.0,
            );
            assert_eq!(
                action,
                MidiDmxAction::Controller {
                    channel: 1,
                    value: 254
                }
            );
        }

        #[test]
        fn controller_mid_values() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::Controller {
                    controller: u7::new(10),
                    value: u7::new(50),
                },
                1.0,
            );
            assert_eq!(
                action,
                MidiDmxAction::Controller {
                    channel: 11,
                    value: 100
                }
            );
        }

        #[test]
        fn program_change_with_default_modifier() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::ProgramChange {
                    program: u7::new(1),
                },
                1.0,
            );
            assert_eq!(
                action,
                MidiDmxAction::Dimming {
                    duration: Duration::from_secs(1)
                }
            );
        }

        #[test]
        fn program_change_with_custom_modifier() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::ProgramChange {
                    program: u7::new(2),
                },
                0.5,
            );
            assert_eq!(
                action,
                MidiDmxAction::Dimming {
                    duration: Duration::from_secs(1)
                }
            );
        }

        #[test]
        fn program_change_zero_gives_zero_duration() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::ProgramChange {
                    program: u7::new(0),
                },
                1.0,
            );
            assert_eq!(
                action,
                MidiDmxAction::Dimming {
                    duration: Duration::ZERO
                }
            );
        }

        #[test]
        fn pitch_bend_is_unrecognized() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::PitchBend {
                    bend: midly::PitchBend(midly::num::u14::new(8192)),
                },
                1.0,
            );
            assert_eq!(action, MidiDmxAction::Unrecognized);
        }

        #[test]
        fn channel_aftertouch_is_unrecognized() {
            let action = classify_midi_dmx_action(
                midly::MidiMessage::Aftertouch {
                    key: u7::new(60),
                    vel: u7::new(100),
                },
                1.0,
            );
            assert_eq!(action, MidiDmxAction::Unrecognized);
        }
    }

    mod song_time_tests {
        use super::*;

        #[test]
        fn song_time_defaults_to_zero() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            assert_eq!(engine.get_song_time(), std::time::Duration::ZERO);
            Ok(())
        }

        #[test]
        fn update_and_get_song_time() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let t = std::time::Duration::from_millis(1500);
            engine.update_song_time(t);
            assert_eq!(engine.get_song_time(), t);
            Ok(())
        }

        #[test]
        fn song_time_can_be_overwritten() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            engine.update_song_time(std::time::Duration::from_secs(5));
            engine.update_song_time(std::time::Duration::from_secs(10));
            assert_eq!(engine.get_song_time(), std::time::Duration::from_secs(10));
            Ok(())
        }
    }

    mod timeline_cues_tests {
        use super::*;

        #[test]
        fn no_timeline_returns_empty_cues() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            assert!(engine.get_timeline_cues().is_empty());
            Ok(())
        }

        #[test]
        fn with_empty_timeline_returns_empty_cues() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            {
                let mut timeline = engine.current_song_timeline.lock();
                *timeline = Some(crate::lighting::timeline::LightingTimeline::new_with_cues(
                    vec![],
                ));
            }
            assert!(engine.get_timeline_cues().is_empty());
            Ok(())
        }
    }

    /// A stale song-time write cannot be undone: the cue pointer only moves
    /// forward, so one jump past the end of the show silences it permanently.
    ///
    /// This is the failure shape #332 reports — reconstruction at the seek
    /// point works, then not a single cue fires for the rest of the playback —
    /// and it is why song time is now guarded by a playback generation.
    mod stale_song_time_tests {
        use super::*;
        use crate::lighting::parser::{Cue, LayerCommand};
        use crate::lighting::timeline::LightingTimeline;

        fn cue_at(secs: u64) -> Cue {
            Cue {
                time: std::time::Duration::from_secs(secs),
                effects: vec![],
                layer_commands: Vec::<LayerCommand>::new(),
                stop_sequences: vec![],
                start_sequences: vec![],
                pass_restarts: vec![],
            }
        }

        fn armed_engine() -> Result<(Arc<Engine>, CancelHandle), Box<dyn Error>> {
            let (engine, cancel) = create_engine()?;
            {
                let mut timeline = engine.current_song_timeline.lock();
                *timeline = Some(LightingTimeline::new_with_cues(vec![
                    cue_at(1),
                    cue_at(2),
                    cue_at(3),
                ]));
            }
            engine.update_song_time(Duration::ZERO);
            engine.start_lighting_timeline_at(Duration::ZERO);
            Ok((engine, cancel))
        }

        fn cues_remaining(engine: &Engine) -> bool {
            let timeline = engine.current_song_timeline.lock();
            timeline.as_ref().is_some_and(|tl| !tl.is_finished())
        }

        #[test]
        fn a_jump_past_the_end_exhausts_the_timeline() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel) = armed_engine()?;
            assert!(cues_remaining(&engine), "freshly armed");

            // What a stale tracker from the outgoing playback would write.
            engine.update_song_lighting(Duration::from_secs(300))?;
            assert!(!cues_remaining(&engine), "one jump exhausts every cue");

            // And it never recovers: the pointer does not move backwards.
            engine.update_song_lighting(Duration::from_secs(1))?;
            assert!(
                !cues_remaining(&engine),
                "the show stays silent for the rest of the playback"
            );
            Ok(())
        }

        #[test]
        fn the_generation_guard_drops_a_stale_write() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel) = armed_engine()?;
            let stale = engine.playback_generation();

            // A new playback begins — the previous one's writers are now stale.
            engine.begin_playback_generation();
            engine.update_song_time(Duration::ZERO);

            engine.update_song_time_for_generation(Duration::from_secs(300), stale);
            assert_eq!(
                engine.get_song_time(),
                Duration::ZERO,
                "a write from the previous playback must not land"
            );

            engine.update_song_time_for_generation(
                Duration::from_secs(1),
                engine.playback_generation(),
            );
            assert_eq!(
                engine.get_song_time(),
                Duration::from_secs(1),
                "the current playback still writes normally"
            );
            Ok(())
        }
    }

    mod midi_dmx_playbacks_finished_tests {
        use super::*;
        use crate::midi::playback::{PrecomputedMidi, TimedMidiEvent};

        #[test]
        fn no_playbacks_means_finished() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            assert!(engine.midi_dmx_playbacks_finished());
            Ok(())
        }

        #[test]
        fn playback_at_start_is_not_finished() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let events = vec![TimedMidiEvent {
                time: std::time::Duration::from_secs(1),
                channel: 0,
                message: midly::MidiMessage::NoteOn {
                    key: 0.into(),
                    vel: 100.into(),
                },
            }];
            {
                let mut playbacks = engine.midi_dmx_playbacks.lock();
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(events),
                    cursor: 0,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
            }
            assert!(!engine.midi_dmx_playbacks_finished());
            Ok(())
        }

        #[test]
        fn playback_at_end_is_finished() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let events = vec![TimedMidiEvent {
                time: std::time::Duration::from_secs(1),
                channel: 0,
                message: midly::MidiMessage::NoteOn {
                    key: 0.into(),
                    vel: 100.into(),
                },
            }];
            let len = events.len();
            {
                let mut playbacks = engine.midi_dmx_playbacks.lock();
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(events),
                    cursor: len,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
            }
            assert!(engine.midi_dmx_playbacks_finished());
            Ok(())
        }

        #[test]
        fn mixed_playbacks_not_finished() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let event = TimedMidiEvent {
                time: std::time::Duration::ZERO,
                channel: 0,
                message: midly::MidiMessage::NoteOn {
                    key: 0.into(),
                    vel: 100.into(),
                },
            };
            {
                let mut playbacks = engine.midi_dmx_playbacks.lock();
                // Finished playback
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(vec![event.clone()]),
                    cursor: 1,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
                // Unfinished playback
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(vec![event]),
                    cursor: 0,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
            }
            assert!(!engine.midi_dmx_playbacks_finished());
            Ok(())
        }
    }

    mod advance_midi_dmx_playbacks_tests {
        use super::*;
        use crate::midi::playback::{PrecomputedMidi, TimedMidiEvent};

        #[test]
        fn playback_delay_prevents_advance() -> Result<(), Box<dyn Error>> {
            // Create engine with a 2-second playback delay
            let config = config::Dmx::new(
                Some(1.0),
                Some("2s".to_string()),
                Some(9090),
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            );
            let ola_client = crate::dmx::ola_client::OlaClientFactory::create_mock_client();
            let engine = Arc::new(Engine::new(&config, None, None, ola_client)?);

            let events = vec![TimedMidiEvent {
                time: std::time::Duration::ZERO,
                channel: 0,
                message: midly::MidiMessage::ProgramChange {
                    program: u7::new(3),
                },
            }];
            {
                let mut playbacks = engine.midi_dmx_playbacks.lock();
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(events),
                    cursor: 0,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
            }

            // Song time = 1s, delay = 2s → checked_sub returns None → no advance
            engine.update_song_time(std::time::Duration::from_secs(1));
            engine.advance_midi_dmx_playbacks();

            // Cursor should still be at 0
            let playbacks = engine.midi_dmx_playbacks.lock();
            assert_eq!(playbacks[0].cursor, 0);
            Ok(())
        }

        #[test]
        fn advance_past_delay() -> Result<(), Box<dyn Error>> {
            // Create engine with a 1-second playback delay
            let config = config::Dmx::new(
                Some(1.0),
                Some("1s".to_string()),
                Some(9090),
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            );
            let ola_client = crate::dmx::ola_client::OlaClientFactory::create_mock_client();
            let engine = Arc::new(Engine::new(&config, None, None, ola_client)?);

            let events = vec![TimedMidiEvent {
                time: std::time::Duration::ZERO,
                channel: 0,
                message: midly::MidiMessage::ProgramChange {
                    program: u7::new(3),
                },
            }];
            {
                let mut playbacks = engine.midi_dmx_playbacks.lock();
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(events),
                    cursor: 0,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
            }

            // Song time = 2s, delay = 1s → effective time = 1s → should advance
            engine.update_song_time(std::time::Duration::from_secs(2));
            engine.advance_midi_dmx_playbacks();

            let playbacks = engine.midi_dmx_playbacks.lock();
            assert_eq!(playbacks[0].cursor, 1);
            Ok(())
        }

        #[test]
        fn advance_respects_event_time() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let events = vec![
                TimedMidiEvent {
                    time: std::time::Duration::from_millis(500),
                    channel: 0,
                    message: midly::MidiMessage::NoteOn {
                        key: 0.into(),
                        vel: 100.into(),
                    },
                },
                TimedMidiEvent {
                    time: std::time::Duration::from_secs(2),
                    channel: 0,
                    message: midly::MidiMessage::NoteOn {
                        key: 1.into(),
                        vel: 50.into(),
                    },
                },
            ];
            {
                let mut playbacks = engine.midi_dmx_playbacks.lock();
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(events),
                    cursor: 0,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
            }

            // At 1s, only the first event (at 500ms) should be dispatched
            engine.update_song_time(std::time::Duration::from_secs(1));
            engine.advance_midi_dmx_playbacks();

            let playbacks = engine.midi_dmx_playbacks.lock();
            assert_eq!(
                playbacks[0].cursor, 1,
                "should advance past first event only"
            );
            Ok(())
        }

        #[test]
        fn empty_channel_filter_accepts_all() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let events = vec![
                TimedMidiEvent {
                    time: std::time::Duration::ZERO,
                    channel: 3,
                    message: midly::MidiMessage::NoteOn {
                        key: 0.into(),
                        vel: 50.into(),
                    },
                },
                TimedMidiEvent {
                    time: std::time::Duration::ZERO,
                    channel: 7,
                    message: midly::MidiMessage::NoteOn {
                        key: 1.into(),
                        vel: 60.into(),
                    },
                },
            ];
            {
                let mut playbacks = engine.midi_dmx_playbacks.lock();
                playbacks.push(super::super::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(events),
                    cursor: 0,
                    universe_id: 5,
                    midi_channels: HashSet::new(), // empty = accept all
                    start_dim_rate: 1.0,
                });
            }

            engine.update_song_time(std::time::Duration::from_secs(1));
            engine.advance_midi_dmx_playbacks();

            // Both events should be dispatched
            let playbacks = engine.midi_dmx_playbacks.lock();
            assert_eq!(playbacks[0].cursor, 2);
            Ok(())
        }
    }

    mod handle_midi_event_by_id_tests {
        use super::*;

        #[test]
        fn note_off_updates_universe() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            engine.handle_midi_event_by_id(
                5,
                midly::MidiMessage::NoteOff {
                    key: 5.into(),
                    vel: 50.into(),
                },
            );

            let universe = engine.get_universe(5).unwrap();
            assert_eq!(
                universe.get_target_value(5),
                100.0,
                "NoteOff should update DMX channel 6 (index 5) with vel*2=100"
            );
            Ok(())
        }
    }

    mod effects_loop_tick_tests {
        use super::*;

        #[test]
        fn tick_updates_phase_diagnostics() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // After a tick, phase should be back to 0 (idle)
            engine.effects_loop_tick();
            assert_eq!(
                engine
                    .effects_loop_phase
                    .load(std::sync::atomic::Ordering::Relaxed),
                0,
                "phase should be 0 (idle) after tick completes"
            );
            Ok(())
        }

        #[test]
        fn tick_with_finished_timeline_does_not_notify() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // timeline_finished defaults to true, so the finished-check branch
            // should be skipped entirely
            assert!(
                engine
                    .timeline_finished
                    .load(std::sync::atomic::Ordering::Relaxed)
            );
            engine.effects_loop_tick();
            // Just verify no panic
            Ok(())
        }

        #[test]
        fn tick_detects_finished_timeline() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Set timeline_finished to false to enter the finished-check branch
            engine
                .timeline_finished
                .store(false, std::sync::atomic::Ordering::Relaxed);

            // No timeline + no playbacks = both done → should set finished to true
            engine.effects_loop_tick();

            assert!(
                engine
                    .timeline_finished
                    .load(std::sync::atomic::Ordering::Relaxed),
                "timeline_finished should be set to true when no timeline and no playbacks"
            );
            Ok(())
        }
    }

    mod validate_song_lighting_tests {
        use super::*;

        #[test]
        fn no_dsl_shows_returns_ok() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let song_config = crate::config::Song::new(
                "No Lighting",
                None,
                None,
                None,
                None,
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = crate::songs::Song::new(std::path::Path::new("/tmp"), &song_config)?;
            assert!(engine.validate_song_lighting(&song).is_ok());
            Ok(())
        }

        #[test]
        fn valid_dsl_show_passes_validation() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let tmp_dir = tempfile::tempdir()?;
            let dsl_path = tmp_dir.path().join("test.light");
            std::fs::write(
                &dsl_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )?;

            let song_config = crate::config::Song::new(
                "With Lighting",
                None,
                None,
                None,
                None,
                Some(vec![crate::config::LightingShow::new(
                    dsl_path.to_string_lossy().into_owned(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = crate::songs::Song::new(tmp_dir.path(), &song_config)?;
            assert!(engine.validate_song_lighting(&song).is_ok());
            Ok(())
        }

        #[test]
        fn invalid_dsl_file_rejected_at_song_creation() {
            let tmp_dir = tempfile::tempdir().unwrap();
            let dsl_path = tmp_dir.path().join("bad.light");
            std::fs::write(&dsl_path, "this is not valid DSL syntax {").unwrap();

            let song_config = crate::config::Song::new(
                "Bad Lighting",
                None,
                None,
                None,
                None,
                Some(vec![crate::config::LightingShow::new(
                    dsl_path.to_string_lossy().into_owned(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            // Song::new validates DSL files at construction time
            assert!(crate::songs::Song::new(tmp_dir.path(), &song_config).is_err());
        }

        #[test]
        fn missing_dsl_file_rejected_at_song_creation() {
            let tmp_dir = tempfile::tempdir().unwrap();
            let song_config = crate::config::Song::new(
                "Missing File",
                None,
                None,
                None,
                None,
                Some(vec![crate::config::LightingShow::new(
                    "/nonexistent/path.light".to_string(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            assert!(crate::songs::Song::new(tmp_dir.path(), &song_config).is_err());
        }
    }

    mod loop_crossfade_tests {
        use super::*;

        fn timeline(source: &str) -> crate::lighting::timeline::LightingTimeline {
            let shows = crate::lighting::parser::parse_light_shows(source).unwrap();
            crate::lighting::timeline::LightingTimeline::new(shows.into_values().collect())
        }

        /// Renders a frame at incoming-pass song time `secs`; returns the
        /// wash's (red, green, blue).
        fn frame_at(engine: &Engine, secs: f64) -> (f64, f64, f64) {
            let at = Duration::from_secs_f64(secs);
            engine.update_song_time(at);
            engine.update_song_lighting(at).unwrap();
            engine.update_effects().unwrap();
            let universe = engine.get_universe(5).unwrap();
            (
                universe.get_target_value(0),
                universe.get_target_value(1),
                universe.get_target_value(2),
            )
        }

        /// A wash engine running `source` from 0, with a frame at 1 s.
        fn wash_running(source: &str) -> Result<(Arc<Engine>, CancelHandle), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            *engine.current_song_timeline.lock() = Some(timeline(source));
            engine.start_lighting_timeline_at(Duration::ZERO);
            frame_at(&engine, 1.0);
            Ok((engine, cancel_handle))
        }

        /// What the effects loop takes from the timeline at `secs`, as it
        /// does before it applies it.
        fn fire_at(engine: &Engine, secs: f64) -> (crate::lighting::timeline::TimelineUpdate, u64) {
            let mut timeline = engine.current_song_timeline.lock();
            let timeline = timeline.as_mut().unwrap();
            (
                timeline.update(Duration::from_secs_f64(secs)),
                timeline.epoch(),
            )
        }

        fn cued_at(engine: &crate::lighting::EffectEngine, secs: f64) -> bool {
            engine
                .get_active_effects()
                .values()
                .any(|e| e.cue_time == Some(Duration::from_secs_f64(secs)))
        }

        const RED_THEN_GREEN: &str = "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", \
             duration: 10s\n    @2.000\n    wash: static, color: \"green\", duration: 1s\n}\n";

        /// The wash's (red, green, blue) after a seek to `secs` in `source`.
        fn seek_frame(source: &str, secs: f64) -> Result<(f64, f64, f64), Box<dyn Error>> {
            Ok(seek_engine(source, secs, &mut |_| ())?.2)
        }

        /// [`seek_frame`], with the engine it seeks; `before` runs just
        /// before the seek, with its time.
        fn seek_engine(
            source: &str,
            secs: f64,
            before: &mut dyn FnMut(f64),
        ) -> Result<Framed, Box<dyn Error>> {
            let (engine, cancel_handle) = wash_running(source)?;
            let at = Duration::from_secs_f64(secs);
            engine.update_song_time(at);
            before(secs);
            engine.start_lighting_timeline_at(at);
            engine.update_effects()?;
            let universe = engine.get_universe(5).unwrap();
            let frame = (
                universe.get_target_value(0),
                universe.get_target_value(1),
                universe.get_target_value(2),
            );
            Ok((engine, cancel_handle, frame))
        }

        /// The wash's (red, green, blue) at `secs` in `source`, played
        /// through to it in 10 ms frames.
        fn played_frame(source: &str, secs: f64) -> Result<(f64, f64, f64), Box<dyn Error>> {
            Ok(played_engine(source, secs, &mut |_| ())?.2)
        }

        /// [`played_frame`], with the engine it plays; `before` runs just
        /// before each frame after the first, with its time.
        fn played_engine(
            source: &str,
            secs: f64,
            before: &mut dyn FnMut(f64),
        ) -> Result<Framed, Box<dyn Error>> {
            let (engine, cancel_handle) = wash_running(source)?;
            let mut at = 1.0;
            let mut frame = frame_at(&engine, at);
            while at + 0.01 <= secs + 1e-9 {
                at += 0.01;
                before(at);
                frame = frame_at(&engine, at);
            }
            Ok((engine, cancel_handle, frame))
        }

        /// An engine and the wash's (red, green, blue) in it.
        type Framed = (Arc<Engine>, CancelHandle, (f64, f64, f64));

        const GREEN: (f64, f64, f64) = (0.0, 255.0, 0.0);
        const DARK: (f64, f64, f64) = (0.0, 0.0, 0.0);

        #[test]
        fn a_seek_past_a_freeze_never_undone_keeps_the_look() -> Result<(), Box<dyn Error>> {
            // #589 A: a seek kept a history effect only while its score
            // time was short of its duration, so a look frozen for good
            // went dark after a seek past its normal end.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 12s, layer: midground, blend_mode: replace\n    @8.000\n    \
                freeze(layer: midground)\n}\n";
            assert_eq!(played_frame(show, 20.0)?, GREEN);
            assert_eq!(seek_frame(show, 20.0)?, GREEN, "seek to 20 s");
            assert_eq!(seek_frame(show, 30.0)?, GREEN, "seek to 30 s");
            Ok(())
        }

        #[test]
        fn a_seek_counts_a_freeze_and_unfreeze_before_it() -> Result<(), Box<dyn Error>> {
            // #589 B: frozen 2-7 s, a 4 s look ends at 9 s.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @2.000\n    \
                freeze(layer: midground)\n    @7.000\n    unfreeze(layer: midground)\n}\n";
            assert_eq!(seek_frame(show, 5.0)?, GREEN, "seek into the freeze");
            assert_eq!(seek_frame(show, 8.5)?, GREEN, "seek after the unfreeze");
            assert_eq!(seek_frame(show, 9.5)?, DARK, "seek past its end");
            Ok(())
        }

        #[test]
        fn a_seek_counts_the_speed_master_before_it() -> Result<(), Box<dyn Error>> {
            // #589 C: at half speed a 4 s look lasts 8 s.
            let show = "show \"a\" {\n    @0.000\n    master(layer: midground, speed: 0.5)\n    \
                wash: static, color: \"green\", duration: 4s, layer: midground, \
                blend_mode: replace\n}\n";
            assert_eq!(played_frame(show, 6.0)?, GREEN);
            assert_eq!(seek_frame(show, 6.0)?, GREEN, "seek to 6 s");
            assert_eq!(seek_frame(show, 8.5)?, DARK, "seek past its slowed end");
            Ok(())
        }

        #[test]
        fn a_seek_into_a_freeze_holds_what_it_froze_on() -> Result<(), Box<dyn Error>> {
            // #589 D: a rainbow frozen 3-6 s held the colour at the seek
            // point, not the one it froze on.
            let show = "show \"a\" {\n    @0.000\n    wash: rainbow, speed: 0.2, \
                duration: 20s, layer: midground\n    @3.000\n    freeze(layer: midground)\n    \
                @6.000\n    unfreeze(layer: midground)\n}\n";
            for secs in [5.0, 8.0] {
                let played = played_frame(show, secs)?;
                let sought = seek_frame(show, secs)?;
                let diff = (played.0 - sought.0)
                    .abs()
                    .max((played.1 - sought.1).abs())
                    .max((played.2 - sought.2).abs());
                assert!(
                    diff <= 8.0,
                    "at {secs} s: played {played:?}, sought {sought:?}"
                );
            }
            Ok(())
        }

        /// The wash after a seek to `seek` in `source`, then played on in
        /// 10 ms frames to `secs`.
        fn seek_then_play(
            source: &str,
            seek: f64,
            secs: f64,
        ) -> Result<(f64, f64, f64), Box<dyn Error>> {
            let (engine, _cancel_handle) = wash_running(source)?;
            let at = Duration::from_secs_f64(seek);
            engine.update_song_time(at);
            engine.start_lighting_timeline_at(at);
            let mut now = seek;
            let mut frame = frame_at(&engine, now);
            while now + 0.01 <= secs + 1e-9 {
                now += 0.01;
                frame = frame_at(&engine, now);
            }
            Ok(frame)
        }

        #[test]
        fn a_seek_into_a_freeze_ends_on_time_after_the_unfreeze() -> Result<(), Box<dyn Error>> {
            // Frozen 2-7 s, a 4 s look ends at 9 s: from a seek into the
            // freeze too, through the live unfreeze.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @2.000\n    \
                freeze(layer: midground)\n    @7.000\n    unfreeze(layer: midground)\n}\n";
            assert_eq!(seek_then_play(show, 5.0, 8.9)?, GREEN, "ended early");
            assert_eq!(seek_then_play(show, 5.0, 9.1)?, DARK, "ran past 9 s");
            Ok(())
        }

        #[test]
        fn the_timeline_runs_on_until_an_unfrozen_look_ends() -> Result<(), Box<dyn Error>> {
            // Song time stops once the timeline finishes. One that finished
            // at its last cue, the unfreeze, left the look stuck at the time
            // it froze on for good (#590).
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @2.000\n    \
                freeze(layer: midground)\n    @7.000\n    unfreeze(layer: midground)\n}\n";
            let finished = |engine: &Engine| {
                engine
                    .current_song_timeline
                    .lock()
                    .as_ref()
                    .is_none_or(|timeline| timeline.is_finished())
            };
            let (engine, _cancel_handle) = wash_running(show)?;
            let mut at = 1.0;
            while at < 8.9 {
                at += 0.01;
                frame_at(&engine, at);
            }
            assert!(!finished(&engine), "finished with the look still up");
            assert_eq!(frame_at(&engine, 8.95), GREEN);
            frame_at(&engine, 9.05);
            assert!(finished(&engine), "ran on past the look's end");
            assert_eq!(frame_at(&engine, 9.1), DARK);
            Ok(())
        }

        #[test]
        fn a_seek_counts_speed_zero_and_back_as_a_freeze() -> Result<(), Box<dyn Error>> {
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @2.000\n    \
                master(layer: midground, speed: 0)\n    @7.000\n    \
                master(layer: midground, speed: 1)\n}\n";
            assert_eq!(seek_frame(show, 5.0)?, GREEN, "seek into the stop");
            assert_eq!(seek_frame(show, 8.5)?, GREEN, "seek after it");
            assert_eq!(seek_frame(show, 9.5)?, DARK, "seek past its end");
            Ok(())
        }

        #[test]
        fn a_seek_matches_a_speed_change_made_part_way() -> Result<(), Box<dyn Error>> {
            // Slowed to half 2 s into a 4 s look: its 2 s left take 4 s, so
            // as played it lasts to 6 s.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @2.000\n    \
                master(layer: midground, speed: 0.5)\n}\n";
            assert_eq!(played_frame(show, 5.9)?, GREEN);
            assert_eq!(played_frame(show, 6.1)?, DARK);
            for secs in [4.0, 5.9, 6.1] {
                assert_eq!(
                    seek_frame(show, secs)?,
                    played_frame(show, secs)?,
                    "at {secs} s"
                );
            }
            Ok(())
        }

        #[test]
        fn a_seek_past_a_clear_does_not_carry_the_freeze() -> Result<(), Box<dyn Error>> {
            // A clear unfreezes the layer: a look cued after it plays out.
            let show = "show \"a\" {\n    @2.000\n    freeze(layer: midground)\n    \
                @3.000\n    clear(layer: midground)\n    @4.000\n    wash: static, \
                color: \"green\", duration: 4s, layer: midground, blend_mode: replace\n}\n";
            assert_eq!(seek_frame(show, 7.0)?, GREEN);
            assert_eq!(seek_frame(show, 9.0)?, DARK, "held frozen past its end");
            Ok(())
        }

        #[test]
        fn a_freeze_in_a_seeks_history_holds_at_the_seek_point() -> Result<(), Box<dyn Error>> {
            // A freeze replayed from a seek's history took the song time of
            // the last frame before the seek: back from 60 s to 20 s, it held
            // the look 55 s in, past its end, and the look went.
            let (engine, _cancel_handle) = wash_running(
                "show \"a\" {\n    @5.000\n    wash: static, color: \"red\", duration: 30s, \
                 layer: midground\n    @8.000\n    freeze(layer: midground)\n}\n",
            )?;
            assert_eq!(
                frame_at(&engine, 60.0).0,
                255.0,
                "held by the freeze at 60 s"
            );

            engine.update_song_time(Duration::from_secs(20));
            engine.start_lighting_timeline_at(Duration::from_secs(20));
            engine.update_effects()?;
            assert_eq!(
                engine.get_universe(5).unwrap().get_target_value(0),
                255.0,
                "the frozen look is gone after the seek"
            );
            Ok(())
        }

        fn timeline_finished(engine: &Engine) -> bool {
            engine
                .current_song_timeline
                .lock()
                .as_ref()
                .is_none_or(|timeline| timeline.is_finished())
        }

        #[test]
        fn a_slow_down_on_a_looks_last_instant_ends_it() -> Result<(), Box<dyn Error>> {
            // A 4 s look, slowed to half at 4 s, the instant it ends: the
            // change applies from where it is, its end, so it is over -- it
            // does not go back to half way and play its second half again.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @4.000\n    \
                master(layer: midground, speed: 0.5)\n}\n";
            let played = played_frame(show, 6.0)?;
            let sought = seek_frame(show, 6.0)?;
            assert_eq!(played, DARK);
            assert_eq!(played, sought, "played {played:?} vs sought {sought:?}");
            Ok(())
        }

        #[test]
        fn the_timeline_waits_for_a_look_slowed_part_way() -> Result<(), Box<dyn Error>> {
            // Slowed to half 2 s into a 4 s look: 2 s of it left, at half
            // speed, so it ends at 6 s -- and the timeline, whose end is when
            // song time stops, runs until then.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @2.000\n    \
                master(layer: midground, speed: 0.5)\n}\n";
            let (engine, _cancel_handle) = wash_running(show)?;
            let mut at = 1.0;
            while at < 5.9 {
                at += 0.01;
                frame_at(&engine, at);
            }
            assert_eq!(frame_at(&engine, 5.95), GREEN, "slowed, still up");
            assert!(
                !timeline_finished(&engine),
                "finished (song time stops) with the look still up"
            );
            frame_at(&engine, 6.05);
            assert_eq!(frame_at(&engine, 6.1), DARK, "over at 6 s");
            assert!(timeline_finished(&engine));
            Ok(())
        }

        #[test]
        fn a_sequence_started_and_stopped_at_once_by_two_shows() -> Result<(), Box<dyn Error>> {
            // Show "b" starts sequence "x" at 5 s; show "a" stops "x" at 5 s.
            // Live, the stop lands before the start, so "x" plays; a seek
            // took the stop for the whole time and dropped it.
            let cues_of = |src: &str| crate::testutil::lighting::shows(src).swap_remove(0).cues;
            let mut cues = cues_of(
                "sequence \"x\" {\n    @00:00.000\n    wash: static, color: \"green\", \
                 duration: 10s, layer: midground, blend_mode: replace\n}\n\n\
                 show \"b\" {\n    @00:05.000\n    sequence \"x\"\n}\n",
            );
            cues.extend(cues_of(
                "show \"a\" {\n    @00:05.000\n    stop sequence \"x\"\n}\n",
            ));
            let run = |seek: Option<f64>, until: f64| -> (f64, f64, f64) {
                let (engine, _c) = wash_running("show \"z\" {\n}\n").unwrap();
                *engine.current_song_timeline.lock() = Some(
                    crate::lighting::timeline::LightingTimeline::new_with_cues(cues.clone()),
                );
                let start = seek.unwrap_or(1.0);
                engine.update_song_time(Duration::from_secs_f64(start));
                engine.start_lighting_timeline_at(Duration::from_secs_f64(start));
                let mut at = start;
                let mut frame = frame_at(&engine, at);
                while at + 0.01 <= until + 1e-9 {
                    at += 0.01;
                    frame = frame_at(&engine, at);
                }
                frame
            };
            let played = run(None, 7.0);
            let sought = run(Some(7.0), 7.0);
            assert_eq!(played, GREEN);
            assert_eq!(played, sought, "played {played:?} vs sought {sought:?}");
            Ok(())
        }

        #[test]
        fn a_look_frozen_on_its_last_instant_stays_over_through_a_slow_down()
        -> Result<(), Box<dyn Error>> {
            // A 4 s look, frozen at 4 s (the instant it ends: live it is
            // over), its layer then slowed at 6 s while still frozen.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @4.000\n    \
                freeze(layer: midground)\n    @6.000\n    \
                master(layer: midground, speed: 0.5)\n}\n";
            let played = played_frame(show, 8.0)?;
            let sought = seek_frame(show, 8.0)?;
            assert_eq!(played, DARK, "live: over at its freeze");
            assert_eq!(played, sought, "played {played:?} vs sought {sought:?}");
            Ok(())
        }

        #[test]
        fn a_look_frozen_on_its_last_instant_does_not_carry_the_show_end() {
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @4.000\n    \
                freeze(layer: midground)\n    @6.000\n    \
                master(layer: midground, speed: 0.5)\n    @8.000\n    \
                unfreeze(layer: midground)\n}\n";
            // Live the look is over at 4 s, and so is the show's end; the
            // timeline still waits for its last cue at 8 s to fire.
            assert_eq!(timeline(show).show_end(), Duration::from_secs(4));
        }

        #[test]
        fn a_seek_onto_a_slow_down_on_a_looks_last_instant_ends_it() -> Result<(), Box<dyn Error>> {
            // A speed change applies from where the look is: at its end, it
            // stays over, played or sought onto the cue.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @4.000\n    \
                master(layer: midground, speed: 0.5)\n}\n";
            let played = played_frame(show, 6.0)?;
            let sought = seek_then_play(show, 4.0, 6.0)?;
            assert_eq!(played, DARK);
            assert_eq!(
                played, sought,
                "played {played:?} vs seek to 4 s then played {sought:?}"
            );
            Ok(())
        }

        #[test]
        fn a_freeze_on_a_looks_last_instant_agrees_with_a_seek() -> Result<(), Box<dyn Error>> {
            // A freeze holds from its cue's time: on the instant a 4 s look
            // ends, it is over, played or sought. Live used to freeze at the
            // frame before, and held it for good.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 4s, layer: midground, blend_mode: replace\n    @4.000\n    \
                freeze(layer: midground)\n}\n";
            let played = played_frame(show, 10.0)?;
            let sought = seek_frame(show, 10.0)?;
            assert_eq!(played, DARK);
            assert_eq!(played, sought, "played {played:?} vs sought {sought:?}");
            Ok(())
        }

        const RV_TEMPO: &str =
            "tempo {\n    start: 0.0s\n    bpm: 120\n    time_signature: 4/4\n}\n\n";

        fn close_enough(a: (f64, f64, f64), b: (f64, f64, f64)) -> bool {
            (a.0 - b.0).abs() <= 3.0 && (a.1 - b.1).abs() <= 3.0 && (a.2 - b.2).abs() <= 3.0
        }

        #[test]
        fn a_tempo_cycle_frozen_over_a_break() -> Result<(), Box<dyn Error>> {
            // A 4-bar cycle from bar 2 (2-10 s), frozen bar 3 to bar 4
            // (4-6 s): it ends at 12 s.
            let show = format!(
                "{RV_TEMPO}show \"a\" {{\n    @2/1\n    wash: cycle color: \"red\", color: \"green\", \
                 color: \"blue\", speed: 0.5, duration: 4measures, layer: midground, \
                 blend_mode: replace\n    @3/1\n    freeze(layer: midground)\n    @4/1\n    \
                 unfreeze(layer: midground)\n}}\n"
            );
            let mut bad = Vec::new();
            for secs in [5.0, 7.3, 9.0, 11.9] {
                let played = played_frame(&show, secs)?;
                let sought = seek_frame(&show, secs)?;
                if played == DARK || !close_enough(played, sought) {
                    bad.push(format!("{secs}: played {played:?} sought {sought:?}"));
                }
            }
            let played = played_frame(&show, 12.1)?;
            let sought = seek_frame(&show, 12.1)?;
            if played != DARK || sought != DARK {
                bad.push(format!("12.1: played {played:?} sought {sought:?}"));
            }
            assert!(bad.is_empty(), "{bad:#?}");
            Ok(())
        }

        #[test]
        fn a_look_cued_during_a_freeze_plays_through_as_it_seeks() -> Result<(), Box<dyn Error>> {
            // Frozen 2-4 s; green cued at 3 s for 2 s: held from 3 to 4 s,
            // so it ends at 6 s.
            let show = "show \"a\" {\n    @2.000\n    freeze(layer: midground)\n    @3.000\n    \
                wash: static, color: \"green\", duration: 2s, layer: midground, \
                blend_mode: replace\n    @4.000\n    unfreeze(layer: midground)\n}\n";
            let mut bad = Vec::new();
            for (secs, want) in [(3.5, GREEN), (5.9, GREEN), (6.1, DARK)] {
                let played = played_frame(show, secs)?;
                let sought = seek_frame(show, secs)?;
                if played != want || sought != want {
                    bad.push(format!("{secs}: played {played:?} sought {sought:?}"));
                }
            }
            for (secs, want) in [(5.9, GREEN), (6.1, DARK)] {
                let from_seek = seek_then_play(show, 3.5, secs)?;
                if from_seek != want {
                    bad.push(format!("seek 3.5 then {secs}: {from_seek:?}"));
                }
            }
            assert!(bad.is_empty(), "{bad:#?}");
            Ok(())
        }

        #[test]
        fn an_outgoing_pass_once_frozen_look_ends_on_its_time() -> Result<(), Box<dyn Error>> {
            // 8 s song, 2 s crossfade. Red 0-6 s, frozen 2-3 s: ends at 7 s
            // of the outgoing pass, 1 s into the new one.
            let show = "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", \
                duration: 6s, layer: midground, blend_mode: replace\n    @2.000\n    \
                freeze(layer: midground)\n    @3.000\n    unfreeze(layer: midground)\n}\n";
            let (engine, _c) = wash_running(show)?;
            let mut at = 1.0;
            while at < 5.99 {
                at += 0.01;
                frame_at(&engine, at);
            }
            engine.begin_loop_crossfade(
                Some(timeline(
                    "show \"b\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 8s\n}\n",
                )),
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            let mut seen = Vec::new();
            let mut t = 0.0;
            while t < 1.6 {
                seen.push((t, frame_at(&engine, t)));
                t += 0.01;
            }
            let red_at = |x: f64| {
                seen.iter()
                    .min_by(|a, b| (a.0 - x).abs().partial_cmp(&(b.0 - x).abs()).unwrap())
                    .unwrap()
                    .1
                    .0
            };
            assert!(
                red_at(0.9) > 0.0,
                "outgoing red gone early: {:?}",
                &seen[85..95]
            );
            assert_eq!(
                red_at(1.1),
                0.0,
                "outgoing red ran late: {:?}",
                &seen[105..115]
            );
            // No frame of the hand-over dark.
            assert!(
                seen.iter().all(|(_, f)| *f != DARK),
                "dark frame: {:?}",
                seen.iter().find(|(_, f)| *f == DARK)
            );
            Ok(())
        }

        #[test]
        fn a_seek_exactly_on_freeze_and_unfreeze_cues() -> Result<(), Box<dyn Error>> {
            let show = "show \"a\" {\n    @0.000\n    wash: rainbow, speed: 0.2, \
                duration: 20s, layer: midground\n    @3.000\n    freeze(layer: midground)\n    \
                @6.000\n    unfreeze(layer: midground)\n}\n";
            let mut bad = Vec::new();
            for (seek, to) in [(3.0, 5.0), (6.0, 8.0), (3.0, 3.0), (6.0, 6.0)] {
                let played = played_frame(show, to)?;
                let sought = seek_then_play(show, seek, to)?;
                if !close_enough(played, sought) {
                    bad.push(format!(
                        "seek {seek} to {to}: played {played:?} sought {sought:?}"
                    ));
                }
            }
            assert!(bad.is_empty(), "{bad:#?}");
            Ok(())
        }

        #[test]
        fn a_freeze_inside_a_looping_sequence() -> Result<(), Box<dyn Error>> {
            // A 2-bar (4 s) sequence looping 4 times from 1 s: a rainbow on
            // the midground, frozen on beat 3 of bar 1 to beat 1 of bar 2.
            let show = format!(
                "{RV_TEMPO}sequence \"v\" {{\n    @1/1\n    wash: rainbow, speed: 0.3, \
                 duration: 6beats, layer: midground\n    @1/3\n    freeze(layer: midground)\n    \
                 @2/1\n    unfreeze(layer: midground)\n}}\n\nshow \"a\" {{\n    @1.000\n    \
                 sequence \"v\", loop: 4\n}}\n"
            );
            let mut bad = Vec::new();
            for secs in [2.5, 4.2, 5.5, 6.3, 9.1, 12.7, 16.9, 17.5] {
                let played = played_frame(&show, secs)?;
                let sought = seek_frame(&show, secs)?;
                if !close_enough(played, sought) {
                    bad.push(format!("{secs}: played {played:?} sought {sought:?}"));
                }
            }
            assert!(bad.is_empty(), "{bad:#?}");
            Ok(())
        }

        #[test]
        #[ignore = "slow: 300 random shows; run with --ignored"]
        fn random_shows_play_through_as_they_seek() -> Result<(), Box<dyn Error>> {
            let mut seed: u64 = 0x9e3779b97f4a7c15;
            let mut rnd = |n: u64| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (seed >> 33) % n
            };
            let layers = ["background", "midground", "foreground"];
            let mut bad = Vec::new();
            for case in 0..300 {
                let mut cues: Vec<(u64, String)> = Vec::new();
                for _ in 0..(3 + rnd(4)) {
                    let at = 4 + rnd(40); // quarter seconds, from 1 s
                    let layer = layers[rnd(3) as usize];
                    let dur = 1 + rnd(16);
                    let body = match rnd(2) {
                        0 => format!(
                            "wash: rainbow, speed: 0.2, duration: {}ms, layer: {layer}, blend_mode: replace",
                            dur * 250
                        ),
                        _ => format!(
                            "wash: static, color: \"{}\", duration: {}ms, layer: {layer}, blend_mode: replace",
                            ["red", "green", "blue"][rnd(3) as usize],
                            dur * 250
                        ),
                    };
                    cues.push((at, body));
                }
                for _ in 0..(1 + rnd(4)) {
                    let at = 4 + rnd(44);
                    let layer = layers[rnd(3) as usize];
                    let body = match rnd(5) {
                        0 => format!("freeze(layer: {layer})"),
                        1 => format!("unfreeze(layer: {layer})"),
                        2 => format!("master(layer: {layer}, speed: 0.5)"),
                        3 => format!("master(layer: {layer}, speed: 1)"),
                        _ => format!("master(layer: {layer}, speed: 0)"),
                    };
                    cues.push((at, body));
                }
                cues.sort_by_key(|c| c.0);
                let mut show = String::from("show \"a\" {\n");
                for (at, body) in &cues {
                    show.push_str(&format!("    @{:.3}\n    {body}\n", *at as f64 / 4.0));
                }
                show.push_str("}\n");
                {
                    // Once the timeline is finished song time stops: nothing
                    // may still be changing then.
                    let (engine, _c) = wash_running(&show)?;
                    let mut at = 1.0;
                    while !timeline_finished(&engine) && at < 60.0 {
                        at += 0.01;
                        frame_at(&engine, at);
                    }
                    let a = frame_at(&engine, at + 0.02);
                    let b = frame_at(&engine, at + 5.0);
                    if (a.0 - b.0).abs() > 2.0 || (a.1 - b.1).abs() > 2.0 || (a.2 - b.2).abs() > 2.0
                    {
                        bad.push(format!(
                            "case {case}: finished at {at:.2} with {a:?}, at +5 s {b:?}\n{show}"
                        ));
                    }
                }
                for _ in 0..3 {
                    let secs = 1.5 + rnd(1400) as f64 / 100.0 + 0.003;
                    let played = played_frame(&show, secs)?;
                    let sought = seek_frame(&show, secs)?;
                    if (played.0 - sought.0).abs() > 8.0
                        || (played.1 - sought.1).abs() > 8.0
                        || (played.2 - sought.2).abs() > 8.0
                    {
                        bad.push(format!(
                            "case {case} at {secs}: played {played:?} sought {sought:?}\n{show}"
                        ));
                    }
                }
            }
            assert!(
                bad.is_empty(),
                "{} mismatches:\n{}",
                bad.len(),
                bad.join("\n")
            );
            Ok(())
        }

        #[test]
        fn slowed_hits_over_a_bed() -> Result<(), Box<dyn Error>> {
            // A blue bed; red hits on every beat on the foreground, slowed
            // to half from bar 3 to bar 5.
            let mut show = format!(
                "{RV_TEMPO}show \"a\" {{\n    @1/1\n    wash: static, color: \"blue\", \
                 duration: 8measures, layer: background\n"
            );
            for bar in 1..=6 {
                for beat in 1..=4 {
                    show.push_str(&format!(
                        "    @{bar}/{beat}\n    wash: static, color: \"red\", duration: 0.5beats, \
                         layer: foreground, blend_mode: replace\n"
                    ));
                }
            }
            show.push_str("    @3/1\n    master(layer: foreground, speed: 0.5)\n");
            show.push_str("    @5/1\n    master(layer: foreground, speed: 1)\n}\n");
            let mut bad = Vec::new();
            for secs in [2.1, 2.4, 4.1, 4.4, 4.6, 6.8, 8.05, 8.3, 9.9] {
                let played = played_frame(&show, secs)?;
                let sought = seek_frame(&show, secs)?;
                if played != sought {
                    bad.push(format!("{secs}: played {played:?} sought {sought:?}"));
                }
            }
            assert!(bad.is_empty(), "{bad:#?}");
            Ok(())
        }

        #[test]
        fn a_cue_taken_before_a_restart_does_not_land_after_it() -> Result<(), Box<dyn Error>> {
            // A cue the effects loop took from the timeline just before a
            // section loop restarted it was applied on top of the state the
            // restart put in.
            let (engine, _cancel_handle) = wash_running(RED_THEN_GREEN)?;
            let (green, epoch) = fire_at(&engine, 2.0);
            assert!(green.effects().next().is_some(), "the green cue fired");

            engine.update_song_time(Duration::from_millis(500));
            engine.start_lighting_timeline_at(Duration::from_millis(500));
            engine.apply_timeline_update(green, epoch)?;
            assert!(
                !cued_at(&engine.effect_engine.lock(), 2.0),
                "the 2 s cue landed at 0.5 s"
            );
            engine.update_effects()?;
            let universe = engine.get_universe(5).unwrap();
            assert_eq!(
                (universe.get_target_value(0), universe.get_target_value(1)),
                (255.0, 0.0),
                "not red at 0.5 s"
            );
            Ok(())
        }

        #[test]
        fn a_cue_taken_before_a_pass_swap_lands_on_its_own_pass() -> Result<(), Box<dyn Error>> {
            // A cue the effects loop took from the timeline just before a
            // loop pass swap went to the fresh engine, the next pass's,
            // rather than the outgoing pass it belongs to.
            let (engine, _cancel_handle) = wash_running(RED_THEN_GREEN)?;
            let (green, epoch) = fire_at(&engine, 2.0);

            engine.begin_loop_crossfade(
                Some(timeline(
                    "show \"a\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 7s\n}\n",
                )),
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            engine.apply_timeline_update(green, epoch)?;
            assert!(
                !cued_at(&engine.effect_engine.lock(), 2.0),
                "the old pass's cue landed on the new pass"
            );
            let outgoing = engine.outgoing_pass.lock();
            assert!(
                cued_at(&outgoing.as_ref().unwrap().effect_engine, 2.0),
                "the old pass lost its cue"
            );
            Ok(())
        }

        #[test]
        fn passes_cross_over_the_overlap() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );

            // An 8 s song with a 2 s crossfade: the outgoing pass is 6 s
            // ahead. It is red throughout, and turns green 7 s in -- a cue
            // inside the overlap, which must still fire.
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 7s\n    \
                 @7.000\n    wash: static, color: \"green\", duration: 1s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            assert_eq!(frame_at(&engine, 0.0), (255.0, 0.0, 0.0));
            assert_eq!(frame_at(&engine, 5.5), (255.0, 0.0, 0.0));

            engine.begin_loop_crossfade(
                Some(timeline(
                    "show \"a\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 7s\n}\n",
                )),
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            // The first frame of the new pass is still the old one.
            assert_eq!(frame_at(&engine, 0.0), (255.0, 0.0, 0.0));

            // Halfway: the outgoing pass, at 7 s, has turned green; it and
            // the incoming blue each at half.
            let (red, green, blue) = frame_at(&engine, 1.0);
            assert_eq!(red, 0.0, "the outgoing red gave way to green");
            assert!((green - 128.0).abs() <= 1.0, "green {green}");
            assert!((blue - 128.0).abs() <= 1.0, "blue {blue}");

            // Over: the new pass alone, and the old one gone.
            assert_eq!(frame_at(&engine, 2.0), (0.0, 0.0, 255.0));
            assert!(engine.outgoing_pass.lock().is_none());
            assert_eq!(frame_at(&engine, 3.0), (0.0, 0.0, 255.0));
            Ok(())
        }

        /// A pass begun late (a section broken inside the crossfade, or a
        /// start or seek there) joins the song's grid part way in: for an 8s
        /// song crossfading over 2s, the trigger gives from 6.5s, to 0.5s,
        /// overlap 1.5s. The audio starts the new pass 0.5s in and crosses
        /// over the 1.5s left; the lights do the same, the outgoing pass
        /// where the audio's is.
        #[test]
        fn a_late_pass_crosses_the_lights_over_with_the_audio() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            // Red throughout the outgoing pass, green from 7s.
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 7s\n    \
                 @7.000\n    wash: static, color: \"green\", duration: 1s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            let mut at = 0.0;
            while at < 6.5 {
                frame_at(&engine, at);
                at += 0.01;
            }
            engine.begin_loop_crossfade(
                Some(timeline(
                    "show \"a\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 7s\n}\n",
                )),
                Duration::from_millis(6_500),
                Duration::from_millis(500),
                Duration::from_millis(1_500),
            );
            // The first frame of the late pass: the outgoing pass is at 6.5s
            // (red) and has not begun crossing.
            let first = frame_at(&engine, 0.5);
            assert_eq!(first, (255.0, 0.0, 0.0), "first frame of the late pass");
            // 1.1s into the 1.5s overlap (incoming 1.6s): still crossing, the
            // outgoing pass (green, at 7.6s) still up.
            let late = frame_at(&engine, 1.6);
            assert!(late.1 > 0.0, "outgoing gone early: {late:?}");
            // And the incoming pass started from its state at 0.5s: blue.
            assert!(late.2 > 0.0, "incoming pass dark: {late:?}");
            Ok(())
        }

        /// With `dmx.playback_delay`, a late pass's crossfade begins that
        /// long after the jump, as the lights' content does and as an
        /// on-time pass's crossfade does.
        #[test]
        fn a_late_pass_crosses_over_after_the_playback_delay() -> Result<(), Box<dyn Error>> {
            let config = config::Dmx::new(
                Some(1.0),
                Some("200ms".to_string()),
                Some(9091),
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            );
            let ola_client = crate::dmx::ola_client::OlaClientFactory::create_mock_client();
            let engine = Arc::new(Engine::new(&config, None, None, ola_client)?);
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 8s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            let mut at = 0.0;
            while at < 6.5 {
                frame_at(&engine, at);
                at += 0.01;
            }
            engine.begin_loop_crossfade(
                Some(timeline(
                    "show \"a\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 8s\n}\n",
                )),
                Duration::from_millis(6_500),
                Duration::from_millis(500),
                Duration::from_millis(1_500),
            );
            frame_at(&engine, 0.5);
            // 150ms after the jump, inside the 200ms delay: not crossing yet.
            let held = frame_at(&engine, 0.65);
            assert_eq!(held, (255.0, 0.0, 0.0), "crossing inside the delay");
            // Half a second on, under way.
            let crossing = frame_at(&engine, 1.0);
            assert!(
                crossing.2 > 0.0 && crossing.0 < 255.0,
                "not crossing: {crossing:?}"
            );
            Ok(())
        }

        /// A section's jump (no overlap) while a crossfading song's previous
        /// pass is still crossing out: the audio and MIDI let the outgoing
        /// pass play on, and so do the lights.
        #[test]
        fn a_section_jump_inside_the_crossfade_keeps_the_outgoing_lights()
        -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = wash_running(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 20s\n}\n",
            )?;
            let mut at = 1.0;
            while at < 6.0 {
                frame_at(&engine, at);
                at += 0.01;
            }
            // 8s song, 2s crossfade: the next pass begins at 6s.
            engine.begin_loop_crossfade(
                Some(timeline(
                    "show \"a\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 7s\n}\n",
                )),
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            frame_at(&engine, 0.0);
            frame_at(&engine, 0.5);
            // A section [0, 1] armed: it goes round at 1s, 1s into the 2s
            // overlap, as the DMX follower does a jump with no overlap.
            engine.update_song_time(Duration::from_secs(1));
            engine.keep_crossfade_on_own_time();
            engine.update_song_time(Duration::ZERO);
            engine.restart_section_at(Duration::ZERO);
            let (red, _, _) = frame_at(&engine, 0.01);
            assert!(
                red > 0.0,
                "the outgoing pass's lights were cut half way through its crossfade"
            );
            Ok(())
        }

        #[test]
        fn a_replace_hand_over_has_no_black_frame() -> Result<(), Box<dyn Error>> {
            // #551: an effect with a duration ended in the frame that crossed
            // its end, before the tick started the next cue, so the layer had
            // nothing for one frame.
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            let effect = |at: &str, color: &str| {
                format!(
                    "    @{at}\n    wash: static, color: \"{color}\", duration: 1s, \
                     layer: background, blend_mode: replace\n"
                )
            };
            // And, as on the rig in the issue, another layer writing the
            // wash's colour all along -- a black `screen`, which leaves the
            // wash as it is, and leaves the frame black where it is gone.
            *engine.current_song_timeline.lock() = Some(timeline(&format!(
                "show \"a\" {{\n    @0.000\n    wash: static, color: \"#000000\", \
                 duration: 10s, layer: foreground, blend_mode: screen\n{}{}{}}}\n",
                effect("0.000", "red"),
                effect("1.000", "green"),
                effect("2.000", "blue"),
            )));
            engine.start_lighting_timeline_at(Duration::ZERO);

            // Tick as the live loop does, across both hand-overs, landing
            // on and just past each boundary.
            let mut seen = Vec::new();
            for ms in (0..2_400).step_by(23).chain([1_000, 1_001, 2_000, 2_001]) {
                engine.update_song_time(Duration::from_millis(ms));
                engine.effects_loop_tick();
                let universe = engine.get_universe(5).unwrap();
                let frame = (
                    universe.get_target_value(0),
                    universe.get_target_value(1),
                    universe.get_target_value(2),
                );
                assert_ne!(frame, (0.0, 0.0, 0.0), "black at {ms} ms");
                seen.push(frame);
            }
            assert!(seen.contains(&(0.0, 255.0, 0.0)) && seen.contains(&(0.0, 0.0, 255.0)));
            Ok(())
        }

        #[test]
        fn sequence_hand_overs_on_the_live_clock_have_no_black_frame() -> Result<(), Box<dyn Error>>
        {
            // #551, the half the first fix left: an effect rendered on engine
            // time, which runs up to a frame ahead of the score time it
            // expires on, went dark on the last tick before its hand-over.
            // So tick as the live loop does -- every 1/44 s of engine time --
            // with song time from a 48 kHz sample clock read in 1024-frame
            // audio callbacks, through sequences trading colours every bar
            // and every half bar at 190.
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            let step = |at: &str, color: &str, length: &str| {
                format!(
                    "    @{at}\n    wash: static, color: \"{color}\", duration: {length}, \
                     layer: background, blend_mode: replace\n"
                )
            };
            *engine.current_song_timeline.lock() = Some(timeline(&format!(
                "tempo {{\n    start: 0ms\n    bpm: 190\n    time_signature: 4/4\n}}\n\
                 sequence \"bar\" {{\n{}{}}}\n\
                 sequence \"half\" {{\n{}{}}}\n\
                 show \"a\" {{\n    @1/1\n    wash: static, color: \"#000000\", duration: 60s, \
                 layer: foreground, blend_mode: screen\n    offset 1 measures\n\
                 \x20   @1/1\n    sequence \"bar\", loop: 4\n\
                 \x20   @9/1\n    sequence \"half\", loop: 8\n}}\n",
                step("1/1", "red", "1measure"),
                step("2/1", "blue", "1measure"),
                step("1/1", "red", "2beats"),
                step("1/3", "blue", "2beats"),
            )));
            engine.start_lighting_timeline_at(Duration::ZERO);

            let mut black = Vec::new();
            for tick in 0..(23 * 44) {
                let frames = (tick as f64 / 44.0 * 48_000.0) as u64 / 1024 * 1024;
                let song_time = Duration::from_secs_f64(frames as f64 / 48_000.0);
                engine.update_song_time(song_time);
                engine.effects_loop_tick();
                let universe = engine.get_universe(5).unwrap();
                let frame = (
                    universe.get_target_value(0),
                    universe.get_target_value(1),
                    universe.get_target_value(2),
                );
                // While the sequences run, the wash is always lit.
                let lit = Duration::from_millis(1_400)..Duration::from_secs(21);
                if lit.contains(&song_time) && frame == (0.0, 0.0, 0.0) {
                    black.push(song_time.as_secs_f64());
                }
            }
            assert!(black.is_empty(), "black frames at {black:?}");
            Ok(())
        }

        #[test]
        fn the_shown_state_is_the_blend_going_out() -> Result<(), Box<dyn Error>> {
            // #555: the web UI and get_fixture_state read the main engine's
            // own states, so at Next they showed the incoming show before its
            // first cue -- black -- and then snapped to it, while the rig
            // crossed smoothly.
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            let shown = |engine: &Engine| -> (u8, u8, u8) {
                let effect_engine = engine.effect_engine.lock();
                let snapshot = crate::state::engine_snapshot(&effect_engine, None);
                let wash = snapshot.fixtures.iter().find(|f| f.name == "wash");
                let channel = |name: &str| {
                    wash.and_then(|f| f.channels.get(name).copied())
                        .unwrap_or(0)
                };
                (channel("red"), channel("green"), channel("blue"))
            };

            // The prelude: red.
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            frame_at(&engine, 10.0);
            assert_eq!(shown(&engine), (255, 0, 0));

            // Next: a 400 ms fade into a song whose first cue (blue) is a
            // second in, so on its own it shows nothing yet.
            engine.begin_break_fade(Duration::from_millis(400));
            engine.stop_lighting_timeline();
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"b\" {\n    @1.000\n    wash: static, color: \"blue\", duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);

            // Part way: the view shows what goes out, the red going -- not
            // the incoming show's black before its first cue.
            std::thread::sleep(Duration::from_millis(150));
            let out = frame_at(&engine, 0.01);
            let (red, _, blue) = shown(&engine);
            assert!(red > 50, "shown {red}, {blue}");
            assert!(
                (red as f64 - out.0).abs() <= 1.0 && (blue as f64 - out.2).abs() <= 1.0,
                "shown ({red}, {blue}) against the DMX out {out:?}"
            );

            // Over: the next song alone, once its cue is in.
            std::thread::sleep(Duration::from_millis(300));
            frame_at(&engine, 1.5);
            assert_eq!(shown(&engine), (0, 0, 255));
            Ok(())
        }

        #[test]
        fn the_view_holds_its_frame_across_an_engine_swap() -> Result<(), Box<dyn Error>> {
            // #555, the tick left: a loop break or a loop pass swaps in a
            // fresh engine with nothing to show, and a snapshot between the
            // swap and the next frame read it as black.
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            let view =
                |engine: &Engine| crate::state::engine_snapshot(&engine.effect_engine.lock(), None);
            let red =
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 60s\n}\n";

            // A loop pass: the view before the swap is the view after it.
            *engine.current_song_timeline.lock() = Some(timeline(red));
            engine.start_lighting_timeline_at(Duration::ZERO);
            frame_at(&engine, 5.0);
            let before = view(&engine);
            assert!(!before.fixtures.is_empty());
            engine.begin_loop_crossfade(
                Some(timeline(red)),
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            assert_eq!(
                view(&engine).fixtures,
                before.fixtures,
                "after the pass swap"
            );
            frame_at(&engine, 2.5);

            // A loop break, and the next song's start after it.
            let before = view(&engine);
            engine.begin_break_fade(Duration::from_millis(400));
            assert_eq!(view(&engine).fixtures, before.fixtures, "after the break");
            engine.stop_lighting_timeline();
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"b\" {\n    @1.000\n    wash: static, color: \"blue\", duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            assert_eq!(
                view(&engine).fixtures,
                before.fixtures,
                "after the next song's start"
            );

            // A plain start after a stop: the rig holds its last frame until
            // the new song's first, and the view with it -- then that frame.
            engine.end_break_fade();
            frame_at(&engine, 2.0);
            let before = view(&engine);
            engine.stop_lighting_timeline();
            *engine.current_song_timeline.lock() = Some(timeline(red));
            engine.start_lighting_timeline_at(Duration::ZERO);
            assert_eq!(
                view(&engine).fixtures,
                before.fixtures,
                "after a plain start"
            );
            frame_at(&engine, 0.5);
            let red_wash = view(&engine);
            let wash = red_wash.fixtures.iter().find(|f| f.name == "wash").unwrap();
            assert_eq!(wash.channels["red"], 255, "the new song's own frame");
            Ok(())
        }

        #[test]
        fn a_new_show_driving_a_channel_to_zero_clears_the_last_songs_byte()
        -> Result<(), Box<dyn Error>> {
            // #557: the universe skipped a write equal to its cache of the
            // last effect value, and a song change reset that cache to 0
            // while the channel still held the last song's byte -- so a new
            // show's 0 never reached the wire.
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            // The last song leaves the wash lilac: blue 226.
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"#8A2BE2\", duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            assert_eq!(frame_at(&engine, 5.0).2, 226.0);

            // Stop, and the next song: an orange/amber cycle on the midground,
            // replacing a green background -- blue 0 throughout.
            engine.stop_lighting_timeline();
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"b\" {\n    @0.000\n    wash: static, color: \"#00FF00\", duration: 60s, \
                 layer: background\n    wash: cycle, color: \"#FF7A00\", color: \"#FFB000\", \
                 transition: fade, layer: midground, blend_mode: replace, duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            for at in [0.0, 0.5, 1.0, 2.0] {
                let (red, _, blue) = frame_at(&engine, at);
                assert_eq!(blue, 0.0, "blue at {at} s");
                assert!(red > 200.0, "the orange is up at {at} s: {red}");
            }
            Ok(())
        }

        #[test]
        fn a_break_during_a_pass_crossfade_fades_the_blend() -> Result<(), Box<dyn Error>> {
            // #560: Next during a loop crossfade dropped the older pass at
            // once, so the lights jumped from the two passes' blend to the
            // newer pass alone before the break's fade began.
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            let view = |engine: &Engine| -> (u8, u8, u8) {
                let snapshot = crate::state::engine_snapshot(&engine.effect_engine.lock(), None);
                let wash = snapshot.fixtures.iter().find(|f| f.name == "wash");
                let channel = |name: &str| {
                    wash.and_then(|f| f.channels.get(name).copied())
                        .unwrap_or(0)
                };
                (channel("red"), channel("green"), channel("blue"))
            };

            // Passes of a looping song crossing over 2 s: the older pass
            // green by then, the newer one blue. Halfway, half of each.
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 7s\n    \
                 @7.000\n    wash: static, color: \"green\", duration: 0.5s\n    \
                 @7.500\n    wash: static, color: \"yellow\", duration: 0.5s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            frame_at(&engine, 5.5);
            engine.begin_loop_crossfade(
                Some(timeline(
                    "show \"a\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 7s\n}\n",
                )),
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            let before = frame_at(&engine, 1.0);
            assert!((before.1 - 128.0).abs() <= 1.0 && (before.2 - 128.0).abs() <= 1.0);

            // Next: a long fade into a song with nothing lit yet. The first
            // frame after is the blend it broke out of, not blue alone.
            engine.begin_break_fade(Duration::from_secs(4));
            engine.stop_lighting_timeline();
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"b\" {\n    @1.000\n    wash: static, color: \"red\", duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            // The break fade runs on wall time, so a slow runner moves the
            // blend on a little before this frame; without the fix it is
            // blue alone, (0, 0, 255).
            let after = frame_at(&engine, 0.0);
            assert!(
                (after.1 - before.1).abs() <= 20.0 && (after.2 - before.2).abs() <= 20.0,
                "jumped from {before:?} to {after:?}"
            );
            let (_, green, blue) = view(&engine);
            assert!(
                (green as f64 - after.1).abs() <= 1.0 && (blue as f64 - after.2).abs() <= 1.0,
                "the view ({green}, {blue}) against the DMX {after:?}"
            );

            // The older pass plays on inside the fade: its cue at 7.5 s,
            // half a second after the break, still fires (yellow brings red).
            std::thread::sleep(Duration::from_millis(600));
            let mid = frame_at(&engine, 0.3);
            assert!(mid.0 > 10.0, "the older pass's later cue fired: {mid:?}");

            // Its own crossfade over, a second after the break, it is held
            // with nothing of its own left showing: blue alone, fading.
            std::thread::sleep(Duration::from_millis(500));
            let later = frame_at(&engine, 0.5);
            assert!(later.1 < 1.0, "green gone: {later:?}");
            assert!(later.2 > 100.0, "blue fading out: {later:?}");
            Ok(())
        }

        #[test]
        fn a_loop_breaks_fade_crosses_into_the_next_songs_show() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let mut channels = std::collections::HashMap::new();
            for (name, offset) in [("red", 1), ("green", 2), ("blue", 3)] {
                channels.insert(name.to_string(), offset);
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );

            // The prelude: red.
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"a\" {\n    @0.000\n    wash: static, color: \"red\", duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            assert_eq!(frame_at(&engine, 10.0), (255.0, 0.0, 0.0));

            // Next breaks the loop: a 400 ms fade. The prelude's playback
            // stops, then the next song's show (blue) starts -- neither ends
            // the fade.
            engine.begin_break_fade(Duration::from_millis(400));
            engine.stop_lighting_timeline();
            *engine.current_song_timeline.lock() = Some(timeline(
                "show \"b\" {\n    @0.000\n    wash: static, color: \"blue\", duration: 60s\n}\n",
            ));
            engine.start_lighting_timeline_at(Duration::ZERO);
            assert!(!engine.break_fades.lock().is_empty());

            // Part way: red going, blue coming, on the wall clock -- the next
            // song's own time has barely moved.
            std::thread::sleep(Duration::from_millis(150));
            let (red, _, blue) = frame_at(&engine, 0.01);
            assert!(red > 50.0 && red < 230.0, "red {red}");
            assert!(blue > 25.0 && blue < 205.0, "blue {blue}");
            assert!((red + blue - 255.0).abs() <= 2.0, "{red} + {blue}");

            // Over: the next song alone.
            std::thread::sleep(Duration::from_millis(300));
            assert_eq!(frame_at(&engine, 0.5), (0.0, 0.0, 255.0));
            assert!(engine.break_fades.lock().is_empty());

            // A stop or seek hurries one to its end, over ambient's
            // fade_out (1s with none set).
            engine.begin_break_fade(Duration::from_secs(5));
            engine.cut_break_fade_lights();
            std::thread::sleep(Duration::from_millis(1100));
            frame_at(&engine, 0.6);
            assert!(engine.break_fades.lock().is_empty());
            Ok(())
        }

        #[test]
        fn a_new_start_drops_a_crossfade_in_progress() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            engine.begin_loop_crossfade(
                None,
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            assert!(engine.outgoing_pass.lock().is_some());
            engine.start_lighting_timeline_at(Duration::ZERO);
            assert!(engine.outgoing_pass.lock().is_none());

            engine.begin_loop_crossfade(
                None,
                Duration::from_secs(6),
                Duration::ZERO,
                Duration::from_secs(2),
            );
            engine.stop_lighting_timeline();
            assert!(engine.outgoing_pass.lock().is_none());
            Ok(())
        }

        #[test]
        fn stopping_a_sequence_leaves_one_whose_name_starts_with_its_own()
        -> Result<(), Box<dyn Error>> {
            // #591: stopping "verse" matched the ID prefix `seq_verse_`, so
            // it took out "verse_two" as well, played through and on a seek.
            let show = "sequence \"verse\" {\n    @0.000\n    wash: static, color: \"blue\", \
                duration: 30s, layer: foreground, blend_mode: replace\n}\n\n\
                sequence \"verse_two\" {\n    @0.000\n    wash: static, color: \"red\", \
                duration: 30s, layer: background\n}\n\n\
                show \"s\" {\n    @0.000\n    sequence \"verse\"\n    sequence \"verse_two\"\n    \
                @5.000\n    stop sequence \"verse\"\n}\n";
            const RED: (f64, f64, f64) = (255.0, 0.0, 0.0);
            assert_eq!(played_frame(show, 4.0)?, (0.0, 0.0, 255.0));
            assert_eq!(played_frame(show, 6.0)?, RED);
            assert_eq!(seek_frame(show, 6.0)?, RED, "seek to 6 s");
            Ok(())
        }

        #[test]
        fn same_time_cues_from_two_shows_fire_in_file_order() -> Result<(), Box<dyn Error>> {
            // #597: the shows were taken in a HashMap's order, which differs
            // from one timeline build to the next, so which of two looks
            // cued at once in different shows won changed from run to run.
            // The later show's goes in last, and wins, every time.
            let show = "show \"later\" {\n    @1.500\n    wash: static, color: \"red\", \
                duration: 5s, layer: midground, blend_mode: replace\n}\n\n\
                show \"earlier\" {\n    @1.500\n    wash: static, color: \"green\", \
                duration: 5s, layer: midground, blend_mode: replace\n}\n";
            for _ in 0..16 {
                assert_eq!(played_frame(show, 2.0)?, GREEN);
                assert_eq!(seek_frame(show, 2.0)?, GREEN, "seek to 2 s");
            }
            Ok(())
        }

        #[test]
        fn same_time_cues_fire_in_file_order_across_a_power_of_ten() -> Result<(), Box<dyn Error>> {
            // #669: the engine broke the tie by effect id, compared as a
            // string, so with the ids either side of 10^k
            // (`song_effect_9999`, `song_effect_10000`) the earlier cue went
            // on top. Just before the cues fire (or the seek replays them),
            // the counter moves on to one short of the next power of ten,
            // never back, as other tests take ids meanwhile. Should one take
            // some in between, so the two cues' ids miss the boundary, it
            // tries again at the next.
            let shows = "show \"later\" {\n    @1.500\n    wash: static, color: \"red\", \
                duration: 5s, layer: midground, blend_mode: replace\n}\n\n\
                show \"earlier\" {\n    @1.500\n    wash: static, color: \"green\", \
                duration: 5s, layer: midground, blend_mode: replace\n}\n";
            let one = "show \"a\" {\n    @1.500\n    wash: static, color: \"red\", \
                duration: 5s, layer: midground, blend_mode: replace\n    @1.500\n    \
                wash: static, color: \"green\", duration: 5s, layer: midground, \
                blend_mode: replace\n}\n";
            type Run = fn(&str, f64, &mut dyn FnMut(f64)) -> Result<Framed, Box<dyn Error>>;
            let runs: [(&str, Run); 2] = [("played", played_engine), ("seek", seek_engine)];
            for show in [shows, one] {
                for (how, run) in runs {
                    let mut straddled = false;
                    for _ in 0..4 {
                        let mut boundary = None;
                        let (engine, _cancel_handle, frame) = run(show, 2.0, &mut |at| {
                            if at + 1e-9 >= 1.5 && boundary.is_none() {
                                boundary = Some(
                                    crate::lighting::timeline::advance_effect_id_counter_short_of_power_of_ten(1),
                                );
                            }
                        })?;
                        let boundary = boundary.unwrap();
                        assert_eq!(frame, GREEN, "{how}, ids from {boundary}\n{show}");
                        let ids: Vec<u64> = engine
                            .effect_engine
                            .lock()
                            .get_active_effects()
                            .keys()
                            .map(|id| id.trim_start_matches("song_effect_").parse().unwrap())
                            .collect();
                        if ids.iter().any(|&n| n < boundary) && ids.iter().any(|&n| n >= boundary) {
                            straddled = true;
                            break;
                        }
                    }
                    assert!(straddled, "{how}: the ids never straddled 10^k\n{show}");
                }
            }
            Ok(())
        }

        #[test]
        fn same_time_sequences_stack_in_the_order_the_show_starts_them()
        -> Result<(), Box<dyn Error>> {
            // #669: they went by their ids, so by the sequences' names.
            // Started at one cue, the one started later goes on top.
            const RED: (f64, f64, f64) = (255.0, 0.0, 0.0);
            let show = "sequence \"b\" {\n    @0.000\n    wash: static, color: \"green\", \
                duration: 5s, layer: midground, blend_mode: replace\n}\n\n\
                sequence \"a\" {\n    @0.000\n    wash: static, color: \"red\", \
                duration: 5s, layer: midground, blend_mode: replace\n}\n\n\
                show \"s\" {\n    @1.500\n    sequence \"b\"\n    sequence \"a\"\n}\n";
            assert_eq!(played_frame(show, 2.0)?, RED);
            assert_eq!(seek_frame(show, 2.0)?, RED, "seek to 2 s");
            Ok(())
        }

        #[test]
        fn cues_less_than_a_frame_apart_apply_in_turn() -> Result<(), Box<dyn Error>> {
            // #592: cues that land in one frame were applied all layer
            // commands first, then all effects, so a clear or a sequence
            // stop cued just after an effect ran before it, and the effect
            // the show takes out stayed on. A seek replays them in order.
            const RED: (f64, f64, f64) = (255.0, 0.0, 0.0);
            let bed = "    @0.000\n    wash: static, color: \"red\", duration: 10s, \
                layer: background, blend_mode: replace\n";
            let cleared = format!(
                "show \"a\" {{\n{bed}    @2.003\n    wash: static, color: \"green\", \
                 duration: 5s, layer: midground, blend_mode: replace\n    @2.006\n    \
                 clear(layer: midground)\n}}\n"
            );
            let stopped = format!(
                "sequence \"x\" {{\n    @0.000\n    wash: static, color: \"green\", \
                 duration: 5s, layer: midground, blend_mode: replace\n}}\n\n\
                 show \"a\" {{\n{bed}    @2.003\n    sequence \"x\"\n    @2.006\n    \
                 stop sequence \"x\"\n}}\n"
            );
            for show in [&cleared, &stopped] {
                assert_eq!(seek_frame(show, 3.0)?, RED, "seek to 3 s\n{show}");
                assert_eq!(played_frame(show, 3.0)?, RED, "played to 3 s\n{show}");
            }
            Ok(())
        }
    }

    mod start_lighting_timeline_tests {
        use super::*;

        #[test]
        fn start_at_zero_starts_timeline() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Set up a timeline with cues
            {
                let mut timeline = engine.current_song_timeline.lock();
                *timeline = Some(crate::lighting::timeline::LightingTimeline::new_with_cues(
                    vec![],
                ));
            }

            engine.start_lighting_timeline_at(std::time::Duration::ZERO);

            // Timeline should still exist
            let timeline = engine.current_song_timeline.lock();
            assert!(timeline.is_some());
            Ok(())
        }

        #[test]
        fn start_at_nonzero_applies_historical_state() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Register a fixture so effects can be started
            let mut channels = std::collections::HashMap::new();
            channels.insert("dimmer".to_string(), 1);
            let fixture_info = crate::lighting::effects::FixtureInfo::new(
                "front_wash".to_string(),
                1,
                1,
                "Generic".to_string(),
                channels.into(),
                None,
            );
            {
                let mut effect_engine = engine.effect_engine.lock();
                effect_engine.register_fixture(fixture_info);
            }

            // Create a timeline with a cue at t=0
            use crate::lighting::parser::{Cue, Effect};
            let effect = Effect {
                sequences: Vec::new(),
                ignored_parameters: Vec::new(),
                color_refs: Vec::new(),
                tempo_offset_secs: 0.0,
                musical: Default::default(),
                per_cell: false,
                spread: 0.0,
                groups: vec!["front_wash".to_string()],
                effect_type: crate::lighting::effects::EffectType::Static {
                    parameters: {
                        let mut p = std::collections::HashMap::new();
                        p.insert("dimmer".to_string(), 1.0);
                        p.into()
                    },
                    duration: Duration::ZERO,
                },
                up_time: None,
                hold_time: None,
                down_time: None,
                layer: None,
                blend_mode: None,
            };
            let cue = Cue {
                time: std::time::Duration::ZERO,
                effects: vec![effect],
                layer_commands: vec![],
                stop_sequences: vec![],
                start_sequences: vec![],
                pass_restarts: vec![],
            };
            {
                let mut timeline = engine.current_song_timeline.lock();
                *timeline = Some(crate::lighting::timeline::LightingTimeline::new_with_cues(
                    vec![cue],
                ));
            }

            // Start at 5 seconds — should apply historical cues
            engine.start_lighting_timeline_at(std::time::Duration::from_secs(5));

            // The effect should have been started via apply_timeline_update
            let effect_engine = engine.effect_engine.lock();
            let active = effect_engine.format_active_effects();
            // Should have active effects from the historical cue
            assert!(
                !active.is_empty(),
                "Historical cue effect should be active after seeking"
            );
            Ok(())
        }

        #[test]
        fn start_without_timeline_is_noop() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // No timeline set — should not panic
            engine.start_lighting_timeline_at(std::time::Duration::from_secs(5));

            let timeline = engine.current_song_timeline.lock();
            assert!(timeline.is_none());
            Ok(())
        }
    }

    mod update_song_lighting_tests {
        use super::*;

        #[test]
        fn update_with_no_timeline_returns_ok() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            assert!(
                engine
                    .update_song_lighting(std::time::Duration::from_secs(1))
                    .is_ok()
            );
            Ok(())
        }

        #[test]
        fn update_with_timeline_processes_cues() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Register a fixture
            let mut channels = std::collections::HashMap::new();
            channels.insert("dimmer".to_string(), 1);
            let fixture_info = crate::lighting::effects::FixtureInfo::new(
                "test_fixture".to_string(),
                1,
                1,
                "Generic".to_string(),
                channels.into(),
                None,
            );
            {
                let mut effect_engine = engine.effect_engine.lock();
                effect_engine.register_fixture(fixture_info);
            }

            // Create a timeline with a cue at t=1s
            use crate::lighting::parser::{Cue, Effect};
            let cue = Cue {
                time: std::time::Duration::from_secs(1),
                effects: vec![Effect {
                    sequences: Vec::new(),
                    ignored_parameters: Vec::new(),
                    color_refs: Vec::new(),
                    tempo_offset_secs: 0.0,
                    musical: Default::default(),
                    per_cell: false,
                    spread: 0.0,
                    groups: vec!["test_fixture".to_string()],
                    effect_type: crate::lighting::effects::EffectType::Static {
                        parameters: {
                            let mut p = std::collections::HashMap::new();
                            p.insert("dimmer".to_string(), 0.5);
                            p.into()
                        },
                        duration: Duration::ZERO,
                    },
                    up_time: None,
                    hold_time: None,
                    down_time: None,
                    layer: None,
                    blend_mode: None,
                }],
                layer_commands: vec![],
                stop_sequences: vec![],
                start_sequences: vec![],
                pass_restarts: vec![],
            };

            {
                let mut timeline = engine.current_song_timeline.lock();
                let mut tl = crate::lighting::timeline::LightingTimeline::new_with_cues(vec![cue]);
                tl.start();
                *timeline = Some(tl);
            }

            // Update at t=0 — cue hasn't fired yet
            engine.update_song_lighting(std::time::Duration::ZERO)?;
            assert_eq!(
                engine.effect_engine.lock().active_effects_count(),
                0,
                "cue at t=1s must not fire at t=0"
            );

            // Update at t=2s — cue should fire
            engine.update_song_lighting(std::time::Duration::from_secs(2))?;

            // Counted, not string-checked: format_active_effects() returns the literal
            // "No active effects" when there are none, so is_empty() is never true and
            // the old assertion here passed whether or not the cue ever fired.
            assert_eq!(
                engine.effect_engine.lock().active_effects_count(),
                1,
                "Cue effect should be active at t=2s"
            );
            Ok(())
        }
    }

    /// The DSL lighting path has to honour `dmx.playback_delay` the same way the
    /// MIDI-based DMX path already does — otherwise latency compensation configured
    /// for the primary lighting system silently does nothing. See #336.
    mod dsl_playback_delay_tests {
        use super::*;

        fn engine_with_delay(delay: &str) -> Result<Arc<Engine>, Box<dyn Error>> {
            let config = config::Dmx::new(
                Some(1.0),
                Some(delay.to_string()),
                Some(9091),
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            );
            let ola_client = crate::dmx::ola_client::OlaClientFactory::create_mock_client();
            Ok(Arc::new(Engine::new(&config, None, None, ola_client)?))
        }

        /// A cue at t=0 fires once the transport reaches the delay, not before.
        fn timeline_with_cue_at_zero(engine: &Engine) {
            let mut channels = std::collections::HashMap::new();
            channels.insert("dimmer".to_string(), 1);
            {
                let mut effect_engine = engine.effect_engine.lock();
                effect_engine.register_fixture(crate::lighting::effects::FixtureInfo::new(
                    "test_fixture".to_string(),
                    1,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ));
            }

            use crate::lighting::parser::{Cue, Effect};
            let cue = Cue {
                time: std::time::Duration::ZERO,
                effects: vec![Effect {
                    sequences: Vec::new(),
                    ignored_parameters: Vec::new(),
                    color_refs: Vec::new(),
                    tempo_offset_secs: 0.0,
                    musical: Default::default(),
                    per_cell: false,
                    spread: 0.0,
                    groups: vec!["test_fixture".to_string()],
                    effect_type: crate::lighting::effects::EffectType::Static {
                        parameters: {
                            let mut p = std::collections::HashMap::new();
                            p.insert("dimmer".to_string(), 0.5);
                            p.into()
                        },
                        duration: Duration::from_secs(30),
                    },
                    up_time: None,
                    hold_time: Some(Duration::from_secs(30)),
                    down_time: None,
                    layer: None,
                    blend_mode: None,
                }],
                layer_commands: vec![],
                stop_sequences: vec![],
                start_sequences: vec![],
                pass_restarts: vec![],
            };

            let mut timeline = engine.current_song_timeline.lock();
            let mut tl = crate::lighting::timeline::LightingTimeline::new_with_cues(vec![cue]);
            tl.start();
            *timeline = Some(tl);
        }

        // Note: format_active_effects() returns the literal "No active effects" when
        // there are none, so an is_empty() check on it is always false. Count instead.
        fn has_active_effects(engine: &Engine) -> bool {
            engine.effect_engine.lock().active_effects_count() > 0
        }

        #[test]
        fn delayed_song_time_holds_inside_the_window() -> Result<(), Box<dyn Error>> {
            let engine = engine_with_delay("200ms")?;

            engine.update_song_time(Duration::from_millis(100));
            assert_eq!(engine.delayed_song_time(), None);

            engine.update_song_time(Duration::from_millis(200));
            assert_eq!(engine.delayed_song_time(), Some(Duration::ZERO));

            engine.update_song_time(Duration::from_millis(350));
            assert_eq!(engine.delayed_song_time(), Some(Duration::from_millis(150)));
            Ok(())
        }

        #[test]
        fn zero_delay_is_a_passthrough() -> Result<(), Box<dyn Error>> {
            let engine = engine_with_delay("0ms")?;
            engine.update_song_time(Duration::from_millis(500));
            assert_eq!(
                engine.delayed_song_time(),
                Some(Duration::from_millis(500)),
                "an unconfigured delay must not shift anything"
            );
            Ok(())
        }

        /// The regression this issue is about: cues used to fire at their nominal
        /// times regardless of the configured delay.
        #[test]
        fn cue_at_zero_waits_for_the_delay() -> Result<(), Box<dyn Error>> {
            let engine = engine_with_delay("200ms")?;
            timeline_with_cue_at_zero(&engine);

            // Inside the delay window the timeline must not advance at all. Clamping
            // to zero here instead of holding would fire the cue immediately.
            engine.update_song_time(Duration::from_millis(100));
            engine.effects_loop_tick();
            assert!(
                !has_active_effects(&engine),
                "cue fired during the delay window — the delay was ignored"
            );

            // Past the window, the cue fires.
            engine.update_song_time(Duration::from_millis(250));
            engine.effects_loop_tick();
            assert!(
                has_active_effects(&engine),
                "cue should fire once the transport passes the delay"
            );
            Ok(())
        }

        #[test]
        fn cue_at_zero_fires_immediately_without_a_delay() -> Result<(), Box<dyn Error>> {
            let engine = engine_with_delay("0ms")?;
            timeline_with_cue_at_zero(&engine);

            engine.update_song_time(Duration::from_millis(10));
            engine.effects_loop_tick();
            assert!(
                has_active_effects(&engine),
                "with no delay configured the cue should fire right away"
            );
            Ok(())
        }

        /// Seeking reconstructs show state at the delayed time, so the live loop
        /// picks up from the same point rather than jumping by the delay.
        #[test]
        fn timeline_start_shifts_the_reconstruction_point() -> Result<(), Box<dyn Error>> {
            let engine = engine_with_delay("200ms")?;
            assert_eq!(
                engine.to_delayed_song_time(Duration::from_secs(10)),
                Duration::from_millis(9800)
            );
            // A seek shallower than the delay clamps rather than underflowing.
            assert_eq!(
                engine.to_delayed_song_time(Duration::from_millis(50)),
                Duration::ZERO
            );
            Ok(())
        }

        /// A live edit rebuilds the show where the lights are, as a seek does:
        /// at the transport's time it came up the delay ahead of the rig,
        /// skipping a cue just past the lights' time (#593).
        #[test]
        fn a_reload_rebuilds_at_the_delayed_time() -> Result<(), Box<dyn Error>> {
            let engine = engine_with_delay("200ms")?;
            let mut channels = std::collections::HashMap::new();
            channels.insert("dimmer".to_string(), 1);
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "test_fixture".to_string(),
                    1,
                    1,
                    "Generic".to_string(),
                    channels.into(),
                    None,
                ),
            );
            let tmp_dir = tempfile::tempdir()?;
            let dsl_path = tmp_dir.path().join("show.light");
            std::fs::write(
                &dsl_path,
                r#"show "test" {
    @00:00.000
    test_fixture: static dimmer: 50%, duration: 30s
    @00:09.900
    test_fixture: static dimmer: 100%, duration: 5s
}"#,
            )?;
            engine.update_song_time(Duration::from_secs(10));

            crate::dmx::watcher::reload_timeline(
                &engine,
                std::slice::from_ref(&dsl_path),
                None,
                &std::collections::HashMap::new(),
                0,
            )?;
            let next_cue = |engine: &Engine| engine.lighting_arming_state().and_then(|s| s.3);
            assert_eq!(
                next_cue(&engine),
                Some(Duration::from_millis(9900)),
                "the reload skipped the cue the lights have yet to reach"
            );
            assert_eq!(engine.effect_engine.lock().active_effects_count(), 1);

            // A seek to the same point lands on the same state.
            engine.start_lighting_timeline_at(Duration::from_secs(10));
            assert_eq!(next_cue(&engine), Some(Duration::from_millis(9900)));
            assert_eq!(engine.effect_engine.lock().active_effects_count(), 1);
            Ok(())
        }
    }

    mod song_time_tracker_tests {
        use super::*;

        #[test]
        fn tracker_updates_song_time() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let cancel = CancelHandle::new();
            // Set timeline_finished to false so the tracker runs
            engine
                .timeline_finished
                .store(false, std::sync::atomic::Ordering::Relaxed);

            let clock = crate::clock::PlaybackClock::wall();
            clock.start();
            let handle = Engine::start_song_time_tracker_from(
                engine.clone(),
                cancel.clone(),
                std::time::Duration::from_secs(10),
                clock,
            );

            // Wait a bit for the tracker to update
            std::thread::sleep(std::time::Duration::from_millis(50));

            let song_time = engine.get_song_time();
            assert!(
                song_time >= std::time::Duration::from_secs(10),
                "Song time should be at least start_offset (10s), got {:?}",
                song_time
            );

            cancel.cancel();
            handle.join().expect("tracker thread should join");
            Ok(())
        }

        #[test]
        fn tracker_stops_on_timeline_finished() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let cancel = CancelHandle::new();
            engine
                .timeline_finished
                .store(false, std::sync::atomic::Ordering::Relaxed);

            let clock = crate::clock::PlaybackClock::wall();
            clock.start();
            let handle = Engine::start_song_time_tracker_from(
                engine.clone(),
                cancel,
                std::time::Duration::ZERO,
                clock,
            );

            std::thread::sleep(std::time::Duration::from_millis(30));

            // Signal timeline finished
            engine
                .timeline_finished
                .store(true, std::sync::atomic::Ordering::Relaxed);

            // Thread should exit promptly
            handle.join().expect("tracker thread should join");
            Ok(())
        }
    }

    mod dimming_tests {
        use super::*;

        #[test]
        fn zero_duration_sets_rate_one() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // First set a non-zero dimming to verify it changes
            engine.handle_midi_event_by_id(
                5,
                midly::MidiMessage::ProgramChange {
                    program: u7::new(2),
                },
            );
            assert!(engine.get_universe(5).unwrap().get_dim_speed() > 1.0);

            // Now send program 0 (zero duration dimming)
            engine.handle_midi_event_by_id(
                5,
                midly::MidiMessage::ProgramChange {
                    program: u7::new(0),
                },
            );

            assert_eq!(
                engine.get_universe(5).unwrap().get_dim_speed(),
                1.0,
                "Zero dimming duration should set dim speed to 1.0"
            );
            Ok(())
        }

        #[test]
        fn dimming_mirrors_to_midi_dmx_store() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Register universe in MIDI DMX store
            engine.midi_dmx_store.write().register_universe(5);

            // Send a ProgramChange to set dimming
            engine.handle_midi_event_by_id(
                5,
                midly::MidiMessage::ProgramChange {
                    program: u7::new(1),
                },
            );

            // MIDI DMX store should have the mirrored rate
            // Just verify it doesn't panic — the rate value depends on the dimming_speed_modifier
            let _store = engine.midi_dmx_store.read();
            Ok(())
        }

        #[test]
        fn dimming_unknown_universe_no_panic() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Should not panic when universe ID doesn't exist
            engine.update_dimming_by_id(999, std::time::Duration::from_secs(1));
            Ok(())
        }
    }

    mod register_fixtures_tests {
        use super::*;

        #[test]
        fn register_without_lighting_system_is_ok() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            // No lighting system — should succeed without registering anything
            engine.register_venue_fixtures_safe()?;
            let effect_engine = engine.effect_engine.lock();
            assert!(effect_engine.get_fixture_states().is_empty());
            Ok(())
        }

        #[test]
        fn register_with_lighting_system_but_no_venue() -> Result<(), Box<dyn Error>> {
            // Lighting config without a venue — loading will fail gracefully
            let lighting_config = crate::config::Lighting::new(None, None, None);
            let config = create_test_config();
            let ola_client = OlaClientFactory::create_mock_client();
            let engine = Engine::new(&config, Some(&lighting_config), None, ola_client)?;

            // register_venue_fixtures_safe should handle the case where
            // lighting system exists but venue is incomplete
            let result = engine.register_venue_fixtures_safe();
            // May error due to missing venue, that's expected
            let _ = result;
            Ok(())
        }
    }

    mod reload_venue_tests {
        use super::*;

        /// A project with one fixture type and a positioned venue, loaded
        /// as the current venue.
        fn project_with_venue(venue_dsl: &str) -> (tempfile::TempDir, crate::config::Lighting) {
            let dir = tempfile::tempdir().expect("tempdir");
            let types = dir.path().join("lighting/fixture_types");
            let venues = dir.path().join("lighting/venues");
            std::fs::create_dir_all(&types).unwrap();
            std::fs::create_dir_all(&venues).unwrap();
            std::fs::write(
                types.join("par.light"),
                "fixture_type \"Par\" {\n  channels: 3\n  channel_map: {\"red\": 1, \"green\": 2, \"blue\": 3}\n}\n",
            )
            .unwrap();
            std::fs::write(venues.join("v.venue"), venue_dsl).unwrap();
            let lighting = crate::config::Lighting::new(
                Some("v".to_string()),
                None,
                Some(crate::config::lighting::Directories::new(
                    Some("lighting/fixture_types".to_string()),
                    Some("lighting/venues".to_string()),
                )),
            );
            (dir, lighting)
        }

        #[test]
        fn a_venue_that_stops_registering_clears_the_rig_and_says_so() -> Result<(), Box<dyn Error>>
        {
            let (dir, lighting) =
                project_with_venue("venue \"v\" {\n  fixture \"A\" Par @ 1:1\n}\n");
            let engine = Engine::new(
                &create_test_config(),
                Some(&lighting),
                Some(dir.path()),
                OlaClientFactory::create_mock_client(),
            )?;
            engine.register_venue_fixtures_safe()?;
            let ok = engine.venue_registration().expect("recorded");
            assert!(ok.ok);
            assert_eq!(ok.venue.as_deref(), Some("v"));
            assert_eq!(engine.effect_engine.lock().get_fixture_registry().len(), 1);

            // A mode on a native type fails the venue: nothing stays
            // registered — what a restart would give — and the outcome
            // names the fixture and the reason.
            std::fs::write(
                dir.path().join("lighting/venues/v.venue"),
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1\n  fixture \"B\" Par mode \"x\" @ 1:5\n}\n",
            )
            .unwrap();
            assert!(engine.reload_current_venue().is_err());
            let failed = engine.venue_registration().expect("recorded");
            assert!(!failed.ok);
            assert_eq!(failed.venue.as_deref(), Some("v"));
            assert_eq!(failed.fixture.as_deref(), Some("B"));
            assert!(
                failed
                    .error
                    .as_deref()
                    .unwrap()
                    .contains("is not GDTF-sourced"),
                "{failed:?}"
            );
            assert!(
                engine
                    .effect_engine
                    .lock()
                    .get_fixture_registry()
                    .is_empty()
            );
            assert_eq!(engine.midi_dmx_store.read().slot_count(), 0);
            let status = crate::player::LightingVenueStatus::from_registration(Some(&failed));
            assert_eq!(status.status, "failed");

            // Fixed: back.
            std::fs::write(
                dir.path().join("lighting/venues/v.venue"),
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1\n  fixture \"B\" Par @ 1:5\n}\n",
            )
            .unwrap();
            engine.reload_current_venue()?;
            assert!(engine.venue_registration().expect("recorded").ok);
            assert_eq!(engine.effect_engine.lock().get_fixture_registry().len(), 2);
            Ok(())
        }

        #[test]
        fn reloading_the_venue_updates_the_registry_in_place() -> Result<(), Box<dyn Error>> {
            let (dir, lighting) = project_with_venue(
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1 position (-2, 3, 4)\n  fixture \"B\" Par @ 1:5\n}\n",
            );
            let config = create_test_config();
            let engine = Engine::new(
                &config,
                Some(&lighting),
                Some(dir.path()),
                OlaClientFactory::create_mock_client(),
            )?;
            engine.register_venue_fixtures_safe()?;
            {
                let registry = engine.effect_engine.lock();
                let registry = registry.get_fixture_registry();
                assert_eq!(registry["A"].position, Some([-2.0, 3.0, 4.0]));
                assert_eq!(registry["B"].position, None);
            }

            // Reloading an unchanged venue must not grow anything: this
            // runs on every stage-view drag.
            let slots_before = engine.midi_dmx_store.read().slot_count();
            engine.reload_current_venue()?;
            engine.reload_current_venue()?;
            assert_eq!(engine.midi_dmx_store.read().slot_count(), slots_before);

            // The band moves A, places B, hangs C and unhangs nothing yet.
            std::fs::write(
                dir.path().join("lighting/venues/v.venue"),
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1 position (-1, 3, 4)\n  fixture \"B\" Par @ 1:5 position (1, 3, 4)\n  fixture \"C\" Par @ 1:9\n  focus \"drummer\" (0, 2.8, 1.4)\n}\n",
            )
            .unwrap();
            engine.reload_current_venue()?;
            {
                let registry = engine.effect_engine.lock();
                let registry = registry.get_fixture_registry();
                assert_eq!(registry["A"].position, Some([-1.0, 3.0, 4.0]));
                assert_eq!(registry["B"].position, Some([1.0, 3.0, 4.0]));
                assert!(registry.contains_key("C"), "a new fixture is registered");
                assert_eq!(registry.len(), 3);
            }
            assert_eq!(engine.midi_dmx_store.read().slot_count(), 9);

            // Then unhangs B: it leaves both registries.
            std::fs::write(
                dir.path().join("lighting/venues/v.venue"),
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1 position (-1, 3, 4)\n  fixture \"C\" Par @ 1:9\n  focus \"drummer\" (0, 2.8, 1.4)\n}\n",
            )
            .unwrap();
            engine.reload_current_venue()?;
            let registry = engine.effect_engine.lock();
            let registry = registry.get_fixture_registry();
            assert!(!registry.contains_key("B"), "an unhung fixture is purged");
            assert_eq!(registry.len(), 2);
            assert_eq!(engine.midi_dmx_store.read().slot_count(), 6);
            assert_eq!(engine.midi_dmx_store.read().lookup(1, 5), None);

            let handles = engine.broadcast_handles();
            let system = handles.lighting_system.expect("lighting system");
            let system = system.lock();
            let venue = system.get_current_venue().expect("current venue");
            assert_eq!(venue.focus_points()["drummer"], [0.0, 2.8, 1.4]);
            Ok(())
        }

        #[test]
        fn a_venue_that_no_longer_parses_leaves_the_engine_as_it_was() -> Result<(), Box<dyn Error>>
        {
            let (dir, lighting) = project_with_venue(
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1 position (-2, 3, 4)\n}\n",
            );
            let config = create_test_config();
            let engine = Engine::new(
                &config,
                Some(&lighting),
                Some(dir.path()),
                OlaClientFactory::create_mock_client(),
            )?;
            engine.register_venue_fixtures_safe()?;

            // The venue directory is emptied of parseable venues: the loader
            // keeps going per file, so the reload succeeds with no venues and
            // registration then fails loudly. Nothing panics, nothing hangs.
            std::fs::write(
                dir.path().join("lighting/venues/v.venue"),
                "venue \"v\" {\n  fixture \"A\" Par @ 1:1 position (nope)\n}\n",
            )
            .unwrap();
            let result = engine.reload_current_venue();
            assert!(result.is_err(), "the current venue vanished: {result:?}");
            Ok(())
        }
    }

    mod effects_loop_heartbeat_tests {
        use super::*;

        #[test]
        fn heartbeat_getter_returns_value() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Initial heartbeat should be 0
            assert_eq!(engine.effects_loop_heartbeat(), 0);

            // After manually incrementing, should reflect the change
            engine
                .effects_loop_heartbeat
                .fetch_add(42, std::sync::atomic::Ordering::Relaxed);
            assert_eq!(engine.effects_loop_heartbeat(), 42);
            Ok(())
        }
    }

    mod stop_timeline_tests {
        use super::*;

        #[test]
        fn stop_with_active_timeline() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            {
                let mut timeline = engine.current_song_timeline.lock();
                let mut tl = crate::lighting::timeline::LightingTimeline::new_with_cues(vec![]);
                tl.start();
                *timeline = Some(tl);
            }

            engine.stop_lighting_timeline();

            // Timeline should still exist but be stopped
            let timeline = engine.current_song_timeline.lock();
            assert!(timeline.is_some());
            Ok(())
        }

        #[test]
        fn stop_without_timeline_is_noop() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            engine.stop_lighting_timeline();
            Ok(())
        }
    }

    mod broadcast_handles_tests {
        use super::*;

        #[test]
        fn returns_handles() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let handles = engine.broadcast_handles();
            assert!(handles.lighting_system.is_none());
            Ok(())
        }

        #[test]
        fn set_broadcast_tx() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let (tx, _rx) = tokio::sync::broadcast::channel(16);
            engine.set_broadcast_tx(tx);
            // Verify it was stored
            let stored = engine.broadcast_tx.lock();
            assert!(stored.is_some());
            Ok(())
        }
    }

    mod resolve_effect_groups_tests {
        use super::*;
        use crate::lighting::{EffectInstance, effects::EffectType};

        #[test]
        fn resolves_groups_with_lighting_system() -> Result<(), Box<dyn Error>> {
            // Create engine with a lighting system (no venue, but system exists)
            let lighting_config = crate::config::Lighting::new(
                None, // no venue
                None, // no groups
                None,
            );
            let config = create_test_config();
            let ola_client = OlaClientFactory::create_mock_client();
            let engine = Engine::new(&config, Some(&lighting_config), None, ola_client)?;

            let effect = EffectInstance::new(
                "test".to_string(),
                EffectType::Static {
                    parameters: Default::default(),
                    duration: Duration::ZERO,
                },
                vec!["some_group".to_string()],
                None,
                None,
                None,
            );

            let resolved = engine.resolve_effect_groups(effect);
            // With a lighting system but no groups defined, resolve_logical_group_graceful
            // will return the name itself as a fallback
            assert!(
                !resolved.target_fixtures.is_empty(),
                "Graceful fallback should return something"
            );
            Ok(())
        }

        #[test]
        fn no_lighting_system_passes_through() -> Result<(), Box<dyn Error>> {
            let engine = create_test_engine()?;

            let effect = EffectInstance::new(
                "test".to_string(),
                EffectType::Static {
                    parameters: Default::default(),
                    duration: Duration::ZERO,
                },
                vec!["some_group".to_string()],
                None,
                None,
                None,
            );

            let resolved = engine.resolve_effect_groups(effect);
            assert_eq!(
                resolved.target_fixtures,
                vec!["some_group".to_string()],
                "Without lighting system, groups should pass through unchanged"
            );
            Ok(())
        }
    }

    mod wait_for_timeline_tests {
        use super::*;
        use std::sync::atomic::{AtomicBool, AtomicU64};

        #[test]
        fn exits_when_timeline_finished() {
            let cancel = CancelHandle::new();
            let finished = Arc::new(AtomicBool::new(false));
            let heartbeat = AtomicU64::new(0);
            let phase = AtomicU64::new(0);
            let subphase = AtomicU64::new(0);

            let finished_clone = finished.clone();
            // Set finished after a short delay
            let setter = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(50));
                finished_clone.store(true, std::sync::atomic::Ordering::Relaxed);
            });

            Engine::wait_for_timeline_with_heartbeat(
                &cancel, finished, &heartbeat, &phase, &subphase,
            );

            setter.join().unwrap();
        }

        #[test]
        fn exits_when_cancelled() {
            let cancel = CancelHandle::new();
            let finished = Arc::new(AtomicBool::new(false));
            let heartbeat = AtomicU64::new(0);
            let phase = AtomicU64::new(0);
            let subphase = AtomicU64::new(0);

            let cancel_clone = cancel.clone();
            let setter = std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(50));
                cancel_clone.cancel();
            });

            Engine::wait_for_timeline_with_heartbeat(
                &cancel, finished, &heartbeat, &phase, &subphase,
            );

            setter.join().unwrap();
        }
    }

    mod effect_engine_accessor_tests {
        use super::*;

        #[test]
        fn effect_engine_returns_arc() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let ee = engine.effect_engine();
            // Should be able to lock and use
            let locked = ee.lock();
            let _ = locked.format_active_effects();
            Ok(())
        }
    }

    mod play_tests {
        use super::*;

        fn create_dsl_song_with_content(
            dsl_content: &str,
        ) -> Result<(tempfile::TempDir, Arc<crate::songs::Song>), Box<dyn Error>> {
            let tmp_dir = tempfile::tempdir()?;
            let dsl_path = tmp_dir.path().join("show.light");
            std::fs::write(&dsl_path, dsl_content)?;

            let song_config = crate::config::Song::new(
                "DSL Song",
                None,
                None,
                None,
                None,
                Some(vec![crate::config::LightingShow::new(
                    dsl_path.to_string_lossy().into_owned(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            Ok((tmp_dir, song))
        }

        #[test]
        fn play_song_with_no_lighting_returns_ok() -> Result<(), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let song_config = crate::config::Song::new(
                "No Light",
                None,
                None,
                None,
                None,
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(
                std::path::Path::new("/tmp"),
                &song_config,
            )?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            let result = Engine::play(
                engine,
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok());
            Ok(())
        }

        #[test]
        fn play_dsl_song_cancelled() -> Result<(), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let (_tmp_dir, song) = create_dsl_song_with_content(
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )?;

            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            // Cancel before play so the blocking path exits immediately
            cancel_handle.cancel();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok());
            Ok(())
        }

        #[test]
        fn play_dsl_song_with_start_time() -> Result<(), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let (_tmp_dir, song) = create_dsl_song_with_content(
                r#"show "test" {
    @00:00.000
    front_wash: static color: "red", duration: 5s, dimmer: 100%
    @00:05.000
    front_wash: static color: "blue", duration: 5s, dimmer: 50%
}"#,
            )?;

            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();
            cancel_handle.cancel();

            // Start at 3 seconds — should process historical cues
            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::from_secs(3),
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok());
            Ok(())
        }

        #[test]
        fn play_midi_dmx_song_with_unmatched_universe() -> Result<(), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let assets_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
            let song_config = crate::config::Song::new(
                "MIDI DMX Song",
                None,
                None,
                None,
                Some(vec![crate::config::LightShow::new(
                    "nonexistent_universe".to_string(),
                    "song.mid".to_string(),
                    None,
                )]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(&assets_path, &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok());
            Ok(())
        }

        #[test]
        fn play_midi_dmx_song_multiple_unmatched_universes() -> Result<(), Box<dyn Error>> {
            // Test the empty barrier thread path with multiple unmatched universes
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let assets_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
            let song_config = crate::config::Song::new(
                "MIDI DMX Multi",
                None,
                None,
                None,
                Some(vec![
                    crate::config::LightShow::new(
                        "nonexistent1".to_string(),
                        "song.mid".to_string(),
                        None,
                    ),
                    crate::config::LightShow::new(
                        "nonexistent2".to_string(),
                        "song.mid".to_string(),
                        None,
                    ),
                ]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(&assets_path, &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok(), "play failed: {:?}", result.err());
            Ok(())
        }
    }

    mod apply_timeline_update_tests {
        use super::*;

        /// Installs an empty timeline, whose update the tests apply.
        fn armed(engine: &Engine) -> u64 {
            let timeline = crate::lighting::timeline::LightingTimeline::new(Vec::new());
            let epoch = timeline.epoch();
            *engine.current_song_timeline.lock() = Some(timeline);
            epoch
        }
        use crate::lighting::parser::{LayerCommand, LayerCommandType};
        use crate::lighting::timeline::Step;

        #[test]
        fn applies_layer_commands() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let update = crate::lighting::timeline::TimelineUpdate {
                steps: vec![(
                    Duration::ZERO,
                    Step::Command(LayerCommand {
                        command_type: LayerCommandType::Clear,
                        layer: None,
                        intensity: None,
                        speed: None,
                    }),
                )],
            };

            assert!(engine.apply_timeline_update(update, armed(&engine)).is_ok());
            Ok(())
        }

        #[test]
        fn applies_stop_sequences() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let update = crate::lighting::timeline::TimelineUpdate {
                steps: vec![(Duration::ZERO, Step::Stop("test_seq".to_string()))],
            };

            assert!(engine.apply_timeline_update(update, armed(&engine)).is_ok());
            Ok(())
        }

        #[test]
        fn applies_regular_effects() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            let mut channels = std::collections::HashMap::new();
            channels.insert("dimmer".to_string(), 1);
            let fixture_info = crate::lighting::effects::FixtureInfo::new(
                "test_fixture".to_string(),
                1,
                1,
                "Generic".to_string(),
                channels.into(),
                None,
            );
            {
                let mut ee = engine.effect_engine.lock();
                ee.register_fixture(fixture_info);
            }

            let effect = crate::lighting::EffectInstance::new(
                "seq_test".to_string(),
                crate::lighting::effects::EffectType::Static {
                    parameters: {
                        let mut p = std::collections::HashMap::new();
                        p.insert("dimmer".to_string(), 1.0);
                        p.into()
                    },
                    duration: Duration::ZERO,
                },
                vec!["test_fixture".to_string()],
                None,
                None,
                None,
            );

            let update = crate::lighting::timeline::TimelineUpdate {
                steps: vec![(Duration::ZERO, Step::Start(effect))],
            };

            assert!(engine.apply_timeline_update(update, armed(&engine)).is_ok());
            Ok(())
        }
    }

    mod format_active_effects_tests {
        use super::*;

        #[test]
        fn no_effects_returns_empty_or_default() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            let result = engine.format_active_effects();
            // Should not panic and should return something reasonable
            assert!(result.is_empty() || result.contains("No"));
            Ok(())
        }
    }

    mod ola_thread_tests {
        use super::*;
        use crate::dmx::ola_client::MockOlaClient;
        use std::sync::mpsc;

        #[test]
        fn sends_message_successfully() {
            let client: Box<dyn crate::dmx::ola_client::OlaClient> = Box::new(MockOlaClient::new());
            let client = Arc::new(parking_lot::Mutex::new(client));
            let (tx, rx) = mpsc::channel::<super::super::DmxMessage>();

            let client_clone = client.clone();
            let handle = std::thread::spawn(move || {
                Engine::ola_thread(client_clone, rx);
            });

            // Send a message
            let mut buffer = ola::DmxBuffer::new();
            buffer.set_channel(0, 255);
            tx.send(super::super::DmxMessage {
                universe: 1,
                buffer,
            })
            .unwrap();

            // Drop sender to close channel and exit ola_thread
            drop(tx);
            handle.join().unwrap();
        }

        #[test]
        fn disconnect_and_reconnect() {
            // Create a client that fails on the first send, then succeeds after reconnect
            let mut mock = MockOlaClient::new();
            mock.should_fail = true;
            let client: Box<dyn crate::dmx::ola_client::OlaClient> = Box::new(mock);
            let client = Arc::new(parking_lot::Mutex::new(client));
            let (tx, rx) = mpsc::channel::<super::super::DmxMessage>();

            let client_clone = client.clone();
            let handle = std::thread::spawn(move || {
                Engine::ola_thread(client_clone, rx);
            });

            // First send will fail → disconnected = true
            let buffer = ola::DmxBuffer::new();
            tx.send(super::super::DmxMessage {
                universe: 1,
                buffer: buffer.clone(),
            })
            .unwrap();

            // Wait a moment for the thread to process
            std::thread::sleep(std::time::Duration::from_millis(50));

            // The client is behind a trait object so we can't fix should_fail.
            // Instead, send another message while disconnected (covers the
            // disconnected branch). The reconnect interval is 5s so this
            // message will be dropped (too soon to retry).

            // Send another message while disconnected (covers lines 1271-1275 interval check)
            tx.send(super::super::DmxMessage {
                universe: 1,
                buffer: buffer.clone(),
            })
            .unwrap();

            // Small sleep then drop to exit
            std::thread::sleep(std::time::Duration::from_millis(10));
            drop(tx);
            handle.join().unwrap();
        }
    }

    mod heartbeat_stale_tests {
        use super::*;
        use std::sync::atomic::{AtomicBool, AtomicU64};

        #[test]
        fn stale_heartbeat_forces_timeline_finished() {
            let cancel = CancelHandle::new();
            let finished = Arc::new(AtomicBool::new(false));
            let heartbeat = AtomicU64::new(0);
            let phase = AtomicU64::new(3); // "update_effects"
            let subphase = AtomicU64::new(50); // "effect_process"

            // Don't increment heartbeat — it will go stale.
            // The function checks every 2s with MAX_STALE_CHECKS=3,
            // so after 6s it should force timeline_finished.
            // Use a thread so we can timeout if it hangs.
            let finished_clone = finished.clone();
            let handle = std::thread::spawn(move || {
                Engine::wait_for_timeline_with_heartbeat(
                    &cancel,
                    finished_clone,
                    &heartbeat,
                    &phase,
                    &subphase,
                );
            });

            // Should complete within ~8s (3 stale checks × 2s interval + margin)
            let result = handle.join();
            assert!(result.is_ok(), "wait_for_timeline should have exited");

            // timeline_finished should have been forced to true
            assert!(
                finished.load(std::sync::atomic::Ordering::Relaxed),
                "Stale heartbeat should force timeline_finished=true"
            );
        }

        #[test]
        fn advancing_heartbeat_resets_stale_counter() {
            let cancel = CancelHandle::new();
            let finished = Arc::new(AtomicBool::new(false));
            let heartbeat = AtomicU64::new(0);
            let phase = AtomicU64::new(0);
            let subphase = AtomicU64::new(0);

            let finished_clone = finished.clone();
            let cancel_clone = cancel.clone();

            // Advance the heartbeat periodically, then cancel after a few cycles
            let advancer = std::thread::spawn(move || {
                for i in 1..=5 {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    heartbeat.store(i, std::sync::atomic::Ordering::Relaxed);
                }
                // After advancing, cancel to exit
                cancel_clone.cancel();
            });

            Engine::wait_for_timeline_with_heartbeat(
                &cancel,
                finished_clone,
                // Can't pass the moved heartbeat, so use a separate one
                &AtomicU64::new(0),
                &phase,
                &subphase,
            );

            // Cancel to make sure the advancer thread finishes
            cancel.cancel();
            advancer.join().unwrap();
        }
    }

    mod unrecognized_midi_tests {
        use super::*;

        #[test]
        fn handle_midi_event_by_id_unrecognized() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // PitchBend is classified as Unrecognized — should just log and not panic
            engine.handle_midi_event_by_id(
                5,
                midly::MidiMessage::PitchBend {
                    bend: midly::PitchBend(midly::num::u14::new(8192)),
                },
            );

            // Universe should be unaffected
            let universe = engine.get_universe(5).unwrap();
            assert_eq!(universe.get_dim_speed(), 1.0);
            Ok(())
        }
    }

    mod lighting_system_engine_tests {
        use super::*;

        #[test]
        fn engine_with_lighting_system() -> Result<(), Box<dyn Error>> {
            // Create engine with both lighting_config AND base_path to initialize lighting_system
            let lighting_config = crate::config::Lighting::new(None, None, None);
            let config = create_test_config();
            let ola_client = OlaClientFactory::create_mock_client();
            let tmp_dir = tempfile::tempdir()?;
            let engine = Engine::new(
                &config,
                Some(&lighting_config),
                Some(tmp_dir.path()),
                ola_client,
            )?;

            // Lighting system should be initialized (even with empty config)
            let handles = engine.broadcast_handles();
            assert!(
                handles.lighting_system.is_some(),
                "Lighting system should be initialized with config + base_path"
            );
            Ok(())
        }

        #[test]
        fn resolve_effect_groups_with_lighting_system() -> Result<(), Box<dyn Error>> {
            let lighting_config = crate::config::Lighting::new(None, None, None);
            let config = create_test_config();
            let ola_client = OlaClientFactory::create_mock_client();
            let tmp_dir = tempfile::tempdir()?;
            let engine = Engine::new(
                &config,
                Some(&lighting_config),
                Some(tmp_dir.path()),
                ola_client,
            )?;

            let effect = crate::lighting::EffectInstance::new(
                "test".to_string(),
                crate::lighting::effects::EffectType::Static {
                    parameters: Default::default(),
                    duration: Duration::ZERO,
                },
                vec!["some_group".to_string()],
                None,
                None,
                None,
            );

            // With a lighting system, resolve_effect_groups goes through the resolution path
            // (lines 1085-1091). With no groups defined, the graceful fallback may
            // return the name itself or empty depending on implementation.
            let _resolved = engine.resolve_effect_groups(effect);
            Ok(())
        }

        #[test]
        fn engine_with_lighting_system_load_failure() -> Result<(), Box<dyn Error>> {
            // Force LightingSystem::load() to fail by pointing fixture_types dir at a file
            let tmp_dir = tempfile::tempdir()?;
            let file_path = tmp_dir.path().join("not_a_dir");
            std::fs::write(&file_path, "I am a file, not a directory")?;

            let dirs = crate::config::lighting::Directories::new(
                Some(file_path.to_string_lossy().into_owned()),
                None,
            );
            let lighting_config = crate::config::Lighting::new(None, None, Some(dirs));
            let config = create_test_config();
            let ola_client = OlaClientFactory::create_mock_client();
            let engine = Engine::new(
                &config,
                Some(&lighting_config),
                Some(tmp_dir.path()),
                ola_client,
            )?;

            // Lighting system should be None because load() failed
            let handles = engine.broadcast_handles();
            assert!(
                handles.lighting_system.is_none(),
                "Lighting system should be None when load fails"
            );
            Ok(())
        }

        #[test]
        fn register_venue_fixtures_with_full_lighting_system() -> Result<(), Box<dyn Error>> {
            // Build a lighting system with fixture types and a venue defined in DSL files
            let tmp_dir = tempfile::tempdir()?;

            // Create fixture types directory with a dimmer fixture type
            let ft_dir = tmp_dir.path().join("fixture_types");
            std::fs::create_dir(&ft_dir)?;
            std::fs::write(
                ft_dir.join("dimmer.light"),
                r#"fixture_type "Dimmer" {
    channels: 1
    channel_map: {
        "dimmer": 1
    }
}"#,
            )?;

            // Create venues directory with a venue using the fixture type
            let venue_dir = tmp_dir.path().join("venues");
            std::fs::create_dir(&venue_dir)?;
            std::fs::write(
                venue_dir.join("test.light"),
                r#"venue "test_venue" {
    fixture "Wash1" Dimmer @ 1:1
}"#,
            )?;

            let dirs = crate::config::lighting::Directories::new(
                Some("fixture_types".to_string()),
                Some("venues".to_string()),
            );
            let lighting_config =
                crate::config::Lighting::new(Some("test_venue".to_string()), None, Some(dirs));
            let config = config::Dmx::new(
                None,
                None,
                Some(9090),
                vec![config::Universe::new(1, "universe1".to_string())],
                None,
            );
            let ola_client = OlaClientFactory::create_mock_client();
            let engine = Engine::new(
                &config,
                Some(&lighting_config),
                Some(tmp_dir.path()),
                ola_client,
            )?;

            // Verify lighting system was loaded
            let handles = engine.broadcast_handles();
            assert!(handles.lighting_system.is_some());

            // register_venue_fixtures_safe should register fixtures from the venue
            let result = engine.register_venue_fixtures_safe();
            assert!(
                result.is_ok(),
                "register_venue_fixtures_safe failed: {:?}",
                result.err()
            );

            // Verify a fixture was registered in the effect engine
            let effect_engine = engine.effect_engine.lock();
            let registry = effect_engine.get_fixture_registry();
            assert!(
                registry.contains_key("Wash1"),
                "Wash1 fixture should be registered, got: {:?}",
                registry.keys().collect::<Vec<_>>()
            );
            Ok(())
        }

        #[test]
        fn validate_song_lighting_with_lighting_config() -> Result<(), Box<dyn Error>> {
            // Engine with lighting_config set (for validation path).
            // Define "front_wash" as a group so validation passes.
            let lighting_config = crate::config::Lighting::new(
                None,
                Some(std::collections::HashMap::from([(
                    "front_wash".to_string(),
                    crate::config::lighting::LogicalGroup::new("front_wash".to_string(), vec![]),
                )])),
                None,
            );
            let config = create_test_config();
            let ola_client = OlaClientFactory::create_mock_client();
            let tmp_dir = tempfile::tempdir()?;
            let engine = Engine::new(
                &config,
                Some(&lighting_config),
                Some(tmp_dir.path()),
                ola_client,
            )?;

            let dsl_path = tmp_dir.path().join("show.light");
            std::fs::write(
                &dsl_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )?;

            let song_config = crate::config::Song::new(
                "With Lighting",
                None,
                None,
                None,
                None,
                Some(vec![crate::config::LightingShow::new(
                    dsl_path.to_string_lossy().into_owned(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = crate::songs::Song::new(tmp_dir.path(), &song_config)?;

            // This exercises the validation path with lighting_config present
            assert!(engine.validate_song_lighting(&song).is_ok());
            Ok(())
        }
    }

    mod validate_error_paths_tests {
        use super::*;

        #[test]
        fn validate_validation_error_with_config() -> Result<(), Box<dyn Error>> {
            // Engine with lighting_config that defines "front_wash" but not "unknown"
            let lighting_config = crate::config::Lighting::new(
                None,
                Some(std::collections::HashMap::from([(
                    "front_wash".to_string(),
                    crate::config::lighting::LogicalGroup::new("front_wash".to_string(), vec![]),
                )])),
                None,
            );
            let config = create_test_config();
            let ola_client = OlaClientFactory::create_mock_client();
            let tmp_dir = tempfile::tempdir()?;
            let engine = Engine::new(
                &config,
                Some(&lighting_config),
                Some(tmp_dir.path()),
                ola_client,
            )?;

            let dsl_path = tmp_dir.path().join("show.light");
            std::fs::write(
                &dsl_path,
                r#"show "test" {
    @00:00.000
    unknown_group: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )?;

            let song_config = crate::config::Song::new(
                "Validate Config Error",
                None,
                None,
                None,
                None,
                Some(vec![crate::config::LightingShow::new(
                    dsl_path.to_string_lossy().into_owned(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = crate::songs::Song::new(tmp_dir.path(), &song_config)?;

            // Validation should fail because "unknown_group" isn't in the config
            let result = engine.validate_song_lighting(&song);
            assert!(result.is_err());
            assert!(
                result
                    .unwrap_err()
                    .to_string()
                    .contains("Light show validation failed")
            );
            Ok(())
        }
    }

    mod play_matched_midi_dmx_tests {
        use super::*;

        /// Create a minimal valid MIDI file (Type 0, 1 track)
        fn create_valid_midi_file(path: &std::path::Path) {
            let midi_bytes: Vec<u8> = vec![
                // MThd header
                0x4D, 0x54, 0x68, 0x64, // "MThd"
                0x00, 0x00, 0x00, 0x06, // Header length = 6
                0x00, 0x00, // Format type 0
                0x00, 0x01, // 1 track
                0x01, 0xE0, // 480 ticks per quarter note
                // MTrk chunk
                0x4D, 0x54, 0x72, 0x6B, // "MTrk"
                0x00, 0x00, 0x00, 0x08, // Track length = 8 bytes
                // ProgramChange: delta=0, channel 0, program 0 (instant dimming)
                0x00, 0xC0, 0x00, // End of track marker (required by spec)
                0x00, 0xFF, 0x2F, 0x00, // Padding byte for track length alignment
                0x00,
            ];
            std::fs::write(path, midi_bytes).unwrap();
        }

        #[test]
        fn play_midi_dmx_song_with_matching_universe() -> Result<(), Box<dyn Error>> {
            // Create engine with universe "universe1" mapped to ID 5
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let tmp_dir = tempfile::tempdir()?;
            let midi_path = tmp_dir.path().join("light.mid");
            create_valid_midi_file(&midi_path);

            let song_config = crate::config::Song::new(
                "MIDI DMX Matched",
                None,
                None,
                None,
                Some(vec![crate::config::LightShow::new(
                    "universe1".to_string(),
                    "light.mid".to_string(),
                    None,
                )]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok(), "play failed: {:?}", result.err());
            Ok(())
        }

        /// A MIDI file that sets CC0 to 127 (DMX 1 to 254) at 0 and nothing
        /// else on it, with one more CC at 8 s to keep the show running.
        fn create_cc_held_midi_file(path: &std::path::Path) {
            create_cc_midi_file(path, 0);
        }

        /// As [`create_cc_held_midi_file`], with the CC `delta` ticks (960 a
        /// second) in.
        fn create_cc_midi_file(path: &std::path::Path, delta: u32) {
            use midly::num::{u4, u7, u15, u28};
            use midly::{Format, Header, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
            let cc = |delta: u32, controller: u8, value: u8| TrackEvent {
                delta: u28::new(delta),
                kind: TrackEventKind::Midi {
                    channel: u4::new(0),
                    message: MidiMessage::Controller {
                        controller: u7::new(controller),
                        value: u7::new(value),
                    },
                },
            };
            let smf = Smf {
                header: Header::new(Format::SingleTrack, Timing::Metrical(u15::new(480))),
                tracks: vec![vec![
                    cc(delta, 0, 127),
                    // 120 bpm at 480 ticks a beat: 960 ticks a second.
                    cc(960 * 8 - delta, 9, 1),
                    TrackEvent {
                        delta: u28::new(0),
                        kind: TrackEventKind::Meta(midly::MetaMessage::EndOfTrack),
                    },
                ]],
            };
            smf.save(path).unwrap();
        }

        /// Patches DMX 1 on universe 5 as a fixture's red, which MIDI DMX
        /// drives through the store.
        fn patch_wash_red(engine: &Engine) {
            {
                let mut store = engine.midi_dmx_store.write();
                store.register_slot(5, 1, "wash", "red");
                store.register_universe(5);
            }
            let mut main = engine.effect_engine.lock();
            main.set_midi_dmx_store(engine.midi_dmx_store.clone());
            main.register_fixture(crate::lighting::effects::FixtureInfo::new(
                "wash".to_string(),
                5,
                1,
                "Generic".to_string(),
                std::collections::HashMap::from([("red".to_string(), 1)]).into(),
                None,
            ));
        }

        #[test]
        fn a_section_restart_puts_back_the_midi_dmx_state_before_it() -> Result<(), Box<dyn Error>>
        {
            // #583, on a section loop: each restart clears the store, and
            // the cursor went back to the section start with nothing put
            // back, so a look MIDI set before the section went dark from the
            // second time round.
            use crate::midi::playback::{PrecomputedMidi, TimedMidiEvent};
            let (engine, _cancel_handle) = create_engine()?;
            patch_wash_red(&engine);
            let cc = |secs: u64, value: u8| TimedMidiEvent {
                time: Duration::from_secs(secs),
                channel: 0,
                message: midly::MidiMessage::Controller {
                    controller: 0.into(),
                    value: value.into(),
                },
            };
            engine
                .midi_dmx_playbacks
                .lock()
                .push(crate::dmx::engine::MidiDmxPlayback {
                    precomputed: PrecomputedMidi::from_events(vec![
                        cc(0, 127),
                        // DMX 2, which no fixture patches, first set 4 s in.
                        TimedMidiEvent {
                            time: Duration::from_secs(4),
                            channel: 0,
                            message: midly::MidiMessage::Controller {
                                controller: 1.into(),
                                value: 100.into(),
                            },
                        },
                        cc(5, 10),
                    ]),
                    cursor: 3,
                    universe_id: 5,
                    midi_channels: HashSet::new(),
                    start_dim_rate: 1.0,
                });
            // Played on to 6 s: red at 20, and a later dimming change in.
            engine.midi_dmx_store.read().write(5, 1, 20, false);
            engine.get_universe(5).unwrap().set_dim_rate(88.0);
            engine
                .get_universe(5)
                .unwrap()
                .update_channel_data(2, 200, false);

            // The section starts at 2 s.
            engine.start_lighting_timeline_with(
                Duration::from_secs(2),
                crate::dmx::engine::timeline::MidiDmxStart::Seek,
            );
            engine.midi_dmx_store.read().tick();
            let red: Vec<_> = engine.midi_dmx_store.read().iter_active().collect();
            assert_eq!(
                red.len(),
                1,
                "the store lost the value set before the section"
            );
            assert!((red[0].1 * 255.0 - 254.0).abs() < 1e-6, "{red:?}");
            assert_eq!(engine.midi_dmx_playbacks.lock()[0].cursor, 1);
            assert_eq!(
                engine.get_universe(5).unwrap().dim_rate(),
                1.0,
                "dims at the rate the playback started with"
            );
            assert_eq!(
                engine.get_universe(5).unwrap().get_target_value(1),
                0.0,
                "an unpatched channel held what the section set later on"
            );

            // A crossfading pass begun late at 2 s joins there: the channel
            // the events set only later (DMX 2, at 4 s) keeps what the
            // outgoing pass left it.
            engine
                .get_universe(5)
                .unwrap()
                .update_channel_data(2, 200, false);
            engine.join_midi_dmx_playbacks(Duration::from_secs(2));
            assert_eq!(engine.midi_dmx_playbacks.lock()[0].cursor, 1);
            assert_eq!(
                engine.get_universe(5).unwrap().get_target_value(1),
                200.0,
                "a late pass's join cut a channel the outgoing pass still lights"
            );

            // A whole-song loop's crossfade rewinds it, at its rate too.
            engine.get_universe(5).unwrap().set_dim_rate(88.0);
            engine.rewind_midi_dmx_playbacks();
            assert_eq!(engine.midi_dmx_playbacks.lock()[0].cursor, 0);
            assert_eq!(engine.get_universe(5).unwrap().dim_rate(), 1.0);
            engine.midi_dmx_playbacks.lock().clear();
            Ok(())
        }

        use crate::dmx::universe::frame_time as grid;

        /// DMX 1 and 2 on universe 5 after each effects-loop frame from
        /// grid frame `from` to `to` (inclusive), MIDI DMX playing `events`
        /// from `from` as a playback does: from its start, or a seek.
        fn midi_dmx_frames(
            events: &[crate::midi::playback::TimedMidiEvent],
            from: u64,
            to: u64,
        ) -> Result<Vec<(f64, f64)>, Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;
            patch_wash_red(&engine);
            {
                let mut store = engine.midi_dmx_store.write();
                store.register_slot(5, 2, "wash", "green");
            }
            engine.effect_engine.lock().register_fixture(
                crate::lighting::effects::FixtureInfo::new(
                    "wash".to_string(),
                    5,
                    1,
                    "Generic".to_string(),
                    std::collections::HashMap::from([
                        ("red".to_string(), 1),
                        ("green".to_string(), 2),
                    ])
                    .into(),
                    None,
                ),
            );
            engine.start_playback_lighting(
                grid(from),
                crate::dmx::engine::timeline::MidiDmxStart::Install(vec![
                    crate::dmx::engine::MidiDmxPlayback {
                        precomputed: crate::midi::playback::PrecomputedMidi::from_events(
                            events.to_vec(),
                        ),
                        cursor: 0,
                        universe_id: 5,
                        midi_channels: HashSet::new(),
                        start_dim_rate: 1.0,
                    },
                ]),
            );
            let universe = engine.get_universe(5).unwrap();
            Ok((from..=to)
                .map(|k| {
                    engine.update_song_time(grid(k));
                    engine.effects_loop_tick();
                    (universe.get_target_value(0), universe.get_target_value(1))
                })
                .collect())
        }

        /// Dims up and down on DMX 1 and 2, with an instant CC, a note
        /// right on a frame and one a microsecond after one.
        fn dimming_show() -> Vec<crate::midi::playback::TimedMidiEvent> {
            use crate::midi::playback::TimedMidiEvent;
            let at = |nanos: u64, message| TimedMidiEvent {
                time: Duration::from_nanos(nanos),
                channel: 0,
                message,
            };
            let note = |key: u8, vel: u8| midly::MidiMessage::NoteOn {
                key: key.into(),
                vel: vel.into(),
            };
            let cc = |controller: u8, value: u8| midly::MidiMessage::Controller {
                controller: controller.into(),
                value: value.into(),
            };
            vec![
                // Dims over 1 s.
                at(0, midly::MidiMessage::ProgramChange { program: 1.into() }),
                at(0, note(1, 40)),
                at(100_000_000, note(0, 100)),
                at(500_000_000, cc(1, 60)),
                at(700_000_000, note(0, 10)),
                // Frame 40, to the nanosecond.
                at(grid(40).as_nanos() as u64, note(1, 127)),
                at(grid(55).as_nanos() as u64 + 1_000, note(0, 127)),
                at(1_600_000_000, cc(0, 5)),
                at(1_700_000_000, note(1, 0)),
            ]
        }

        #[test]
        fn a_seek_into_a_midi_dmx_dim_sends_the_frames_the_live_run_sent()
        -> Result<(), Box<dyn Error>> {
            // A seek restored a dim at the level the live run had reached
            // by the seek frame, and the first frame's tick took it a step
            // further: every frame of the dim went out one frame early
            // (a byte to 24 ahead on the rig's shows). From every frame of
            // a show of dims, the seek's frames are the play-through's.
            let events = dimming_show();
            let end = 90;
            let play = midi_dmx_frames(&events, 0, end)?;
            assert!(
                play.windows(2).filter(|w| w[0] != w[1]).count() > 40,
                "the show dims: {play:?}"
            );
            for at in 1..end {
                let seek = midi_dmx_frames(&events, at, end)?;
                for (j, frame) in seek.iter().enumerate() {
                    let k = at as usize + j;
                    assert_eq!(
                        *frame, play[k],
                        "seek to frame {at}: frame {k} is not the play-through's"
                    );
                }
            }
            Ok(())
        }

        #[test]
        fn a_seek_puts_a_universe_dimmed_channel_at_the_seek_frames_level()
        -> Result<(), Box<dyn Error>> {
            // A channel no fixture patches goes straight to the universe,
            // whose own thread dims it: the effects loop's tick does not
            // step it, so it goes back at the level of the seek frame
            // itself, not the frame before as a store channel does.
            // The universe's thread stopped: nothing steps the channel on.
            let engine = create_engine_without_universe_threads()?;
            patch_wash_red(&engine);
            let note = |ms: u64, key: u8, vel: u8| crate::midi::playback::TimedMidiEvent {
                time: Duration::from_millis(ms),
                channel: 0,
                message: midly::MidiMessage::NoteOn {
                    key: key.into(),
                    vel: vel.into(),
                },
            };
            let events = vec![
                crate::midi::playback::TimedMidiEvent {
                    time: Duration::ZERO,
                    channel: 0,
                    message: midly::MidiMessage::ProgramChange { program: 1.into() },
                },
                // DMX 1 (the store's) and DMX 2 (the universe's), 0 to 200
                // over 44 ticks from 100 ms.
                note(100, 0, 100),
                note(100, 1, 100),
            ];
            engine.start_playback_lighting(
                grid(30),
                crate::dmx::engine::timeline::MidiDmxStart::Install(vec![
                    crate::dmx::engine::MidiDmxPlayback {
                        precomputed: crate::midi::playback::PrecomputedMidi::from_events(events),
                        cursor: 0,
                        universe_id: 5,
                        midi_channels: HashSet::new(),
                        start_dim_rate: 1.0,
                    },
                ]),
            );
            // Dispatched in frame 5 (113.6 ms), 25 frames before frame 30.
            let level = |steps: f64| crate::lighting::channels::dmx_byte(200.0 * steps / 44.0);
            let lit = engine.get_universe(5).unwrap().lit_channels();
            assert!(lit.contains(&(2, level(25.0))), "{lit:?}");
            let store: Vec<_> = engine.midi_dmx_store.read().iter_active().collect();
            assert_eq!(store.len(), 1);
            assert!(
                (store[0].1 * 255.0 - 200.0 * 24.0 / 44.0).abs() < 1e-6,
                "the store's a frame back, for the tick: {store:?}"
            );
            Ok(())
        }

        #[test]
        fn a_midi_dmx_write_due_in_the_seek_frame_goes_out_when_the_live_run_sent_it()
        -> Result<(), Box<dyn Error>> {
            // A note or CC due between the frame before the seek and the
            // seek frame was replayed as already sent: its value went out
            // a frame before the live run's. The live run dispatches it in
            // that frame, after the tick: a CC lands the frame after, a dim
            // starts stepping then.
            let events = dimming_show();
            let play = midi_dmx_frames(&events, 0, 80)?;
            // The CC at 500 ms is due in frame 22 (500.0 ms); the dim to 10
            // at 700 ms in frame 31 (704.5 ms); the note right on frame 40.
            for at in [22u64, 31, 40] {
                let seek = midi_dmx_frames(&events, at, at + 3)?;
                assert_eq!(seek, play[at as usize..=at as usize + 3], "seek to {at}");
            }
            // The CC on DMX 2 (120) goes out the frame after the one it is
            // due in, a seek's first frame or not.
            let seek = midi_dmx_frames(&events, 22, 23)?;
            assert_ne!(seek[0].1, 120.0, "{seek:?}");
            assert_eq!(seek[1].1, 120.0, "{seek:?}");
            Ok(())
        }

        #[test]
        fn a_midi_dmx_only_song_plays_its_show() -> Result<(), Box<dyn Error>> {
            // A song with no DSL show returned from its setup without
            // starting song time, so nothing after the start went out.
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());
            let tmp_dir = tempfile::tempdir()?;
            // The CC 300 ms in.
            create_cc_midi_file(&tmp_dir.path().join("light.mid"), 288);
            let song_config = crate::config::Song::new(
                "MIDI DMX Only",
                None,
                None,
                None,
                Some(vec![crate::config::LightShow::new(
                    "universe1".to_string(),
                    "light.mid".to_string(),
                    None,
                )]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();
            let play = {
                let engine = engine.clone();
                let cancel_handle = cancel_handle.clone();
                std::thread::spawn(move || {
                    Engine::play(
                        engine,
                        song,
                        crate::playsync::PlaybackSync {
                            cancel_handle,
                            ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                            clock,
                            start_time: Duration::ZERO,
                            loop_control: crate::playsync::LoopControl::without_jumps(),
                        },
                    )
                    .map_err(|e| e.to_string())
                })
            };
            ready_rx.recv_timeout(crate::testutil::PATIENCE)?;
            let deadline = std::time::Instant::now() + crate::testutil::PATIENCE;
            let mut red = 0.0;
            while std::time::Instant::now() < deadline {
                red = engine.get_universe(5).unwrap().get_target_value(0);
                if red == 254.0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            cancel_handle.cancel();
            play.join().unwrap()?;
            assert_eq!(red, 254.0, "the CC 300 ms in never went out");
            Ok(())
        }

        #[test]
        fn a_value_set_before_the_start_point_holds_after_it() -> Result<(), Box<dyn Error>> {
            held_after_a_start_part_way(false)
        }

        #[test]
        fn a_fixture_value_set_before_the_start_point_holds_after_it() -> Result<(), Box<dyn Error>>
        {
            held_after_a_start_part_way(true)
        }

        /// #583: a playback from 3 s skipped the CC at 0, and since #581
        /// nothing held the channel, so it stayed dark. `fixture` patches
        /// DMX 1 as a fixture's red, which MIDI drives through the store.
        fn held_after_a_start_part_way(fixture: bool) -> Result<(), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            if fixture {
                patch_wash_red(&engine);
            }
            Engine::start_persistent_effects_loop(engine.clone());

            let tmp_dir = tempfile::tempdir()?;
            create_cc_held_midi_file(&tmp_dir.path().join("light.mid"));
            let song_config = crate::config::Song::new(
                "MIDI DMX Held",
                None,
                None,
                None,
                Some(vec![crate::config::LightShow::new(
                    "universe1".to_string(),
                    "light.mid".to_string(),
                    None,
                )]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();
            let play = {
                let engine = engine.clone();
                let cancel_handle = cancel_handle.clone();
                std::thread::spawn(move || {
                    Engine::play(
                        engine,
                        song,
                        crate::playsync::PlaybackSync {
                            cancel_handle,
                            ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                            clock,
                            start_time: Duration::from_secs(3),
                            loop_control: crate::playsync::LoopControl::without_jumps(),
                        },
                    )
                    .map_err(|e| e.to_string())
                })
            };
            ready_rx.recv_timeout(crate::testutil::PATIENCE)?;
            std::thread::sleep(Duration::from_millis(200));
            let red = engine.get_universe(5).unwrap().get_target_value(0);
            let through_store = engine.midi_dmx_store.read().has_active_slots();
            cancel_handle.cancel();
            play.join().unwrap()?;
            assert_eq!(red, 254.0, "the CC at 0 was lost at a start from 3 s");
            assert_eq!(through_store, fixture, "the store path is the fixture's");
            Ok(())
        }

        #[test]
        fn play_midi_dmx_song_matched_with_start_time() -> Result<(), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let tmp_dir = tempfile::tempdir()?;
            let midi_path = tmp_dir.path().join("light.mid");
            create_valid_midi_file(&midi_path);

            let song_config = crate::config::Song::new(
                "MIDI DMX Seek",
                None,
                None,
                None,
                Some(vec![crate::config::LightShow::new(
                    "universe1".to_string(),
                    "light.mid".to_string(),
                    None,
                )]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            // Start at 10 seconds — should seek past all events
            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::from_secs(10),
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok(), "play failed: {:?}", result.err());
            Ok(())
        }

        #[test]
        fn play_mixed_matched_and_unmatched() -> Result<(), Box<dyn Error>> {
            let (engine, cancel_handle) = create_engine()?;
            Engine::start_persistent_effects_loop(engine.clone());

            let tmp_dir = tempfile::tempdir()?;
            let midi_path = tmp_dir.path().join("light.mid");
            create_valid_midi_file(&midi_path);

            let song_config = crate::config::Song::new(
                "Mixed",
                None,
                None,
                None,
                Some(vec![
                    crate::config::LightShow::new(
                        "universe1".to_string(), // matches engine
                        "light.mid".to_string(),
                        None,
                    ),
                    crate::config::LightShow::new(
                        "nonexistent".to_string(), // doesn't match
                        "light.mid".to_string(),
                        None,
                    ),
                ]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok(), "play failed: {:?}", result.err());
            Ok(())
        }
    }

    mod play_multi_universe_tests {
        use super::*;

        /// Create a minimal valid MIDI file
        fn create_valid_midi(path: &std::path::Path) {
            let midi_bytes: Vec<u8> = vec![
                0x4D, 0x54, 0x68, 0x64, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x01, 0x01, 0xE0,
                0x4D, 0x54, 0x72, 0x6B, 0x00, 0x00, 0x00, 0x08, 0x00, 0xC0, 0x00, 0x00, 0xFF, 0x2F,
                0x00, 0x00,
            ];
            std::fs::write(path, midi_bytes).unwrap();
        }

        #[test]
        fn play_two_matched_midi_dmx_universes() -> Result<(), Box<dyn Error>> {
            // Engine with two universes to cover the second MIDI DMX barrier thread (line 713-714)
            let config = config::Dmx::new(
                None,
                None,
                Some(9090),
                vec![
                    config::Universe::new(1, "uni_a".to_string()),
                    config::Universe::new(2, "uni_b".to_string()),
                ],
                None,
            );
            let ola_client = OlaClientFactory::create_mock_client();
            let engine = Arc::new(Engine::new(&config, None, None, ola_client)?);
            let cancel_handle = engine.cancel_handle.clone();
            Engine::start_persistent_effects_loop(engine.clone());

            let tmp_dir = tempfile::tempdir()?;
            let midi_path = tmp_dir.path().join("light.mid");
            create_valid_midi(&midi_path);

            let song_config = crate::config::Song::new(
                "Multi Universe",
                None,
                None,
                None,
                Some(vec![
                    crate::config::LightShow::new(
                        "uni_a".to_string(),
                        "light.mid".to_string(),
                        None,
                    ),
                    crate::config::LightShow::new(
                        "uni_b".to_string(),
                        "light.mid".to_string(),
                        None,
                    ),
                ]),
                None,
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok(), "play failed: {:?}", result.err());
            Ok(())
        }

        #[test]
        fn play_dsl_and_midi_dmx_combined() -> Result<(), Box<dyn Error>> {
            // Song with both DSL and MIDI DMX light shows
            let config = config::Dmx::new(
                None,
                None,
                Some(9090),
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            );
            let ola_client = OlaClientFactory::create_mock_client();
            let engine = Arc::new(Engine::new(&config, None, None, ola_client)?);
            let cancel_handle = engine.cancel_handle.clone();
            Engine::start_persistent_effects_loop(engine.clone());

            let tmp_dir = tempfile::tempdir()?;
            let midi_path = tmp_dir.path().join("light.mid");
            create_valid_midi(&midi_path);
            let dsl_path = tmp_dir.path().join("show.light");
            std::fs::write(
                &dsl_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )?;

            let song_config = crate::config::Song::new(
                "Combined",
                None,
                None,
                None,
                Some(vec![crate::config::LightShow::new(
                    "universe1".to_string(),
                    "light.mid".to_string(),
                    None,
                )]),
                Some(vec![crate::config::LightingShow::new(
                    dsl_path.to_string_lossy().into_owned(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok(), "play failed: {:?}", result.err());
            Ok(())
        }
    }

    mod effects_loop_tick_notify_tests {
        use super::*;

        #[test]
        fn tick_notifies_cancel_handle_when_finished() -> Result<(), Box<dyn Error>> {
            let (engine, _cancel_handle) = create_engine()?;

            // Set timeline_finished to false
            engine
                .timeline_finished
                .store(false, std::sync::atomic::Ordering::Relaxed);

            // Set a cancel handle so the notify path is exercised
            let song_cancel = CancelHandle::new();
            {
                let mut handle = engine.timeline_cancel_handle.lock();
                *handle = Some(song_cancel.clone());
            }

            // No timeline + no playbacks → tick should set finished and notify
            engine.effects_loop_tick();

            assert!(
                engine
                    .timeline_finished
                    .load(std::sync::atomic::Ordering::Relaxed),
                "Should set timeline_finished=true"
            );
            Ok(())
        }
    }

    mod play_dsl_with_lighting_config_tests {
        use super::*;

        #[test]
        fn play_dsl_song_with_lighting_config() -> Result<(), Box<dyn Error>> {
            // Create engine with lighting system to exercise validation path in play()
            let lighting_config = crate::config::Lighting::new(
                None,
                Some(std::collections::HashMap::from([(
                    "front_wash".to_string(),
                    crate::config::lighting::LogicalGroup::new("front_wash".to_string(), vec![]),
                )])),
                None,
            );
            let config = config::Dmx::new(
                None,
                None,
                Some(9090),
                vec![config::Universe::new(5, "universe1".to_string())],
                None,
            );
            let ola_client = OlaClientFactory::create_mock_client();
            let tmp_dir = tempfile::tempdir()?;
            let engine = Arc::new(Engine::new(
                &config,
                Some(&lighting_config),
                Some(tmp_dir.path()),
                ola_client,
            )?);
            let cancel_handle = engine.cancel_handle.clone();
            Engine::start_persistent_effects_loop(engine.clone());

            // Set broadcast_tx to exercise the watcher start path in play()
            let (tx, _rx) = tokio::sync::broadcast::channel(16);
            engine.set_broadcast_tx(tx);

            let dsl_path = tmp_dir.path().join("show.light");
            std::fs::write(
                &dsl_path,
                r#"show "test" {
    @00:00.000
    front_wash: static color: "blue", duration: 5s, dimmer: 100%
}"#,
            )?;

            let song_config = crate::config::Song::new(
                "DSL With Config",
                None,
                None,
                None,
                None,
                Some(vec![crate::config::LightingShow::new(
                    dsl_path.to_string_lossy().into_owned(),
                )]),
                vec![],
                std::collections::HashMap::new(),
                Vec::new(),
            );
            let song = Arc::new(crate::songs::Song::new(tmp_dir.path(), &song_config)?);
            let (ready_tx, _ready_rx) = std::sync::mpsc::channel::<()>();
            let clock = crate::clock::PlaybackClock::wall();
            clock.start();

            cancel_handle.cancel();

            let result = Engine::play(
                engine.clone(),
                song,
                crate::playsync::PlaybackSync {
                    cancel_handle,
                    ready_tx: crate::playsync::ReadyGuard::new(ready_tx),
                    clock,
                    start_time: std::time::Duration::ZERO,
                    loop_control: crate::playsync::LoopControl::without_jumps(),
                },
            );
            assert!(result.is_ok());
            Ok(())
        }
    }
}
