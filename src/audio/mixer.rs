// Copyright (C) 2027 Michael Wilson <mike@mdwn.dev>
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
// Core audio mixing logic that can be used by both CPAL and test implementations
use crate::audio::crossfade::GainEnvelope;
use crate::audio::sample_source::ChannelMappedSampleSource;
use crate::audio::track_gains::TrackGains;
use arc_swap::ArcSwapOption;
use crossbeam_queue::ArrayQueue;
use parking_lot::{Mutex, RwLock};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
#[cfg(test)]
use std::time::Instant;
use tracing::debug;

// Thread-local scratch buffers for process_into_output.
// BATCH_READ_SCRATCH: 8192 samples covers 512 frames * 16 channels; resized if needed.

thread_local! {
    static BATCH_READ_SCRATCH: RefCell<Vec<f32>> = RefCell::new(vec![0.0; 8192]);
}

/// Something the audio callback has to say about a source, logged off the
/// callback by the mixer's log thread: the callback only queues it.
#[derive(Debug)]
enum MixerEvent {
    /// Found finished, or cancelled with no fade-out to see out.
    Skipped { source_id: u64, finished: bool },
    /// Its scheduled cut reached.
    CancelReached {
        source_id: u64,
        cancel_sample: u64,
        current_sample: u64,
    },
    /// Its fade-out envelope completed.
    FadedOut { source_id: u64 },
    /// It read short and is exhausted.
    Exhausted { source_id: u64 },
    /// It had nothing to give when it was due, and is silent.
    Starved { source_id: u64 },
    /// It plays again, in time with the rest, having been silent for `frames`.
    CaughtUp { source_id: u64, frames: u64 },
    /// A read error dropped it mid-playback.
    ReadError {
        source_id: u64,
        error: crate::audio::sample_source::error::SampleSourceError,
    },
    /// The finished sources removed after a callback, and how many there were
    /// before.
    Removed { count: usize, before: usize },
}

impl MixerEvent {
    fn log(self) {
        match self {
            MixerEvent::Skipped {
                source_id,
                finished,
            } => debug!(
                source_id,
                reason = if finished {
                    "already_finished"
                } else {
                    "cancel_handle_cancelled"
                },
                "mixer: source marked finished (skip)"
            ),
            MixerEvent::CancelReached {
                source_id,
                cancel_sample,
                current_sample,
            } => debug!(
                source_id,
                cancel_sample,
                current_sample,
                "mixer: source marked finished (cancel_at_sample reached)"
            ),
            MixerEvent::FadedOut { source_id } => debug!(
                source_id,
                "mixer: source marked finished (fade-out envelope completed)"
            ),
            MixerEvent::Exhausted { source_id } => debug!(
                source_id,
                "mixer: source marked finished (read_frames returned fewer frames)"
            ),
            MixerEvent::Starved { source_id } => tracing::warn!(
                source_id,
                "A song's file could not be read in time, so its tracks are silent. The disk is \
                 slow, or busy with something else"
            ),
            MixerEvent::CaughtUp { source_id, frames } => tracing::warn!(
                source_id,
                frames,
                "The tracks that were silent play again, in time with the rest"
            ),
            // A read error drops just this source while the mix keeps going --
            // worth a warning, not just a debug line.
            MixerEvent::ReadError { source_id, error } => tracing::warn!(
                source_id,
                "mixer: source dropped mid-playback (read_frames error): {}",
                error
            ),
            MixerEvent::Removed { count, before } => debug!(
                count,
                remaining_before = before,
                "mixer: removing finished sources"
            ),
        }
    }
}

/// The audio callback's side of the mixer's log: a bounded lock-free queue the
/// callback pushes to without waiting, and a count of what did not fit.
#[derive(Clone)]
struct MixerLog {
    tx: crossbeam_channel::Sender<MixerEvent>,
    dropped: Arc<AtomicU64>,
}

/// What the mixer let go of, dropped by its log thread rather than where it
/// was let go: the audio callback must not free (the last reference to a
/// song's track is its decoder and open file), and a callback's snapshot of
/// the sources can hold one a moment after it is taken out of the list.
/// Kept [`RETIRE_AFTER`] before it is dropped, by when no callback holds it.
struct Retired {
    /// Sources the callback took out: a queue allocated up front, pushed to
    /// without a lock.
    from_callback: ArrayQueue<Arc<SourceEntry>>,
    /// Sources and envelopes other threads let go of.
    others: Mutex<Vec<Retiree>>,
}

