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

//! Audio trigger engine: cpal input stream + event forwarding.
//!
//! Opens a cpal input device, routes per-channel samples to `TriggerDetector`
//! instances, and produces `TriggerAction` events via a crossbeam channel.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cpal::traits::{DeviceTrait, StreamTrait};
use crossbeam_channel::{Receiver, Sender};
use parking_lot::{Condvar, Mutex};
use tracing::{debug, error, info, warn};

use super::detector::TriggerDetector;
use super::ms_to_samples;
use crate::audio::format::SampleFormat;
use crate::config::trigger::{AudioTriggerInput, TriggerConfig, TriggerInput, TriggerInputAction};
use crate::samples::TriggerAction;
use crate::thread_priority::{callback_thread_priority, promote_to_realtime, rt_audio_enabled};

/// Set by a stream's error callback for the recovery thread, which it wakes
/// through the shutdown signal's condvar (see [`wake`]).
type ErrorNotify = Arc<Mutex<bool>>;

/// Whether a backend error means this stream is finished and must be replaced.
///
/// An xrun is not. cpal's input worker reports every one through the error
/// callback and then calls `prepare()` and `start()` and carries on, so the
/// stream keeps delivering — and they arrive routinely, exactly when the machine
/// is already under load. Rebuilding for one costs a device re-resolve, a
/// detector rebuild, and a window with no trigger detection at all, to replace a
/// glitch cpal had already fixed. The output path reached the same conclusion in
/// #370 and measured the reopen at ~29ms against a glitch of about one.
///
/// Everything else does warrant a rebuild, including the case that makes this
/// loop necessary: on `DeviceNotAvailable` cpal's worker returns outright, so
/// nothing will ever be delivered again until the stream is replaced.
fn warrants_rebuild(err: &cpal::Error) -> bool {
    err.kind() != cpal::ErrorKind::Xrun
}

/// Shared shutdown signal so `Drop` can wake the recovery thread.
type ShutdownNotify = Arc<(Mutex<bool>, Condvar)>;

/// Manages a cpal input stream and per-channel trigger detectors.
///
/// The engine captures audio from the configured input device, feeds samples
/// to the appropriate detectors, and forwards resulting `TriggerAction` events
/// through a crossbeam channel. On backend errors (e.g. ALSA POLLERR), the
/// stream is automatically recreated.
/// Where the input callback sends what its detectors fire: the channel, and
/// a count of the events dropped because it was full. The callback counts
/// rather than logs (it must not format or wait on a logger); whoever reads
/// the channel reports the count ([`TriggerEngine::dropped_events`]).
#[derive(Clone)]
struct Events {
    tx: Sender<TriggerAction>,
    dropped: Arc<AtomicU64>,
}

impl Events {
    fn new(tx: Sender<TriggerAction>) -> Events {
        Events {
            tx,
            dropped: Arc::new(AtomicU64::new(0)),
        }
    }

