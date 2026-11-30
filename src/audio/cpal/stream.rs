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
use std::error::Error;
use std::sync::Arc;
use std::time::Instant;

use cpal::traits::{DeviceTrait, StreamTrait};
use tracing::{error, info};

use crate::audio::format::{SampleFormat, TargetFormat};
use crate::audio::health::{OutputHealth, has_output_signal};
use crate::audio::mixer::{AudioMixer, PreparedSource};
use crate::thread_priority::{
    callback_thread_priority, env_flag, promote_to_realtime, rt_audio_enabled,
};

use super::CondvarNotify;
use super::device::resolve_output_device;
use super::profiler::CallbackProfiler;

// ── Output stream abstraction ────────────────────────────────────────

/// A playing audio output stream. Dropping it stops playback.
/// Wraps the backend-specific stream handle so the lifecycle code in
/// `start_output_thread` is backend-agnostic.
pub(crate) trait OutputStream: Send {}

/// Factory that builds output streams for a specific device + format.
/// Implementations own the device handle and format details; the thread
/// only asks "give me a new stream" each time recovery is needed.
pub(crate) trait OutputStreamFactory: Send + 'static {
    /// Build a new output stream that mixes audio from `mixer`, draining
    /// new sources from `source_rx`.  The implementation must wire the
    /// `error_notify` condvar so the lifecycle thread can detect backend
    /// errors and recreate the stream.
    fn build_stream(
        &self,
        mixer: AudioMixer,
        source_rx: crossbeam_channel::Receiver<PreparedSource>,
        num_channels: u16,
        error_notify: CondvarNotify,
        health: Arc<OutputHealth>,
    ) -> Result<Box<dyn OutputStream>, Box<dyn Error>>;

    /// What the output thread's diagnostics name this output by.
    fn describe(&self) -> OutputDescription;
}

/// The device and period an output stream is built for, for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputDescription {
    /// The device name, as configured.
    pub(crate) device: String,
    /// The stream's period in frames, or `None` where the backend chose it.
    pub(crate) period_frames: Option<u32>,
    /// The stream's sample rate.
    pub(crate) sample_rate: u32,
    /// Which setting chose the period, so advice names the one to change.
    pub(crate) period_setting: PeriodSetting,
}

/// Which configuration setting the stream's period came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PeriodSetting {
    /// `stream_buffer_size` unset: the period is `buffer_size`.
    BufferSize,
    /// `stream_buffer_size: <n>`.
    Fixed,
    /// `stream_buffer_size: default`: the backend chose.
    BackendDefault,
    /// `stream_buffer_size: min`, at the device's reported minimum.
    Min,
    /// `stream_buffer_size: min`, but the device reported no minimum, so the
    /// period fell back to `buffer_size`.
    MinFallback,
}

impl PeriodSetting {
    /// What to change for a longer period.
    pub(crate) fn advice(self) -> &'static str {
        match self {
            PeriodSetting::BufferSize => {
                "raise audio.buffer_size, or set audio.stream_buffer_size to a larger period"
            }
            PeriodSetting::Fixed => {
                "raise audio.stream_buffer_size (audio.buffer_size does not set the period \
                 while stream_buffer_size is set)"
            }
            PeriodSetting::BackendDefault => {
                "set audio.stream_buffer_size to a frame count above the backend's default \
                 (audio.buffer_size does not set the period while stream_buffer_size is set)"
            }
            PeriodSetting::Min => {
                "audio.stream_buffer_size is min, the smallest period the device allows; \
                 set it to a larger frame count"
            }
            PeriodSetting::MinFallback => {
                "audio.stream_buffer_size is min, but the device reports no minimum, so the \
                 period fell back to audio.buffer_size: raise audio.buffer_size, or set \
                 stream_buffer_size to a larger frame count"
            }
        }
    }
}

/// Wraps a `cpal::Stream` so it satisfies `OutputStream`.
struct CpalOutputStream {
    _stream: cpal::Stream,
}

impl OutputStream for CpalOutputStream {}