enum Retiree {
    Source(#[allow(dead_code)] Arc<SourceEntry>),
    Envelope(#[allow(dead_code)] Arc<GainEnvelope>),
    Gains(#[allow(dead_code)] Arc<TrackGains>),
}

/// The audio callback's own state, kept with its mixer (a thread-local would
/// be shared by two mixers' callbacks on one thread) and locked only by it.
/// Allocated up front, so the callback adds to it without allocating while
/// it is under [`SOURCES_CAPACITY`].
struct CallbackState {
    /// The sources the last callback mixed: refreshed from the list when the
    /// list is free, mixed again when another thread holds it.
    snapshot: Vec<Arc<SourceEntry>>,
    /// Sources the callback took in but could not yet put in the list (it
    /// was taken): mixed from the callback they arrive in all the same.
    unlisted: Vec<Arc<SourceEntry>>,
    /// The ids of the sources a callback finds finished.
    finished: Vec<u64>,
}

impl CallbackState {
    fn new() -> CallbackState {
        CallbackState {
            snapshot: Vec::with_capacity(SOURCES_CAPACITY),
            unlisted: Vec::with_capacity(SOURCES_CAPACITY),
            finished: Vec::with_capacity(SOURCES_CAPACITY),
        }
    }
}

/// How long what the mixer lets go of is kept before it is dropped: many
/// callbacks' worth, so no callback's snapshot still holds it.
const RETIRE_AFTER: std::time::Duration = std::time::Duration::from_millis(500);

/// How many sources the callback can take out between two of the log
/// thread's drains; past it, a finished source waits in the list a while.
const RETIRE_QUEUE: usize = 1024;

/// How many sources the list holds before adding one reallocates it; the
/// callback adds what a song starts, and must not allocate to.
const SOURCES_CAPACITY: usize = 256;

impl Retired {
    fn new() -> Retired {
        Retired {
            from_callback: ArrayQueue::new(RETIRE_QUEUE),
            others: Mutex::new(Vec::new()),
        }
    }

    fn envelope(&self, envelope: Option<Arc<GainEnvelope>>) {
        if let Some(envelope) = envelope {
            self.others.lock().push(Retiree::Envelope(envelope));
        }
    }
}

/// A source in the mixer. What other threads read and set (which source it
/// is, its labels, its cut and its fades) is here, read without a lock and
/// set atomically; what the audio callback renders with is in `render`,
/// which only the callback locks, so it never waits on another thread for
/// it.
pub struct SourceEntry {
    pub id: u64,
    /// The source's channel labels, copied in: what a fade or a cut picks by.
    labels: Vec<Vec<String>>,
    cancel_handle: crate::playsync::CancelHandle,
    is_finished: Arc<AtomicBool>,
    cancel_at_sample: Option<Arc<AtomicU64>>,
    start_at_sample: Option<u64>,
    gain_envelope: ArcSwapOption<GainEnvelope>,
    break_envelope: ArcSwapOption<GainEnvelope>,
    /// Frames it was silent for because they had not been read when they were
    /// due: passed over when they come, so that it stays in time with the
    /// other sources, the lights and MIDI. The callback's alone.
    behind: AtomicU64,
    /// How long the silence it is in has been, for the log.
    silent: AtomicU64,
    render: Mutex<ActiveSource>,
}

impl SourceEntry {
    fn new(mut source: ActiveSource) -> SourceEntry {
        SourceEntry {
            id: source.id,
            labels: source.source.channel_mappings().to_vec(),
            cancel_handle: source.cancel_handle.clone(),
            is_finished: source.is_finished.clone(),
            cancel_at_sample: source.cancel_at_sample.clone(),
            start_at_sample: source.start_at_sample,
            gain_envelope: ArcSwapOption::new(source.gain_envelope.take()),
            break_envelope: ArcSwapOption::new(source.break_envelope.take()),
            behind: AtomicU64::new(0),
            silent: AtomicU64::new(0),
            render: Mutex::new(source),
        }
    }

    /// The render state, for a test to look at.
    #[cfg(test)]
    pub fn render(&self) -> parking_lot::MutexGuard<'_, ActiveSource> {
        self.render.lock()
    }

    /// The source's own fade, if it has one.
    pub fn gain_envelope(&self) -> Option<Arc<GainEnvelope>> {
        self.gain_envelope.load_full()
    }

    /// The break (or stop) fade over it, if one is under way.
    pub fn break_envelope(&self) -> Option<Arc<GainEnvelope>> {
        self.break_envelope.load_full()
    }
}

/// How many events the mixer's log queue holds before the callback drops them.
const MIXER_LOG_QUEUE: usize = 1024;

/// How often the mixer's log thread drains its queue. It polls rather than
/// blocking on the queue, so the callback never has a sleeping reader to wake.
const MIXER_LOG_POLL: std::time::Duration = std::time::Duration::from_millis(20);

impl MixerLog {
    /// A log queue, and the thread that logs what the callback queues and
    /// drops what the mixer let go of ([`Retired`]). The thread ends once
    /// every mixer sharing the queue is gone.
    fn new(retired: Arc<Retired>) -> Self {
        let (tx, rx) = crossbeam_channel::bounded::<MixerEvent>(MIXER_LOG_QUEUE);
        let dropped = Arc::new(AtomicU64::new(0));
        let log_dropped = dropped.clone();
        let _ = std::thread::Builder::new()
            .name("mtrack-mixer-log".into())
            .spawn(move || {
                // What was let go of, and when: dropped once it has aged.
                let mut aging: std::collections::VecDeque<(std::time::Instant, Retiree)> =
                    std::collections::VecDeque::new();
                loop {
                    let now = std::time::Instant::now();
                    while let Some(source) = retired.from_callback.pop() {
                        aging.push_back((now, Retiree::Source(source)));
                    }
                    for retiree in retired.others.lock().drain(..) {
                        aging.push_back((now, retiree));
                    }
                    while aging
                        .front()
                        .is_some_and(|(at, _)| now.duration_since(*at) >= RETIRE_AFTER)
                    {
                        aging.pop_front();
                    }
                    loop {
                        match rx.try_recv() {
                            Ok(event) => event.log(),
                            Err(crossbeam_channel::TryRecvError::Empty) => break,
                            Err(crossbeam_channel::TryRecvError::Disconnected) => return,
                        }
                    }
                    let dropped = log_dropped.swap(0, Ordering::Relaxed);
                    if dropped > 0 {
                        tracing::warn!(dropped, "mixer: log events dropped (queue full)");
                    }
                    std::thread::sleep(MIXER_LOG_POLL);
                }
            });
        MixerLog { tx, dropped }
    }

    /// Queues `event`, without waiting: what an audience hears whatever the
    /// level, the rest if debug logging is on for the mixer.
    fn send(&self, event: MixerEvent) {
        let wanted = matches!(
            event,
            MixerEvent::ReadError { .. } | MixerEvent::Starved { .. } | MixerEvent::CaughtUp { .. }
        ) || tracing::enabled!(tracing::Level::DEBUG);
        if wanted && self.tx.try_send(event).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// A source that has been through `prepare_source` and can be inserted by the
/// audio callback without further allocation-heavy work.
pub type PreparedSource = Arc<SourceEntry>;

/// Core audio mixing logic that's independent of any audio backend
#[derive(Clone)]
pub struct AudioMixer {
    /// Active audio sources currently playing
    /// Taken by the audio callback only when free (`try_read`,
    /// `try_write`): the callback never waits for it.
    active_sources: Arc<RwLock<Vec<Arc<SourceEntry>>>>,
    /// Number of output channels
    num_channels: u16,
    /// Sample rate
    sample_rate: u32,
    /// Global sample counter for scheduling (increments each frame processed)
    sample_counter: Arc<AtomicU64>,
    /// Shared per-output-track gains. Read once per callback (no per-sample
    /// atomics); `None` until installed at hardware init (e.g. mock devices).
    track_gains: Arc<ArcSwapOption<TrackGains>>,
    /// What the mixer let go of, for its log thread to drop.
    retired: Arc<Retired>,
    /// The audio callback's state; only the callback locks it.
    callback: Arc<Mutex<CallbackState>>,
    /// Held by a thread setting envelopes (fades, cuts) from its reading of
    /// them to its writing, so two such threads do not interleave. Never
    /// taken by the callback.
    envelope_setter: Arc<Mutex<()>>,
    /// Where the audio callback queues what it has to say, for logging off it.
    log: MixerLog,
    /// Performance monitoring (test only)
    #[cfg(test)]
    frame_count: Arc<AtomicUsize>,
    #[cfg(test)]
    total_frame_time: Arc<AtomicUsize>, // in microseconds
    #[cfg(test)]
    max_frame_time: Arc<AtomicUsize>, // in microseconds
}

/// One precomputed (track label -> output channel) mapping edge for a source
/// channel. Gain is applied per edge: a source channel mapped through two
/// labels gets one edge per (label, output channel) pair, each scaled by its
/// own track gain.
#[derive(Clone, Copy, Debug)]
pub struct OutputMapping {
    /// 0-indexed output channel.
    pub output_index: usize,
    /// Index into the source's local gain table (`SourceGain`). Entry 0 is a
    /// synthetic unity slot used for edges with no track gain.
    pub gain_idx: u32,
    /// Combined (envelope constant x track) gain folded in once per batch by
    /// the mixer's constant fast path; not meaningful while a fade or gain
    /// ramp is active.
    pub cached_gain: f32,
}

/// Per-source track gain state, owned by the audio callback.
///
/// `slot_ids`, `cur`, and `inc` are parallel arrays indexed by
/// `OutputMapping::gain_idx`. Entry 0 is a synthetic unity slot
/// (`cur[0] == 1.0`, `inc[0] == 0.0`, `slot_ids[0]` unused). `cur` ramps
/// linearly toward the target read from `TrackGains` once per callback batch,
/// avoiding both per-sample atomic loads and zipper noise.
#[derive(Default)]
pub struct SourceGain {
    /// Local gain table index -> global `TrackGains` slot.
    pub slot_ids: Vec<usize>,
    /// Current linear gain per table entry.
    pub cur: Vec<f32>,
    /// Per-frame linear gain increment for the current batch.
    pub inc: Vec<f32>,
}

/// Represents an active audio source in the mixer
pub struct ActiveSource {
    /// Unique ID for this source
    pub id: u64,
    /// The channel mapped sample source
    pub source: Box<dyn ChannelMappedSampleSource + Send + Sync>,
    /// Track mappings for this source (needed for precomputation)
    pub track_mappings: HashMap<String, Vec<u16>>,
    /// Precomputed channel mappings: source_channel_index -> mapping edges.
    /// This eliminates HashMap lookups during mixing for better performance
    pub channel_mappings: Vec<Vec<OutputMapping>>,
    /// Per-track gain state for this source (filled by `add_source`).
    pub gain: SourceGain,
    /// Cached source channel count (avoids repeated trait calls)
    pub cached_source_channel_count: u16,
    /// Whether this source has finished playing
    pub is_finished: Arc<AtomicBool>,
    /// Cancel handle for this source
    pub cancel_handle: crate::playsync::CancelHandle,
    /// Sample count at which this source should start playing (for fixed-latency scheduling)
    /// If None, the source plays immediately
    pub start_at_sample: Option<u64>,
    /// Sample count at which this source should stop playing (for scheduled cuts)
    /// If None, the source plays until finished or cancelled
    pub cancel_at_sample: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// Optional gain envelope applied during mixing. When present, all samples
    /// from this source are multiplied by the envelope's current gain value.
    /// Used for crossfading during loop transitions and song-to-song transitions.
    /// When a fade-out envelope completes (end_gain = 0), the source is auto-finished.
    pub gain_envelope: Option<Arc<crate::audio::crossfade::GainEnvelope>>,
    /// A loop break's (or a stop's) fade-out, anchored to the mixer's
    /// samples, over the source's own envelope: the two multiply, so
    /// whatever the playback had under way -- a pass crossing over, a
    /// section's switch about to be made -- goes on as it would have,
    /// faded. Auto-finishes the source as a fade-out envelope does.
    pub break_envelope: Option<Arc<crate::audio::crossfade::GainEnvelope>>,
}

impl AudioMixer {
    /// Creates a new audio mixer
    pub fn new(num_channels: u16, sample_rate: u32) -> Self {
        let retired = Arc::new(Retired::new());
        Self {
            active_sources: Arc::new(RwLock::new(Vec::with_capacity(SOURCES_CAPACITY))),
            num_channels,
            sample_rate,
            sample_counter: Arc::new(AtomicU64::new(0)),
            track_gains: Arc::new(ArcSwapOption::empty()),
            log: MixerLog::new(retired.clone()),
            retired,
            callback: Arc::new(Mutex::new(CallbackState::new())),
            envelope_setter: Arc::new(Mutex::new(())),
            #[cfg(test)]
            frame_count: Arc::new(AtomicUsize::new(0)),
            #[cfg(test)]
            total_frame_time: Arc::new(AtomicUsize::new(0)),
            #[cfg(test)]
            max_frame_time: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Returns the current sample count (for scheduling triggered sources)
    pub fn current_sample(&self) -> u64 {
        self.sample_counter.load(Ordering::Relaxed)
    }

    /// Returns a clone of the sample counter Arc for use by the PlaybackClock.
    pub fn sample_counter(&self) -> Arc<AtomicU64> {
        self.sample_counter.clone()
    }

    /// Installs the shared per-output-track gains. Applies to sources added
    /// afterwards; sources already playing pick up gain changes (not new
    /// slot tables) on their next callback.
    pub fn set_track_gains(&self, track_gains: Arc<TrackGains>) {
        // The old gains go to the log thread to drop: a callback holding
        // them as they are replaced would otherwise free them.
        if let Some(old) = self.track_gains.swap(Some(track_gains)) {
            self.retired.others.lock().push(Retiree::Gains(old));
        }
    }

    /// Precomputes channel mappings for optimal performance during mixing.
    ///
    /// Also builds the source's local gain table: one entry per distinct
    /// track gain slot referenced by this source's labels, with entry 0 as
    /// the synthetic unity slot. The current gain is initialized from the
    /// target so sources start at the set gain with no ramp (this is how
    /// gains set while stopped apply to the next song).
    fn precompute_channel_mappings(
        source: &dyn ChannelMappedSampleSource,
        track_mappings: &HashMap<String, Vec<u16>>,
        track_gains: Option<&TrackGains>,
    ) -> (Vec<Vec<OutputMapping>>, SourceGain) {
        let source_channel_count = source.source_channel_count() as usize;
        let mut channel_mappings = Vec::with_capacity(source_channel_count);
        let mut gain = SourceGain {
            slot_ids: vec![usize::MAX],
            cur: vec![1.0],
            inc: vec![0.0],
        };
        // Dedup: global TrackGains slot -> local gain table index.
        let mut local_by_slot: HashMap<usize, u32> = HashMap::new();

        for source_channel in 0..source_channel_count {
            let mut output_mappings = Vec::new();

            // Get the labels for this source channel
            if let Some(labels) = source.channel_mappings().get(source_channel) {
                // For each label, find the corresponding output channels
                for label in labels {
                    if let Some(track_channels) = track_mappings.get(label) {
                        let gain_idx = match track_gains.and_then(|tg| tg.slot(label)) {
                            Some(slot) => *local_by_slot.entry(slot).or_insert_with(|| {
                                let idx = gain.slot_ids.len() as u32;
                                let target =
                                    track_gains.expect("slot implies track_gains").linear(slot);
                                gain.slot_ids.push(slot);
                                gain.cur.push(target);
                                gain.inc.push(0.0);
                                idx
                            }),
                            None => 0,
                        };
                        // Convert 1-indexed track channels to 0-indexed output indices
                        for &track_channel in track_channels {
                            let output_index = (track_channel - 1) as usize;
                            output_mappings.push(OutputMapping {
                                output_index,
                                gain_idx,
                                cached_gain: gain.cur[gain_idx as usize],
                            });
                        }
                    }
                }
            }

            channel_mappings.push(output_mappings);
        }

        (channel_mappings, gain)
    }

    /// Prepares a source for mixing: caches its channel count and precomputes
    /// its channel mappings. Allocation-heavy — call this on the producer
    /// thread, never in the audio callback.
    pub fn prepare_source(&self, source: &mut ActiveSource) {
        // Cache source channel count (avoids repeated trait calls)
        if source.cached_source_channel_count == 0 {
            source.cached_source_channel_count = source.source.source_channel_count();
        }
        // Precompute channel mappings for optimal performance
        let track_gains = self.track_gains.load_full();
        let (channel_mappings, gain) = Self::precompute_channel_mappings(
            source.source.as_ref(),
            &source.track_mappings,
            track_gains.as_deref(),
        );
        source.channel_mappings = channel_mappings;
        source.gain = gain;
    }

    /// A source prepared ([`AudioMixer::prepare_source`]) and wrapped for
    /// the mixer, ready to insert. Allocates: not for the audio callback.
    pub fn prepared(&self, mut source: ActiveSource) -> PreparedSource {
        self.prepare_source(&mut source);
        Arc::new(SourceEntry::new(source))
    }

    /// Inserts an already-prepared source, waiting for the list. Not for
    /// the audio callback, which inserts with [`AudioMixer::try_push_prepared`].
    pub fn push_prepared(&self, source: PreparedSource) {
        self.active_sources.write().push(source);
    }

    /// Inserts every prepared source waiting on `pending`, together, if the
    /// list is free: for the audio callback, which neither waits for the list
    /// nor allocates while it is under [`SOURCES_CAPACITY`]. Taken, the list
    /// leaves them waiting for the next callback.
    pub fn insert_pending(&self, pending: &crossbeam_channel::Receiver<PreparedSource>) {
        let Some(mut state) = self.callback.try_lock() else {
            return;
        };
        let state = &mut *state;
        // Taken in now, and mixed from this callback whether or not the
        // list is free: a sample's start is a buffer from its trigger.
        while let Ok(source) = pending.try_recv() {
            state.snapshot.push(source.clone());
            state.unlisted.push(source);
        }
        if !state.unlisted.is_empty()
            && let Some(mut sources) = self.active_sources.try_write()
        {
            sources.extend(state.unlisted.drain(..));
        }
    }

    /// Adds a new audio source to the mixer. Prepare + insert in one call,
    /// for callers not on the audio callback (tests, direct use).
    pub fn add_source(&self, source: ActiveSource) {
        let source = self.prepared(source);
        self.push_prepared(source);
    }

    /// Removes sources by ID. What it takes out is dropped by the log
    /// thread, not here: a callback may be mixing it as it goes.
    /// Note: `source_ids.contains()` is O(M) per retained source, making this
    /// O(N * M) overall. This is fine for typical counts (< 32 sources) but would
    /// need a HashSet if source counts ever grow significantly.
    pub fn remove_sources(&self, source_ids: &[u64]) {
        let mut sources = self.active_sources.write();
        let mut others = self.retired.others.lock();
        sources.retain(|source| {
            let remove = source_ids.contains(&source.id);
            if remove {
                // Finished: a callback mixing its last snapshot, the list
                // being taken, skips it rather than playing it on.
                source.is_finished.store(true, Ordering::Relaxed);
                others.push(Retiree::Source(source.clone()));
            }
            !remove
        });
    }

    /// The ids of the sources in the mixer.
    pub fn source_ids(&self) -> Vec<u64> {
        self.active_sources.read().iter().map(|s| s.id).collect()
    }

    /// Whether any source is in the mixer.
    pub fn has_sources(&self) -> bool {
        !self.active_sources.read().is_empty()
    }

    /// Schedules cancellation of the given sources at a precise global sample.
    ///
    /// Sources must have been added with `cancel_at_sample = Some(_)` (the
    /// usual case via `build_active_source`). The atomic store is lock-free so
    /// the audio callback can observe the new cutoff on its next batch.
    /// Silently skips sources without a pre-allocated cancel slot.
    pub fn set_cancel_at_sample(&self, source_ids: &[u64], sample: u64) {
        let sources = self.active_sources.read();
        for source in sources.iter() {
            if source_ids.contains(&source.id)
                && let Some(ref cancel_at) = source.cancel_at_sample
            {
                cancel_at.store(sample, Ordering::Relaxed);
            }
        }
    }

    /// Fades out every source of the playback `playback` cancels over
    /// `fade_samples` on `curve`, or `cut_samples` for a source whose tracks
    /// `cut` picks (it is given each source's channel labels). The fade
    /// runs over each source's own envelope: a pass crossing over carries
    /// on crossing, and a source scheduled to start (the next pass, a
    /// section's next time round) starts as it would have, under the fade,
    /// so the audio makes the jumps the playback has already committed.
    /// Other playbacks' sources, triggered samples and notifications among
    /// them, are left alone. Returns the ids now fading.
    pub fn fade_out_playback(
        &self,
        playback: &crate::playsync::CancelHandle,
        fade_samples: u64,
        curve: crate::audio::crossfade::CrossfadeCurve,
        cut_samples: u64,
        cut: impl Fn(&[Vec<String>]) -> bool,
    ) -> Vec<u64> {
        self.fade_out_matching(
            |source| source.cancel_handle.same_as(playback),
            fade_samples,
            curve,
            cut_samples,
            cut,
        )
    }

    /// Fades out the sources `ids` names over `samples`, each from the gain
    /// it has now, as [`AudioMixer::fade_out_playback`] does.
    pub fn fade_out_sources(&self, ids: &[u64], samples: u64) {
        self.fade_out_matching(
            |source| ids.contains(&source.id),
            samples,
            crate::audio::crossfade::CrossfadeCurve::Linear,
            samples,
            |_| false,
        );
    }

    /// Where `envelope` has got to at mixer sample `now`: one anchored to a
    /// sample by that sample, one that runs as the source renders by its
    /// position.
    fn envelope_gain(envelope: Option<&crate::audio::crossfade::GainEnvelope>, now: u64) -> f32 {
        match envelope {
            None => 1.0,
            Some(env) => match env.start_at_sample() {
                Some(start) if now < start => env.start_gain(),
                Some(start) => env.gain_at(now - start),
                None if env.is_finished() => env.end_gain(),
                None => env.gain_at(env.position()),
            },
        }
    }

    fn fade_out_matching(
        &self,
        select: impl Fn(&SourceEntry) -> bool,
        fade_samples: u64,
        fade_curve: crate::audio::crossfade::CrossfadeCurve,
        cut_samples: u64,
        cut: impl Fn(&[Vec<String>]) -> bool,
    ) -> Vec<u64> {
        let _setting = self.envelope_setter.lock();
        use crate::audio::crossfade::{CrossfadeCurve, GainEnvelope};
        let now = self.current_sample();
        let sources = self.active_sources.read();
        let mut fading = Vec::new();
        for source in sources.iter() {
            if !select(source) {
                continue;
            }
            // One that would start only once the fade is over never does.
            let (samples, curve) = if cut(&source.labels) {
                (cut_samples, CrossfadeCurve::Linear)
            } else {
                (fade_samples, fade_curve)
            };
            if source
                .start_at_sample
                .is_some_and(|start| start >= now.saturating_add(samples))
            {
                source.is_finished.store(true, Ordering::Relaxed);
                continue;
            }
            // From where an earlier break fade has got to, if one is under
            // way: a cut of a fade carries on down, never back up.
            let from = Self::envelope_gain(source.break_envelope.load().as_deref(), now);
            self.set_envelope(
                &source.break_envelope,
                GainEnvelope::new(from, 0.0, samples, curve).with_start_sample(now),
            );
            fading.push(source.id);
        }
        fading
    }

    /// Cuts every source of the playback `playback` cancels at mixer sample
    /// `at`, over `samples`: a section's next time round taking over. Each
    /// follows its own envelope up to `at` -- a pass part way through
    /// crossing over carries on crossing -- and fades from there, ending at
    /// `at + samples`, or sooner if it was to end sooner anyway. Other
    /// playbacks' sources, and those `spare` names, are left alone. Returns
    /// the ids cut.
    pub fn cut_playback_at(
        &self,
        playback: &crate::playsync::CancelHandle,
        at: u64,
        samples: u64,
        spare: &[u64],
    ) -> Vec<u64> {
        let _setting = self.envelope_setter.lock();
        use crate::audio::crossfade::GainEnvelope;
        let now = self.current_sample();
        let sources = self.active_sources.read();
        let mut cut = Vec::new();
        for source in sources.iter() {
            if !source.cancel_handle.same_as(playback) || spare.contains(&source.id) {
                continue;
            }
            // Its own envelope's gain at a mixer sample to come: one that
            // runs as the source renders gets as far as the mixer does, from
            // when the source starts.
            let starts = source.start_at_sample.unwrap_or(now).max(now);
            let own_envelope = source.gain_envelope.load_full();
            let own = |t: u64| match own_envelope.as_deref() {
                Some(env) if env.start_at_sample().is_none() && !env.is_finished() => {
                    env.gain_at(env.position() + t.saturating_sub(starts))
                }
                env => Self::envelope_gain(env, t),
            };
            // Its own envelope until the cut, followed in short steps, then
            // down from where that leaves it.
            // From now, or from `at` if that has passed already (a cut
            // scheduled late), so the fade and the cancel end together.
            let base = now.min(at);
            let step = u64::from(self.sample_rate / 500).max(1);
            let span = at - base;
            let mut knots: Vec<(u64, f32)> = (0..span)
                .step_by(step as usize)
                .map(|offset| (offset, own(base + offset)))
                .collect();
            knots.push((span, own(at)));
            knots.push((span + samples.max(1), 0.0));
            self.set_envelope(
                &source.gain_envelope,
                GainEnvelope::piecewise(knots.into()).with_start_sample(base),
            );
            if let Some(cancel_at) = &source.cancel_at_sample {
                let end = at + samples;
                let _ = cancel_at.try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                    (current == 0 || current > end).then_some(end)
                });
            }
            cut.push(source.id);
        }
        cut
    }

    /// Replaces the break fades of the sources `ids` names that `keep`
    /// picks (it is given each source's channel labels), each with its own
    /// copy of `envelope`.
    pub fn replace_break_envelopes(
        &self,
        ids: &[u64],
        envelope: &crate::audio::crossfade::GainEnvelope,
        keep: impl Fn(&[Vec<String>]) -> bool,
    ) {
        let _setting = self.envelope_setter.lock();
        let sources = self.active_sources.read();
        for source in sources.iter() {
            if ids.contains(&source.id) && keep(&source.labels) {
                self.set_envelope(&source.break_envelope, envelope.fresh());
            }
        }
    }

    /// Sets a gain envelope on all active sources matching the given IDs.
    /// Each source gets its own envelope instance so they don't share the
    /// atomic position counter (which would cause the fade to advance
    /// N times faster with N sources).
    pub fn set_gain_envelope(
        &self,
        source_ids: &[u64],
        envelope: Arc<crate::audio::crossfade::GainEnvelope>,
    ) {
        let _setting = self.envelope_setter.lock();
        let sources = self.active_sources.read();
        for source in sources.iter() {
            if source_ids.contains(&source.id) {
                self.set_envelope(&source.gain_envelope, envelope.fresh());
            }
        }
    }

    /// Sets an envelope slot: the callback sees the new envelope on its next
    /// read; the old one goes to the log thread to drop.
    fn set_envelope(&self, slot: &ArcSwapOption<GainEnvelope>, envelope: GainEnvelope) {
        self.retired.envelope(slot.swap(Some(Arc::new(envelope))));
    }

    /// Processes one frame of audio mixing with performance monitoring (test only):
    /// a frame-at-a-time mix of its own, not the callback's batch path
    /// ([`AudioMixer::process_into_output`]). Clones the Arc references so the
    /// lock is not held while mixing.
    #[cfg(test)]
    pub fn process_frame(&self) -> Vec<f32> {
        #[cfg(test)]
        let start_time = Instant::now();
        let mut frame = vec![0.0f32; self.num_channels as usize];

        // Get a snapshot of source references to process (minimize lock duration)
        let sources_to_process = {
            let sources = self.active_sources.read();
            sources.clone()
        };

        let mut finished_source_ids = Vec::new();
        // Reusable scratch buffer for source frames (max 64 channels should cover most cases)
        let mut source_frame_buffer = vec![0.0f32; 64];

        // Process each source without holding the lock
        for entry in sources_to_process {
            let mut active_source = entry.render.lock();

            if active_source.is_finished.load(Ordering::Relaxed)
                || active_source.cancel_handle.is_cancelled()
            {
                finished_source_ids.push(active_source.id);
                continue;
            }

            // Get next frame from this source
            let source_channel_count = active_source.cached_source_channel_count as usize;
            // Resize buffer if needed (should be rare)
            if source_frame_buffer.len() < source_channel_count {
                source_frame_buffer.resize(source_channel_count, 0.0);
            }

            // Test path: apply track gain targets directly (no ramping) so
            // frame-level assertions stay simple.
            if let Some(tg) = self.track_gains.load().as_deref() {
                for i in 1..active_source.gain.slot_ids.len() {
                    let target = tg.linear(active_source.gain.slot_ids[i]);
                    active_source.gain.cur[i] = target;
                }
            }

            match active_source
                .source
                .next_frame(&mut source_frame_buffer[..source_channel_count])
            {
                Ok(Some(_count)) => {
                    // Process each channel in the source frame using precomputed mappings
                    for (source_channel, &sample) in source_frame_buffer[..source_channel_count]
                        .iter()
                        .enumerate()
                    {
                        // Use precomputed channel mappings for optimal performance
                        if let Some(output_mappings) =
                            active_source.channel_mappings.get(source_channel)
                        {
                            // Map this sample to all precomputed output channels
                            for m in output_mappings {
                                if m.output_index < frame.len() {
                                    // Mix: add new sample to existing
                                    frame[m.output_index] +=
                                        sample * active_source.gain.cur[m.gain_idx as usize];
                                }
                            }
                        }
                    }
                }
                Ok(None) => {
                    if active_source.source.is_exhausted().unwrap_or(true) {
                        active_source.is_finished.store(true, Ordering::Relaxed);
                        finished_source_ids.push(active_source.id);
                    }
                }
                Err(_) => {
                    // A track gone mid-song fails the song: the rest are
                    // not to play on without it.
                    active_source.cancel_handle.flag_failure();
                    active_source.is_finished.store(true, Ordering::Relaxed);
                    finished_source_ids.push(active_source.id);
                }
            }
        }

        // Remove finished sources in a separate, quick write lock
        if !finished_source_ids.is_empty() {
            self.remove_sources(&finished_source_ids);
        }

        // Update performance statistics (test only)
        #[cfg(test)]
        {
            let frame_time = start_time.elapsed();
            let frame_time_us = frame_time.as_micros() as usize;

            self.frame_count.fetch_add(1, Ordering::Relaxed);
            self.total_frame_time
                .fetch_add(frame_time_us, Ordering::Relaxed);

            // Update max frame time (compare_exchange_weak, for thread safety)
            let mut current_max = self.max_frame_time.load(Ordering::Relaxed);
            while frame_time_us > current_max {
                match self.max_frame_time.compare_exchange_weak(
                    current_max,
                    frame_time_us,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(x) => current_max = x,
                }
            }
        }

        frame
    }

    /// Processes multiple frames of audio mixing (test only)
    #[cfg(test)]
    pub fn process_frames(&self, num_frames: usize) -> Vec<f32> {
        let mut frames = Vec::with_capacity(num_frames * self.num_channels as usize);

        for _ in 0..num_frames {
            let frame = self.process_frame();
            frames.extend(frame);
        }

        frames
    }

    /// Processes multiple frames directly into the provided output buffer (zero-allocation)
    /// The buffer must be sized to num_frames * num_channels.
    pub fn process_into_output(&self, output: &mut [f32], num_frames: usize) {
        let channels = self.num_channels as usize;
        debug_assert_eq!(output.len(), num_frames * channels);

        // Get current sample position for scheduling
        let current_sample = self.sample_counter.load(Ordering::Relaxed);
        let buffer_end_sample = current_sample + num_frames as u64;

        // Clear the buffer once
        output.fill(0.0);

        // The callback's own state: only it locks it, so this does not wait.
        // (Two threads mixing one mixer at once is not a callback; the second
        // gets silence.)
        let Some(mut state) = self.callback.try_lock() else {
            return;
        };
        let CallbackState {
            snapshot: sources_to_process,
            unlisted,
            finished: finished_source_ids,
        } = &mut *state;
        finished_source_ids.clear();
        // The sources the last callback mixed, refreshed from the list when
        // the list is free, mixed again when another thread holds it, rather
        // than waiting for that thread. What it holds that has left the list
        // is dropped by the log thread, later.
        if let Some(sources) = self.active_sources.try_read() {
            sources_to_process.clear();
            sources_to_process.extend(sources.iter().cloned());
            sources_to_process.extend(unlisted.iter().cloned());
        }

        // Snapshot the shared track gains once per callback. Individual gain
        // targets are read once per source below — never per sample.
        let track_gains = self.track_gains.load();

        // Process each active source across all frames
        for entry in sources_to_process.iter() {
            // The envelopes as they are now: another thread may set either
            // at any time, and the callback sees it on its next read.
            let envelope_guard = entry.gain_envelope.load();
            let break_envelope_guard = entry.break_envelope.load();
            let envelope: Option<&Arc<GainEnvelope>> = envelope_guard.as_ref();
            let break_envelope: Option<&Arc<GainEnvelope>> = break_envelope_guard.as_ref();

            // Sources with an active fade-out envelope should continue playing
            // until the fade completes, even if cancelled. This allows crossfade
            // transitions to complete smoothly when breaking out of a loop.
            let has_active_fade_out = [envelope, break_envelope]
                .into_iter()
                .flatten()
                .any(|env| env.end_gain() == 0.0 && !env.is_finished());

            if entry.is_finished.load(Ordering::Relaxed)
                || (entry.cancel_handle.is_cancelled() && !has_active_fade_out)
            {
                self.log.send(MixerEvent::Skipped {
                    source_id: entry.id,
                    finished: entry.is_finished.load(Ordering::Relaxed),
                });
                finished_source_ids.push(entry.id);
                continue;
            }

            // Only the callback locks a source's render state: never waited on.
            let mut active_source = entry.render.lock();

            // Check if this source has a scheduled cancellation time
            if let Some(ref cancel_at) = entry.cancel_at_sample {
                let cancel_sample = cancel_at.load(Ordering::Relaxed);
                if cancel_sample > 0 && current_sample >= cancel_sample {
                    self.log.send(MixerEvent::CancelReached {
                        source_id: entry.id,
                        cancel_sample,
                        current_sample,
                    });
                    entry.is_finished.store(true, Ordering::Relaxed);
                    finished_source_ids.push(entry.id);
                    continue;
                }
            }

            // Check if this source should start playing yet (fixed-latency scheduling)
            let start_frame = if let Some(start_at) = entry.start_at_sample {
                if start_at >= buffer_end_sample {
                    // Source hasn't reached its start time yet, skip entirely
                    continue;
                }
                // Calculate which frame in this buffer to start at
                if start_at > current_sample {
                    (start_at - current_sample) as usize
                } else {
                    0 // Start time already passed, play from beginning of buffer
                }
            } else {
                0 // No scheduling, play immediately
            };

            // Check if this source has a scheduled end time within this buffer
            let end_frame = if let Some(ref cancel_at) = entry.cancel_at_sample {
                let cancel_sample = cancel_at.load(Ordering::Relaxed);
                if cancel_sample > 0
                    && cancel_sample > current_sample
                    && cancel_sample < buffer_end_sample
                {
                    // Source should stop partway through this buffer
                    (cancel_sample - current_sample) as usize
                } else {
                    num_frames
                }
            } else {
                num_frames
            };

            // cancel_at_sample can be set by another thread to a value before
            // start_at_sample, making end_frame < start_frame. Skip gracefully.
            // The source stays alive for one extra callback; on the next callback
            // the early cancel_at_sample check (above) will fire and remove it.
            if end_frame <= start_frame {
                continue;
            }

            let source_channel_count = active_source.cached_source_channel_count as usize;
            let frames_needed = end_frame - start_frame;

            // Refresh per-track gain ramps for this batch: one relaxed load
            // per referenced track, then a linear ramp across the batch
            // toward the target (~10-20ms at typical buffer sizes), which
            // avoids zipper noise without per-frame atomics.
            if let Some(tg) = track_gains.as_deref() {
                for i in 1..active_source.gain.slot_ids.len() {
                    let target = tg.linear(active_source.gain.slot_ids[i]);
                    let cur = active_source.gain.cur[i];
                    if (target - cur).abs() < 1e-6 {
                        active_source.gain.cur[i] = target;
                        active_source.gain.inc[i] = 0.0;
                    } else {
                        active_source.gain.inc[i] = (target - cur) / frames_needed as f32;
                    }
                }
            }

            // Safety invariant: BATCH_READ_SCRATCH is reused across source iterations
            // without clearing. This is safe because we only read back
            // `frames_got * source_channel_count` samples from the buffer, and
            // `read_frames` is required to write exactly that many samples.
            // Stale data beyond that range is never accessed.
            BATCH_READ_SCRATCH.with(|cell| {
                let mut buf = cell.borrow_mut();
                let batch_samples = frames_needed * source_channel_count;
                if buf.len() < batch_samples {
                    buf.resize(batch_samples, 0.0);
                }
                let batch_buf = &mut buf[..batch_samples];

                let mut behind = entry.behind.load(Ordering::Relaxed);
                if behind > 0 {
                    behind -= active_source.source.skip_frames(behind as usize) as u64;
                    entry.behind.store(behind, Ordering::Relaxed);
                }

                match active_source.source.read_frames(batch_buf, frames_needed) {
                    Ok(frames_got) => {
                        if behind == 0 && frames_got > 0 {
                            let silent = entry.silent.swap(0, Ordering::Relaxed);
                            if silent > 0 {
                                self.log.send(MixerEvent::CaughtUp {
                                    source_id: entry.id,
                                    frames: silent,
                                });
                            }
                        }
                        // Gain handling. The default crossfade (~240 samples at
                        // 5ms / 48k) is much shorter than a typical device
                        // buffer (1024 frames), so a single once-per-batch gain
                        // collapses the fade into a step — and at a loop boundary
                        // it leaves a silence gap between the cut-out source and
                        // the not-yet-ramped incoming source. Apply the envelope
                        // gain per-frame while a fade is actually in progress;
                        // keep the cheap constant path for the common cases (no
                        // envelope, or an already-finished one that sits at its
                        // end gain).
                        let fade_active = [envelope, break_envelope]
                            .into_iter()
                            .flatten()
                            .any(|env| !env.is_finished());
                        let constant_gain = envelope.map_or(1.0, |env| env.end_gain())
                            * break_envelope.map_or(1.0, |env| env.end_gain());

                        // Track gain ramping is rare (only the batches right
                        // after a gain change); everything else takes the
                        // constant fast path below.
                        let track_ramp_active =
                            active_source.gain.inc.iter().any(|&inc| inc != 0.0);

                        if !fade_active && !track_ramp_active {
                            // Fast path: all gains constant across this batch.
                            // Fold envelope constant and track gain into each
                            // mapping edge once, leaving the inner loop a
                            // single load + FMA per edge.
                            let src = &mut *active_source;
                            for mappings in src.channel_mappings.iter_mut() {
                                for m in mappings.iter_mut() {
                                    m.cached_gain =
                                        constant_gain * src.gain.cur[m.gain_idx as usize];
                                }
                            }
                            for frame_idx in 0..frames_got {
                                let src_offset = frame_idx * source_channel_count;
                                let dst_base = (start_frame + frame_idx) * channels;
                                for (source_channel, &sample) in batch_buf
                                    [src_offset..src_offset + source_channel_count]
                                    .iter()
                                    .enumerate()
                                {
                                    if let Some(output_mappings) =
                                        src.channel_mappings.get(source_channel)
                                    {
                                        for m in output_mappings {
                                            if m.output_index < channels {
                                                output[dst_base + m.output_index] +=
                                                    sample * m.cached_gain;
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            for frame_idx in 0..frames_got {
                                let gain = if fade_active {
                                    // `advance_at` consumes one frame: for a
                                    // sample-anchored envelope it maps the frame's
                                    // global sample to a position; for a render-driven
                                    // one it simply steps the position. Either way the
                                    // ramp tracks the actual audio sample-for-sample.
                                    let global = current_sample + (start_frame + frame_idx) as u64;
                                    let at = |env: Option<&Arc<GainEnvelope>>| {
                                        env.map_or(1.0, |env| {
                                            if env.is_finished() {
                                                env.end_gain()
                                            } else {
                                                env.advance_at(global, 1)
                                            }
                                        })
                                    };
                                    at(envelope) * at(break_envelope)
                                } else {
                                    constant_gain
                                };
                                let src_offset = frame_idx * source_channel_count;
                                let dst_base = (start_frame + frame_idx) * channels;
                                let frame_f = frame_idx as f32;
                                for (source_channel, &sample) in batch_buf
                                    [src_offset..src_offset + source_channel_count]
                                    .iter()
                                    .enumerate()
                                {
                                    if let Some(output_mappings) =
                                        active_source.channel_mappings.get(source_channel)
                                    {
                                        for m in output_mappings {
                                            if m.output_index < channels {
                                                // Per-edge track gain: current ramp
                                                // value for this frame. Pure FMA
                                                // shape — no branches or atomics.
                                                let idx = m.gain_idx as usize;
                                                let track_gain = active_source.gain.cur[idx]
                                                    + active_source.gain.inc[idx] * frame_f;
                                                output[dst_base + m.output_index] +=
                                                    sample * gain * track_gain;
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Advance gain ramps by the frames actually mixed; a
                        // full batch lands on the target (snapped exactly on
                        // the next callback by the |delta| < 1e-6 fast path).
                        for i in 1..active_source.gain.cur.len() {
                            let advanced = active_source.gain.cur[i]
                                + active_source.gain.inc[i] * frames_got as f32;
                            active_source.gain.cur[i] = advanced;
                        }

                        // Auto-finish sources whose fade-out envelope has completed.
                        let faded_out = [envelope, break_envelope]
                            .into_iter()
                            .flatten()
                            .any(|env| env.is_finished() && env.end_gain() == 0.0);
                        if faded_out {
                            self.log.send(MixerEvent::FadedOut {
                                source_id: entry.id,
                            });
                            entry.is_finished.store(true, Ordering::Relaxed);
                            finished_source_ids.push(entry.id);
                        }

                        if frames_got < frames_needed {
                            // Buffered sources report false during transient underruns;
                            // unbuffered sources return None → treated as EOF.
                            if active_source.source.is_exhausted().unwrap_or(true) {
                                self.log.send(MixerEvent::Exhausted {
                                    source_id: entry.id,
                                });
                                entry.is_finished.store(true, Ordering::Relaxed);
                                finished_source_ids.push(entry.id);
                            } else {
                                let missed = (frames_needed - frames_got) as u64;
                                entry.behind.store(behind + missed, Ordering::Relaxed);
                                if entry.silent.fetch_add(missed, Ordering::Relaxed) == 0 {
                                    self.log.send(MixerEvent::Starved {
                                        source_id: entry.id,
                                    });
                                }
                            }
                        }
                    }
                    Err(error) => {
                        self.log.send(MixerEvent::ReadError {
                            source_id: entry.id,
                            error,
                        });
                        // A track gone mid-song fails the song, the rest of
                        // it not to play on without the track; the device's
                        // watch cancels it (no lock taken here).
                        entry.cancel_handle.flag_failure();
                        entry.is_finished.store(true, Ordering::Relaxed);
                        finished_source_ids.push(entry.id);
                    }
                }
            });
        }

        // Increment the sample counter
        self.sample_counter
            .fetch_add(num_frames as u64, Ordering::Relaxed);

        // Clean up finished sources inline, unless another thread has the
        // sources locked: the callback does not wait for it. They are marked
        // finished (or their playback cancelled), so the next callback finds
        // them again and removes them then.
        if !finished_source_ids.is_empty()
            && let Some(mut sources) = self.active_sources.try_write()
        {
            // Out of the list, into the retire queue: the log thread drops
            // them, not the callback. One the queue has no room for stays
            // in the list, finished, until a later callback.
            let before = sources.len();
            sources.retain(|source| {
                !finished_source_ids.contains(&source.id)
                    || self.retired.from_callback.push(source.clone()).is_err()
            });
            self.log.send(MixerEvent::Removed {
                count: before - sources.len(),
                before,
            });
        }
        // One that finished before it could be listed is retired the same way.
        if !finished_source_ids.is_empty() {
            unlisted.retain(|source| {
                !finished_source_ids.contains(&source.id)
                    || self.retired.from_callback.push(source.clone()).is_err()
            });
        }
    }

    /// Gets the number of output channels
    pub fn num_channels(&self) -> u16 {
        self.num_channels
    }

    /// Gets the sample rate
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The sources in the mixer, for a test to look at.
    #[cfg(test)]
    pub fn get_active_sources(&self) -> Arc<RwLock<Vec<Arc<SourceEntry>>>> {
        self.active_sources.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::sample_source::ChannelMappedSampleSource;
    use crate::playsync::CancelHandle;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use crate::testutil::mixer::{
        active_source_uncached as make_active_source, memory_source as create_test_source,
    };

    /// A source that says which thread dropped it.
    struct DropWatch {
        inner: Box<dyn ChannelMappedSampleSource + Send + Sync>,
        dropped_on: Arc<Mutex<Option<std::thread::ThreadId>>>,
    }

    impl Drop for DropWatch {
        fn drop(&mut self) {
            *self.dropped_on.lock() = Some(std::thread::current().id());
        }
    }

    impl ChannelMappedSampleSource for DropWatch {
        fn next_sample(
            &mut self,
        ) -> Result<Option<f32>, crate::audio::sample_source::error::SampleSourceError> {
            self.inner.next_sample()
        }
        fn channel_mappings(&self) -> &[Vec<String>] {
            self.inner.channel_mappings()
        }
        fn source_channel_count(&self) -> u16 {
            self.inner.source_channel_count()
        }
    }

    fn mono(
        samples: Vec<f32>,
    ) -> (
        Box<dyn ChannelMappedSampleSource + Send + Sync>,
        HashMap<String, Vec<u16>>,
    ) {
        let source = create_test_source(samples, 1, vec![vec!["t".to_string()]]);
        (source, HashMap::from([("t".to_string(), vec![1])]))
    }

    #[test]
    fn the_callback_does_not_free_a_finished_source() {
        let mixer = AudioMixer::new(1, 44100);
        let dropped_on = Arc::new(Mutex::new(None));
        let (inner, mappings) = mono(vec![0.5; 4]);
        let watched = DropWatch {
            inner,
            dropped_on: dropped_on.clone(),
        };
        mixer.add_source(make_active_source(1, Box::new(watched), mappings));
        // The callback's thread: the source ends, and is taken out.
        let callback = std::thread::spawn({
            let mixer = mixer.clone();
            move || {
                let mut output = vec![0.0f32; 64];
                mixer.process_into_output(&mut output, 64);
                mixer.process_into_output(&mut output, 64);
                std::thread::current().id()
            }
        });
        let callback = callback.join().unwrap();
        assert!(!mixer.has_sources(), "taken out of the list");
        assert!(dropped_on.lock().is_none(), "not dropped yet: retired");
        let deadline = std::time::Instant::now() + RETIRE_AFTER * 4;
        while dropped_on.lock().is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let dropped = dropped_on.lock().expect("dropped by the log thread");
        assert_ne!(dropped, callback, "dropped off the callback's thread");
    }

    #[test]
    fn the_callback_does_not_wait_for_the_list() {
        let mixer = AudioMixer::new(1, 44100);
        let (source, mappings) = mono(vec![0.5; 44100]);
        mixer.add_source(make_active_source(1, source, mappings));
        let mut output = vec![0.0f32; 64];
        mixer.process_into_output(&mut output, 64);
        // Another thread holds the list, as a fade or an insert does.
        let held = mixer.active_sources.clone();
        let (taken, take) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _guard = held.write();
            taken.send(()).unwrap();
            released.recv().unwrap();
        });
        take.recv().unwrap();
        let started = std::time::Instant::now();
        let mut output = vec![0.0f32; 64];
        mixer.process_into_output(&mut output, 64);
        assert!(started.elapsed() < std::time::Duration::from_millis(100));
        assert!(
            output.iter().all(|&s| s == 0.5),
            "the last snapshot plays on"
        );
        release.send(()).unwrap();
        holder.join().unwrap();
    }

    /// Holds `list` for writing on another thread until the returned sender
    /// is dropped or sent to.
    fn hold_list(
        list: Arc<RwLock<Vec<Arc<SourceEntry>>>>,
    ) -> (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>) {
        let (taken, take) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let holder = std::thread::spawn(move || {
            let _guard = list.write();
            taken.send(()).unwrap();
            let _ = released.recv();
        });
        take.recv().unwrap();
        (release, holder)
    }

    #[test]
    fn a_mixer_never_mixes_another_mixers_sources() {
        // Two mixers' callbacks on one thread: the second, its list taken,
        // mixes its own last snapshot (none), not the first one's.
        let a = AudioMixer::new(1, 44100);
        let (source, mappings) = mono(vec![0.5; 44100]);
        a.add_source(make_active_source(1, source, mappings));
        let b = AudioMixer::new(1, 44100);
        let mut output = vec![0.0f32; 64];
        a.process_into_output(&mut output, 64);
        assert!(output.iter().all(|&s| s == 0.5));
        let (release, holder) = hold_list(b.active_sources.clone());
        let mut output = vec![0.0f32; 64];
        b.process_into_output(&mut output, 64);
        assert!(output.iter().all(|&s| s == 0.0), "{output:?}");
        drop(release);
        holder.join().unwrap();
    }

    #[test]
    fn a_new_source_plays_from_its_callback_while_the_list_is_taken() {
        let mixer = AudioMixer::new(1, 44100);
        let (tx, rx) = crossbeam_channel::bounded(4);
        let (release, holder) = hold_list(mixer.active_sources.clone());
        let (source, mappings) = mono(vec![0.5; 44100]);
        tx.send(mixer.prepared(make_active_source(1, source, mappings)))
            .unwrap();
        let mut output = vec![0.0f32; 64];
        mixer.insert_pending(&rx);
        mixer.process_into_output(&mut output, 64);
        assert!(output.iter().all(|&s| s == 0.5), "not delayed: {output:?}");
        drop(release);
        holder.join().unwrap();
        // Once the list is free, it is listed.
        mixer.insert_pending(&rx);
        assert_eq!(mixer.source_ids(), vec![1]);
    }

    #[test]
    fn replaced_track_gains_are_retired_not_dropped() {
        let mixer = AudioMixer::new(1, 44100);
        let old = Arc::new(TrackGains::from_config(&HashMap::new(), None));
        let watched = Arc::downgrade(&old);
        mixer.set_track_gains(old);
        mixer.set_track_gains(Arc::new(TrackGains::from_config(&HashMap::new(), None)));
        // Kept by the swap, wherever they wait: the retire list, or the log
        // thread's aging queue, which it may already have moved them to (a
        // check of the list alone would race that move).
        assert!(watched.upgrade().is_some(), "not dropped by the swap");
        // ... and dropped by the log thread once they have aged.
        let deadline = std::time::Instant::now() + RETIRE_AFTER * 4;
        while watched.strong_count() > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(watched.strong_count(), 0, "the log thread drops them");
    }

    #[test]
    fn a_fade_set_elsewhere_does_not_take_a_sources_render_lock() {
        let mixer = AudioMixer::new(1, 44100);
        let playback = CancelHandle::new();
        let (source, mappings) = mono(vec![0.5; 44100]);
        let mut active = make_active_source(1, source, mappings);
        active.cancel_handle = playback.clone();
        mixer.add_source(active);
        // The callback mid-mix, holding the source's render state.
        let entry = mixer.active_sources.read()[0].clone();
        let _rendering = entry.render();
        let fader = std::thread::spawn({
            let mixer = mixer.clone();
            move || {
                mixer.fade_out_playback(
                    &playback,
                    100,
                    crate::audio::crossfade::CrossfadeCurve::Linear,
                    100,
                    |_| false,
                )
            }
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !fader.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(fader.is_finished(), "the fade waited on the render lock");
        assert_eq!(fader.join().unwrap(), vec![1]);
        assert!(entry.break_envelope().is_some());
    }

    #[test]
    fn test_basic_mixing() {
        let mixer = AudioMixer::new(2, 44100);

        // Create a test source with known samples - single channel
        let samples = vec![0.5, 0.8]; // 2 frames of 1 channel
        let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        let active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]); // Map to channel 1 only
            map
        });

        mixer.add_source(active_source);

        // Process frames
        let frames = mixer.process_frames(2);

        assert_eq!(frames.len(), 4); // 2 frames * 2 channels
        // The output should be: [frame1_ch1, frame1_ch2, frame2_ch1, frame2_ch2]
        // Which is: [0.5, 0.0, 0.8, 0.0] based on the input samples
        assert_eq!(frames[0], 0.5); // Frame 1, Channel 1
        assert_eq!(frames[1], 0.0); // Frame 1, Channel 2 (unused)
        assert_eq!(frames[2], 0.8); // Frame 2, Channel 1
        assert_eq!(frames[3], 0.0); // Frame 2, Channel 2 (unused)
    }

    #[test]
    fn test_multiple_source_mixing() {
        let mixer = AudioMixer::new(2, 44100);

        // Add two sources
        let source1 = create_test_source(
            vec![0.5, 0.3],
            2,
            vec![vec!["ch0".to_string()], vec!["ch1".to_string()]],
        );
        let source2 = create_test_source(
            vec![0.2, 0.1],
            2,
            vec![vec!["ch0".to_string()], vec!["ch1".to_string()]],
        );

        let active_source1 = make_active_source(1, source1, {
            let mut map = HashMap::new();
            map.insert("ch0".to_string(), vec![1]);
            map.insert("ch1".to_string(), vec![2]);
            map
        });

        let active_source2 = make_active_source(2, source2, {
            let mut map = HashMap::new();
            map.insert("ch0".to_string(), vec![1]);
            map.insert("ch1".to_string(), vec![2]);
            map
        });

        mixer.add_source(active_source1);
        mixer.add_source(active_source2);

        // Process one frame - should mix both sources
        let frame = mixer.process_frame();

        assert_eq!(frame.len(), 2);
        assert_eq!(frame[0], 0.7); // 0.5 + 0.2
        assert_eq!(frame[1], 0.4); // 0.3 + 0.1
    }

    #[test]
    fn test_32_channel_mixing() {
        let mixer = AudioMixer::new(32, 44100);

        // Create a source that maps to specific channels
        let mut samples = vec![0.0; 64]; // 2 frames * 32 channels
        samples[0] = 0.5; // Channel 0, frame 0
        samples[1] = 0.3; // Channel 1, frame 0
        samples[32] = 0.8; // Channel 0, frame 1
        samples[33] = 0.2; // Channel 1, frame 1

        let source = create_test_source(samples, 32, {
            let mut mappings = vec![vec![]; 32];
            mappings[0] = vec!["ch0".to_string()];
            mappings[1] = vec!["ch1".to_string()];
            mappings
        });
        let active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("ch0".to_string(), vec![1]); // Map to channel 1
            map.insert("ch1".to_string(), vec![2]); // Map to channel 2
            map
        });

        mixer.add_source(active_source);

        // Process frames
        let frames = mixer.process_frames(2);

        assert_eq!(frames.len(), 64); // 2 frames * 32 channels
        assert_eq!(frames[0], 0.5); // Channel 1, frame 1
        assert_eq!(frames[1], 0.3); // Channel 2, frame 1
        assert_eq!(frames[32], 0.8); // Channel 1, frame 2
        assert_eq!(frames[33], 0.2); // Channel 2, frame 2

        // All other channels should be 0.0
        for frame in frames.iter().take(32).skip(2) {
            assert_eq!(*frame, 0.0);
        }
        for frame in frames.iter().take(64).skip(34) {
            assert_eq!(*frame, 0.0);
        }
    }

    #[test]
    fn test_cancel_before_start_does_not_panic() {
        // When cancel_at_sample < start_at_sample, the subtraction
        // end_frame - start_frame would underflow. The mixer must handle this
        // gracefully (produce silence, no panic).
        let mixer = AudioMixer::new(2, 44100);

        let samples = vec![0.5; 1024]; // plenty of audio
        let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        // start_at_sample=400, cancel_at_sample=200 — cancel comes before start
        let cancel_at = Arc::new(AtomicU64::new(200));
        let mut active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });
        active_source.start_at_sample = Some(400);
        active_source.cancel_at_sample = Some(cancel_at);

        mixer.add_source(active_source);

        // Process a buffer that spans both cancel and start points.
        // current_sample starts at 0, buffer covers samples 0..512.
        // end_frame = (200 - 0) = 200, start_frame = (400 - 0) = 400.
        // Unguarded, this would panic on 200 - 400.
        let mut output = vec![0.0f32; 512 * 2];
        mixer.process_into_output(&mut output, 512);

        // Source should have produced silence (skipped entirely)
        for &sample in &output {
            assert_eq!(sample, 0.0);
        }

        // The source lingers for one callback (skipped via `continue`), then on
        // the next callback the early cancel_at_sample check removes it.
        let mut output2 = vec![0.0f32; 512 * 2];
        mixer.process_into_output(&mut output2, 512);
        for &sample in &output2 {
            assert_eq!(sample, 0.0);
        }
        // After two callbacks the source should be cleaned up.
        assert_eq!(mixer.active_sources.read().len(), 0);
    }

    #[test]
    fn test_process_into_output_basic() {
        // Verify that process_into_output produces the same audio as process_frames
        // for a start-aligned source (no scheduling).
        let mixer = AudioMixer::new(2, 44100);

        let samples = vec![0.5, 0.8, 0.3, 0.6]; // 4 frames of 1 channel
        let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        let active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });

        mixer.add_source(active_source);

        let mut output = vec![0.0f32; 4 * 2]; // 4 frames * 2 channels
        mixer.process_into_output(&mut output, 4);

        assert_eq!(output[0], 0.5); // Frame 0, Ch 0
        assert_eq!(output[1], 0.0); // Frame 0, Ch 1 (unmapped)
        assert_eq!(output[2], 0.8); // Frame 1, Ch 0
        assert_eq!(output[3], 0.0); // Frame 1, Ch 1
        assert_eq!(output[4], 0.3); // Frame 2, Ch 0
        assert_eq!(output[5], 0.0); // Frame 2, Ch 1
        assert_eq!(output[6], 0.6); // Frame 3, Ch 0
        assert_eq!(output[7], 0.0); // Frame 3, Ch 1
    }

    #[test]
    fn test_process_into_output_start_at_sample_mid_buffer() {
        // Source starts partway through the buffer (start_at_sample > current_sample).
        let mixer = AudioMixer::new(2, 44100);

        // 4 frames of 1 channel; source should start at frame index 2 in the buffer.
        let samples = vec![0.1, 0.2, 0.3, 0.4];
        let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        let mut active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });
        active_source.start_at_sample = Some(2); // Start at sample 2

        mixer.add_source(active_source);

        // Buffer covers samples 0..4 (4 frames). Source starts at sample 2.
        let mut output = vec![0.0f32; 4 * 2];
        mixer.process_into_output(&mut output, 4);

        // Frames 0-1 should be silence, frames 2-3 should have source audio.
        assert_eq!(output[0], 0.0); // Frame 0, Ch 0 (before start)
        assert_eq!(output[1], 0.0); // Frame 0, Ch 1
        assert_eq!(output[2], 0.0); // Frame 1, Ch 0 (before start)
        assert_eq!(output[3], 0.0); // Frame 1, Ch 1
        assert_eq!(output[4], 0.1); // Frame 2, Ch 0 (source starts)
        assert_eq!(output[5], 0.0); // Frame 2, Ch 1
        assert_eq!(output[6], 0.2); // Frame 3, Ch 0
        assert_eq!(output[7], 0.0); // Frame 3, Ch 1
    }

    #[test]
    fn test_process_into_output_cancel_at_sample_mid_buffer() {
        // Source is cancelled partway through the buffer.
        let mixer = AudioMixer::new(2, 44100);

        let samples = vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        let cancel_at = Arc::new(AtomicU64::new(3)); // Cancel at sample 3
        let mut active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });
        active_source.cancel_at_sample = Some(cancel_at);

        mixer.add_source(active_source);

        // Buffer covers samples 0..8. Source plays frames 0..3 then stops.
        let mut output = vec![0.0f32; 8 * 2];
        mixer.process_into_output(&mut output, 8);

        // Frames 0-2 should have audio, frames 3-7 should be silence.
        assert_eq!(output[0], 0.1); // Frame 0
        assert_eq!(output[2], 0.2); // Frame 1
        assert_eq!(output[4], 0.3); // Frame 2
        assert_eq!(output[6], 0.0); // Frame 3 (after cancel)
        assert_eq!(output[8], 0.0); // Frame 4
        assert_eq!(output[10], 0.0); // Frame 5
    }

    #[test]
    fn test_process_into_output_source_finishes_before_buffer_end() {
        // Source has fewer frames than the buffer size.
        let mixer = AudioMixer::new(2, 44100);

        let samples = vec![0.7, 0.9]; // Only 2 frames of 1 channel
        let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        let active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });

        mixer.add_source(active_source);

        // Request 8 frames but source only has 2.
        let mut output = vec![0.0f32; 8 * 2];
        mixer.process_into_output(&mut output, 8);

        // Frames 0-1 should have audio, the rest should be silence.
        assert_eq!(output[0], 0.7); // Frame 0, Ch 0
        assert_eq!(output[1], 0.0); // Frame 0, Ch 1
        assert_eq!(output[2], 0.9); // Frame 1, Ch 0
        assert_eq!(output[3], 0.0); // Frame 1, Ch 1
        for (i, val) in output.iter().enumerate().skip(4) {
            assert_eq!(*val, 0.0, "output[{i}] should be silence");
        }

        // Source should have been marked finished and cleaned up.
        assert_eq!(mixer.active_sources.read().len(), 0);
    }