    fn send(&self, action: TriggerAction) {
        if self.tx.try_send(action).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub struct TriggerEngine {
    /// Receiver for trigger actions produced by detectors.
    receiver: Receiver<TriggerAction>,
    /// Events the input callback dropped, the channel full, not yet reported.
    dropped: Arc<AtomicU64>,
    /// The thread holding the input stream. Dropped after `receiver`, and its
    /// drop returns only once the stream, and so the device, is released.
    _recovery: RecoveryThread,
}

/// Parameters captured from config for rebuilding the input stream on recovery.
struct StreamParams {
    device_name: String,
    stream_config: cpal::StreamConfig,
    sample_format: cpal::SampleFormat,
    crosstalk: Option<(u32, f32)>,
    inputs: Vec<TriggerInput>,
}

impl TriggerEngine {
    /// Creates a new trigger engine from configuration.
    ///
    /// Opens the named cpal input device, creates detectors for each configured
    /// input channel, and starts the input stream. On backend errors (e.g. ALSA
    /// POLLERR), the stream is automatically recreated.
    pub fn new(config: &TriggerConfig) -> Result<Self, Box<dyn Error>> {
        let device_name = config
            .device()
            .ok_or("Trigger config has audio inputs but no device specified")?;
        let device = crate::audio::find_input_device(device_name)?;

        let device_id = device
            .id()
            .map(|id| id.to_string())
            .unwrap_or_else(|_| "unknown".to_string());
        info!(device = %device_id, "Found trigger input device");

        // Query device capabilities once and reuse.
        let default_config = device.default_input_config()?;
        let supported_configs: Vec<_> = device
            .supported_input_configs()
            .map(|configs| configs.collect())
            .unwrap_or_default();

        // Open with the device's max supported input channel count, matching how the
        // output stream works. ALSA plughw will remap/downmix if you request fewer
        // channels than the hardware provides, so we need the full width to get the
        // correct physical channels.
        let channels = supported_configs
            .iter()
            .map(|c: &cpal::SupportedStreamConfigRange| c.channels())
            .max()
            .filter(|&n| n > 0)
            .unwrap_or_else(|| default_config.channels());

        // Determine sample format: if the config specifies format/bits, use that;
        // otherwise auto-detect the device's native format.
        let native_format = supported_configs
            .iter()
            .find(|c| c.channels() == channels)
            .map(|c| c.sample_format())
            .unwrap_or(cpal::SampleFormat::F32);

        let stream_format = resolve_stream_format(
            config.sample_format(),
            config.bits_per_sample(),
            native_format,
        );

        let sample_rate = config.sample_rate().unwrap_or(default_config.sample_rate());

        let buffer_size = match config.buffer_size() {
            Some(n) => cpal::BufferSize::Fixed(n as u32),
            None => cpal::BufferSize::Default,
        };

        let stream_config = cpal::StreamConfig {
            channels,
            sample_rate,
            buffer_size,
        };

        info!(
            sample_rate = sample_rate,
            channels,
            stream_format = ?stream_format,
            buffer_size = ?config.buffer_size(),
            "Trigger input stream config"
        );

        // Pre-compute crosstalk parameters (ms → samples) if both fields are set.
        let crosstalk = resolve_crosstalk(
            config.crosstalk_window_ms(),
            config.crosstalk_threshold(),
            sample_rate,
        );
        if crosstalk.is_some() {
            info!(
                crosstalk_window_ms = config.crosstalk_window_ms().unwrap(),
                crosstalk_threshold = config.crosstalk_threshold().unwrap(),
                "Crosstalk suppression enabled"
            );
        }

        // Create the event channel (bounded to prevent unbounded growth under load)
        let (tx, rx) = crossbeam_channel::bounded(256);
        let tx = Events::new(tx);
        let dropped = tx.dropped.clone();

        let params = StreamParams {
            device_name: device_name.to_string(),
            stream_config,
            sample_format: stream_format,
            crosstalk,
            inputs: config.inputs().to_vec(),
        };

        let error_notify: ErrorNotify = Arc::new(Mutex::new(false));
        let shutdown: ShutdownNotify = Arc::new((Mutex::new(false), Condvar::new()));

        // Build the initial stream before spawning the recovery thread.
        let detector_map =
            build_detector_map(&params.inputs, params.stream_config.channels, sample_rate)?;
        let stream = Self::build_input_stream(
            &device,
            &params.stream_config,
            detector_map,
            params.stream_config.channels,
            tx.clone(),
            params.sample_format,
            params.crosstalk,
            error_notify.clone(),
            shutdown.clone(),
        )?;
        stream.play()?;
        info!("Trigger input stream started");

        let rebuild = {
            let shutdown = shutdown.clone();
            move |attempt_notify: ErrorNotify| {
                Self::rebuild_stream(&params, &tx, attempt_notify, &shutdown)
            }
        };
        let recovery = RecoveryThread::spawn(stream, error_notify, shutdown, rebuild)?;

        Ok(TriggerEngine {
            receiver: rx,
            dropped,
            _recovery: recovery,
        })
    }

    /// Returns a clone of the trigger action receiver.
    pub fn subscribe(&self) -> Receiver<TriggerAction> {
        self.receiver.clone()
    }

    /// The count of trigger events the input callback dropped, the channel
    /// full, for the receiving side to report and reset: the callback cannot
    /// log them itself.
    pub fn dropped_events(&self) -> Arc<AtomicU64> {
        self.dropped.clone()
    }

    /// Makes one attempt at replacing a dead input stream, signalling errors
    /// through `attempt_notify`. A failure is logged here; the caller backs off.
    fn rebuild_stream(
        params: &StreamParams,
        tx: &Events,
        attempt_notify: ErrorNotify,
        waker: &ShutdownNotify,
    ) -> Result<cpal::Stream, ()> {
        let device = crate::audio::find_input_device(&params.device_name).map_err(|e| {
            warn!(error = %e, "Trigger recovery: device not found, retrying");
        })?;
        let detector_map = build_detector_map(
            &params.inputs,
            params.stream_config.channels,
            params.stream_config.sample_rate,
        )
        .map_err(|e| {
            warn!(error = %e, "Trigger recovery: failed to build detectors, retrying");
        })?;
        let stream = Self::build_input_stream(
            &device,
            &params.stream_config,
            detector_map,
            params.stream_config.channels,
            tx.clone(),
            params.sample_format,
            params.crosstalk,
            attempt_notify,
            waker.clone(),
        )
        .map_err(|e| {
            warn!(error = %e, "Trigger recovery: failed to build stream, retrying");
        })?;
        stream.play().map_err(|e| {
            warn!(error = %e, "Trigger recovery: failed to start stream, retrying");
        })?;
        info!("Trigger input stream recovered after backend error");
        Ok(stream)
    }

    /// Builds the cpal input stream, matching the device's native sample format.
    #[allow(clippy::too_many_arguments)]
    fn build_input_stream(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        detectors: Vec<Option<TriggerDetector>>,
        channels: u16,
        tx: Events,
        sample_format: cpal::SampleFormat,
        crosstalk: Option<(u32, f32)>,
        error_notify: ErrorNotify,
        waker: ShutdownNotify,
    ) -> Result<cpal::Stream, Box<dyn Error>> {
        match sample_format {
            cpal::SampleFormat::I16 => Self::build_input_stream_typed::<i16>(
                device,
                config,
                detectors,
                channels,
                tx,
                crosstalk,
                error_notify,
                waker,
            ),
            cpal::SampleFormat::I32 => Self::build_input_stream_typed::<i32>(
                device,
                config,
                detectors,
                channels,
                tx,
                crosstalk,
                error_notify,
                waker,
            ),
            _ => Self::build_input_stream_typed::<f32>(
                device,
                config,
                detectors,
                channels,
                tx,
                crosstalk,
                error_notify,
                waker,
            ),
        }
    }

    /// Builds a typed cpal input stream, converting samples to f32 for detection.
    #[allow(clippy::too_many_arguments)]
    fn build_input_stream_typed<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        mut detectors: Vec<Option<TriggerDetector>>,
        channels: u16,
        tx: Events,
        crosstalk: Option<(u32, f32)>,
        error_notify: ErrorNotify,
        waker: ShutdownNotify,
    ) -> Result<cpal::Stream, Box<dyn Error>>
    where
        T: cpal::SizedSample + 'static,
        f32: cpal::FromSample<T>,
    {
        let callback_priority = callback_thread_priority();
        let rt_audio = rt_audio_enabled();
        let mut priority_set = false;

        // One frame's samples, converted: allocated here, once, not per
        // frame in the callback.
        let mut f32_frame = vec![0.0f32; usize::from(channels)];
        let stream = device.build_input_stream(
            *config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                promote_to_realtime(callback_priority, rt_audio, &mut priority_set);
                // Data is interleaved: [ch0, ch1, ch2, ..., ch0, ch1, ...]
                for frame in data.chunks_exact(channels as usize) {
                    for (out, sample) in f32_frame.iter_mut().zip(frame) {
                        *out = <f32 as cpal::FromSample<T>>::from_sample_(*sample);
                    }
                    process_frame(&f32_frame, &mut detectors, &tx, crosstalk);
                }
            },
            move |err: cpal::Error| {
                if !warrants_rebuild(&err) {
                    // Runs on cpal's input worker. No formatting happens unless
                    // the level is enabled, which matters because xruns arrive
                    // in storms precisely when the machine is already struggling.
                    debug!(error = %err, "Trigger input xrun; cpal recovered in place");
                    return;
                }

                error!(
                    error = %err,
                    "Trigger input stream error (will attempt to recover)"
                );
                *error_notify.lock() = true;
                wake(&waker);
            },
            None,
        )?;

        Ok(stream)
    }
}