/// Builds CPAL output streams for a given device, format, and buffer config.
pub(super) struct CpalOutputStreamFactory {
    /// The handle streams are built from. Replaced when it goes stale — see
    /// [`CpalOutputStreamFactory::build_stream`].
    device: parking_lot::Mutex<cpal::Device>,
    /// The name the device was resolved by, so a rebuild can re-resolve it.
    device_name: String,
    /// Whether this handle has ever produced a stream.
    ///
    /// Gates re-resolution: a handle that has worked and then stopped may have
    /// gone stale, but one that has never worked is simply wrong, and
    /// re-resolving it would just find the same device again. Without this, a
    /// config the device rejects makes every attempt of the perpetual 500ms
    /// retry enumerate twice — once in `Device::get` and once here — holding the
    /// enumeration lock for a good fraction of every second.
    has_built: std::sync::atomic::AtomicBool,
    target_format: TargetFormat,
    config: cpal::StreamConfig,
    max_samples: usize,
    period_setting: PeriodSetting,
}

impl CpalOutputStreamFactory {
    pub(super) fn new(
        device: cpal::Device,
        device_name: String,
        target_format: TargetFormat,
        output_buffer_size: Option<u32>,
        period_setting: PeriodSetting,
    ) -> Self {
        let buffer_size = match output_buffer_size {
            Some(size) => cpal::BufferSize::Fixed(size),
            None => cpal::BufferSize::Default,
        };
        // Template config — num_channels is filled in at build_stream time.
        let config = cpal::StreamConfig {
            channels: 0,
            sample_rate: target_format.sample_rate,
            buffer_size,
        };
        let max_samples = output_buffer_size
            .map(|f| f as usize * 64)
            .unwrap_or(4096 * 64);

        Self {
            device: parking_lot::Mutex::new(device),
            device_name,
            has_built: std::sync::atomic::AtomicBool::new(false),
            target_format,
            config,
            max_samples,
            period_setting,
        }
    }
}

impl OutputStreamFactory for CpalOutputStreamFactory {
    fn describe(&self) -> OutputDescription {
        OutputDescription {
            device: self.device_name.clone(),
            period_frames: match self.config.buffer_size {
                cpal::BufferSize::Fixed(frames) => Some(frames),
                cpal::BufferSize::Default => None,
            },
            sample_rate: self.target_format.sample_rate,
            period_setting: self.period_setting,
        }
    }

    /// Builds a stream, re-resolving the device by name if the handle we hold
    /// turns out to be dead.
    ///
    /// A handle that worked once is not guaranteed to work again. ALSA keys a
    /// device by name, so the original handle reopens the interface fine after a
    /// power cycle — but CoreAudio keys it by `AudioDeviceID` and WASAPI by
    /// endpoint, and a re-plugged interface comes back under a *new* one. There
    /// the handle is dead for good, and the recovery loop in `OutputManager`
    /// would retry it forever without this.
    ///
    /// Re-resolution only happens after a build has already failed *and* the
    /// handle has worked at least once before, so the working path costs nothing
    /// and a device that simply rejects the configuration is not enumerated for
    /// twice a second forever.
    fn build_stream(
        &self,
        mixer: AudioMixer,
        source_rx: crossbeam_channel::Receiver<PreparedSource>,
        num_channels: u16,
        error_notify: CondvarNotify,
        health: Arc<OutputHealth>,
    ) -> Result<Box<dyn OutputStream>, Box<dyn Error>> {
        use std::sync::atomic::Ordering;

        let device = self.device.lock().clone();
        let first_err = match self.build_on(
            &device,
            mixer.clone(),
            source_rx.clone(),
            num_channels,
            error_notify.clone(),
            health.clone(),
        ) {
            Ok(stream) => {
                self.has_built.store(true, Ordering::Relaxed);
                return Ok(stream);
            }
            Err(e) => e,
        };

        // A handle that has never worked is wrong, not stale — re-resolving it
        // would find the same device and fail the same way.
        if !self.has_built.load(Ordering::Relaxed) {
            return Err(first_err);
        }

        let resolved = match resolve_output_device(&self.device_name) {
            Ok(Some(resolved)) => resolved,
            // Genuinely absent, or we cannot tell. Either way the original error
            // is the more useful one to report.
            Ok(None) => return Err(first_err),
            Err(e) => {
                error!(
                    device = %self.device_name,
                    err = %e,
                    "Failed to re-resolve audio device after a failed stream build"
                );
                return Err(first_err);
            }
        };

        let stream = self.build_on(
            &resolved.device,
            mixer,
            source_rx,
            num_channels,
            error_notify,
            health,
        )?;
        info!(
            device = %self.device_name,
            "Audio device came back under a new handle; stream rebuilt"
        );
        self.has_built.store(true, Ordering::Relaxed);
        *self.device.lock() = resolved.device;
        Ok(stream)
    }
}