    #[test]
    fn fade_out_playback_fades_one_playback_from_where_each_source_is() {
        use crate::audio::crossfade::{CrossfadeCurve, GainEnvelope};
        let mixer = AudioMixer::new(1, 48_000);
        let mut tm = HashMap::new();
        tm.insert("pad".to_string(), vec![1]);
        tm.insert("click".to_string(), vec![1]);
        let playback = CancelHandle::new();
        let source = |id, track: &str, value: f32| {
            let mut s = make_active_source(
                id,
                create_test_source(vec![value; 4_000], 1, vec![vec![track.to_string()]]),
                tm.clone(),
            );
            s.cancel_handle = playback.clone();
            s
        };

        // A pad at full gain; a second, half way through fading in; a click;
        // one not yet started; and a triggered sample of its own playback.
        mixer.add_source(source(1, "pad", 1.0));
        let mut fading_in = source(2, "pad", 1.0);
        fading_in.gain_envelope =
            Some(Arc::new(GainEnvelope::fade_in(400, CrossfadeCurve::Linear)));
        mixer.add_source(fading_in);
        mixer.add_source(source(3, "click", 1.0));
        let mut pending = source(4, "pad", 1.0);
        pending.start_at_sample = Some(600);
        mixer.add_source(pending);
        let mut late = source(6, "pad", 1.0);
        late.start_at_sample = Some(10_000);
        mixer.add_source(late);
        let mut other = make_active_source(
            5,
            create_test_source(vec![1.0; 4_000], 1, vec![vec!["pad".to_string()]]),
            tm.clone(),
        );
        other.cancel_handle = CancelHandle::new();
        mixer.add_source(other);

        let mut out = vec![0.0f32; 200];
        mixer.process_into_output(&mut out, 200);

        let fading =
            mixer.fade_out_playback(&playback, 1_000, CrossfadeCurve::EqualPower, 10, |labels| {
                labels.iter().flatten().all(|l| l == "click")
            });
        assert_eq!(fading, vec![1, 2, 3, 4]);
        let envelopes = |id: u64| {
            let sources = mixer.active_sources.read();
            let s = sources.iter().find(|s| s.id == id).unwrap().clone();
            let of =
                |e: Option<Arc<GainEnvelope>>| e.map(|e| (e.start_gain(), e.duration_samples()));
            (of(s.gain_envelope()), of(s.break_envelope()))
        };
        assert_eq!(envelopes(1), (None, Some((1.0, 1_000))), "full gain fades");
        assert_eq!(
            envelopes(2),
            (Some((0.0, 400)), Some((1.0, 1_000))),
            "half way in carries on in, under the fade"
        );
        assert_eq!(envelopes(3).1, Some((1.0, 10)), "the click cuts");
        assert_eq!(
            envelopes(4).1,
            Some((1.0, 1_000)),
            "the pending source starts as scheduled, under the fade"
        );
        assert_eq!(
            envelopes(5),
            (None, None),
            "another playback's source is left alone"
        );
        let late_finished = {
            let sources = mixer.active_sources.read();
            let s = sources.iter().find(|s| s.id == 6).unwrap().clone();

            s.is_finished.load(Ordering::Relaxed)
        };
        assert!(
            late_finished,
            "one starting only after the fade never starts"
        );

        // A second fade -- a stop cutting the first -- carries on down from
        // where the first has got to, never back up.
        let mut out = vec![0.0f32; 500];
        mixer.process_into_output(&mut out, 500);
        mixer.fade_out_playback(&playback, 10, CrossfadeCurve::Linear, 10, |_| false);
        let (from, _) = envelopes(1).1.unwrap();
        let (expected, _) = CrossfadeCurve::EqualPower.gains(0.5);
        assert!((from - expected).abs() < 0.01, "{from} vs {expected}");
    }