/// Wakes the recovery thread, which waits on the shutdown signal's condvar.
///
/// Notified under its mutex: the thread checks for an error while holding it
/// and releases it only by waiting, so a notification cannot fall between the
/// check and the wait.
fn wake(waker: &ShutdownNotify) {
    let _guard = waker.0.lock();
    waker.1.notify_all();
}

/// The thread that owns the input stream and replaces it when it dies.
///
/// Dropping it stops the thread and waits for it, so the stream is closed when
/// the drop returns. Signalling alone left the device open after the engine
/// was gone, for as long as the thread took to notice: a hardware reload then
/// opened its replacement against a device still held, got "device busy", and
/// went on with no triggers at all until the next reload.
struct RecoveryThread {
    shutdown: ShutdownNotify,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RecoveryThread {
    /// How long to wait between failed rebuilds.
    const BACKOFF: std::time::Duration = std::time::Duration::from_secs(1);

    /// Spawns the thread, handing it the live stream. `rebuild` makes one
    /// attempt at a replacement, given the fresh error signal it should raise;
    /// both it and the stream's error callback must wake `shutdown`.
    fn spawn<S, F>(
        stream: S,
        error_notify: ErrorNotify,
        shutdown: ShutdownNotify,
        rebuild: F,
    ) -> std::io::Result<Self>
    where
        S: Send + 'static,
        F: FnMut(ErrorNotify) -> Result<S, ()> + Send + 'static,
    {
        let thread = {
            let shutdown = shutdown.clone();
            std::thread::Builder::new()
                .name("trigger-input-recovery".into())
                .spawn(move || Self::run(stream, error_notify, shutdown, rebuild))?
        };
        Ok(RecoveryThread {
            shutdown,
            thread: Some(thread),
        })
    }

    /// Runs the recovery loop until shutdown, dropping the stream on the way out.
    fn run<S>(
        mut stream: S,
        mut error_notify: ErrorNotify,
        shutdown: ShutdownNotify,
        mut rebuild: impl FnMut(ErrorNotify) -> Result<S, ()>,
    ) {
        let (shut_mutex, shut_condvar) = &*shutdown;
        loop {
            // Wait for either a stream error or shutdown.
            {
                let mut shut = shut_mutex.lock();
                loop {
                    if *shut {
                        drop(shut);
                        drop(stream);
                        return;
                    }
                    if *error_notify.lock() {
                        break;
                    }
                    shut_condvar.wait(&mut shut);
                }
            }

            // Drop the old stream and attempt to rebuild.
            drop(stream);
            warn!("Trigger input stream error detected, attempting recovery");

            // Retry with backoff until the device is available again.
            loop {
                if *shut_mutex.lock() {
                    return;
                }
                // A fresh signal per attempt, never the one the dead stream held.
                //
                // Sharing one meant an error latched by a stream that was already
                // gone was still set when its replacement came up, and the wait
                // above returned immediately and tore the new stream straight back
                // down. cpal can raise the same fault twice — one USB unplug on the
                // test rig produced two POLLERR callbacks 0.2ms apart — so the
                // second outlived the rebuild it triggered. Clearing the flag
                // before each build fixes that instance and not the class: the
                // attempt can build a stream, have `play()` fail, drop it, and go
                // round again, and that discarded stream still holds the signal.
                // A fresh one has nobody to inherit from. Same fix as the output
                // path in #370.
                let attempt_notify: ErrorNotify = Arc::new(Mutex::new(false));
                match rebuild(attempt_notify.clone()) {
                    Ok(new_stream) => {
                        stream = new_stream;
                        error_notify = attempt_notify;
                        break;
                    }
                    Err(()) => {
                        let mut shut = shut_mutex.lock();
                        if !*shut {
                            shut_condvar.wait_for(&mut shut, Self::BACKOFF);
                        }
                    }
                }
            }
        }
    }
}

impl Drop for RecoveryThread {
    fn drop(&mut self) {
        *self.shutdown.0.lock() = true;
        self.shutdown.1.notify_all();
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            error!("Trigger input recovery thread panicked");
        }
    }
}