impl CpalOutputStreamFactory {
    /// Builds a stream on one specific device handle.
    fn build_on(
        &self,
        device: &cpal::Device,
        mixer: AudioMixer,
        source_rx: crossbeam_channel::Receiver<PreparedSource>,
        num_channels: u16,
        error_notify: CondvarNotify,
        health: Arc<OutputHealth>,
    ) -> Result<Box<dyn OutputStream>, Box<dyn Error>> {
        // Finalize config with actual channel count / sample rate from mixer.
        let config = cpal::StreamConfig {
            channels: num_channels,
            sample_rate: self.target_format.sample_rate,
            buffer_size: self.config.buffer_size,
        };
        let max_samples = self.max_samples.max(num_channels as usize * 4096);

        let stream = if self.target_format.sample_format == SampleFormat::Float {
            let health_for_errors = health.clone();
            let mut callback = create_direct_f32_callback(mixer, source_rx, num_channels, health);
            let notify = error_notify;
            device.build_output_stream(
                config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    callback(data, info);
                },
                error_handler(notify, health_for_errors),
                None,
            )?
        } else {
            match self.target_format.bits_per_sample {
                16 => {
                    let health_for_errors = health.clone();
                    let mut callback = create_direct_int_callback::<i16>(
                        mixer,
                        source_rx,
                        num_channels,
                        max_samples,
                        health,
                    );
                    let notify = error_notify;
                    device.build_output_stream(
                        config,
                        move |data: &mut [i16], info: &cpal::OutputCallbackInfo| {
                            callback(data, info);
                        },
                        error_handler(notify, health_for_errors),
                        None,
                    )?
                }
                32 => {
                    let health_for_errors = health.clone();
                    let mut callback = create_direct_int_callback::<i32>(
                        mixer,
                        source_rx,
                        num_channels,
                        max_samples,
                        health,
                    );
                    let notify = error_notify;
                    device.build_output_stream(
                        config,
                        move |data: &mut [i32], info: &cpal::OutputCallbackInfo| {
                            callback(data, info);
                        },
                        error_handler(notify, health_for_errors),
                        None,
                    )?
                }
                bits => {
                    return Err(format!("Unsupported bit depth for integer format: {bits}").into());
                }
            }
        };

        stream.play()?;
        Ok(Box::new(CpalOutputStream { _stream: stream }))
    }
}

/// The stream error handler, shared by all three sample-format arms.
///
/// Was written out three times, identically, which is how the health recording
/// below would have ended up on two of the three paths.
///
/// Records the error before waking the output thread, so a status read that
/// races the rebuild sees the reason rather than an unexplained stall.
fn error_handler(
    notify: CondvarNotify,
    health: Arc<OutputHealth>,
) -> impl FnMut(cpal::Error) + Send + 'static {
    move |err: cpal::Error| {
        // Runs on cpal's audio worker, which ALSA has already promoted to
        // realtime priority (`boost_current_thread_priority` sits at the top of
        // the loop that calls this), so the common path has to stay cheap.
        //
        // An underrun is not a stream failure. cpal reports every XRUN through
        // this same callback and then calls `prepare()` and carries on, so they
        // arrive routinely — and precisely when the machine is already
        // struggling. Recording one as an error would bury the reason a device
        // actually failed under a pile of glitches, overwrite its message, and
        // cost an allocation and a lock on the audio thread each time.
        //
        // It also does not wake the rebuild. `prepare()` is cpal's own recovery
        // and it works, so tearing the stream down and opening the device again
        // replaces a glitch of about a millisecond with a full reopen — measured
        // at ~29ms on the test rig. Same outcome, thirty times the interruption.
        //
        // Under cpal 0.17 POLLERR was the exception and did still rebuild, because
        // cpal returned it as an error *before* reaching the `avail()` call whose
        // EPIPE would have taken the recovery path, leaving the PCM stuck in XRUN.
        // 0.18 fixed that: POLLERR now falls through to `avail_delay()`, comes back
        // as `Xrun`, and the worker's `prepare()` clears it. So POLLERR lands here
        // too, and the reopen it used to force is no longer needed.
        if err.kind() == cpal::ErrorKind::Xrun {
            health.record_underrun();
            return;
        }

        error!(
            "CPAL output stream error: {} (will attempt to recover)",
            err
        );
        health.record_stream_error(&err.to_string());

        let (mutex, condvar) = &*notify;
        let mut guard = mutex.lock();
        *guard = true;
        condvar.notify_one();
    }
}

