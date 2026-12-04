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

//! Offline analysis of click track audio to extract a beat grid.
//!
//! Detects onsets (clicks) in the audio and classifies them as accented
//! (measure boundaries) or normal beats. The result is a [`BeatGrid`] with
//! absolute beat times and measure boundary indices, suitable for snapping
//! loop points to musically meaningful positions.

use std::path::Path;

use tracing::warn;

use super::sample_source::audio::AudioSampleSource;
use super::sample_source::traits::SampleSource;

// The grid itself lives in `beat_grid` (pure, so the web UI can compile it
// to WebAssembly); it is re-exported here, where analysis produces it.
pub use super::beat_grid::BeatGrid;

// ── Onset detection parameters ───────────────────────────────────────────────

const WINDOW_SIZE: usize = 512;
const HOP_SIZE: usize = 256;
const LOCKOUT_MS: f64 = 30.0;
const THRESHOLD_MULTIPLIER: f32 = 3.0;
const NOISE_ALPHA: f32 = 0.001;
const MIN_THRESHOLD: f32 = 0.001;
const MIN_ONSETS_FOR_ANALYSIS: usize = 4;

/// Where a click starts: its first sample at least this share as loud as
/// its loudest. The energy windows only say which hop a click is in, a hop
/// (5-6ms) of play in each beat time; the samples say where in it the
/// click begins.
const ATTACK_FRACTION: f32 = 0.2;

// ── ZCR window for accent classification ─────────────────────────────────────

const ZCR_WINDOW_MS: f64 = 10.0;

/// How far apart, as a share of the largest value, the two kinds of click
/// have to be for one to be the accent. Clicks that all sound alike still
/// differ a little, by where each onset is caught; split anyway, they would
/// put bar lines wherever that jitter fell.
const MIN_ACCENT_CONTRAST: f32 = 0.15;

/// The beats in a bar of a click with no accent to find bars by: four, as
/// most music is counted.
const UNACCENTED_BEATS_PER_BAR: usize = 4;

// ── Public types ─────────────────────────────────────────────────────────────

/// A detected onset (click) in the audio.
#[derive(Debug, Clone)]
pub struct Onset {
    /// Absolute time in seconds from the start of the file.
    pub time_secs: f64,
    /// Peak amplitude of this onset (0.0–1.0).
    pub amplitude: f32,
}

/// Classifies onsets into "accented" (downbeat) vs "normal".
///
/// Returns a bool vec parallel to the input onsets where `true` = accented.
/// The `samples` parameter provides the full mono audio buffer for analysis.
pub trait AccentClassifier {
    fn classify(&self, onsets: &[Onset], samples: &[f32], sample_rate: u32) -> Vec<bool>;
}

/// Classifies accents by zero-crossing rate. Different click sounds (e.g.,
/// a higher-pitched cowbell vs a lower woodblock) have different ZCR values.
pub struct ZcrClassifier;

/// Classifies accents by amplitude. Louder clicks are considered accented.
pub struct AmplitudeClassifier;

// ── Onset detection ──────────────────────────────────────────────────────────

/// Reads audio from `file`, extracts a single channel, and returns the mono sample buffer.
fn read_mono_samples(file: &Path, file_channel: u16) -> Option<(Vec<f32>, u32)> {
    let mut source = match AudioSampleSource::from_file(file, None, 4096) {
        Ok(s) => s,
        Err(e) => {
            warn!("Failed to open click track {}: {}", file.display(), e);
            return None;
        }
    };

    let sample_rate = source.sample_rate();
    let channel_count = source.channel_count() as usize;
    if channel_count == 0 {
        return None;
    }

    let target_channel = (file_channel as usize).saturating_sub(1);
    if target_channel >= channel_count {
        warn!(
            "file_channel {} exceeds channel count {} for {}",
            file_channel,
            channel_count,
            file.display()
        );
        return None;
    }

    let mut mono = Vec::new();
    let mut buf = vec![0.0_f32; 16384];
    let mut interleaved_idx: usize = 0;

    loop {
        let n = match source.read_samples(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };

        for &sample in &buf[..n] {
            let ch = interleaved_idx % channel_count;
            interleaved_idx += 1;
            if ch == target_channel {
                mono.push(sample);
            }
        }
    }

    if mono.is_empty() {
        return None;
    }

    Some((mono, sample_rate))
}