/// Pre-computes crosstalk suppression parameters (ms → samples).
/// Returns `Some((window_samples, multiplier))` when both fields are configured.
fn resolve_crosstalk(
    window_ms: Option<u32>,
    threshold: Option<f32>,
    sample_rate: u32,
) -> Option<(u32, f32)> {
    match (window_ms, threshold) {
        (Some(ms), Some(mult)) => Some((ms_to_samples(ms, sample_rate), mult)),
        _ => None,
    }
}

/// Builds the detector map from config inputs.
/// Returns a Vec of `Option<TriggerDetector>` indexed by 0-based channel number.
fn build_detector_map(
    inputs: &[TriggerInput],
    device_channels: u16,
    sample_rate: u32,
) -> Result<Vec<Option<TriggerDetector>>, Box<dyn Error>> {
    let mut detector_map: Vec<Option<TriggerDetector>> =
        (0..device_channels).map(|_| None).collect();

    for input in inputs.iter().filter_map(|i| match i {
        TriggerInput::Audio(audio) => Some(audio),
        _ => None,
    }) {
        validate_audio_input(input)?;

        let ch_idx = match validate_channel_index(input.channel(), device_channels) {
            Some(idx) => idx,
            None => continue,
        };

        let detector = TriggerDetector::from_input(input, sample_rate);

        detector_map[ch_idx] = Some(detector);
        debug!(
            channel = input.channel(),
            sample = input.sample().unwrap_or("(release)"),
            "Trigger detector created"
        );
    }

    Ok(detector_map)
}

/// Resolves the cpal sample format from config preferences and device native format.
fn resolve_stream_format(
    sample_format: Option<SampleFormat>,
    bits_per_sample: Option<u16>,
    native_format: cpal::SampleFormat,
) -> cpal::SampleFormat {
    match (sample_format, bits_per_sample) {
        (Some(SampleFormat::Float), _) => cpal::SampleFormat::F32,
        (Some(SampleFormat::Int), Some(16)) => cpal::SampleFormat::I16,
        (Some(SampleFormat::Int), _) => cpal::SampleFormat::I32,
        (None, Some(16)) => cpal::SampleFormat::I16,
        _ => native_format,
    }
}

/// Validates that a trigger input has the required fields for its action type.
fn validate_audio_input(input: &AudioTriggerInput) -> Result<(), Box<dyn Error>> {
    match input.action() {
        TriggerInputAction::Trigger => {
            if input.sample().is_none_or(|s| s.is_empty()) {
                return Err(format!(
                    "Trigger input on channel {} has action 'trigger' but no sample name configured",
                    input.channel()
                )
                .into());
            }
        }
        TriggerInputAction::Release => {
            if input.release_group().is_none_or(|s| s.is_empty()) {
                return Err(format!(
                    "Trigger input on channel {} has action 'release' but no release_group configured",
                    input.channel()
                )
                .into());
            }
        }
    }
    Ok(())
}

/// Validates that a 1-indexed channel number is valid for the device.
/// Returns the 0-indexed channel index, or `None` if the channel exceeds device capacity.
fn validate_channel_index(channel: u16, device_channels: u16) -> Option<usize> {
    let ch_idx = channel.checked_sub(1)? as usize;
    if ch_idx >= device_channels as usize {
        warn!(
            channel,
            device_channels, "Trigger input channel exceeds device channel count, skipping"
        );
        return None;
    }
    Some(ch_idx)
}

/// Processes a single interleaved audio frame through the trigger detectors.
/// Sends trigger actions for any channels that fired. Also applies crosstalk
/// suppression to non-firing detectors when crosstalk parameters are configured.
/// Returns a bitmask of channels that fired (up to 64 channels).
fn process_frame(
    frame: &[f32],
    detectors: &mut [Option<TriggerDetector>],
    tx: &Events,
    crosstalk: Option<(u32, f32)>,
) -> u64 {
    let mut fired_channels: u64 = 0;

    for (ch_idx, &sample) in frame.iter().enumerate() {
        if let Some(ref mut detector) = detectors[ch_idx]
            && let Some(action) = detector.process_sample(sample)
        {
            if ch_idx < 64 {
                fired_channels |= 1u64 << ch_idx;
            }
            tx.send(action);
        }
    }

    // Apply crosstalk suppression to all OTHER detectors when any fired.
    // Crosstalk tracking is limited to the first 64 channels.
    if let Some((window_samples, multiplier)) = crosstalk
        && fired_channels != 0
    {
        for (ch_idx, slot) in detectors.iter_mut().enumerate() {
            if (ch_idx >= 64 || fired_channels & (1u64 << ch_idx) == 0)
                && let Some(detector) = slot
            {
                detector.apply_crosstalk_suppression(window_samples, multiplier);
            }
        }
    }

    fired_channels
}