/// Drains pending sources from the channel and adds them to the mixer.
pub(super) fn drain_pending_sources(
    mixer: &AudioMixer,
    source_rx: &crossbeam_channel::Receiver<PreparedSource>,
) {
    while let Ok(new_source) = source_rx.try_recv() {
        mixer.push_prepared(new_source);
    }
}

/// What observes one callback: timing, which is opt-in and env-gated, and
/// liveness, which is always on.
///
/// Bundled rather than passed separately so the mixing functions don't take
/// another argument every time something wants to watch the callback.
pub(super) struct CallbackInstruments<'a> {
    pub(super) profiler: &'a mut CallbackProfiler,
    pub(super) health: &'a OutputHealth,
}

/// Core f32 mixing logic: drains pending sources, mixes into the output buffer,
/// profiles, and records liveness.
pub(super) fn process_f32_callback(
    data: &mut [f32],
    mixer: &AudioMixer,
    source_rx: &crossbeam_channel::Receiver<PreparedSource>,
    num_channels: u16,
    instruments: CallbackInstruments<'_>,
) {
    let CallbackInstruments { profiler, health } = instruments;
    drain_pending_sources(mixer, source_rx);
    let num_frames = data.len() / num_channels as usize;
    let start = profiler.on_cb_start();
    mixer.process_into_output(data, num_frames);
    profiler.on_mix_done(start);
    profiler.maybe_log_float();
    // Checked after mixing, so it reflects what the device is actually handed.
    health.record_callback(has_output_signal(data));
}

/// Core integer mixing logic: drains pending sources, mixes into a temp f32 buffer,
/// converts to the target integer type, profiles, and records liveness.
/// `temp_buffer` must be pre-allocated to the max expected sample count to avoid
/// allocations in the callback.
pub(super) fn process_int_callback<T: cpal::Sample + cpal::FromSample<f32>>(
    data: &mut [T],
    mixer: &AudioMixer,
    source_rx: &crossbeam_channel::Receiver<PreparedSource>,
    num_channels: u16,
    temp_buffer: &mut [f32],
    instruments: CallbackInstruments<'_>,
) {
    let CallbackInstruments { profiler, health } = instruments;
    drain_pending_sources(mixer, source_rx);
    // Never allocate in the callback: clamp to pre-allocated size. If the backend
    // ever sends a larger buffer, we mix only the first max_samples and zero the rest.
    let n = std::cmp::min(data.len(), temp_buffer.len());
    let temp_slice = &mut temp_buffer[..n];
    let num_frames = n / num_channels as usize;
    let start = profiler.on_cb_start();
    mixer.process_into_output(temp_slice, num_frames);
    profiler.on_mix_done(start);
    let start_convert = start.map(|_| Instant::now());
    let zero = T::from_sample(0.0);
    for (out, &sample) in data[..n].iter_mut().zip(temp_slice.iter()) {
        *out = T::from_sample(sample);
    }
    if n < data.len() {
        data[n..].fill(zero);
    }
    profiler.on_convert_done(start_convert);
    profiler.maybe_log_int();
    // Taken from the f32 buffer rather than the converted integers: the silence
    // floor is expressed in float terms, so it needs no per-format scaling and
    // means the same thing at every bit depth.
    health.record_callback(has_output_signal(temp_slice));
}