/// Detects onsets in a mono audio buffer using short-time energy with adaptive
/// noise floor tracking. An onset's time is the click's first sample
/// ([`attack_sample`]), so a click at sample 0 is at 0 and the spacing of
/// clicks is kept to the sample.
pub fn detect_onsets(samples: &[f32], sample_rate: u32) -> Vec<Onset> {
    if samples.len() < WINDOW_SIZE {
        return vec![];
    }

    let lockout_samples = (LOCKOUT_MS / 1000.0 * sample_rate as f64) as usize;
    let mut onsets = Vec::new();
    let mut noise_floor: f32 = 0.0;
    let mut lockout_remaining: usize = 0;
    let mut in_onset = false;
    let mut onset_peak: f32 = 0.0;
    let mut onset_first_window: usize = 0;
    let mut onset_peak_window: usize = 0;

    let mut pos = 0;
    while pos + WINDOW_SIZE <= samples.len() {
        // Compute short-time energy for this window.
        let window = &samples[pos..pos + WINDOW_SIZE];
        let energy: f32 = window.iter().map(|s| s * s).sum::<f32>() / WINDOW_SIZE as f32;
        let rms = energy.sqrt();

        if lockout_remaining > 0 {
            lockout_remaining = lockout_remaining.saturating_sub(HOP_SIZE);
            pos += HOP_SIZE;
            continue;
        }

        let threshold = (noise_floor * THRESHOLD_MULTIPLIER).max(MIN_THRESHOLD);

        if rms > threshold {
            if !in_onset {
                in_onset = true;
                onset_peak = rms;
                onset_first_window = pos;
                onset_peak_window = pos;
            } else if rms > onset_peak {
                onset_peak = rms;
                onset_peak_window = pos;
            }
        } else if in_onset {
            // End of onset — record it.
            onsets.push(Onset {
                time_secs: attack_sample(samples, onset_first_window, onset_peak_window) as f64
                    / sample_rate as f64,
                amplitude: onset_peak,
            });
            in_onset = false;
            lockout_remaining = lockout_samples;
        }

        // Update noise floor only when below threshold (quiet regions).
        if rms < threshold {
            noise_floor = noise_floor * (1.0 - NOISE_ALPHA) + rms * NOISE_ALPHA;
        }

        pos += HOP_SIZE;
    }

    // If we ended mid-onset, capture it.
    if in_onset {
        onsets.push(Onset {
            time_secs: attack_sample(samples, onset_first_window, onset_peak_window) as f64
                / sample_rate as f64,
            amplitude: onset_peak,
        });
    }

    onsets
}

/// The sample a click starts on, given the starts of the first window loud
/// enough to be it and of its loudest. The window a hop before the first
/// was quiet, so the click starts after that one's start: the first sample
/// from there that reaches [`ATTACK_FRACTION`] of the loudest up to the end
/// of the loudest window. Measured against the loudest, a little noise
/// that crossed the threshold just ahead of the click is not taken for it.
fn attack_sample(samples: &[f32], first_window: usize, peak_window: usize) -> usize {
    let start = first_window.saturating_sub(HOP_SIZE);
    let end = (peak_window + WINDOW_SIZE).min(samples.len());
    let span = &samples[start..end];
    let loudest = span.iter().fold(0.0_f32, |loudest, s| loudest.max(s.abs()));
    span.iter()
        .position(|s| s.abs() >= loudest * ATTACK_FRACTION)
        .map_or(first_window, |offset| start + offset)
}

// ── Accent classification ────────────────────────────────────────────────────

/// The zero-crossing rate of the `len` samples from `start`.
fn compute_zcr(samples: &[f32], start: usize, len: usize) -> f32 {
    let start = start.min(samples.len());
    let end = (start + len).min(samples.len());
    let window = &samples[start..end];

    if window.len() < 2 {
        return 0.0;
    }

    let crossings = window
        .windows(2)
        .filter(|w| (w[0] >= 0.0) != (w[1] >= 0.0))
        .count();

    crossings as f32 / (window.len() - 1) as f32
}

/// Finds the optimal threshold to split values into two classes by finding
/// the largest gap in sorted values.
fn split_threshold(values: &[f32]) -> f32 {
    if values.len() < 2 {
        return values.first().cloned().unwrap_or(0.0);
    }

    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let mut best_gap = 0.0_f32;
    let mut best_threshold = sorted[0];

    for w in sorted.windows(2) {
        let gap = w[1] - w[0];
        if gap > best_gap {
            best_gap = gap;
            best_threshold = (w[0] + w[1]) / 2.0;
        }
    }

    best_threshold
}

impl AccentClassifier for ZcrClassifier {
    fn classify(&self, onsets: &[Onset], samples: &[f32], sample_rate: u32) -> Vec<bool> {
        if onsets.is_empty() {
            return vec![];
        }

        // From each click's start, so every click is measured over the
        // same part of itself: a window reaching back into the silence
        // before a click counts fewer crossings, by however far it reaches.
        let window = ((ZCR_WINDOW_MS / 1000.0) * sample_rate as f64) as usize;

        let zcr_values: Vec<f32> = onsets
            .iter()
            .map(|onset| {
                let start = (onset.time_secs * sample_rate as f64).round() as usize;
                compute_zcr(samples, start, window)
            })
            .collect();

        minority(&zcr_values)
    }
}

impl AccentClassifier for AmplitudeClassifier {
    fn classify(&self, onsets: &[Onset], _samples: &[f32], _sample_rate: u32) -> Vec<bool> {
        if onsets.is_empty() {
            return vec![];
        }

        let amplitudes: Vec<f32> = onsets.iter().map(|o| o.amplitude).collect();
        minority(&amplitudes)
    }
}

/// Which of `values` (one a click) are the accent: split in two at the
/// widest gap, the smaller side, since downbeats are the fewer. None when
/// that gap is narrower than [`MIN_ACCENT_CONTRAST`]: the clicks are all of
/// one kind.
fn minority(values: &[f32]) -> Vec<bool> {
    let threshold = split_threshold(values);
    let above_count = values.iter().filter(|&&v| v >= threshold).count();
    let below_count = values.len() - above_count;
    let below_max = values
        .iter()
        .copied()
        .filter(|&v| v < threshold)
        .fold(f32::MIN, f32::max);
    let above_min = values
        .iter()
        .copied()
        .filter(|&v| v >= threshold)
        .fold(f32::MAX, f32::min);
    let largest = values.iter().copied().fold(0.0_f32, f32::max);
    if below_count == 0 || above_min - below_max < MIN_ACCENT_CONTRAST * largest {
        return vec![false; values.len()];
    }
    let accent_is_above = above_count <= below_count;
    values
        .iter()
        .map(|&v| {
            if accent_is_above {
                v >= threshold
            } else {
                v < threshold
            }
        })
        .collect()
}