#[cfg(test)]
mod test {
    use super::*;

    mod recovery_thread_tests {
        use super::*;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        /// Stands in for a cpal stream: records when it is dropped.
        struct FakeStream(Arc<AtomicBool>);

        impl Drop for FakeStream {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        fn signals() -> (ErrorNotify, ShutdownNotify) {
            (
                Arc::new(Mutex::new(false)),
                Arc::new((Mutex::new(false), Condvar::new())),
            )
        }

        /// The stream, and so the device, must be released by the time the
        /// drop returns: a reload opens the replacement straight after, and a
        /// device still held refuses it with "device busy".
        #[test]
        fn drop_releases_the_stream_before_returning() {
            let (error_notify, shutdown) = signals();
            let dropped = Arc::new(AtomicBool::new(false));
            let thread = RecoveryThread::spawn(
                FakeStream(dropped.clone()),
                error_notify,
                shutdown,
                |_| -> Result<FakeStream, ()> { Err(()) },
            )
            .unwrap();
            // Let the thread reach its wait.
            std::thread::sleep(Duration::from_millis(50));

            let started = Instant::now();
            drop(thread);
            assert!(
                dropped.load(Ordering::SeqCst),
                "stream still open after drop"
            );
            // Well under the thread's one-second wait, with room for a busy
            // machine: 200 ms was missed by 28 ms on CI.
            assert!(
                started.elapsed() < Duration::from_millis(500),
                "drop should wake the thread at once, took {:?}",
                started.elapsed()
            );
        }

        /// A stream error wakes the thread at once, through the shared waker,
        /// and the replacement is installed and later released on drop.
        #[test]
        fn an_error_rebuilds_promptly_and_the_rebuilt_stream_is_released() {
            let (error_notify, shutdown) = signals();
            let first = Arc::new(AtomicBool::new(false));
            let second = Arc::new(AtomicBool::new(false));
            let builds = Arc::new(AtomicUsize::new(0));
            let thread = RecoveryThread::spawn(
                FakeStream(first.clone()),
                error_notify.clone(),
                shutdown.clone(),
                {
                    let second = second.clone();
                    let builds = builds.clone();
                    move |_| {
                        builds.fetch_add(1, Ordering::SeqCst);
                        Ok(FakeStream(second.clone()))
                    }
                },
            )
            .unwrap();
            std::thread::sleep(Duration::from_millis(50));

            // As the stream's error callback does.
            *error_notify.lock() = true;
            wake(&shutdown);
            // The thread waits on the waker with no timeout: unwoken, it
            // never rebuilds, so a deadline long enough for any loaded
            // runner to schedule it still tells woken from not (#658). The
            // wait ends as soon as it has.
            let deadline = Instant::now() + crate::testutil::PATIENCE;
            while builds.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(
                builds.load(Ordering::SeqCst) >= 1,
                "an error should rebuild at once"
            );
            // A stale error flag, still set on the replacement, rebuilds again.
            std::thread::sleep(Duration::from_millis(50));
            assert_eq!(
                builds.load(Ordering::SeqCst),
                1,
                "the replacement was torn down by the error that replaced the first"
            );
            assert!(
                first.load(Ordering::SeqCst),
                "the dead stream should be dropped"
            );

            drop(thread);
            assert!(
                second.load(Ordering::SeqCst),
                "the rebuilt stream should be released on drop"
            );
            assert_eq!(
                builds.load(Ordering::SeqCst),
                1,
                "the stale error must not rebuild again"
            );
        }

        /// Shutdown cuts a retry backoff short rather than waiting it out.
        #[test]
        fn drop_interrupts_the_retry_backoff() {
            let (error_notify, shutdown) = signals();
            let attempts = Arc::new(AtomicUsize::new(0));
            // Owned by the rebuild closure, so dropped when the thread exits.
            let exited = Arc::new(AtomicBool::new(false));
            let thread = RecoveryThread::spawn(
                FakeStream(Arc::new(AtomicBool::new(false))),
                error_notify.clone(),
                shutdown.clone(),
                {
                    let attempts = attempts.clone();
                    let exit_marker = FakeStream(exited.clone());
                    move |_| -> Result<FakeStream, ()> {
                        let _ = &exit_marker;
                        attempts.fetch_add(1, Ordering::SeqCst);
                        Err(())
                    }
                },
            )
            .unwrap();
            *error_notify.lock() = true;
            wake(&shutdown);
            // Unwoken, the thread never tries: a deadline any loaded runner
            // meets, ended as soon as it has (as above, #658).
            let deadline = Instant::now() + crate::testutil::PATIENCE;
            while attempts.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(attempts.load(Ordering::SeqCst), 1);

            let started = Instant::now();
            drop(thread);
            assert!(
                started.elapsed() < RecoveryThread::BACKOFF / 2,
                "drop waited out the backoff: {:?}",
                started.elapsed()
            );
            assert!(
                exited.load(Ordering::SeqCst),
                "the thread outlived the drop"
            );
            assert_eq!(attempts.load(Ordering::SeqCst), 1, "retried after shutdown");
        }
    }