/// f32 callback: read directly into CPAL buffer (true zero-copy)
/// Direct mixer callback for f32 output - no intermediate ring buffer
fn create_direct_f32_callback(
    mixer: AudioMixer,
    source_rx: crossbeam_channel::Receiver<PreparedSource>,
    num_channels: u16,
    health: Arc<OutputHealth>,
) -> impl FnMut(&mut [f32], &cpal::OutputCallbackInfo) + Send + 'static {
    let callback_priority = callback_thread_priority();
    let rt_audio = rt_audio_enabled();
    let profile_audio = env_flag("MTRACK_PROFILE_AUDIO");
    let mut profiler = CallbackProfiler::new(profile_audio);
    let mut priority_set = false;

    move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
        promote_to_realtime(callback_priority, rt_audio, &mut priority_set);
        process_f32_callback(
            data,
            &mixer,
            &source_rx,
            num_channels,
            CallbackInstruments {
                profiler: &mut profiler,
                health: &health,
            },
        );
    }
}

/// Direct mixer callback for integer output - no intermediate ring buffer.
/// `max_samples` should be the stream period size in samples (e.g. buffer_size * num_channels)
/// so the temp buffer is pre-allocated and never resized in the callback.
fn create_direct_int_callback<T: cpal::Sample + cpal::FromSample<f32> + std::fmt::Debug>(
    mixer: AudioMixer,
    source_rx: crossbeam_channel::Receiver<PreparedSource>,
    num_channels: u16,
    max_samples: usize,
    health: Arc<OutputHealth>,
) -> impl FnMut(&mut [T], &cpal::OutputCallbackInfo) + Send + 'static
where
    f32: cpal::FromSample<T>,
{
    let mut temp_buffer = vec![0.0f32; max_samples];
    let callback_priority = callback_thread_priority();
    let rt_audio = rt_audio_enabled();
    let profile_audio = env_flag("MTRACK_PROFILE_AUDIO");
    let mut profiler = CallbackProfiler::new(profile_audio);
    let mut priority_set = false;

    move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
        promote_to_realtime(callback_priority, rt_audio, &mut priority_set);
        process_int_callback(
            data,
            &mixer,
            &source_rx,
            num_channels,
            &mut temp_buffer,
            CallbackInstruments {
                profiler: &mut profiler,
                health: &health,
            },
        );
    }
}

#[cfg(test)]
pub(super) mod test {
    use crate::audio::health::{LIVENESS_WINDOW, SIGNAL_WINDOW};

    use super::super::CondvarNotify;
    use super::*;
    use crate::audio::mixer::AudioMixer;

    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::testutil::mixer::{
        active_source as make_active_source, memory_source as make_test_source,
    };

    /// A mock output stream that stays alive until dropped.
    struct MockOutputStream {
        _alive: Arc<AtomicBool>,
    }

    impl OutputStream for MockOutputStream {}

    impl Drop for MockOutputStream {
        fn drop(&mut self) {
            self._alive.store(false, Ordering::Relaxed);
        }
    }

    /// A mock factory that succeeds, creating a MockOutputStream.
    pub(in crate::audio::cpal) struct MockOutputStreamFactory {
        alive: Arc<AtomicBool>,
    }

    impl MockOutputStreamFactory {
        pub(in crate::audio::cpal) fn new() -> (Self, Arc<AtomicBool>) {
            let alive = Arc::new(AtomicBool::new(false));
            (
                Self {
                    alive: alive.clone(),
                },
                alive,
            )
        }
    }

    /// `buffer_size` is ignored once `stream_buffer_size` is set, so advice
    /// to raise it is advice to change nothing.
    #[test]
    fn underrun_advice_names_the_setting_in_force() {
        assert!(
            PeriodSetting::BufferSize
                .advice()
                .starts_with("raise audio.buffer_size")
        );
        for setting in [PeriodSetting::Fixed, PeriodSetting::BackendDefault] {
            let advice = setting.advice();
            assert!(advice.contains("audio.stream_buffer_size"), "{advice}");
            assert!(!advice.starts_with("raise audio.buffer_size"), "{advice}");
        }
        assert!(
            PeriodSetting::MinFallback
                .advice()
                .contains("fell back to audio.buffer_size")
        );
    }

    /// What every mock factory describes itself as.
    fn mock_description() -> OutputDescription {
        OutputDescription {
            device: "mock".to_string(),
            period_frames: Some(512),
            sample_rate: 44100,
            period_setting: PeriodSetting::BufferSize,
        }
    }

    impl OutputStreamFactory for MockOutputStreamFactory {
        fn describe(&self) -> OutputDescription {
            mock_description()
        }