    /// Renders `frames` of a mono mixer, a buffer at a time.
    fn render_mono(mixer: &AudioMixer, frames: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(frames);
        let mut left = frames;
        while left > 0 {
            let n = left.min(64);
            let mut buf = vec![0.0f32; n];
            mixer.process_into_output(&mut buf, n);
            out.extend(buf);
            left -= n;
        }
        out
    }

    #[test]
    fn a_break_lets_a_scheduled_section_switch_happen_under_its_fade() {
        use crate::audio::crossfade::{CrossfadeCurve, GainEnvelope};
        let mixer = AudioMixer::new(1, 48_000);
        let mut tm = HashMap::new();
        tm.insert("t".to_string(), vec![1]);
        let playback = CancelHandle::new();
        let source = |id, value: f32| {
            let mut s = make_active_source(
                id,
                create_test_source(vec![value; 8_000], 1, vec![vec!["t".to_string()]]),
                tm.clone(),
            );
            s.cancel_handle = playback.clone();
            s
        };
        // A section's switch scheduled at 1_000: the pass playing out fades
        // over 10 samples from there and is cut; the next time round, at
        // half the level to tell them apart, comes in.
        let switch = 1_000u64;
        let mut outgoing = source(1, 1.0);
        outgoing.gain_envelope = Some(Arc::new(
            GainEnvelope::fade_out(10, CrossfadeCurve::Linear).with_start_sample(switch),
        ));
        outgoing.cancel_at_sample = Some(Arc::new(AtomicU64::new(switch + 10)));
        mixer.add_source(outgoing);
        let mut incoming = source(2, 0.5);
        incoming.start_at_sample = Some(switch);
        incoming.gain_envelope = Some(Arc::new(GainEnvelope::fade_in(10, CrossfadeCurve::Linear)));
        mixer.add_source(incoming);

        let mut out = render_mono(&mixer, 192);
        let now = mixer.current_sample();
        mixer.fade_out_playback(&playback, 4_000, CrossfadeCurve::Linear, 10, |_| false);
        out.extend(render_mono(&mixer, 4_500));

        let fade = |at: usize| 1.0 - (at as f32 - now as f32) / 4_000.0;
        // Before the switch the pass playing out fades; after it the next
        // time round plays on, under the same fade, to its end.
        for at in [500usize, 990] {
            assert!((out[at] - fade(at)).abs() < 0.01, "{at}: {}", out[at]);
        }
        for at in [1_020usize, 2_000, 4_000] {
            assert!((out[at] - 0.5 * fade(at)).abs() < 0.01, "{at}: {}", out[at]);
        }
        // No step: the switch keeps its own short crossfade.
        for at in now as usize..out.len() - 1 {
            assert!(
                (out[at + 1] - out[at]).abs() < 0.06,
                "step at {at}: {} to {}",
                out[at],
                out[at + 1]
            );
        }
        assert!(out[now as usize + 4_010..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_section_cut_follows_a_fade_under_way_to_the_cut() {
        use crate::audio::crossfade::{CrossfadeCurve, GainEnvelope};
        let mixer = AudioMixer::new(1, 48_000);
        let mut tm = HashMap::new();
        tm.insert("t".to_string(), vec![1]);
        let playback = CancelHandle::new();
        let mut fading_in = make_active_source(
            1,
            create_test_source(vec![1.0; 8_000], 1, vec![vec!["t".to_string()]]),
            tm.clone(),
        );
        fading_in.cancel_handle = playback.clone();
        fading_in.cancel_at_sample = Some(Arc::new(AtomicU64::new(0)));
        fading_in.gain_envelope = Some(Arc::new(GainEnvelope::fade_in(
            2_000,
            CrossfadeCurve::Linear,
        )));
        mixer.add_source(fading_in);
        let mut out = render_mono(&mixer, 512);
        let now = mixer.current_sample() as usize;
        let at = now + 960;
        mixer.cut_playback_at(&playback, at as u64, 10, &[]);
        out.extend(render_mono(&mixer, 2_000));
        // It goes on fading in, not held where the cut found it, right up to
        // the cut; then it is gone.
        for t in [now + 200, now + 600, at - 5] {
            let expected = t as f32 / 2_000.0;
            assert!(
                (out[t] - expected).abs() < 0.02,
                "{t}: {} vs {expected}",
                out[t]
            );
        }
        assert!(out[at + 20..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_break_mid_crossover_lets_the_outgoing_pass_finish_crossing() {
        use crate::audio::crossfade::{CrossfadeCurve, GainEnvelope};
        let mixer = AudioMixer::new(1, 48_000);
        let mut tm = HashMap::new();
        tm.insert("t".to_string(), vec![1]);
        let playback = CancelHandle::new();
        let source = |id| {
            let mut s = make_active_source(
                id,
                create_test_source(vec![1.0; 12_000], 1, vec![vec!["t".to_string()]]),
                tm.clone(),
            );
            s.cancel_handle = playback.clone();
            s
        };
        // Two passes crossing over 2_000 samples from 0: the outgoing is cut
        // where its fade ends.
        let mut outgoing = source(1);
        outgoing.gain_envelope = Some(Arc::new(
            GainEnvelope::fade_out(2_000, CrossfadeCurve::EqualPower).with_start_sample(0),
        ));
        outgoing.cancel_at_sample = Some(Arc::new(AtomicU64::new(2_000)));
        mixer.add_source(outgoing);
        let mut incoming = source(2);
        incoming.gain_envelope = Some(Arc::new(
            GainEnvelope::fade_in(2_000, CrossfadeCurve::EqualPower).with_start_sample(0),
        ));
        mixer.add_source(incoming);

        let mut out = render_mono(&mixer, 512);
        mixer.fade_out_playback(&playback, 8_000, CrossfadeCurve::Linear, 10, |_| false);
        out.extend(render_mono(&mixer, 9_000));

        // The crossing goes on under the fade, the outgoing pass all the way
        // down by its cut: no step there, or anywhere.
        for at in 0..out.len() - 1 {
            assert!(
                (out[at + 1] - out[at]).abs() < 0.01,
                "step at {at}: {} to {}",
                out[at],
                out[at + 1]
            );
        }
        // Past the crossing, the incoming pass alone, faded.
        let fade = |at: usize| 1.0 - (at as f32 - 512.0) / 8_000.0;
        assert!((out[4_000] - fade(4_000)).abs() < 0.01, "{}", out[4_000]);
    }

    #[test]
    fn section_loop_swap_lands_on_exact_sample() {
        // Models a section-loop crossfade scheduled by the audio monitor:
        // the outgoing source fades out and is cut at the loop boundary, while
        // the pre-built incoming source is delayed to start at fade_start and
        // ramps in. We verify the incoming audio appears at the exact sample,
        // proving the loop point is sample-accurate (not jitter-bound).
        let mixer = AudioMixer::new(1, 48_000);

        let crossfade_samples = 10u64;
        let loop_sample = 100u64;
        let fade_start = loop_sample - crossfade_samples; // 90

        // Outgoing source: constant 1.0 for plenty of frames.
        let old_samples = vec![1.0f32; 300];
        let old_source = create_test_source(old_samples, 1, vec![vec!["t".to_string()]]);
        let mut tm = HashMap::new();
        tm.insert("t".to_string(), vec![1]);

        let mut old = make_active_source(1, old_source, tm.clone());
        // Pre-allocated cancel slot, set below to the loop boundary.
        old.cancel_at_sample = Some(Arc::new(AtomicU64::new(0)));
        mixer.add_source(old);

        // Incoming source: silence except a distinctive 0.5 impulse at source
        // index 50 — our stand-in for "beat 2", well past the fade-in window.
        let mut new_samples = vec![0.0f32; 200];
        new_samples[50] = 0.5;
        let new_source = create_test_source(new_samples, 1, vec![vec!["t".to_string()]]);
        let mut new = make_active_source(2, new_source, tm);
        // Delayed start: first sample plays at the fade_start boundary.
        new.start_at_sample = Some(fade_start);
        new.cancel_at_sample = Some(Arc::new(AtomicU64::new(0)));
        new.gain_envelope = Some(Arc::new(crate::audio::crossfade::GainEnvelope::fade_in(
            crossfade_samples,
            crate::audio::crossfade::CrossfadeCurve::Linear,
        )));
        mixer.add_source(new);

        // Schedule the outgoing fade-out (anchored at fade_start) and the cut
        // at the loop boundary, exactly as the audio monitor does.
        mixer.set_gain_envelope(
            &[1],
            Arc::new(
                crate::audio::crossfade::GainEnvelope::fade_out(
                    crossfade_samples,
                    crate::audio::crossfade::CrossfadeCurve::Linear,
                )
                .with_start_sample(fade_start),
            ),
        );
        mixer.set_cancel_at_sample(&[1], loop_sample);

        // Mix 256 frames in small, deliberately mis-aligned buffers so we
        // exercise the cross-buffer scheduling math.
        let mut collected = vec![0.0f32; 256];
        let buf = 16usize;
        for chunk in collected.chunks_mut(buf) {
            mixer.process_into_output(chunk, chunk.len());
        }

        // Before the fade, only the outgoing source is audible at full gain.
        assert_eq!(
            collected[50], 1.0,
            "old source should be full gain pre-fade"
        );
        assert_eq!(collected[89], 1.0, "old source full gain up to fade_start");

        // The incoming impulse must land at fade_start + 50 = 140, at full
        // gain (past the 10-sample fade-in), and nowhere else.
        assert_eq!(
            collected[139], 0.0,
            "no audio one sample before the impulse"
        );
        assert_eq!(
            collected[140], 0.5,
            "incoming impulse must land on sample 140"
        );
        assert_eq!(collected[141], 0.0, "no audio one sample after the impulse");

        // After the boundary the outgoing source is gone; only the (silent
        // here) incoming source remains.
        assert_eq!(collected[150], 0.0, "old source must be cut by loop_sample");
    }

    #[test]
    fn section_loop_crossfade_has_no_gap_with_production_buffer() {
        // With the real-world 1024-frame device buffer and the 5ms
        // (240-sample @ 48k) crossfade, the boundary crossfade falls *inside* a
        // single callback buffer. A gain computed once per batch would cut the
        // outgoing source at loop_sample while the incoming source sat at
        // fade-in position 0 (gain 0) for the rest of that buffer -> a silence
        // gap. Gain applied per frame while a fade runs leaves none.
        let mixer = AudioMixer::new(1, 48_000);

        let crossfade_samples = 240u64; // 5ms @ 48k, matches DEFAULT_CROSSFADE
        let loop_sample = 500u64; // mid-buffer, with >= crossfade_samples before it
        let fade_start = loop_sample - crossfade_samples; // 260

        let mut tm = HashMap::new();
        tm.insert("t".to_string(), vec![1]);

        // Both sources are constant 1.0. A correct linear crossfade of two unity
        // sources is 1.0 at every sample, so any sample reading 0.0 is a gap.
        let mut old = make_active_source(
            1,
            create_test_source(vec![1.0f32; 1024], 1, vec![vec!["t".to_string()]]),
            tm.clone(),
        );
        old.cancel_at_sample = Some(Arc::new(AtomicU64::new(0)));
        mixer.add_source(old);

        let mut new = make_active_source(
            2,
            create_test_source(vec![1.0f32; 1024], 1, vec![vec!["t".to_string()]]),
            tm,
        );
        new.start_at_sample = Some(fade_start);
        new.cancel_at_sample = Some(Arc::new(AtomicU64::new(0)));
        new.gain_envelope = Some(Arc::new(crate::audio::crossfade::GainEnvelope::fade_in(
            crossfade_samples,
            crate::audio::crossfade::CrossfadeCurve::Linear,
        )));
        mixer.add_source(new);

        mixer.set_gain_envelope(
            &[1],
            Arc::new(
                crate::audio::crossfade::GainEnvelope::fade_out(
                    crossfade_samples,
                    crate::audio::crossfade::CrossfadeCurve::Linear,
                )
                .with_start_sample(fade_start),
            ),
        );
        mixer.set_cancel_at_sample(&[1], loop_sample);

        // One production-sized callback buffer that spans the whole crossfade.
        let mut out = vec![0.0f32; 1024];
        mixer.process_into_output(&mut out, 1024);

        let min_after_boundary = out[(loop_sample as usize)..]
            .iter()
            .cloned()
            .fold(f32::INFINITY, f32::min);
        assert!(
            min_after_boundary > 0.5,
            "silence gap after loop boundary: min gain {min_after_boundary} \
             (out[700] = {})",
            out[700]
        );
    }

    #[test]
    fn test_process_into_output_multiple_sources() {
        // Two sources mixed together through process_into_output.
        let mixer = AudioMixer::new(2, 44100);

        let source1 = create_test_source(
            vec![0.5, 0.3],
            2,
            vec![vec!["ch0".to_string()], vec!["ch1".to_string()]],
        );
        let source2 = create_test_source(
            vec![0.2, 0.1],
            2,
            vec![vec!["ch0".to_string()], vec!["ch1".to_string()]],
        );

        let active_source1 = make_active_source(1, source1, {
            let mut map = HashMap::new();
            map.insert("ch0".to_string(), vec![1]);
            map.insert("ch1".to_string(), vec![2]);
            map
        });

        let active_source2 = make_active_source(2, source2, {
            let mut map = HashMap::new();
            map.insert("ch0".to_string(), vec![1]);
            map.insert("ch1".to_string(), vec![2]);
            map
        });

        mixer.add_source(active_source1);
        mixer.add_source(active_source2);

        let mut output = vec![0.0f32; 2]; // 1 frame * 2 channels
        mixer.process_into_output(&mut output, 1);

        assert!((output[0] - 0.7).abs() < 1e-6); // 0.5 + 0.2
        assert!((output[1] - 0.4).abs() < 1e-6); // 0.3 + 0.1
    }

    #[test]
    fn test_process_into_output_start_and_cancel_mid_buffer() {
        // Source starts and stops within the same buffer.
        let mixer = AudioMixer::new(2, 44100);

        let samples = vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        let cancel_at = Arc::new(AtomicU64::new(6)); // Cancel at sample 6
        let mut active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });
        active_source.start_at_sample = Some(2); // Start at sample 2
        active_source.cancel_at_sample = Some(cancel_at);

        mixer.add_source(active_source);

        // Buffer covers samples 0..8. Source plays frames 2..6.
        let mut output = vec![0.0f32; 8 * 2];
        mixer.process_into_output(&mut output, 8);

        // Frames 0-1: silence (before start)
        assert_eq!(output[0], 0.0);
        assert_eq!(output[2], 0.0);
        // Frames 2-5: audio (4 frames from the source)
        assert_eq!(output[4], 0.1); // Frame 2: first source frame
        assert_eq!(output[6], 0.2); // Frame 3
        assert_eq!(output[8], 0.3); // Frame 4
        assert_eq!(output[10], 0.4); // Frame 5
        // Frames 6-7: silence (after cancel)
        assert_eq!(output[12], 0.0);
        assert_eq!(output[14], 0.0);
    }

    /// A source that returns 0 frames on the first N calls to read_frames
    /// (simulating buffer underruns), then yields real data. is_exhausted()
    /// returns Some(false) until truly done — exactly like BufferedSampleSource.
    struct UnderrunSimSource {
        inner: Box<dyn ChannelMappedSampleSource>,
        underrun_calls_remaining: usize,
        exhausted: AtomicBool,
    }

    impl UnderrunSimSource {
        fn new(inner: Box<dyn ChannelMappedSampleSource>, underrun_calls: usize) -> Self {
            Self {
                inner,
                underrun_calls_remaining: underrun_calls,
                exhausted: AtomicBool::new(false),
            }
        }
    }

    impl ChannelMappedSampleSource for UnderrunSimSource {
        fn next_sample(
            &mut self,
        ) -> Result<Option<f32>, crate::audio::sample_source::error::SampleSourceError> {
            self.inner.next_sample()
        }

        fn next_frame(
            &mut self,
            output: &mut [f32],
        ) -> Result<Option<usize>, crate::audio::sample_source::error::SampleSourceError> {
            self.inner.next_frame(output)
        }

        fn read_frames(
            &mut self,
            output: &mut [f32],
            max_frames: usize,
        ) -> Result<usize, crate::audio::sample_source::error::SampleSourceError> {
            if self.underrun_calls_remaining > 0 {
                self.underrun_calls_remaining -= 1;
                return Ok(0); // Simulate empty buffer
            }
            let got = self.inner.read_frames(output, max_frames)?;
            if got < max_frames {
                self.exhausted.store(true, Ordering::Relaxed);
            }
            Ok(got)
        }

        fn channel_mappings(&self) -> &[Vec<String>] {
            self.inner.channel_mappings()
        }

        fn source_channel_count(&self) -> u16 {
            self.inner.source_channel_count()
        }

        fn is_exhausted(&self) -> Option<bool> {
            Some(self.exhausted.load(Ordering::Relaxed))
        }
    }

    /// Frames 1, 2, 3, ... of which only `ready` have been read so far, as a
    /// buffered source's are when the disk is slow.
    struct SlowlyRead {
        next: usize,
        ready: Arc<AtomicUsize>,
        mappings: Vec<Vec<String>>,
    }

    impl ChannelMappedSampleSource for SlowlyRead {
        fn next_sample(
            &mut self,
        ) -> Result<Option<f32>, crate::audio::sample_source::error::SampleSourceError> {
            if self.next == self.ready.load(Ordering::Relaxed) {
                return Ok(None);
            }
            self.next += 1;
            Ok(Some(self.next as f32))
        }

        fn skip_frames(&mut self, max_frames: usize) -> usize {
            let skipped = max_frames.min(self.ready.load(Ordering::Relaxed) - self.next);
            self.next += skipped;
            skipped
        }

        fn channel_mappings(&self) -> &[Vec<String>] {
            &self.mappings
        }

        fn source_channel_count(&self) -> u16 {
            1
        }

        fn is_exhausted(&self) -> Option<bool> {
            Some(false)
        }
    }

    #[test]
    fn a_track_that_fell_silent_plays_on_in_time_with_the_rest() {
        let mixer = AudioMixer::new(1, 44100);
        let ready = Arc::new(AtomicUsize::new(6));
        let source = SlowlyRead {
            next: 0,
            ready: ready.clone(),
            mappings: vec![vec!["test".to_string()]],
        };
        mixer.add_source(make_active_source(
            1,
            Box::new(source),
            HashMap::from([("test".to_string(), vec![1])]),
        ));
        // Each frame it plays is the frame of the song that is due: the
        // number of the frame, or silence.
        let callback = |ready_now: usize| {
            ready.store(ready_now, Ordering::Relaxed);
            let mut output = [0.0f32; 4];
            mixer.process_into_output(&mut output, 4);
            output
        };
        assert_eq!(callback(6), [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(callback(6), [5.0, 6.0, 0.0, 0.0]);
        assert_eq!(callback(6), [0.0; 4]);
        // Some of what it missed has come, and none of what is due.
        assert_eq!(callback(9), [0.0; 4]);
        assert_eq!(callback(40), [17.0, 18.0, 19.0, 20.0]);
        assert_eq!(callback(40), [21.0, 22.0, 23.0, 24.0]);
    }

    /// A track whose decoding has failed: every read is the failure.
    struct FailedTrack;

    impl ChannelMappedSampleSource for FailedTrack {
        fn next_sample(
            &mut self,
        ) -> Result<Option<f32>, crate::audio::sample_source::error::SampleSourceError> {
            Err(crate::audio::sample_source::error::SampleSourceError::DecodeFailed)
        }

        fn channel_mappings(&self) -> &[Vec<String>] {
            static MAPPINGS: std::sync::OnceLock<Vec<Vec<String>>> = std::sync::OnceLock::new();
            MAPPINGS.get_or_init(|| vec![vec!["t".to_string()]])
        }

        fn source_channel_count(&self) -> u16 {
            1
        }
    }

    #[test]
    fn a_track_failing_flags_its_playback_as_failed() {
        let mixer = AudioMixer::new(2, 44100);
        let mut mappings = HashMap::new();
        mappings.insert("t".to_string(), vec![1]);
        let active = make_active_source(1, Box::new(FailedTrack), mappings);
        let cancel = active.cancel_handle.clone();
        mixer.add_source(active);
        let mut output = vec![0.0f32; 64 * 2];
        mixer.process_into_output(&mut output, 64);
        // The callback cannot take the cancel's lock: it flags, and the
        // device's watch ends the song with all its outputs.
        assert!(cancel.failure_flagged());
        assert!(!cancel.is_cancelled());
        assert_eq!(mixer.active_sources.read().len(), 0);
    }

    #[test]
    fn test_mixer_keeps_source_alive_during_transient_underrun() {
        // A short read from a buffered source (an underrun) is not EOF: the
        // mixer must not discard the source while it still has data.
        let mixer = AudioMixer::new(2, 44100);

        let samples = vec![0.5, 0.8, 0.3, 0.6]; // 4 frames of 1 channel
        let inner = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        // First call to read_frames returns 0 (underrun), subsequent calls work.
        let source: Box<dyn ChannelMappedSampleSource + Send + Sync> =
            Box::new(UnderrunSimSource::new(inner, 1));

        let is_finished = Arc::new(AtomicBool::new(false));
        let mut active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });
        active_source.is_finished = is_finished.clone();

        mixer.add_source(active_source);

        // First callback: underrun returns 0 frames → silence.
        // Source must NOT be removed.
        let mut output = vec![0.0f32; 4 * 2];
        mixer.process_into_output(&mut output, 4);

        for &sample in &output {
            assert_eq!(sample, 0.0, "underrun callback should produce silence");
        }
        assert!(
            !is_finished.load(Ordering::Relaxed),
            "source must not be marked finished on transient underrun"
        );
        assert_eq!(
            mixer.active_sources.read().len(),
            1,
            "source must remain active"
        );

        // Second callback: data flows normally.
        let mut output2 = vec![0.0f32; 4 * 2];
        mixer.process_into_output(&mut output2, 4);

        assert_eq!(output2[0], 0.5); // Frame 0, Ch 0
        assert_eq!(output2[2], 0.8); // Frame 1, Ch 0
        assert_eq!(output2[4], 0.3); // Frame 2, Ch 0
        assert_eq!(output2[6], 0.6); // Frame 3, Ch 0
    }

    #[test]
    fn test_mixer_finishes_source_when_truly_exhausted() {
        // Complement to the underrun test: once is_exhausted() returns
        // Some(true), the mixer must still clean up the source.
        let mixer = AudioMixer::new(2, 44100);

        let samples = vec![0.5, 0.8]; // Only 2 frames
        let inner = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

        // No underruns — source runs out immediately.
        let source: Box<dyn ChannelMappedSampleSource + Send + Sync> =
            Box::new(UnderrunSimSource::new(inner, 0));

        let active_source = make_active_source(1, source, {
            let mut map = HashMap::new();
            map.insert("test".to_string(), vec![1]);
            map
        });

        mixer.add_source(active_source);

        // Request 8 frames but source only has 2 and is_exhausted() → Some(true).
        let mut output = vec![0.0f32; 8 * 2];
        mixer.process_into_output(&mut output, 8);

        assert_eq!(output[0], 0.5);
        assert_eq!(output[2], 0.8);
        for (i, val) in output.iter().enumerate().skip(4) {
            assert_eq!(*val, 0.0, "output[{i}] should be silence");
        }
        assert_eq!(
            mixer.active_sources.read().len(),
            0,
            "exhausted source must be removed"
        );
    }

    mod precompute_channel_mappings_tests {
        use super::*;

        /// Extracts just the output indices for a source channel.
        fn out_indices(mappings: &[Vec<OutputMapping>], ch: usize) -> Vec<usize> {
            mappings[ch].iter().map(|m| m.output_index).collect()
        }

        #[test]
        fn single_channel_single_output() {
            let source = create_test_source(vec![0.0], 1, vec![vec!["vocals".to_string()]]);
            let mut track_mappings = HashMap::new();
            track_mappings.insert("vocals".to_string(), vec![1]);

            let (mappings, _) =
                AudioMixer::precompute_channel_mappings(source.as_ref(), &track_mappings, None);
            assert_eq!(mappings.len(), 1);
            assert_eq!(out_indices(&mappings, 0), vec![0]); // channel 1 → index 0
        }

        #[test]
        fn one_source_to_multiple_outputs() {
            let source = create_test_source(vec![0.0], 1, vec![vec!["mono".to_string()]]);
            let mut track_mappings = HashMap::new();
            // Map "mono" to output channels 1 and 2
            track_mappings.insert("mono".to_string(), vec![1, 2]);

            let (mappings, _) =
                AudioMixer::precompute_channel_mappings(source.as_ref(), &track_mappings, None);
            assert_eq!(mappings.len(), 1);
            assert_eq!(out_indices(&mappings, 0), vec![0, 1]); // channels 1,2 → indices 0,1
        }

        #[test]
        fn unmapped_label_produces_empty_outputs() {
            let source = create_test_source(vec![0.0], 1, vec![vec!["not_in_config".to_string()]]);
            let track_mappings = HashMap::new(); // empty — no labels match

            let (mappings, _) =
                AudioMixer::precompute_channel_mappings(source.as_ref(), &track_mappings, None);
            assert_eq!(mappings.len(), 1);
            assert!(mappings[0].is_empty());
        }

        #[test]
        fn multi_channel_source() {
            let source = create_test_source(
                vec![0.0; 2],
                2,
                vec![vec!["left".to_string()], vec!["right".to_string()]],
            );
            let mut track_mappings = HashMap::new();
            track_mappings.insert("left".to_string(), vec![1]);
            track_mappings.insert("right".to_string(), vec![2]);

            let (mappings, _) =
                AudioMixer::precompute_channel_mappings(source.as_ref(), &track_mappings, None);
            assert_eq!(mappings.len(), 2);
            assert_eq!(out_indices(&mappings, 0), vec![0]); // left → index 0
            assert_eq!(out_indices(&mappings, 1), vec![1]); // right → index 1
        }

        #[test]
        fn source_channel_with_multiple_labels() {
            // A source channel labelled with two labels, both mapped
            let source = create_test_source(
                vec![0.0],
                1,
                vec![vec!["main".to_string(), "monitor".to_string()]],
            );
            let mut track_mappings = HashMap::new();
            track_mappings.insert("main".to_string(), vec![1]);
            track_mappings.insert("monitor".to_string(), vec![3]);

            let (mappings, _) =
                AudioMixer::precompute_channel_mappings(source.as_ref(), &track_mappings, None);
            assert_eq!(mappings.len(), 1);
            assert_eq!(out_indices(&mappings, 0), vec![0, 2]); // ch1→0, ch3→2
        }

        #[test]
        fn no_labels_on_source_channel() {
            // Source has an empty label vector for a channel
            let source = create_test_source(vec![0.0], 1, vec![vec![]]);
            let mut track_mappings = HashMap::new();
            track_mappings.insert("anything".to_string(), vec![1]);

            let (mappings, _) =
                AudioMixer::precompute_channel_mappings(source.as_ref(), &track_mappings, None);
            assert_eq!(mappings.len(), 1);
            assert!(mappings[0].is_empty());
        }

        #[test]
        fn without_track_gains_all_edges_unity() {
            let source = create_test_source(vec![0.0], 1, vec![vec!["vocals".to_string()]]);
            let mut track_mappings = HashMap::new();
            track_mappings.insert("vocals".to_string(), vec![1, 2]);

            let (mappings, gain) =
                AudioMixer::precompute_channel_mappings(source.as_ref(), &track_mappings, None);
            assert!(mappings[0].iter().all(|m| m.gain_idx == 0));
            assert_eq!(gain.cur, vec![1.0]);
        }

        #[test]
        fn with_track_gains_edges_get_slots() {
            use crate::audio::track_gains::TrackGains;

            let source = create_test_source(
                vec![0.0],
                1,
                vec![vec!["main".to_string(), "monitor".to_string()]],
            );
            let mut track_mappings = HashMap::new();
            track_mappings.insert("main".to_string(), vec![1]);
            track_mappings.insert("monitor".to_string(), vec![3]);

            let tg = TrackGains::from_config(&track_mappings, None);
            tg.set_db("monitor", -6.0).unwrap();

            let (mappings, gain) = AudioMixer::precompute_channel_mappings(
                source.as_ref(),
                &track_mappings,
                Some(&tg),
            );
            // Two edges with distinct, non-unity gain table entries.
            assert_eq!(mappings[0].len(), 2);
            assert_ne!(mappings[0][0].gain_idx, mappings[0][1].gain_idx);
            assert!(mappings[0].iter().all(|m| m.gain_idx != 0));
            // Current gain initialized from targets (monitor at -6 dB).
            let monitor_idx = mappings[0][1].gain_idx as usize;
            assert!((gain.cur[monitor_idx] - 0.5012).abs() < 0.001);
        }
    }

    mod track_gain_tests {
        use super::*;
        use crate::audio::track_gains::{MIN_GAIN_DB, TrackGains};

        fn t_mappings() -> HashMap<String, Vec<u16>> {
            HashMap::from([("t".to_string(), vec![1])])
        }

        fn ones_source(frames: usize) -> Box<dyn ChannelMappedSampleSource> {
            create_test_source(vec![1.0; frames], 1, vec![vec!["t".to_string()]])
        }

        fn install_gains(
            mixer: &AudioMixer,
            mappings: &HashMap<String, Vec<u16>>,
        ) -> Arc<TrackGains> {
            let tg = Arc::new(TrackGains::from_config(mappings, None));
            mixer.set_track_gains(tg.clone());
            tg
        }

        #[test]
        fn gain_applied_from_source_start() {
            // Gains set before a source is added apply immediately (no ramp).
            let mixer = AudioMixer::new(1, 48000);
            let tg = install_gains(&mixer, &t_mappings());
            tg.set_db("t", -6.0).unwrap();

            mixer.add_source(make_active_source(1, ones_source(8), t_mappings()));
            let mut out = vec![0.0f32; 8];
            mixer.process_into_output(&mut out, 8);
            for s in out {
                assert!((s - 0.5012).abs() < 0.001, "expected ~0.5012, got {s}");
            }
        }

        #[test]
        fn min_gain_mutes_exactly() {
            let mixer = AudioMixer::new(1, 48000);
            let tg = install_gains(&mixer, &t_mappings());
            tg.set_db("t", MIN_GAIN_DB).unwrap();

            mixer.add_source(make_active_source(1, ones_source(8), t_mappings()));
            let mut out = vec![0.0f32; 8];
            mixer.process_into_output(&mut out, 8);
            assert!(
                out.iter().all(|&s| s == 0.0),
                "expected silence, got {out:?}"
            );
        }

        #[test]
        fn gain_change_ramps_across_batch() {
            let mixer = AudioMixer::new(1, 48000);
            let tg = install_gains(&mixer, &t_mappings());
            mixer.add_source(make_active_source(1, ones_source(2048), t_mappings()));

            // First batch at unity.
            let mut out = vec![0.0f32; 512];
            mixer.process_into_output(&mut out, 512);
            assert!(out.iter().all(|&s| (s - 1.0).abs() < 1e-6));

            // Change gain; the next batch must ramp smoothly, not step.
            tg.set_db("t", -6.0).unwrap();
            let mut out = vec![0.0f32; 512];
            mixer.process_into_output(&mut out, 512);
            assert!(
                (out[0] - 1.0).abs() < 0.01,
                "ramp starts at old gain, got {}",
                out[0]
            );
            assert!(
                (out[511] - 0.5012).abs() < 0.01,
                "ramp ends near target, got {}",
                out[511]
            );
            for w in out.windows(2) {
                assert!(
                    w[1] <= w[0] + 1e-6,
                    "ramp must be monotonic: {} -> {}",
                    w[0],
                    w[1]
                );
            }

            // Following batch sits at the target.
            let mut out = vec![0.0f32; 512];
            mixer.process_into_output(&mut out, 512);
            assert!(out.iter().all(|&s| (s - 0.5012).abs() < 0.001));
        }

        #[test]
        fn per_edge_gains_for_multi_label_channel() {
            // One source channel feeding two tracks: muting one track must
            // not affect the other edge.
            let mixer = AudioMixer::new(2, 48000);
            let mappings: HashMap<String, Vec<u16>> = HashMap::from([
                ("main".to_string(), vec![1]),
                ("monitor".to_string(), vec![2]),
            ]);
            let tg = install_gains(&mixer, &mappings);
            tg.set_db("monitor", MIN_GAIN_DB).unwrap();

            let source = create_test_source(
                vec![1.0; 4],
                1,
                vec![vec!["main".to_string(), "monitor".to_string()]],
            );
            mixer.add_source(make_active_source(1, source, mappings));

            let mut out = vec![0.0f32; 8];
            mixer.process_into_output(&mut out, 4);
            for frame in out.chunks(2) {
                assert!((frame[0] - 1.0).abs() < 1e-6, "main stays at unity");
                assert_eq!(frame[1], 0.0, "monitor is muted");
            }
        }

        #[test]
        fn no_track_gains_installed_is_unity() {
            let mixer = AudioMixer::new(1, 48000);
            mixer.add_source(make_active_source(1, ones_source(8), t_mappings()));
            let mut out = vec![0.0f32; 8];
            mixer.process_into_output(&mut out, 8);
            assert!(out.iter().all(|&s| (s - 1.0).abs() < 1e-6));
        }
    }

    mod remove_sources_tests {
        use super::*;

        #[test]
        fn remove_single_source() {
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(vec![0.0; 100], 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            mixer.add_source(make_active_source(42, source, mappings));

            assert_eq!(mixer.active_sources.read().len(), 1);
            mixer.remove_sources(&[42]);
            assert_eq!(mixer.active_sources.read().len(), 0);
        }

        #[test]
        fn remove_subset_of_sources() {
            let mixer = AudioMixer::new(2, 44100);
            for id in 1..=3 {
                let source = create_test_source(vec![0.0; 100], 1, vec![vec!["t".to_string()]]);
                let mut mappings = HashMap::new();
                mappings.insert("t".to_string(), vec![1]);
                mixer.add_source(make_active_source(id, source, mappings));
            }

            assert_eq!(mixer.active_sources.read().len(), 3);
            mixer.remove_sources(&[1, 3]);
            let sources = mixer.active_sources.read();
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0].id, 2);
        }

        #[test]
        fn remove_nonexistent_id_is_noop() {
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(vec![0.0; 100], 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            mixer.add_source(make_active_source(1, source, mappings));

            mixer.remove_sources(&[99]);
            assert_eq!(mixer.active_sources.read().len(), 1);
        }

        #[test]
        fn remove_from_empty_mixer() {
            let mixer = AudioMixer::new(2, 44100);
            mixer.remove_sources(&[1, 2, 3]); // should not panic
            assert_eq!(mixer.active_sources.read().len(), 0);
        }
    }

    mod sample_counter_tests {
        use super::*;

        #[test]
        fn starts_at_zero() {
            let mixer = AudioMixer::new(2, 44100);
            assert_eq!(mixer.current_sample(), 0);
        }

        #[test]
        fn advances_by_frame_count() {
            let mixer = AudioMixer::new(2, 44100);
            let mut output = vec![0.0f32; 256 * 2];
            mixer.process_into_output(&mut output, 256);
            assert_eq!(mixer.current_sample(), 256);
        }

        #[test]
        fn accumulates_across_calls() {
            let mixer = AudioMixer::new(2, 44100);
            let mut output = vec![0.0f32; 128 * 2];
            mixer.process_into_output(&mut output, 128);
            mixer.process_into_output(&mut output, 128);
            mixer.process_into_output(&mut output, 128);
            assert_eq!(mixer.current_sample(), 384);
        }
    }

    mod cancel_handle_tests {
        use super::*;

        #[test]
        fn cancel_handle_removes_source() {
            let mixer = AudioMixer::new(2, 44100);
            let samples = vec![0.5; 1000];
            let source = create_test_source(samples, 1, vec![vec!["t".to_string()]]);

            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            let active = make_active_source(1, source, mappings);
            let cancel = active.cancel_handle.clone();
            mixer.add_source(active);

            // First callback: source is alive
            let mut output = vec![0.0f32; 64 * 2];
            mixer.process_into_output(&mut output, 64);
            assert_eq!(mixer.active_sources.read().len(), 1);
            assert!(output[0] > 0.0); // source is producing audio

            // Cancel the source
            cancel.cancel();

            // Next callback: source should be cleaned up
            let mut output2 = vec![0.0f32; 64 * 2];
            mixer.process_into_output(&mut output2, 64);
            assert_eq!(mixer.active_sources.read().len(), 0);
            for &sample in &output2 {
                assert_eq!(sample, 0.0);
            }
        }

        #[test]
        fn already_finished_source_skipped() {
            let mixer = AudioMixer::new(2, 44100);
            let samples = vec![0.5; 1000];
            let source = create_test_source(samples, 1, vec![vec!["t".to_string()]]);

            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            let active = make_active_source(1, source, mappings);
            active.is_finished.store(true, Ordering::Relaxed);
            mixer.add_source(active);

            let mut output = vec![0.0f32; 64 * 2];
            mixer.process_into_output(&mut output, 64);

            // Should be silence and source cleaned up
            for &sample in &output {
                assert_eq!(sample, 0.0);
            }
            assert_eq!(mixer.active_sources.read().len(), 0);
        }
    }

    mod channel_mapping_mixing_tests {
        use super::*;

        #[test]
        fn one_to_many_channel_mapping() {
            // A mono source mapped to both output channels
            let mixer = AudioMixer::new(2, 44100);
            let samples = vec![0.5, 0.8]; // 2 frames, 1 channel
            let source = create_test_source(samples, 1, vec![vec!["mono".to_string()]]);

            let mut mappings = HashMap::new();
            mappings.insert("mono".to_string(), vec![1, 2]); // Map to both outputs
            mixer.add_source(make_active_source(1, source, mappings));

            let mut output = vec![0.0f32; 2 * 2];
            mixer.process_into_output(&mut output, 2);

            assert_eq!(output[0], 0.5); // Frame 0, Ch 0
            assert_eq!(output[1], 0.5); // Frame 0, Ch 1 (same source)
            assert_eq!(output[2], 0.8); // Frame 1, Ch 0
            assert_eq!(output[3], 0.8); // Frame 1, Ch 1
        }

        #[test]
        fn unmapped_source_produces_silence() {
            let mixer = AudioMixer::new(2, 44100);
            let samples = vec![0.5, 0.8];
            let source = create_test_source(samples, 1, vec![vec!["not_configured".to_string()]]);

            let mappings = HashMap::new(); // No mappings at all
            mixer.add_source(make_active_source(1, source, mappings));

            let mut output = vec![0.0f32; 2 * 2];
            mixer.process_into_output(&mut output, 2);

            for &sample in &output {
                assert_eq!(sample, 0.0);
            }
        }

        #[test]
        fn source_with_out_of_range_output_channel() {
            // Track mapping points to channel 5 but mixer only has 2 channels
            let mixer = AudioMixer::new(2, 44100);
            let samples = vec![0.5];
            let source = create_test_source(samples, 1, vec![vec!["test".to_string()]]);

            let mut mappings = HashMap::new();
            mappings.insert("test".to_string(), vec![5]); // Out of range
            mixer.add_source(make_active_source(1, source, mappings));

            let mut output = vec![0.0f32; 2];
            mixer.process_into_output(&mut output, 1);

            // Should not panic, should produce silence
            for &sample in &output {
                assert_eq!(sample, 0.0);
            }
        }
    }

    mod mixer_properties_tests {
        use super::*;

        #[test]
        fn num_channels_returns_configured_value() {
            assert_eq!(AudioMixer::new(2, 44100).num_channels(), 2);
            assert_eq!(AudioMixer::new(32, 48000).num_channels(), 32);
        }

        #[test]
        fn sample_rate_returns_configured_value() {
            assert_eq!(AudioMixer::new(2, 44100).sample_rate(), 44100);
            assert_eq!(AudioMixer::new(2, 48000).sample_rate(), 48000);
        }

        #[test]
        fn add_source_precomputes_channel_count() {
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(
                vec![0.0; 4],
                2,
                vec![vec!["a".to_string()], vec!["b".to_string()]],
            );
            let active = make_active_source(1, source, HashMap::new());
            assert_eq!(active.cached_source_channel_count, 0); // not yet set
            mixer.add_source(active);

            let sources = mixer.active_sources.read();
            let source = sources[0].render();
            assert_eq!(source.cached_source_channel_count, 2);
        }

        #[test]
        fn empty_mixer_produces_silence() {
            let mixer = AudioMixer::new(4, 44100);
            let mut output = vec![1.0f32; 256 * 4]; // fill with non-zero
            mixer.process_into_output(&mut output, 256);
            for &sample in &output {
                assert_eq!(sample, 0.0);
            }
        }
    }

    mod process_frame_tests {
        use super::*;

        #[test]
        fn process_frame_source_exhausts() {
            // Source has 2 mono samples. Processing 3 frames should exhaust it
            // and trigger the Ok(None) path + finished source cleanup in process_frame.
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(vec![0.5, 0.8], 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            mixer.add_source(make_active_source(1, source, mappings));

            // First 2 frames produce audio
            let f1 = mixer.process_frame();
            assert_eq!(f1[0], 0.5);
            let f2 = mixer.process_frame();
            assert_eq!(f2[0], 0.8);

            // Third frame: source returns None → marked finished
            let f3 = mixer.process_frame();
            assert_eq!(f3[0], 0.0);
            assert_eq!(mixer.active_sources.read().len(), 0);
        }

        #[test]
        fn process_frame_cancelled_source() {
            // A source whose cancel_handle is already cancelled before processing.
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(vec![0.5; 100], 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            let active = make_active_source(1, source, mappings);
            let cancel = active.cancel_handle.clone();
            mixer.add_source(active);

            // Cancel before processing
            cancel.cancel();

            let frame = mixer.process_frame();
            assert_eq!(frame[0], 0.0); // Cancelled → silence
            assert_eq!(mixer.active_sources.read().len(), 0);
        }

        #[test]
        fn process_frame_erroring_source() {
            // A source that returns Err on next_frame → triggers the Err path.
            let mixer = AudioMixer::new(2, 44100);

            // ErroringSource errors on every next_sample; wrapped in a
            // ChannelMappedSource.
            let error_source = ErroringSource;
            let source: Box<dyn ChannelMappedSampleSource> =
                Box::new(crate::audio::sample_source::ChannelMappedSource::new(
                    Box::new(error_source),
                    vec![vec!["t".to_string()]],
                    1,
                ));

            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            mixer.add_source(make_active_source(1, source, mappings));

            let frame = mixer.process_frame();
            assert_eq!(frame[0], 0.0); // Error → silence
            assert_eq!(mixer.active_sources.read().len(), 0);
        }

        #[test]
        fn process_into_output_start_at_already_passed() {
            // Source with start_at_sample in the past (already passed).
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(vec![0.5; 20], 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            let mut active = make_active_source(1, source, mappings);
            active.start_at_sample = Some(0); // Start at sample 0

            mixer.add_source(active);

            // Advance the counter past the start time
            let mut warmup = vec![0.0f32; 10 * 2];
            mixer.process_into_output(&mut warmup, 10);
            // sample_counter is now 10, start_at is 0 → already passed

            // Next buffer: start_at < current_sample → start_frame = 0
            let mut output = vec![0.0f32; 4 * 2];
            mixer.process_into_output(&mut output, 4);
            // Source should play from the beginning of the buffer
            assert!(
                output[0] > 0.0,
                "source should produce audio when start_at already passed"
            );
        }

        #[test]
        fn process_into_output_erroring_source() {
            // Tests the read_frames error path in process_into_output.
            let mixer = AudioMixer::new(2, 44100);

            let error_source = ErroringSource;
            let source: Box<dyn ChannelMappedSampleSource> =
                Box::new(crate::audio::sample_source::ChannelMappedSource::new(
                    Box::new(error_source),
                    vec![vec!["t".to_string()]],
                    1,
                ));

            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            mixer.add_source(make_active_source(1, source, mappings));

            let mut output = vec![0.0f32; 4 * 2];
            mixer.process_into_output(&mut output, 4);
            // Error → source removed, output is silence
            assert_eq!(mixer.active_sources.read().len(), 0);
        }

        #[test]
        fn process_into_output_cancel_at_beyond_buffer() {
            // cancel_at_sample set beyond the buffer range → source plays full buffer.
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(vec![0.5; 100], 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            let mut active = make_active_source(1, source, mappings);
            active.cancel_at_sample = Some(Arc::new(AtomicU64::new(99999)));
            mixer.add_source(active);

            let mut output = vec![0.0f32; 8 * 2];
            mixer.process_into_output(&mut output, 8);
            // All frames should have audio
            for i in 0..8 {
                assert_eq!(output[i * 2], 0.5, "frame {i} should have audio");
            }
        }

        /// A callback that finds the sources locked by another thread does
        /// not wait to remove the finished ones: it leaves them, silent, for
        /// the next callback to remove.
        #[test]
        fn process_into_output_leaves_removal_to_the_next_callback_when_locked() {
            let mixer = AudioMixer::new(2, 44100);
            let source = create_test_source(vec![0.5; 100], 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            let active = make_active_source(1, source, mappings);
            active.cancel_handle.cancel();
            mixer.add_source(active);

            let sources = mixer.get_active_sources();
            let mut output = vec![0.0f32; 8 * 2];
            {
                let _reader = sources.read();
                mixer.process_into_output(&mut output, 8);
            }
            assert!(output.iter().all(|&s| s == 0.0));
            assert_eq!(sources.read().len(), 1, "removed under another's lock");
            mixer.process_into_output(&mut output, 8);
            assert!(output.iter().all(|&s| s == 0.0));
            assert!(sources.read().is_empty(), "left for the next callback");
        }
    }

    /// A source that always errors on next_sample.
    struct ErroringSource;

    impl crate::audio::sample_source::traits::SampleSource for ErroringSource {
        fn next_sample(
            &mut self,
        ) -> Result<Option<f32>, crate::audio::sample_source::error::SampleSourceError> {
            Err(
                crate::audio::sample_source::error::SampleSourceError::SampleConversionFailed(
                    "test error".into(),
                ),
            )
        }

        fn channel_count(&self) -> u16 {
            1
        }

        fn sample_rate(&self) -> u32 {
            44100
        }

        fn bits_per_sample(&self) -> u16 {
            32
        }

        fn sample_format(&self) -> crate::audio::SampleFormat {
            crate::audio::SampleFormat::Float
        }

        fn duration(&self) -> Option<std::time::Duration> {
            None
        }
    }

    mod process_frame_resize_buffer {
        use super::*;

        #[test]
        fn process_frame_handles_large_source_channel_count() {
            // Source with > 64 channels to exercise the resize path in process_frame
            let mixer = AudioMixer::new(2, 44100);
            let channel_count = 70;
            let mut samples = vec![0.0f32; channel_count];
            samples[0] = 0.5;
            let mut mappings_vec: Vec<Vec<String>> = Vec::new();
            for i in 0..channel_count {
                mappings_vec.push(vec![format!("ch{}", i)]);
            }
            let source = create_test_source(samples, channel_count as u16, mappings_vec);
            let mut track_mappings = HashMap::new();
            track_mappings.insert("ch0".to_string(), vec![1]);
            mixer.add_source(make_active_source(1, source, track_mappings));

            let frame = mixer.process_frame();
            assert_eq!(frame[0], 0.5);
        }
    }

    mod cancel_at_sample_zero_tests {
        use super::*;

        #[test]
        fn cancel_at_sample_zero_means_no_cancel() {
            // cancel_at_sample with value 0 should be treated as "no cancel"
            let mixer = AudioMixer::new(2, 44100);
            let samples = vec![0.5; 100];
            let source = create_test_source(samples, 1, vec![vec!["t".to_string()]]);
            let mut mappings = HashMap::new();
            mappings.insert("t".to_string(), vec![1]);
            let mut active = make_active_source(1, source, mappings);
            active.cancel_at_sample = Some(Arc::new(AtomicU64::new(0)));
            mixer.add_source(active);

            let mut output = vec![0.0f32; 8 * 2];
            mixer.process_into_output(&mut output, 8);
            // cancel_at = 0 means "don't cancel", so source should still play
            assert!(output[0] > 0.0, "source should play when cancel_at is 0");
        }
    }
}