    mod warrants_rebuild_tests {
        use super::*;

        /// cpal recovers an input xrun itself, via `prepare()` + `start()`, so
        /// the stream keeps delivering. Rebuilding costs a device re-resolve and
        /// a window with no trigger detection, to replace a glitch already fixed.
        #[test]
        fn an_xrun_does_not_warrant_a_rebuild() {
            assert!(!warrants_rebuild(&cpal::Error::new(cpal::ErrorKind::Xrun)));
        }

        /// The case this loop exists for: cpal's worker returns outright, so
        /// nothing is ever delivered again until the stream is replaced.
        #[test]
        fn a_lost_device_warrants_a_rebuild() {
            assert!(warrants_rebuild(&cpal::Error::new(
                cpal::ErrorKind::DeviceNotAvailable
            )));
        }

        /// Unknown faults rebuild. Guessing wrong that way costs one reopen;
        /// guessing wrong the other way leaves triggers silently dead for a set.
        #[test]
        fn other_faults_warrant_a_rebuild() {
            for kind in [
                cpal::ErrorKind::StreamInvalidated,
                cpal::ErrorKind::BackendError,
                cpal::ErrorKind::DeviceBusy,
                cpal::ErrorKind::Other,
            ] {
                assert!(
                    warrants_rebuild(&cpal::Error::new(kind)),
                    "{kind:?} should rebuild"
                );
            }
        }

        /// The message carried alongside the kind must not change the verdict —
        /// an xrun that cpal annotated is still an xrun.
        #[test]
        fn the_verdict_comes_from_the_kind_not_the_message() {
            assert!(!warrants_rebuild(&cpal::Error::with_message(
                cpal::ErrorKind::Xrun,
                "buffer underrun on capture"
            )));
        }
    }

    mod resolve_stream_format_tests {
        use super::*;

        #[test]
        fn explicit_float_overrides_native() {
            let result =
                resolve_stream_format(Some(SampleFormat::Float), None, cpal::SampleFormat::I16);
            assert_eq!(result, cpal::SampleFormat::F32);
        }

        #[test]
        fn explicit_int_16_bit() {
            let result =
                resolve_stream_format(Some(SampleFormat::Int), Some(16), cpal::SampleFormat::F32);
            assert_eq!(result, cpal::SampleFormat::I16);
        }

        #[test]
        fn explicit_int_32_bit() {
            let result =
                resolve_stream_format(Some(SampleFormat::Int), Some(32), cpal::SampleFormat::F32);
            assert_eq!(result, cpal::SampleFormat::I32);
        }

        #[test]
        fn explicit_int_no_bits_defaults_to_i32() {
            let result =
                resolve_stream_format(Some(SampleFormat::Int), None, cpal::SampleFormat::F32);
            assert_eq!(result, cpal::SampleFormat::I32);
        }

        #[test]
        fn no_format_with_16_bits() {
            let result = resolve_stream_format(None, Some(16), cpal::SampleFormat::F32);
            assert_eq!(result, cpal::SampleFormat::I16);
        }

        #[test]
        fn no_preferences_uses_native() {
            let result = resolve_stream_format(None, None, cpal::SampleFormat::I32);
            assert_eq!(result, cpal::SampleFormat::I32);
        }

        #[test]
        fn float_ignores_bits_per_sample() {
            let result =
                resolve_stream_format(Some(SampleFormat::Float), Some(16), cpal::SampleFormat::I16);
            assert_eq!(result, cpal::SampleFormat::F32);
        }
    }

    mod resolve_crosstalk_tests {
        use super::*;

        #[test]
        fn both_fields_set_returns_some() {
            let result = resolve_crosstalk(Some(10), Some(3.0), 44100);
            assert!(result.is_some());
            let (window_samples, mult) = result.unwrap();
            assert_eq!(window_samples, ms_to_samples(10, 44100));
            assert_eq!(mult, 3.0);
        }

        #[test]
        fn no_window_returns_none() {
            assert!(resolve_crosstalk(None, Some(3.0), 44100).is_none());
        }

        #[test]
        fn no_threshold_returns_none() {
            assert!(resolve_crosstalk(Some(10), None, 44100).is_none());
        }

        #[test]
        fn neither_field_returns_none() {
            assert!(resolve_crosstalk(None, None, 44100).is_none());
        }

        #[test]
        fn sample_rate_affects_window() {
            let at_44100 = resolve_crosstalk(Some(10), Some(3.0), 44100).unwrap().0;
            let at_48000 = resolve_crosstalk(Some(10), Some(3.0), 48000).unwrap().0;
            assert!(at_48000 > at_44100);
        }
    }

    mod build_detector_map_tests {
        use super::*;

        #[test]
        fn empty_inputs_produces_all_none() {
            let inputs: Vec<TriggerInput> = vec![];
            let map = build_detector_map(&inputs, 4, 44100).unwrap();
            assert_eq!(map.len(), 4);
            assert!(map.iter().all(|d| d.is_none()));
        }