        fn build_stream(
            &self,
            _mixer: AudioMixer,
            _source_rx: crossbeam_channel::Receiver<PreparedSource>,
            _num_channels: u16,
            _error_notify: CondvarNotify,
            _health: Arc<OutputHealth>,
        ) -> Result<Box<dyn OutputStream>, Box<dyn Error>> {
            self.alive.store(true, Ordering::Relaxed);
            Ok(Box::new(MockOutputStream {
                _alive: self.alive.clone(),
            }))
        }
    }

    /// A factory that always fails to build a stream.
    pub(in crate::audio::cpal) struct FailingOutputStreamFactory;

    impl OutputStreamFactory for FailingOutputStreamFactory {
        fn describe(&self) -> OutputDescription {
            mock_description()
        }

        fn build_stream(
            &self,
            _mixer: AudioMixer,
            _source_rx: crossbeam_channel::Receiver<PreparedSource>,
            _num_channels: u16,
            _error_notify: CondvarNotify,
            _health: Arc<OutputHealth>,
        ) -> Result<Box<dyn OutputStream>, Box<dyn Error>> {
            Err("mock build failure".into())
        }
    }

    /// Shared state for ErrorCapturingFactory so tests can trigger error recovery
    /// after the factory has been moved into the output thread.
    struct ErrorCapturingState {
        alive: Arc<AtomicBool>,
        /// Builds attempted, counted once each is done: a stream built is
        /// counted once its error notify is captured, so a fault triggered
        /// after the count has risen reaches that stream, not the one before.
        builds: parking_lot::Mutex<u32>,
        /// Notified on each count.
        built: parking_lot::Condvar,
        captured_error_notify: parking_lot::Mutex<Option<CondvarNotify>>,
        /// Number of upcoming builds that should fail, simulating a device that is
        /// mid-re-enumeration and not yet openable.
        fail_next: std::sync::atomic::AtomicU32,
    }

    /// A factory that captures the error_notify so tests can trigger stream error recovery.
    pub(in crate::audio::cpal) struct ErrorCapturingFactory {
        state: Arc<ErrorCapturingState>,
    }

    /// Handle returned to test code for inspecting and controlling the factory.
    pub(in crate::audio::cpal) struct ErrorCapturingHandle {
        state: Arc<ErrorCapturingState>,
    }

    impl ErrorCapturingHandle {
        pub(in crate::audio::cpal) fn trigger_error(&self) {
            if let Some(notify) = self.state.captured_error_notify.lock().as_ref() {
                let (mutex, condvar) = &**notify;
                let mut guard = mutex.lock();
                *guard = true;
                condvar.notify_one();
            }
        }

        pub(in crate::audio::cpal) fn build_count(&self) -> u32 {
            *self.state.builds.lock()
        }

        /// Waits for the build count to reach `count`. Bounded only as a
        /// guard against a test hanging: a build takes no time.
        pub(in crate::audio::cpal) fn wait_for_builds(&self, count: u32) {
            let mut builds = self.state.builds.lock();
            let deadline = std::time::Instant::now() + crate::testutil::PATIENCE;
            while *builds < count {
                assert!(
                    !self
                        .state
                        .built
                        .wait_until(&mut builds, deadline)
                        .timed_out(),
                    "{} builds, never {count}",
                    *builds
                );
            }
        }

        pub(in crate::audio::cpal) fn is_alive(&self) -> bool {
            self.state.alive.load(Ordering::Relaxed)
        }

        /// Make the next `n` build attempts fail, as a USB device would while it is
        /// re-enumerating after a power cycle.
        pub(in crate::audio::cpal) fn fail_next_builds(&self, n: u32) {
            self.state.fail_next.store(n, Ordering::Relaxed);
        }
    }

    impl ErrorCapturingFactory {
        pub(in crate::audio::cpal) fn new() -> (Self, ErrorCapturingHandle) {
            let state = Arc::new(ErrorCapturingState {
                alive: Arc::new(AtomicBool::new(false)),
                builds: parking_lot::Mutex::new(0),
                built: parking_lot::Condvar::new(),
                captured_error_notify: parking_lot::Mutex::new(None),
                fail_next: std::sync::atomic::AtomicU32::new(0),
            });
            let handle = ErrorCapturingHandle {
                state: state.clone(),
            };
            (Self { state }, handle)
        }
    }