// ── Main entry point ─────────────────────────────────────────────────────────

/// Analyzes a click track audio file and returns a beat grid.
///
/// The `classifier` determines how accented (downbeat) clicks are distinguished
/// from normal beats. Pass `&ZcrClassifier` for timbral classification or
/// `&AmplitudeClassifier` for volume-based classification.
pub fn analyze_click_track(
    file: &Path,
    file_channel: u16,
    classifier: &dyn AccentClassifier,
) -> Option<BeatGrid> {
    let (samples, sample_rate) = read_mono_samples(file, file_channel)?;
    let onsets = detect_onsets(&samples, sample_rate);

    if onsets.len() < MIN_ONSETS_FOR_ANALYSIS {
        warn!(
            "Click track {} has only {} onsets, need at least {}",
            file.display(),
            onsets.len(),
            MIN_ONSETS_FOR_ANALYSIS
        );
        return None;
    }

    let accents = classifier.classify(&onsets, &samples, sample_rate);

    let beats: Vec<f64> = onsets.iter().map(|o| o.time_secs).collect();
    let mut measure_starts: Vec<usize> = accents
        .iter()
        .enumerate()
        .filter(|&(_, &a)| a)
        .map(|(i, _)| i)
        .collect();
    // With no downbeats to hear, bars of four from its first click: so the
    // song still has bars to place its sections and `@bar/beat` cues by.
    if measure_starts.len() < 2 {
        measure_starts = (0..beats.len()).step_by(UNACCENTED_BEATS_PER_BAR).collect();
    }

    let mut grid = BeatGrid {
        beats,
        measure_starts,
    };

    // Refine beat positions to remove onset detection jitter
    refine_beat_grid(&mut grid);

    Some(grid)
}

/// Convenience wrapper that uses `ZcrClassifier` as the default accent classifier.
pub fn analyze_click_track_default(file: &Path, file_channel: u16) -> Option<BeatGrid> {
    analyze_click_track(file, file_channel, &ZcrClassifier)
}

/// Refine beat positions by snapping beats in stable tempo sections to an
/// ideal grid. This removes onset jitter (a recorded click's attack, noise) which
/// can cause BPM miscalculations at section boundaries.
///
/// Only beats within stable sections (where consecutive intervals are within
/// `band_bpm` of each other) are adjusted. Beats in ramps/transitions are
/// left at their detected positions.
pub fn refine_beat_grid(grid: &mut BeatGrid) {
    if grid.beats.len() < 2 {
        return;
    }

    // Configuration
    let band_bpm = 4.0; // max BPM deviation within a stable section
    let min_stable = 8; // minimum beats to form a stable section
    let max_snap_secs = 0.015; // don't move a beat more than 15ms

    // Compute instantaneous BPM at each beat
    let mut bpms: Vec<f64> = grid
        .beats
        .windows(2)
        .map(|w| {
            let interval = w[1] - w[0];
            if interval > 0.0 { 60.0 / interval } else { 0.0 }
        })
        .collect();
    if let Some(&last) = bpms.last() {
        bpms.push(last);
    }

    // Find stable sections using fixed-mean approach
    let mut sections: Vec<(usize, usize, f64)> = Vec::new(); // (start, end_exclusive, mean_bpm)
    let mut pos = 0;
    while pos < bpms.len() {
        let seed_end = (pos + min_stable).min(bpms.len());
        if seed_end > bpms.len() || seed_end - pos < min_stable {
            break;
        }
        let seed_bpms = &bpms[pos..seed_end];
        let seed_mean = seed_bpms.iter().sum::<f64>() / seed_bpms.len() as f64;
        let max_dev = seed_bpms
            .iter()
            .map(|b| (b - seed_mean).abs())
            .fold(0.0f64, f64::max);
        if max_dev > band_bpm {
            pos += 1;
            continue;
        }

        // Extend using fixed mean
        let mut end = seed_end;
        while end < bpms.len() {
            if (bpms[end] - seed_mean).abs() > band_bpm {
                break;
            }
            end += 1;
        }

        if end - pos >= min_stable {
            // Recompute mean from the full section for precision
            let mean = bpms[pos..end].iter().sum::<f64>() / (end - pos) as f64;
            sections.push((pos, end, mean));
            pos = end;
        } else {
            pos += 1;
        }
    }

    // Snap beats within each stable section to the ideal grid.
    // Anchor from a few beats into the section (not the very first beat,
    // which may be at the boundary and jittery). Snap both forward and
    // backward from the anchor.
    for &(start, end, mean_bpm) in &sections {
        let ideal_interval = 60.0 / mean_bpm;
        let section_len = end - start;

        // Anchor a few beats in (or at the midpoint for short sections)
        let anchor_offset = min_stable.min(section_len / 2).max(1);
        let anchor_idx = start + anchor_offset;
        let anchor_time = grid.beats[anchor_idx];

        // Snap forward from anchor
        for i in (anchor_idx + 1)..end.min(grid.beats.len()) {
            let beats_from_anchor = (i - anchor_idx) as f64;
            let ideal_time = anchor_time + beats_from_anchor * ideal_interval;
            if (ideal_time - grid.beats[i]).abs() <= max_snap_secs {
                grid.beats[i] = ideal_time;
            }
        }

        // Snap backward from anchor (including the first beat)
        for i in (start..anchor_idx).rev() {
            let beats_from_anchor = (anchor_idx - i) as f64;
            let ideal_time = anchor_time - beats_from_anchor * ideal_interval;
            if (ideal_time - grid.beats[i]).abs() <= max_snap_secs {
                grid.beats[i] = ideal_time;
            }
        }
    }
}

// ── Tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SAMPLE_RATE: u32 = 44100;

    /// Generates a mono click track with impulses at the given BPM.
    /// `accented_every` controls accent pattern (e.g., 4 = accent every 4 beats).
    /// Accented clicks use a higher frequency burst, normal clicks use lower.
    fn generate_click_track(
        bpm: f64,
        duration_secs: f64,
        accented_every: u32,
        sample_rate: u32,
    ) -> Vec<f32> {
        // A 5ms burst: accented ~4kHz and louder, normal ~1kHz.
        generate_clicks(
            bpm,
            duration_secs,
            accented_every,
            sample_rate,
            |accented, t| {
                (t < 0.005).then(|| {
                    let (freq, amplitude) = if accented {
                        (4000.0, 0.9)
                    } else {
                        (1000.0, 0.7)
                    };
                    (2.0 * std::f64::consts::PI * freq * t).sin() * amplitude
                })
            },
        )
    }

    /// A click track of 30ms bursts that ring down, every click as loud,
    /// the accent told only by its pitch: 1500Hz against 1000Hz.
    fn generate_ringing_click_track(
        bpm: f64,
        duration_secs: f64,
        accented_every: u32,
        sample_rate: u32,
    ) -> Vec<f32> {
        generate_clicks(
            bpm,
            duration_secs,
            accented_every,
            sample_rate,
            |accented, t| {
                (t < 0.03).then(|| {
                    let freq = if accented { 1500.0 } else { 1000.0 };
                    (2.0 * std::f64::consts::PI * freq * t).sin() * 0.8 * (1.0 - t / 0.03)
                })
            },
        )
    }

    /// Clicks `bpm` times a minute from sample 0, each at the sample its
    /// time falls in (so the spacing is not a whole number of samples),
    /// every `accented_every`th accented. `click` is the click's waveform
    /// at `t` seconds into it, `None` once it has ended.
    fn generate_clicks(
        bpm: f64,
        duration_secs: f64,
        accented_every: u32,
        sample_rate: u32,
        click: impl Fn(bool, f64) -> Option<f64>,
    ) -> Vec<f32> {
        let total_samples = (duration_secs * sample_rate as f64) as usize;
        let mut samples = vec![0.0_f32; total_samples];
        let beat_interval = 60.0 / bpm;
        let mut beat = 0u32;
        loop {
            let start = (beat as f64 * beat_interval * sample_rate as f64) as usize;
            if start >= total_samples {
                break;
            }
            let accented = beat.is_multiple_of(accented_every);
            for (i, sample) in samples[start..].iter_mut().enumerate() {
                match click(accented, i as f64 / sample_rate as f64) {
                    Some(value) => *sample = value as f32,
                    None => break,
                }
            }
            beat += 1;
        }
        samples
    }

    #[test]
    fn detect_onsets_silence() {
        let samples = vec![0.0_f32; TEST_SAMPLE_RATE as usize * 2];
        let onsets = detect_onsets(&samples, TEST_SAMPLE_RATE);
        assert!(onsets.is_empty());
    }

    #[test]
    fn detect_onsets_regular() {
        let samples = generate_click_track(120.0, 5.0, 4, TEST_SAMPLE_RATE);
        let onsets = detect_onsets(&samples, TEST_SAMPLE_RATE);

        // 120 BPM for 5 seconds = 10 beats.
        assert!(
            onsets.len() >= 8 && onsets.len() <= 12,
            "Expected ~10 onsets, got {}",
            onsets.len()
        );

        // Check timing: inter-onset intervals should be ~0.5s (120 BPM).
        for w in onsets.windows(2) {
            let ioi = w[1].time_secs - w[0].time_secs;
            assert!(
                (ioi - 0.5).abs() < 0.05,
                "IOI should be ~0.5s, got {:.3}",
                ioi
            );
        }
    }

    /// An onset is at its click's first sample, wherever the click falls
    /// among the energy windows, not at a window's middle.
    #[test]
    fn an_onset_is_at_its_click_s_first_sample() {
        let sample_rate = 48000;
        let samples = generate_click_track(97.5, 5.0, 4, sample_rate);
        let onsets = detect_onsets(&samples, sample_rate);
        assert_eq!(onsets.len(), 9, "{onsets:?}");
        for (beat, onset) in onsets.iter().enumerate() {
            let click = (beat as f64 * 60.0 / 97.5 * sample_rate as f64) as usize;
            let found = onset.time_secs * sample_rate as f64;
            assert!(
                (found - click as f64).abs() <= 2.0,
                "click {beat} at sample {click}, found at {found}"
            );
        }
    }

    /// A little noise loud enough to open an onset just ahead of a click is
    /// not taken for the click's start.
    #[test]
    fn noise_just_ahead_of_a_click_is_not_its_start() {
        let sample_rate = 44100;
        let mut samples = vec![0.0_f32; sample_rate as usize];
        let click = 10_000;
        for (i, sample) in samples[click - 200..click].iter_mut().enumerate() {
            *sample = if i % 2 == 0 { 0.05 } else { -0.05 };
        }
        for (i, sample) in samples[click..click + 1000].iter_mut().enumerate() {
            *sample = ((2.0 * std::f64::consts::PI * 1000.0 * i as f64 / sample_rate as f64).sin()
                * 0.8) as f32;
        }
        let onsets = detect_onsets(&samples, sample_rate);
        assert_eq!(onsets.len(), 1, "{onsets:?}");
        let found = onsets[0].time_secs * sample_rate as f64;
        assert!((found - click as f64).abs() <= 2.0, "found at {found}");
    }

    #[test]
    fn detect_onsets_empty_input() {
        let onsets = detect_onsets(&[], TEST_SAMPLE_RATE);
        assert!(onsets.is_empty());
    }

    #[test]
    fn detect_onsets_short_input() {
        let samples = vec![0.0_f32; 100]; // shorter than WINDOW_SIZE
        let onsets = detect_onsets(&samples, TEST_SAMPLE_RATE);
        assert!(onsets.is_empty());
    }

    #[test]
    fn zcr_classifier_separates_frequencies() {
        let samples = generate_click_track(120.0, 5.0, 4, TEST_SAMPLE_RATE);
        let onsets = detect_onsets(&samples, TEST_SAMPLE_RATE);

        let classifier = ZcrClassifier;
        let accents = classifier.classify(&onsets, &samples, TEST_SAMPLE_RATE);

        assert_eq!(accents.len(), onsets.len());

        let accent_count = accents.iter().filter(|&&a| a).count();
        assert!(
            accent_count > 0 && accent_count < accents.len(),
            "Should have mix of accented ({}) and normal ({})",
            accent_count,
            accents.len() - accent_count
        );
    }

    #[test]
    fn amplitude_classifier_separates_volumes() {
        let samples = generate_click_track(120.0, 5.0, 4, TEST_SAMPLE_RATE);
        let onsets = detect_onsets(&samples, TEST_SAMPLE_RATE);

        let classifier = AmplitudeClassifier;
        let accents = classifier.classify(&onsets, &samples, TEST_SAMPLE_RATE);

        assert_eq!(accents.len(), onsets.len());

        let accent_count = accents.iter().filter(|&&a| a).count();
        assert!(
            accent_count > 0 && accent_count < accents.len(),
            "Should have mix of accented ({}) and normal ({})",
            accent_count,
            accents.len() - accent_count
        );
    }

    #[test]
    fn custom_classifier_works() {
        struct AlternatingClassifier;
        impl AccentClassifier for AlternatingClassifier {
            fn classify(&self, onsets: &[Onset], _samples: &[f32], _sample_rate: u32) -> Vec<bool> {
                onsets.iter().enumerate().map(|(i, _)| i % 3 == 0).collect()
            }
        }

        let onsets: Vec<Onset> = (0..9)
            .map(|i| Onset {
                time_secs: i as f64 * 0.5,
                amplitude: 0.8,
            })
            .collect();

        let classifier = AlternatingClassifier;
        let accents = classifier.classify(&onsets, &[], 44100);

        assert_eq!(
            accents,
            vec![true, false, false, true, false, false, true, false, false]
        );
    }

    #[test]
    fn beat_grid_4_4() {
        let samples = generate_click_track(120.0, 10.0, 4, TEST_SAMPLE_RATE);
        let onsets = detect_onsets(&samples, TEST_SAMPLE_RATE);

        let classifier = ZcrClassifier;
        let accents = classifier.classify(&onsets, &samples, TEST_SAMPLE_RATE);

        let beats: Vec<f64> = onsets.iter().map(|o| o.time_secs).collect();
        let measure_starts: Vec<usize> = accents
            .iter()
            .enumerate()
            .filter(|&(_, &a)| a)
            .map(|(i, _)| i)
            .collect();

        let grid = BeatGrid {
            beats,
            measure_starts,
        };

        // Should have ~20 beats (120 BPM * 10s / 60).
        assert!(
            grid.beat_count() >= 18 && grid.beat_count() <= 22,
            "Expected ~20 beats, got {}",
            grid.beat_count()
        );

        // Measure starts should be every 4 beats.
        assert!(
            grid.measure_starts.len() >= 4,
            "Expected at least 4 measure starts, got {}",
            grid.measure_starts.len()
        );

        // Beats between consecutive measure starts should be ~4.
        for w in grid.measure_starts.windows(2) {
            let gap = w[1] - w[0];
            assert_eq!(gap, 4, "Expected 4 beats per measure, got {}", gap);
        }
    }

    #[test]
    fn beat_grid_3_pattern() {
        let samples = generate_click_track(120.0, 10.0, 3, TEST_SAMPLE_RATE);
        let onsets = detect_onsets(&samples, TEST_SAMPLE_RATE);

        let classifier = ZcrClassifier;
        let accents = classifier.classify(&onsets, &samples, TEST_SAMPLE_RATE);

        let measure_starts: Vec<usize> = accents
            .iter()
            .enumerate()
            .filter(|&(_, &a)| a)
            .map(|(i, _)| i)
            .collect();

        // Beats between consecutive measure starts should be ~3.
        for w in measure_starts.windows(2) {
            let gap = w[1] - w[0];
            assert_eq!(gap, 3, "Expected 3 beats per measure, got {}", gap);
        }
    }

    #[test]
    fn beat_grid_measure_time_range() {
        let grid = BeatGrid {
            beats: vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5],
            measure_starts: vec![0, 4],
        };

        assert_eq!(grid.measure_count(), 1);

        let (start, end) = grid.measure_time_range(0).unwrap();
        assert!((start - 0.0).abs() < f64::EPSILON);
        assert!((end - 2.0).abs() < f64::EPSILON);

        // Out of range.
        assert!(grid.measure_time_range(2).is_none());
    }

    #[test]
    fn beat_grid_beat_time() {
        let grid = BeatGrid {
            beats: vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5],
            measure_starts: vec![0, 4],
        };

        // Whole beats land on grid entries.
        assert_eq!(grid.beat_time(0, 1.0), Some(0.0));
        assert_eq!(grid.beat_time(0, 3.0), Some(1.0));
        assert_eq!(grid.beat_time(1, 1.0), Some(2.0));
        // Fractional beats interpolate linearly.
        assert_eq!(grid.beat_time(0, 4.5), Some(1.75));
        // The final grid beat is addressable; past it is not.
        assert_eq!(grid.beat_time(1, 4.0), Some(3.5));
        assert!(grid.beat_time(1, 4.5).is_none());
        // A beat stays inside its measure: beat 5 of a four-beat measure is
        // the next measure's downbeat, not a position in this one.
        assert!(grid.beat_time(0, 5.0).is_none());
        assert!(grid.beat_time(0, 6.5).is_none());
        // Invalid inputs.
        assert!(grid.beat_time(0, 0.5).is_none());
        assert!(grid.beat_time(2, 1.0).is_none());
        assert!(grid.beat_time(0, f64::NAN).is_none());
    }

    #[test]
    fn beat_grid_beats_in_measure() {
        let grid = BeatGrid {
            beats: vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0],
            measure_starts: vec![0, 4],
        };

        assert_eq!(grid.beats_in_measure(0), Some(4));
        // The last measure runs to the end of the grid, however short.
        assert_eq!(grid.beats_in_measure(1), Some(3));
        assert_eq!(grid.beats_in_measure(2), None);
    }

    #[test]
    fn beat_grid_measure_count() {
        let grid = BeatGrid {
            beats: vec![0.0, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5],
            measure_starts: vec![0, 3, 6],
        };

        assert_eq!(grid.measure_count(), 2);
        assert_eq!(grid.beat_count(), 8);
    }

    #[test]
    fn full_analysis_end_to_end() {
        let samples = generate_click_track(120.0, 10.0, 4, TEST_SAMPLE_RATE);

        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("click.wav");

        let samples_i32: Vec<i32> = samples
            .iter()
            .map(|&s| (s * i32::MAX as f32) as i32)
            .collect();
        crate::testutil::write_wav(wav_path.clone(), vec![samples_i32], TEST_SAMPLE_RATE).unwrap();

        let result = analyze_click_track_default(&wav_path, 1);
        assert!(result.is_some(), "Analysis should succeed");

        let grid = result.unwrap();
        assert!(grid.beat_count() >= 18, "Should have at least 18 beats");
        assert!(
            grid.measure_starts.len() >= 4,
            "Should have at least 4 measure starts"
        );

        // Verify measure boundaries are every 4 beats.
        for w in grid.measure_starts.windows(2) {
            assert_eq!(w[1] - w[0], 4);
        }
    }

    #[test]
    fn a_click_with_no_accent_is_read_as_bars_of_four() {
        // Every click alike (`accented_every` 1), and only the first unlike
        // the rest: no downbeats to find, either way.
        for accented_every in [1, u32::MAX] {
            let samples = generate_click_track(120.0, 10.0, accented_every, TEST_SAMPLE_RATE);
            let dir = tempfile::tempdir().unwrap();
            let wav_path = dir.path().join("click.wav");
            let samples_i32: Vec<i32> = samples
                .iter()
                .map(|&s| (s * i32::MAX as f32) as i32)
                .collect();
            crate::testutil::write_wav(wav_path.clone(), vec![samples_i32], TEST_SAMPLE_RATE)
                .unwrap();

            let grid = analyze_click_track_default(&wav_path, 1).unwrap();
            assert!(grid.beat_count() >= 18, "{accented_every}: {grid:?}");
            assert_eq!(
                grid.measure_starts,
                (0..grid.beats.len()).step_by(4).collect::<Vec<_>>(),
                "{accented_every}"
            );
            // So a show can be cued in bars on it.
            let map = grid.to_tempo_map().expect("a tempo map");
            let bar_two = map.measure_to_time_with_offset(2, 1.0, 0, 0.0).unwrap();
            assert!(
                (bar_two.as_secs_f64() - grid.beats[4]).abs() < 0.02,
                "{accented_every}: bar 2 at {bar_two:?}, its click at {}",
                grid.beats[4]
            );
        }
    }

    type ClickGenerator = fn(f64, f64, u32, u32) -> Vec<f32>;

    /// The tempo a click track at `bpm` guesses, clicking `bpm` times a
    /// minute from sample 0 at `sample_rate` with an accent every
    /// `accented_every` clicks: as a song made from it is guessed
    /// (`guess_for_song` with no MIDI file reads its click as this does).
    fn guessed_from_click(
        generate: ClickGenerator,
        bpm: f64,
        accented_every: u32,
        sample_rate: u32,
    ) -> crate::config::TempoConfig {
        let samples = generate(bpm, 8.0, accented_every, sample_rate);
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("click.wav");
        let samples_i32: Vec<i32> = samples
            .iter()
            .map(|&s| (s * i32::MAX as f32) as i32)
            .collect();
        crate::testutil::write_wav(wav_path.clone(), vec![samples_i32], sample_rate).unwrap();
        let grid = analyze_click_track_default(&wav_path, 1).expect("a beat grid");
        let (source, guessed) =
            crate::audio::midi_tempo::guess(None, Some(&grid)).expect("a guess");
        assert_eq!(source, crate::audio::midi_tempo::GuessSource::BeatGrid);
        guessed.to_config()
    }

    /// What is wrong with the guess for a steady click (none when it is
    /// right): one tempo in one meter from its first click, no change, the
    /// tempo to within a twentieth of a BPM (so it is not rounded to the
    /// next whole one), and bar 1 within 2ms of the click. Both kinds of
    /// click are tried, at 44.1kHz and 48kHz: a short one whose accent is
    /// higher and louder, and one that rings for 30ms, its accent only
    /// higher.
    fn wrong_steady_guesses(bpm: f64, accented_every: u32, signature: &str) -> Vec<String> {
        let generators: [(&str, ClickGenerator); 2] = [
            ("short", generate_click_track),
            ("ringing", generate_ringing_click_track),
        ];
        let mut wrong = Vec::new();
        for sample_rate in [44100, 48000] {
            for (kind, generate) in generators {
                let config = guessed_from_click(generate, bpm, accented_every, sample_rate);
                let start = config.start.unwrap_or(0.0);
                if config.time_signature != signature
                    || !config.changes.is_empty()
                    || (config.bpm - bpm).abs() > 0.05
                    || start.abs() > 0.002
                {
                    wrong.push(format!(
                        "{kind} click, {bpm} BPM, accent every {accented_every}, \
                         {sample_rate} Hz: {config:?}"
                    ));
                }
            }
        }
        wrong
    }

    #[test]
    fn a_four_four_click_at_120_guesses_four_four_at_120() {
        let wrong = wrong_steady_guesses(120.0, 4, "4/4");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_four_four_click_at_132_guesses_132() {
        let wrong = wrong_steady_guesses(132.0, 4, "4/4");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_four_four_click_at_97_5_guesses_97_5() {
        let wrong = wrong_steady_guesses(97.5, 4, "4/4");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_three_four_click_guesses_three_four() {
        let wrong = wrong_steady_guesses(120.0, 3, "3/4");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A 6/8 click at a quarter note of 120 clicks every eighth, 240 a
    /// minute, an accent every six. The accents alone cannot tell 6/8 from
    /// 6/4 at twice the tempo, and the grid reads its clicks as quarter
    /// notes (`TimeSignature::from_grid_beats`), so it guesses 6/4 at 240:
    /// bars of six clicks, each where the 6/8 bar is.
    #[test]
    fn a_six_eight_click_guesses_bars_of_six_clicks() {
        let wrong = wrong_steady_guesses(240.0, 6, "6/4");
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn analysis_returns_none_for_silence() {
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("silence.wav");

        let samples = vec![0_i32; TEST_SAMPLE_RATE as usize * 5];
        crate::testutil::write_wav(wav_path.clone(), vec![samples], TEST_SAMPLE_RATE).unwrap();

        let result = analyze_click_track_default(&wav_path, 1);
        assert!(
            result.is_none(),
            "Should return None for silent click track"
        );
    }

    #[test]
    fn split_threshold_separates_bimodal() {
        let values: Vec<f32> = vec![0.1, 0.12, 0.11, 0.09, 0.8, 0.85, 0.82, 0.78];
        let threshold = split_threshold(&values);

        for &v in &[0.09_f32, 0.1, 0.11, 0.12] {
            assert!(
                v < threshold,
                "Low value {} should be below threshold {}",
                v,
                threshold
            );
        }
        for &v in &[0.78_f32, 0.8, 0.82, 0.85] {
            assert!(
                v >= threshold,
                "High value {} should be at/above threshold {}",
                v,
                threshold
            );
        }
    }

    #[test]
    fn split_threshold_empty() {
        assert_eq!(split_threshold(&[]), 0.0);
    }

    #[test]
    fn split_threshold_uniform() {
        let values = vec![0.5, 0.5, 0.5];
        let threshold = split_threshold(&values);
        assert!((threshold - 0.5).abs() < 0.1);
    }

    mod from_tempo_map {
        use super::super::BeatGrid;
        use crate::tempo::{
            TempoChange, TempoChangePosition, TempoMap, TempoTransition, TimeSignature,
            TransitionCurve,
        };
        use std::time::Duration;

        fn assert_close(actual: f64, expected: f64, context: &str) {
            assert!(
                (actual - expected).abs() < 1e-6,
                "{context}: expected {expected}, got {actual}"
            );
        }

        #[test]
        fn simple_four_four() {
            // 120 BPM 4/4 for 4 seconds = 8 beats, 2 measures.
            let map = TempoMap::new(Duration::ZERO, 120.0, TimeSignature::new(4, 4), Vec::new());
            let grid = BeatGrid::from_tempo_map(&map, Duration::from_secs(4));
            assert_eq!(grid.beats.len(), 8);
            assert_eq!(grid.measure_starts, vec![0, 4]);
            for (i, beat) in grid.beats.iter().enumerate() {
                assert_close(*beat, i as f64 * 0.5, "beat time");
            }
        }

        #[test]
        fn start_offset_shifts_grid() {
            let map = TempoMap::new(
                Duration::from_secs_f64(0.35),
                120.0,
                TimeSignature::new(4, 4),
                Vec::new(),
            );
            let grid = BeatGrid::from_tempo_map(&map, Duration::from_secs(2));
            assert_close(grid.beats[0], 0.35, "first beat at start offset");
            assert_close(grid.beats[1], 0.85, "second beat");
        }

        #[test]
        fn seven_eight_emits_denominator_notes() {
            // 7/8 at quarter = 120 -> eighth = 0.25s. 7 beats per measure,
            // measures are 1.75s long.
            let map = TempoMap::new(Duration::ZERO, 120.0, TimeSignature::new(7, 8), Vec::new());
            let grid = BeatGrid::from_tempo_map(&map, Duration::from_secs_f64(3.5));
            assert_eq!(grid.beats.len(), 14);
            assert_eq!(grid.measure_starts, vec![0, 7]);
            for (i, beat) in grid.beats.iter().enumerate() {
                assert_close(*beat, i as f64 * 0.25, "eighth-note beat time");
            }
        }

        #[test]
        fn snap_tempo_change() {
            // 4/4: 2 measures at 120 (2s each -> beats every 0.5s), then 60
            // (beats every 1s) from measure 3.
            let map = TempoMap::new(
                Duration::ZERO,
                120.0,
                TimeSignature::new(4, 4),
                vec![TempoChange {
                    position: TempoChangePosition::MeasureBeat(3, 1.0),
                    original_measure_beat: None,
                    bpm: Some(60.0),
                    time_signature: None,
                    transition: TempoTransition::Snap,
                }],
            );
            let grid = BeatGrid::from_tempo_map(&map, Duration::from_secs(8));
            // Measures 1-2: 8 beats over 0..4s; measure 3: beats at 4,5,6,7.
            assert_eq!(grid.beats.len(), 12);
            assert_eq!(grid.measure_starts, vec![0, 4, 8]);
            assert_close(grid.beats[8], 4.0, "measure 3 downbeat");
            assert_close(grid.beats[9], 5.0, "measure 3 beat 2");
        }

        #[test]
        fn time_signature_change_alters_beats_per_measure() {
            // Measure 1 in 4/4, measures 2+ in 6/8 (six eighth notes each).
            let map = TempoMap::new(
                Duration::ZERO,
                120.0,
                TimeSignature::new(4, 4),
                vec![TempoChange {
                    position: TempoChangePosition::MeasureBeat(2, 1.0),
                    original_measure_beat: None,
                    bpm: None,
                    time_signature: Some(TimeSignature::new(6, 8)),
                    transition: TempoTransition::Snap,
                }],
            );
            // Measure 1: 2s; 6/8 measures at 120 quarter-bpm: 1.5s each.
            let grid = BeatGrid::from_tempo_map(&map, Duration::from_secs_f64(3.5));
            assert_eq!(grid.measure_starts, vec![0, 4]);
            // Measure 2 has 6 beats spaced 0.25s starting at 2.0.
            assert_eq!(grid.beats.len(), 4 + 6);
            for k in 0..6 {
                assert_close(grid.beats[4 + k], 2.0 + k as f64 * 0.25, "6/8 eighth note");
            }
        }

        #[test]
        fn gradual_transition_tightens_spacing() {
            // Ramp from 120 to 240 over measure 2; beat spacing must strictly
            // decrease through the transition and settle at 0.25s.
            let map = TempoMap::new(
                Duration::ZERO,
                120.0,
                TimeSignature::new(4, 4),
                vec![TempoChange {
                    position: TempoChangePosition::MeasureBeat(2, 1.0),
                    original_measure_beat: None,
                    bpm: Some(240.0),
                    time_signature: None,
                    transition: TempoTransition::Measures(1.0, TransitionCurve::Linear),
                }],
            );
            let grid = BeatGrid::from_tempo_map(&map, Duration::from_secs(6));
            let spacing: Vec<f64> = grid.beats.windows(2).map(|w| w[1] - w[0]).collect();
            // Measure 1 is steady at 120.
            assert_close(spacing[0], 0.5, "pre-transition spacing");
            assert_close(spacing[2], 0.5, "pre-transition spacing");
            // Through measure 2 the spacing strictly decreases.
            for w in spacing[3..7].windows(2) {
                assert!(
                    w[1] < w[0] - 1e-9,
                    "transition spacing should decrease, got {:?}",
                    &spacing[3..7]
                );
            }
            // After the transition we are at 240 BPM.
            let last = *spacing.last().unwrap();
            assert_close(last, 0.25, "post-transition spacing");
        }

        #[test]
        fn truncates_at_duration() {
            let map = TempoMap::new(Duration::ZERO, 120.0, TimeSignature::new(4, 4), Vec::new());
            // 1.2s cuts off mid-measure: beats at 0.0, 0.5, 1.0.
            let grid = BeatGrid::from_tempo_map(&map, Duration::from_secs_f64(1.2));
            assert_eq!(grid.beats.len(), 3);
            assert_eq!(grid.measure_starts, vec![0]);
        }

        #[test]
        fn zero_duration_is_empty() {
            let map = TempoMap::new(Duration::ZERO, 120.0, TimeSignature::new(4, 4), Vec::new());
            let grid = BeatGrid::from_tempo_map(&map, Duration::ZERO);
            assert!(grid.beats.is_empty());
            assert!(grid.measure_starts.is_empty());
        }
    }
}