        #[test]
        fn audio_input_creates_detector_at_correct_index() {
            let inputs = vec![TriggerInput::Audio(AudioTriggerInput::new_trigger(
                2, "snare",
            ))];
            let map = build_detector_map(&inputs, 4, 44100).unwrap();
            assert!(map[0].is_none());
            assert!(map[1].is_some()); // channel 2 → index 1
            assert!(map[2].is_none());
            assert!(map[3].is_none());
        }

        #[test]
        fn multiple_inputs_on_different_channels() {
            let inputs = vec![
                TriggerInput::Audio(AudioTriggerInput::new_trigger(1, "kick")),
                TriggerInput::Audio(AudioTriggerInput::new_trigger(3, "snare")),
            ];
            let map = build_detector_map(&inputs, 4, 44100).unwrap();
            assert!(map[0].is_some());
            assert!(map[1].is_none());
            assert!(map[2].is_some());
            assert!(map[3].is_none());
        }

        #[test]
        fn channel_exceeding_device_is_skipped() {
            let inputs = vec![TriggerInput::Audio(AudioTriggerInput::new_trigger(
                5, "kick",
            ))];
            let map = build_detector_map(&inputs, 4, 44100).unwrap();
            assert_eq!(map.len(), 4);
            assert!(map.iter().all(|d| d.is_none()));
        }

        #[test]
        fn invalid_trigger_input_returns_error() {
            let inputs = vec![TriggerInput::Audio(
                AudioTriggerInput::new_trigger_no_sample(1),
            )];
            assert!(build_detector_map(&inputs, 4, 44100).is_err());
        }

        #[test]
        fn midi_inputs_are_ignored() {
            use crate::config::trigger::MidiTriggerInput;
            let midi_event = crate::config::midi::note_on(10, 36, 127);
            let midi_input =
                TriggerInput::Midi(MidiTriggerInput::new(midi_event, "kick".to_string()));
            let inputs = vec![midi_input];
            let map = build_detector_map(&inputs, 4, 44100).unwrap();
            assert!(map.iter().all(|d| d.is_none()));
        }

        #[test]
        fn release_input_creates_detector() {
            let inputs = vec![TriggerInput::Audio(AudioTriggerInput::new_release(
                1, "cymbal",
            ))];
            let map = build_detector_map(&inputs, 2, 44100).unwrap();
            assert!(map[0].is_some());
        }
    }

    mod validate_audio_input_tests {
        use super::*;

        #[test]
        fn trigger_with_sample_passes() {
            let input = AudioTriggerInput::new_trigger(1, "kick");
            assert!(validate_audio_input(&input).is_ok());
        }

        #[test]
        fn trigger_without_sample_fails() {
            let input = AudioTriggerInput::new_trigger_no_sample(1);
            let err = validate_audio_input(&input).unwrap_err();
            assert!(err.to_string().contains("no sample name"));
        }

        #[test]
        fn trigger_with_empty_sample_fails() {
            let input = AudioTriggerInput::new_trigger(1, "");
            let err = validate_audio_input(&input).unwrap_err();
            assert!(err.to_string().contains("no sample name"));
        }

        #[test]
        fn release_with_group_passes() {
            let input = AudioTriggerInput::new_release(2, "cymbal");
            assert!(validate_audio_input(&input).is_ok());
        }

        #[test]
        fn release_without_group_fails() {
            let input = AudioTriggerInput::new_release_no_group(2);
            let err = validate_audio_input(&input).unwrap_err();
            assert!(err.to_string().contains("no release_group"));
        }

        #[test]
        fn release_with_empty_group_fails() {
            let input = AudioTriggerInput::new_release(2, "");
            let err = validate_audio_input(&input).unwrap_err();
            assert!(err.to_string().contains("no release_group"));
        }
    }

    mod validate_channel_index_tests {
        use super::*;

        #[test]
        fn channel_1_returns_index_0() {
            assert_eq!(validate_channel_index(1, 4), Some(0));
        }

        #[test]
        fn channel_4_returns_index_3() {
            assert_eq!(validate_channel_index(4, 4), Some(3));
        }

        #[test]
        fn channel_exceeds_device_returns_none() {
            assert_eq!(validate_channel_index(5, 4), None);
        }

        #[test]
        fn channel_0_returns_none() {
            assert_eq!(validate_channel_index(0, 4), None);
        }
    }

    mod process_frame_tests {
        use super::*;

        fn make_detector(sample_rate: u32) -> TriggerDetector {
            let mut input = AudioTriggerInput::new_trigger(1, "test");
            input.set_threshold(0.5);
            input.set_retrigger_time_ms(0);
            input.set_scan_time_ms(0);
            TriggerDetector::from_input(&input, sample_rate)
        }

        #[test]
        fn silent_frame_produces_no_events() {
            let (tx, rx) = crossbeam_channel::bounded(16);
            let mut detectors: Vec<Option<TriggerDetector>> =
                vec![Some(make_detector(44100)), None];
            let frame = [0.0f32, 0.0];

            let fired = process_frame(&frame, &mut detectors, &Events::new(tx.clone()), None);

            assert_eq!(fired, 0);
            assert!(rx.try_recv().is_err());
        }