    impl OutputStreamFactory for ErrorCapturingFactory {
        fn describe(&self) -> OutputDescription {
            mock_description()
        }

        fn build_stream(
            &self,
            _mixer: AudioMixer,
            _source_rx: crossbeam_channel::Receiver<PreparedSource>,
            _num_channels: u16,
            error_notify: CondvarNotify,
            _health: Arc<OutputHealth>,
        ) -> Result<Box<dyn OutputStream>, Box<dyn Error>> {
            let built = if self
                .state
                .fail_next
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                .is_ok()
            {
                Err("device is not available".into())
            } else {
                *self.state.captured_error_notify.lock() = Some(error_notify);
                self.state.alive.store(true, Ordering::Relaxed);
                Ok(Box::new(MockOutputStream {
                    _alive: self.state.alive.clone(),
                }) as Box<dyn OutputStream>)
            };
            *self.state.builds.lock() += 1;
            self.state.built.notify_all();
            built
        }
    }

    mod process_callbacks {
        use super::*;

        fn setup(channels: u16) -> (AudioMixer, crossbeam_channel::Receiver<PreparedSource>) {
            let (tx, rx) = crossbeam_channel::bounded(64);
            let mixer = AudioMixer::new(channels, 44100);

            // Pre-load a source with known data via the channel.
            let mut track_mappings = HashMap::new();
            track_mappings.insert("ch0".to_string(), vec![1]);
            if channels > 1 {
                track_mappings.insert("ch1".to_string(), vec![2]);
            }

            let labels: Vec<Vec<String>> =
                (0..channels).map(|i| vec![format!("ch{}", i)]).collect();
            // 4 frames of data per channel.
            let samples: Vec<f32> = (0..4 * channels as usize)
                .map(|i| (i + 1) as f32 * 0.1)
                .collect();
            let mut source =
                make_active_source(make_test_source(samples, channels, labels), track_mappings);
            mixer.prepare_source(&mut source);
            tx.send(std::sync::Arc::new(parking_lot::Mutex::new(source)))
                .unwrap();

            (mixer, rx)
        }