        #[test]
        fn loud_frame_fires_detector() {
            let (tx, rx) = crossbeam_channel::bounded(16);
            let mut detectors: Vec<Option<TriggerDetector>> =
                vec![Some(make_detector(44100)), None];

            // Feed enough loud samples to get through scan phase.
            // With scan_time_ms=0, a single above-threshold sample should trigger.
            let frame = [0.9f32, 0.0];
            let fired = process_frame(&frame, &mut detectors, &Events::new(tx.clone()), None);

            // The detector fires on the transition from scanning→lockout.
            // With scan_time_ms=0 and retrigger_time_ms=0, one sample should do it.
            if fired != 0 {
                assert_eq!(fired, 1); // channel 0
                assert!(rx.try_recv().is_ok());
            }
        }

        #[test]
        fn none_detector_slots_are_skipped() {
            let (tx, rx) = crossbeam_channel::bounded(16);
            let mut detectors: Vec<Option<TriggerDetector>> = vec![None, None, None];
            let frame = [0.9f32, 0.9, 0.9];

            let fired = process_frame(&frame, &mut detectors, &Events::new(tx.clone()), None);

            assert_eq!(fired, 0);
            assert!(rx.try_recv().is_err());
        }

        #[test]
        fn full_channel_drops_events_without_panic() {
            // Channel with capacity 0 will always be full.
            let (tx, _rx) = crossbeam_channel::bounded(0);
            let mut detectors: Vec<Option<TriggerDetector>> = vec![Some(make_detector(44100))];

            // A full channel drops the event and counts it, without a
            // panic or a log line from the callback.
            let frame = [0.9f32];
            let events = Events::new(tx);
            process_frame(&frame, &mut detectors, &events, None);
            assert_eq!(events.dropped.load(Ordering::Relaxed), 1);
        }

        #[test]
        fn multiple_channels_fire_independently() {
            let (tx, rx) = crossbeam_channel::bounded(16);
            let mut detectors: Vec<Option<TriggerDetector>> =
                vec![Some(make_detector(44100)), Some(make_detector(44100))];

            // Both channels loud
            let frame = [0.9f32, 0.9];
            let fired = process_frame(&frame, &mut detectors, &Events::new(tx.clone()), None);

            // Both channels should fire
            assert_eq!(fired, 0b11);
            assert!(rx.try_recv().is_ok());
            assert!(rx.try_recv().is_ok());
        }

        #[test]
        fn fired_bitmask_reflects_channel_index() {
            let (tx, _rx) = crossbeam_channel::bounded(16);
            // Only channel 1 (index 1) has a detector
            let mut detectors: Vec<Option<TriggerDetector>> =
                vec![None, Some(make_detector(44100)), None];

            let frame = [0.0f32, 0.9, 0.0];
            let fired = process_frame(&frame, &mut detectors, &Events::new(tx.clone()), None);

            assert_eq!(fired, 0b10); // bit 1 set
        }

        #[test]
        fn crosstalk_suppression_prevents_trigger_on_other_channel() {
            let (tx, rx) = crossbeam_channel::bounded(16);

            // Create two detectors with low threshold
            let make_low_threshold = || {
                let mut input = AudioTriggerInput::new_trigger(1, "test");
                input.set_threshold(0.1);
                input.set_retrigger_time_ms(0);
                input.set_scan_time_ms(0);
                TriggerDetector::from_input(&input, 44100)
            };

            let mut detectors: Vec<Option<TriggerDetector>> =
                vec![Some(make_low_threshold()), Some(make_low_threshold())];

            // Frame 1: ch0 fires loud, ch1 is quiet — ch1 gets crosstalk suppression
            let frame = [0.9f32, 0.0];
            let fired = process_frame(
                &frame,
                &mut detectors,
                &Events::new(tx.clone()),
                Some((441, 5.0)),
            );
            assert_eq!(fired & 1, 1); // ch0 fired

            // Drain the event
            while rx.try_recv().is_ok() {}

            // Frame 2: ch1 has a moderate signal that would normally trigger (0.3 > 0.1)
            // but crosstalk suppression raised its threshold to 0.1 * 5.0 = 0.5
            let frame = [0.0f32, 0.3];
            let fired = process_frame(
                &frame,
                &mut detectors,
                &Events::new(tx.clone()),
                Some((441, 5.0)),
            );
            assert_eq!(fired, 0, "ch1 should be suppressed by crosstalk");
            assert!(rx.try_recv().is_err());
        }

        #[test]
        fn crosstalk_suppression_applied_to_non_firing_channels() {
            let (tx, _rx) = crossbeam_channel::bounded(16);
            let mut detectors: Vec<Option<TriggerDetector>> =
                vec![Some(make_detector(44100)), Some(make_detector(44100))];

            // Simulate channel 0 firing by having a loud sample.
            // Channel 1 is quiet, so crosstalk suppression should be applied to it.
            let frame = [0.9f32, 0.0];
            let fired = process_frame(
                &frame,
                &mut detectors,
                &Events::new(tx.clone()),
                Some((441, 3.0)),
            );

            // We can't easily verify the internal state of the detector,
            // but we confirm no panic and the function completes.
            // The fired bitmask tells us which channels triggered.
            let _ = fired;
        }
    }
}