        /// Bundles a throwaway profiler and health recorder for a test callback.
        fn instruments<'a>(
            profiler: &'a mut CallbackProfiler,
            health: &'a OutputHealth,
        ) -> CallbackInstruments<'a> {
            CallbackInstruments { profiler, health }
        }

        #[test]
        fn f32_callback_mixes_into_buffer() {
            let (mixer, rx) = setup(2);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut output = vec![0.0f32; 8]; // 4 frames * 2 channels

            process_f32_callback(
                &mut output,
                &mixer,
                &rx,
                2,
                instruments(&mut profiler, &health),
            );

            // Source should have been drained from channel and mixed in.
            assert!(rx.try_recv().is_err(), "channel should be empty");
            // At least some non-zero samples should be present.
            assert!(
                output.iter().any(|&s| s != 0.0),
                "output should contain mixed audio"
            );
        }

        /// Through the real mixing path: playing audio must register as signal, and
        /// an idle device must not. This is the distinction that lets "mtrack is
        /// silent" be told apart from "the device is silent".
        #[test]
        fn f32_callback_records_signal_in_health() {
            let (mixer, rx) = setup(2);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut output = vec![0.0f32; 8];

            process_f32_callback(
                &mut output,
                &mixer,
                &rx,
                2,
                instruments(&mut profiler, &health),
            );

            let snap = health.snapshot();
            assert_eq!(snap.callbacks, 1);
            assert!(snap.callback_alive(LIVENESS_WINDOW));
            assert!(snap.writing_signal(SIGNAL_WINDOW));
        }

        /// An open device with nothing playing is alive but not signalling. Silence
        /// here is correct, not a fault — which is why the health snapshot reports
        /// facts and leaves the verdict to a caller that knows the playback state.
        #[test]
        fn f32_callback_idle_is_alive_but_silent() {
            let (_tx, rx) = crossbeam_channel::bounded::<PreparedSource>(64);
            let mixer = AudioMixer::new(2, 44100);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut output = vec![1.0f32; 8];

            process_f32_callback(
                &mut output,
                &mixer,
                &rx,
                2,
                instruments(&mut profiler, &health),
            );

            let snap = health.snapshot();
            assert!(snap.callback_alive(LIVENESS_WINDOW));
            assert!(
                !snap.writing_signal(SIGNAL_WINDOW),
                "an idle device writes silence and must not report signal"
            );
        }

        /// The integer path tests the f32 buffer before conversion, so the silence
        /// floor means the same thing regardless of bit depth.
        #[test]
        fn int_callback_records_signal_in_health() {
            let (mixer, rx) = setup(2);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut temp = vec![0.0f32; 4096];
            let mut output = vec![0i16; 8];

            process_int_callback(
                &mut output,
                &mixer,
                &rx,
                2,
                &mut temp,
                instruments(&mut profiler, &health),
            );

            let snap = health.snapshot();
            assert_eq!(snap.callbacks, 1);
            assert!(snap.writing_signal(SIGNAL_WINDOW));
        }

        #[test]
        fn f32_callback_produces_silence_with_no_sources() {
            let (_tx, rx) = crossbeam_channel::bounded::<PreparedSource>(64);
            let mixer = AudioMixer::new(2, 44100);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut output = vec![1.0f32; 8];

            process_f32_callback(
                &mut output,
                &mixer,
                &rx,
                2,
                instruments(&mut profiler, &health),
            );

            assert!(output.iter().all(|&s| s == 0.0), "output should be silence");
        }

        #[test]
        fn int_callback_converts_to_i16() {
            let (mixer, rx) = setup(1);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut temp_buffer = vec![0.0f32; 4];
            let mut output = vec![0i16; 4];

            process_int_callback(
                &mut output,
                &mixer,
                &rx,
                1,
                &mut temp_buffer,
                instruments(&mut profiler, &health),
            );

            assert!(rx.try_recv().is_err(), "channel should be empty");
            assert!(
                output.iter().any(|&s| s != 0),
                "output should contain converted audio"
            );
        }

        #[test]
        fn int_callback_converts_to_i32() {
            let (mixer, rx) = setup(1);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut temp_buffer = vec![0.0f32; 4];
            let mut output = vec![0i32; 4];

            process_int_callback(
                &mut output,
                &mixer,
                &rx,
                1,
                &mut temp_buffer,
                instruments(&mut profiler, &health),
            );

            assert!(rx.try_recv().is_err(), "channel should be empty");
            assert!(
                output.iter().any(|&s| s != 0),
                "output should contain converted audio"
            );
        }

        #[test]
        fn int_callback_clamps_to_temp_buffer_size() {
            let (mixer, rx) = setup(1);
            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            // temp_buffer smaller than output — extra samples should be zeroed.
            let mut temp_buffer = vec![0.0f32; 2];
            let mut output = vec![99i16; 4];

            process_int_callback(
                &mut output,
                &mixer,
                &rx,
                1,
                &mut temp_buffer,
                instruments(&mut profiler, &health),
            );

            // The last 2 samples should be zeroed since they exceed the temp buffer.
            assert_eq!(output[2], 0);
            assert_eq!(output[3], 0);
        }

        #[test]
        fn f32_callback_drains_multiple_sources() {
            let (tx, rx) = crossbeam_channel::bounded(64);
            let mixer = AudioMixer::new(1, 44100);

            // Send two sources.
            for _ in 0..2 {
                let mut mappings = HashMap::new();
                mappings.insert("ch0".to_string(), vec![1]);
                let mut source = make_active_source(
                    make_test_source(vec![0.5; 4], 1, vec![vec!["ch0".to_string()]]),
                    mappings,
                );
                mixer.prepare_source(&mut source);
                tx.send(std::sync::Arc::new(parking_lot::Mutex::new(source)))
                    .unwrap();
            }

            let (mut profiler, health) = (CallbackProfiler::new(false), OutputHealth::new());
            let mut output = vec![0.0f32; 4];

            process_f32_callback(
                &mut output,
                &mixer,
                &rx,
                1,
                instruments(&mut profiler, &health),
            );

            assert!(rx.try_recv().is_err(), "both sources should be drained");
            // Two sources each contributing 0.5 should sum to ~1.0.
            assert!(output[0] > 0.5, "output should be sum of both sources");
        }
    }
}
