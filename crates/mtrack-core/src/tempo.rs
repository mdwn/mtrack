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

use std::time::Duration;

use crate::position::duration_from_secs_saturating;

/// Default BPM used when no tempo map is available.
pub const DEFAULT_BPM: f64 = 120.0;

/// How far a MIDI file's beats may miss its song's click (RMS, in ms) and
/// still be taken for its tempo: above it the tempo editor warns that the
/// MIDI's tempo map does not line up with the audio.
pub const MIDI_ALIGNMENT_WARN_MS: f64 = 15.0;

/// The meter assumed when none is given: common time.
pub const DEFAULT_TIME_SIGNATURE: TimeSignature = TimeSignature {
    numerator: 4,
    denominator: 4,
};

/// Time signature (numerator/denominator)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSignature {
    pub numerator: u32,
    pub denominator: u32,
}

impl TimeSignature {
    pub fn new(numerator: u32, denominator: u32) -> Self {
        TimeSignature {
            numerator,
            denominator,
        }
    }

    /// Get beats per measure, normalized to quarter-note beats.
    /// For example, 4/4 returns 4.0, 6/8 returns 3.0 (six eighth-notes = three quarter-notes).
    pub fn beats_per_measure(&self) -> f64 {
        self.numerator as f64 * 4.0 / self.denominator as f64
    }

    /// How many beats the beat grid counts in a measure: one per
    /// denominator note, the numerator, so 6/8 is six beats where
    /// [`Self::beats_per_measure`] has three. The unit a section's
    /// `start_beat`/`end_beat` and a click track's beats are in; the one
    /// named conversion between the two.
    pub fn grid_beats_per_measure(&self) -> u32 {
        self.numerator
    }

    /// The signature a grid of `beats` clicks a measure is written as:
    /// `beats/4`, the inverse of [`Self::grid_beats_per_measure`] for a
    /// grid whose clicks are read as quarter notes.
    pub fn from_grid_beats(beats: u32) -> Self {
        TimeSignature::new(beats, 4)
    }
}

/// The denominators a song's time signature may have: the powers of two up
/// to 32.
pub const SONG_DENOMINATORS: [u32; 6] = [1, 2, 4, 8, 16, 32];
/// The largest numerator a song's time signature may have.
pub const SONG_MAX_NUMERATOR: u32 = 64;
/// The largest denominator a light show's time signature may have. Past
/// it a beat is too short to cue (#635: at `1/4294967295` a measure
/// rounded to nothing and the show failed with an unrelated error).
pub const LIGHT_MAX_DENOMINATOR: u32 = 64;

/// What a time signature may be: what a song's `tempo:` block takes, or
/// what a light show's `tempo {}` block takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatureRange {
    /// A numerator from 1 to 64 over a power of two up to 32.
    Song,
    /// Any numerator over a denominator up to 64, neither zero.
    Light,
}

/// Parses a "numerator/denominator" time signature string, in `range`.
pub fn parse_signature_in(raw: &str, range: SignatureRange) -> Result<TimeSignature, String> {
    let mut parts = raw.split('/');
    let (numerator, denominator) = match (parts.next(), parts.next(), parts.next()) {
        (Some(n), Some(d), None) => (
            n.trim()
                .parse::<u32>()
                .map_err(|_| format!("invalid time signature numerator in {raw:?}"))?,
            d.trim()
                .parse::<u32>()
                .map_err(|_| format!("invalid time signature denominator in {raw:?}"))?,
        ),
        _ => {
            return Err(format!(
                "time signature {raw:?} must be numerator/denominator"
            ));
        }
    };
    match range {
        SignatureRange::Song => {
            if numerator == 0 || numerator > SONG_MAX_NUMERATOR {
                return Err(format!("time signature numerator {numerator} out of range"));
            }
            if !SONG_DENOMINATORS.contains(&denominator) {
                return Err(format!(
                    "time signature denominator {denominator} must be a power of two up to 32"
                ));
            }
        }
        SignatureRange::Light => {
            if numerator == 0 || denominator == 0 {
                return Err(format!(
                    "time signature {raw:?} must not have a zero numerator or denominator"
                ));
            }
            if denominator > LIGHT_MAX_DENOMINATOR {
                return Err(format!(
                    "time signature {raw:?} has denominator {denominator}; \
                     the most it may be is {LIGHT_MAX_DENOMINATOR}"
                ));
            }
        }
    }
    Ok(TimeSignature::new(numerator, denominator))
}

/// Tempo transition curve type
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TransitionCurve {
    /// Linear interpolation: bpm(t) = old_bpm + (new_bpm - old_bpm) * t
    Linear,
    // Future: EaseIn, EaseOut, EaseInOut, etc.
}

impl TransitionCurve {
    /// Get BPM at normalized time t (0.0 to 1.0) during transition
    pub fn bpm_at(&self, t: f64, old_bpm: f64, new_bpm: f64) -> f64 {
        match self {
            TransitionCurve::Linear => {
                let t = t.clamp(0.0, 1.0);
                old_bpm + (new_bpm - old_bpm) * t
            }
        }
    }

    /// Calculate how many beats occur in the remaining portion of a transition
    /// from elapsed to total_duration
    pub fn beats_in_remaining_transition(
        &self,
        old_bpm: f64,
        new_bpm: f64,
        total_duration: f64,
        elapsed: f64,
    ) -> f64 {
        match self {
            TransitionCurve::Linear => {
                // beats = integral(bpm(t)/60 dt) from elapsed to total_duration
                // = (1/60) * [old_bpm * (total - elapsed) + (new_bpm - old_bpm) * (total^2 - elapsed^2) / (2*T)]
                (old_bpm * (total_duration - elapsed)
                    + (new_bpm - old_bpm) * (total_duration * total_duration - elapsed * elapsed)
                        / (2.0 * total_duration))
                    / 60.0
            }
        }
    }

    /// Solve for duration dt given a number of beats, starting from elapsed time into the transition
    /// Returns the time duration needed for the given number of beats, or
    /// `None` where the curve has no answer: a tempo of zero, or more beats
    /// than the curve reaches (a ramp down ends before them; the caller
    /// settles at the new tempo from there).
    pub fn solve_duration_for_beats(
        &self,
        old_bpm: f64,
        new_bpm: f64,
        total_duration: f64,
        elapsed: f64,
        beats: f64,
    ) -> Option<f64> {
        match self {
            TransitionCurve::Linear => {
                // beats = integral(bpm(t)/60 dt) from elapsed to (elapsed + dt)
                // = (1/60) * [old_bpm * dt + (new_bpm - old_bpm) * (dt^2 + 2*elapsed*dt) / (2*T)]
                // Rearranging to quadratic: a*dt^2 + b*dt + c = 0
                let a = (new_bpm - old_bpm) / (2.0 * total_duration * 60.0);
                let b = (old_bpm + (new_bpm - old_bpm) * elapsed / total_duration) / 60.0;
                let c = -beats;

                if a.abs() < f64::EPSILON {
                    // Linear case (constant BPM): b * dt = beats
                    if b.abs() < f64::EPSILON {
                        None // Zero BPM — cannot solve
                    } else {
                        Some(-c / b)
                    }
                } else {
                    let discriminant = b * b - 4.0 * a * c;
                    (discriminant >= 0.0).then(|| {
                        // The root that starts at dt = 0 and grows with
                        // `beats`. With b > 0, `-b + sqrt` cancels when `a`
                        // is tiny (a near-flat ramp, #638), so take the same
                        // root as 2c / (-b - sqrt), which doesn't.
                        let root = discriminant.sqrt();
                        if b > 0.0 {
                            2.0 * c / (-b - root)
                        } else {
                            (-b + root) / (2.0 * a)
                        }
                    })
                }
            }
        }
    }

    /// How long a whole transition from `old_bpm` to `new_bpm` lasts when it
    /// is written to span `beats` beats: the time in which the curve covers
    /// exactly that many, as a DAW renders "over N beats". The inverse of
    /// [`TransitionCurve::beats_in_remaining_transition`] from its start.
    pub fn duration_for_beats(&self, old_bpm: f64, new_bpm: f64, beats: f64) -> f64 {
        match self {
            TransitionCurve::Linear => {
                // A tempo linear in time averages (old + new) / 2 over the
                // transition, so N beats take N * 60 / that.
                let mean_bpm = (old_bpm + new_bpm) / 2.0;
                if mean_bpm > 0.0 {
                    steady_secs(mean_bpm, beats)
                } else {
                    steady_secs(old_bpm, beats)
                }
            }
        }
    }
}

/// Seconds that `beats` beats take at a steady `bpm`.
pub(crate) fn steady_secs(bpm: f64, beats: f64) -> f64 {
    beats * 60.0 / bpm
}

/// Beats covered in `secs` at a steady `bpm`. The inverse of [`steady_secs`].
pub(crate) fn steady_beats(bpm: f64, secs: f64) -> f64 {
    secs * bpm / 60.0
}

/// State of an in-progress gradual tempo transition while walking a tempo map
/// beat-by-beat. Tracks how far into the ramp the current position is so that
/// beat→time conversion integrates through the curve instead of snapping.
#[derive(Debug, Clone, Copy)]
struct SegmentRamp {
    old_bpm: f64,
    new_bpm: f64,
    total_secs: f64,
    elapsed_secs: f64,
    curve: TransitionCurve,
}

impl SegmentRamp {
    /// The ramp a tempo change to `new_bpm` starts, given the BPM actually in
    /// effect when it is reached; `None` for a snap. A transition in measures
    /// counts its length in the metre `metre` gives, asked for only then.
    fn started_by(
        transition: TempoTransition,
        bpm_at_change: f64,
        new_bpm: f64,
        metre: impl FnOnce() -> TimeSignature,
    ) -> Option<SegmentRamp> {
        let (beats, curve) = match transition {
            TempoTransition::Snap => return None,
            TempoTransition::Beats(beats, curve) => (beats, curve),
            TempoTransition::Measures(measures, curve) => {
                (measures * metre().beats_per_measure(), curve)
            }
        };
        Some(SegmentRamp {
            old_bpm: bpm_at_change,
            new_bpm,
            total_secs: curve.duration_for_beats(bpm_at_change, new_bpm, beats),
            elapsed_secs: 0.0,
            curve,
        })
    }

    /// Beats left between the current position and the end of the ramp.
    fn beats_remaining(&self) -> f64 {
        self.curve.beats_in_remaining_transition(
            self.old_bpm,
            self.new_bpm,
            self.total_secs,
            self.elapsed_secs,
        )
    }

    /// Seconds needed to advance `beats` beats from the current position,
    /// integrating through the remainder of the ramp and then continuing at
    /// `settled_bpm` once the ramp completes.
    fn secs_for_beats(&self, beats: f64, settled_bpm: f64) -> f64 {
        let remaining = self.beats_remaining();
        if beats <= remaining {
            self.curve
                .solve_duration_for_beats(
                    self.old_bpm,
                    self.new_bpm,
                    self.total_secs,
                    self.elapsed_secs,
                    beats,
                )
                .unwrap_or_else(|| steady_secs((self.old_bpm + self.new_bpm) / 2.0, beats))
        } else {
            (self.total_secs - self.elapsed_secs) + steady_secs(settled_bpm, beats - remaining)
        }
    }

    /// Beats covered in `secs` from the current position, integrating through
    /// the remainder of the ramp and then continuing at `settled_bpm`. The
    /// inverse of [`SegmentRamp::secs_for_beats`].
    fn beats_in_secs(&self, secs: f64, settled_bpm: f64) -> f64 {
        let secs_left = self.total_secs - self.elapsed_secs;
        let remaining = self.beats_remaining();
        if secs >= secs_left {
            remaining + steady_beats(settled_bpm, secs - secs_left)
        } else {
            remaining
                - self.curve.beats_in_remaining_transition(
                    self.old_bpm,
                    self.new_bpm,
                    self.total_secs,
                    self.elapsed_secs + secs,
                )
        }
    }

    /// BPM after advancing `secs` from the current position.
    fn bpm_after_secs(&self, secs: f64) -> f64 {
        let t = ((self.elapsed_secs + secs) / self.total_secs).clamp(0.0, 1.0);
        self.curve.bpm_at(t, self.old_bpm, self.new_bpm)
    }

    /// The ramp state after advancing `secs`, or `None` once it has completed.
    fn advanced_by(self, secs: f64) -> Option<SegmentRamp> {
        let elapsed = self.elapsed_secs + secs;
        if elapsed >= self.total_secs {
            None
        } else {
            Some(SegmentRamp {
                elapsed_secs: elapsed,
                ..self
            })
        }
    }
}

/// Seconds needed to advance `beats` beats given an optional in-progress ramp,
/// settling at `bpm` when no ramp is active (or after it completes).
fn segment_secs_for_beats(ramp: Option<&SegmentRamp>, bpm: f64, beats: f64) -> f64 {
    match ramp {
        Some(ramp) => ramp.secs_for_beats(beats, bpm),
        None => steady_secs(bpm, beats),
    }
}

/// Beats covered in `secs` given an optional in-progress ramp, settling at
/// `bpm` when no ramp is active (or after it completes). The inverse of
/// [`segment_secs_for_beats`].
fn segment_beats_in_secs(ramp: Option<&SegmentRamp>, bpm: f64, secs: f64) -> f64 {
    match ramp {
        Some(ramp) => ramp.beats_in_secs(secs, bpm),
        None => steady_beats(bpm, secs),
    }
}

/// A beat position rounded to a millionth of a beat.
///
/// Times are whole nanoseconds, so a position read back from a time carries
/// a few nanoseconds' worth of noise (about 3e-9 of a beat at 180 BPM). Adding
/// a length to that and converting back lands a nanosecond off the position a
/// cue computes from the exact beat, and an effect ending "on the next
/// downbeat" leaves a nanosecond gap before it (#534). A millionth of a beat
/// is far below that noise's reach yet far finer than anything musical --
/// 0.2 µs at 300 BPM -- so snapping removes the noise and nothing else.
pub(crate) fn snap_beats(beats: f64) -> f64 {
    (beats * 1e6).round() / 1e6
}

/// Tempo transition type
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TempoTransition {
    /// Instant change (snap)
    Snap,
    /// Gradual change over N beats with a curve
    Beats(f64, TransitionCurve),
    /// Gradual change over N measures with a curve
    Measures(f64, TransitionCurve),
}

/// A tempo and a ramp's length are positive and finite: a tempo of 0 puts
/// every later beat infinitely far away, and a ramp of no length has no
/// curve. What a song's `tempo:` config and a light show's `tempo {}`
/// block are held to, in the same words. This checks the starting tempo;
/// [`check_change_bpm`] and [`check_transition`] a change's, whose `at`
/// names its position as the error says it ("measure 3", "4.000s").
pub(crate) fn check_bpm(bpm: f64) -> Result<(), String> {
    walkable(bpm)
        .then_some(())
        .ok_or_else(|| format!("tempo bpm must be positive, got {bpm}"))
}

/// A change's tempo, by [`check_bpm`]'s rule.
pub(crate) fn check_change_bpm(at: &str, bpm: f64) -> Result<(), String> {
    walkable(bpm)
        .then_some(())
        .ok_or_else(|| format!("tempo change at {at} has invalid bpm {bpm}"))
}

/// A change's ramp, by [`check_bpm`]'s rule.
pub(crate) fn check_transition(at: &str, transition: TempoTransition) -> Result<(), String> {
    match transition {
        TempoTransition::Beats(length, _) | TempoTransition::Measures(length, _)
            if !walkable(length) =>
        {
            Err(format!(
                "tempo change at {at} has invalid transition length"
            ))
        }
        _ => Ok(()),
    }
}

fn walkable(x: f64) -> bool {
    x.is_finite() && x > 0.0
}

/// Position where a tempo change occurs
#[derive(Debug, Clone, PartialEq)]
pub enum TempoChangePosition {
    /// Absolute time position
    Time(Duration),
    /// Measure/beat position
    MeasureBeat(u32, f64),
}

/// A tempo change at a specific position (can be measure/beat or absolute time)
#[derive(Debug, Clone, PartialEq)]
pub struct TempoChange {
    /// Position where this change occurs
    pub position: TempoChangePosition,
    /// Original measure/beat position (if this was originally specified as measure/beat)
    /// This is used to preserve measure/beat information after conversion to Time
    pub original_measure_beat: Option<(u32, f64)>,
    /// New BPM (if changed)
    pub bpm: Option<f64>,
    /// New time signature (if changed)
    pub time_signature: Option<TimeSignature>,
    /// Transition type and duration
    pub transition: TempoTransition,
}

impl TempoChangePosition {
    /// Get absolute time if this is a Time position
    pub fn absolute_time(&self) -> Option<Duration> {
        match self {
            TempoChangePosition::Time(t) => Some(*t),
            TempoChangePosition::MeasureBeat(_, _) => None,
        }
    }
}

/// Where a change is reached from the state before it: at the beat
/// position its bar gives, or at its time.
#[derive(Debug, Clone, Copy)]
enum ChangeAt {
    Beats(f64),
    Time(Duration),
}

/// Where the beat walk stands just past a change: the beat position and
/// time of the change, the tempo from there, and the time signature set by
/// the changes through it (at once, whether or not a barline has been
/// reached since: what a ramp in measures counts its length in; the grid
/// applies a mid-bar change from the next bar, `Metres::at_measure`).
#[derive(Debug, Clone, Copy)]
struct SegmentState {
    beats: f64,
    time: Duration,
    bpm: f64,
    ramp: Option<SegmentRamp>,
    metre: TimeSignature,
}

impl SegmentState {
    /// The state just past `change`, reached at `at` from this one: the
    /// change's position in beats and time, through any gradual transition
    /// still in progress, then the tempo it sets. A ramp in measures counts
    /// its length in the signature set at its position: by the changes
    /// through this one and any other at the same position, `beside` (asked
    /// for only then, given the state at the change), whichever order they
    /// are listed in. A change before this state's time counts as at it, as
    /// the beat walks have it.
    fn through<'c, I>(
        &self,
        at: ChangeAt,
        change: &TempoChange,
        beside: impl FnOnce(&SegmentState) -> I,
    ) -> SegmentState
    where
        I: Iterator<Item = &'c TempoChange>,
    {
        let (beats, time, advanced_secs) = match at {
            ChangeAt::Beats(beats) => {
                let secs = segment_secs_for_beats(self.ramp.as_ref(), self.bpm, beats - self.beats);
                (
                    beats,
                    self.time
                        .saturating_add(duration_from_secs_saturating(secs)),
                    secs,
                )
            }
            ChangeAt::Time(time) => {
                let secs = time.saturating_sub(self.time).as_secs_f64();
                let beats = self.beats + segment_beats_in_secs(self.ramp.as_ref(), self.bpm, secs);
                (beats, self.time.max(time), secs)
            }
        };
        // The BPM actually in effect at this change may be a mid-ramp value.
        let bpm_at_change = match self.ramp.as_ref() {
            Some(ramp) => ramp.bpm_after_secs(advanced_secs),
            None => self.bpm,
        };
        let mut next = SegmentState {
            beats,
            time,
            bpm: self.bpm,
            ramp: self.ramp.and_then(|ramp| ramp.advanced_by(advanced_secs)),
            metre: change.time_signature.unwrap_or(self.metre),
        };
        if let Some(new_bpm) = change.bpm {
            let ramp = SegmentRamp::started_by(change.transition, bpm_at_change, new_bpm, || {
                beside(&next)
                    .filter_map(|other| other.time_signature)
                    .last()
                    .unwrap_or(next.metre)
            });
            next.ramp = ramp;
            next.bpm = new_bpm;
        }
        next
    }

    /// The time of a beat position at or past this state's, before the next.
    fn time_at(&self, beats: f64) -> Duration {
        self.time
            .saturating_add(duration_from_secs_saturating(segment_secs_for_beats(
                self.ramp.as_ref(),
                self.bpm,
                beats - self.beats,
            )))
    }

    /// The beat position of a time at or past this state's, before the
    /// next. The inverse of [`SegmentState::time_at`].
    fn beats_at(&self, time: Duration) -> f64 {
        let secs = time.saturating_sub(self.time).as_secs_f64();
        self.beats + segment_beats_in_secs(self.ramp.as_ref(), self.bpm, secs)
    }

    /// The tempo at a time at or past this state's, before the next.
    fn bpm_at(&self, time: Duration) -> f64 {
        match self.ramp.as_ref() {
            Some(ramp) => ramp.bpm_after_secs(time.saturating_sub(self.time).as_secs_f64()),
            None => self.bpm,
        }
    }
}

/// A measure/beat position as the `@measure/beat` position reports show
/// it, the beat to two decimals: `@3/1.00`.
pub(crate) fn position_label_for(measure: u32, beat: f64) -> String {
    format!("@{measure}/{beat:.2}")
}

/// Bar order: by measure, then by beat.
pub(crate) fn measure_beat_order(a: (u32, f64), b: (u32, f64)) -> std::cmp::Ordering {
    a.0.cmp(&b.0)
        .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
}

/// Positions below this many beats are counted in whole bars at a time;
/// see [`exact_eighths`].
const EXACT_BEATS: f64 = (1u64 << 45) as f64;

/// Whether `x` is a whole number of eighths of a beat below
/// [`EXACT_BEATS`]. A bar of a time signature with a power-of-two
/// denominator up to 32 is such a length, and so is any whole number of
/// them below that bound: an f64 holds every such value exactly (2^45 /
/// 2^-3 = 2^48 of them, under its 2^53). So counting `n` such bars onto,
/// or off, a position in one step gives bit for bit what counting them one
/// by one does: added to a sum that is such a value, every partial sum is
/// one too; taken off any position `r` below the bound, each difference is
/// a whole multiple of `r`'s ulp (at most 2^-8, which divides an eighth)
/// no larger than `r`, which an f64 holds exactly too. A light show's
/// signature may have any denominator; a bar of 4/3 is not such a length,
/// nor a sum once one is in it, and those count one bar at a time.
fn exact_eighths(x: f64) -> bool {
    x < EXACT_BEATS && (x * 8.0).fract() == 0.0
}

/// Whether a change anchored at `beat` of its bar is on the downbeat, so
/// it governs that bar; one anchored mid-bar governs from the next.
fn on_downbeat(beat: f64) -> bool {
    (beat - 1.0).abs() < 0.001
}

/// The time signature changes as the beat grid has them, in bar order: a
/// change anchored mid-bar governs from the next bar.
#[derive(Debug, Clone)]
struct Metres {
    initial: TimeSignature,
    changes: Vec<(u32, f64, TimeSignature)>,
}

impl Metres {
    fn new(initial: TimeSignature) -> Self {
        Metres {
            initial,
            changes: Vec::new(),
        }
    }

    /// Adds a change at a (measure, beat) position, keeping bar order.
    fn add(&mut self, measure: u32, beat: f64, signature: TimeSignature) {
        self.changes.push((measure, beat, signature));
        self.changes
            .sort_by(|a, b| measure_beat_order((a.0, a.1), (b.0, b.1)));
    }

    /// The time signature in effect at a given measure number. Changes
    /// apply at the start of their specified measure.
    fn at_measure(&self, measure: u32) -> TimeSignature {
        let mut ts = self.initial;
        for (change_m, change_b, new_ts) in &self.changes {
            // Apply changes that occur before this measure, or exactly at
            // the start (beat ≈ 1) of this measure.
            if *change_m < measure || (*change_m == measure && on_downbeat(*change_b)) {
                ts = *new_ts;
            }
        }
        ts
    }

    /// The first bar past `measure` where a signature change applies (see
    /// [`Metres::at_measure`]), or `None` when none does: up to it, every
    /// bar from `measure` on has the signature `measure` has.
    fn next_boundary(&self, measure: u32) -> Option<u32> {
        self.changes
            .iter()
            .map(|(m, b, _)| if on_downbeat(*b) { *m } else { m + 1 })
            .filter(|&bar| bar > measure)
            .min()
    }

    /// Total quarter-note beats from measure 1, beat 1 to the given
    /// (target_measure, target_beat), accounting for time signature changes.
    ///
    /// Counted a run of same-signature bars at a time where that is exact
    /// (see [`exact_eighths`]), bar by bar where it is not, to the same
    /// beat either way.
    fn beats_at(&self, target_measure: u32, target_beat: f64) -> f64 {
        let mut target_beats = 0.0;
        let mut current_measure: u32 = 1;

        while current_measure < target_measure {
            let per_measure = self.at_measure(current_measure).beats_per_measure();
            let run = self
                .next_boundary(current_measure)
                .map_or(target_measure, |b| b.min(target_measure))
                - current_measure;
            let bars = if exact_eighths(per_measure)
                && exact_eighths(target_beats)
                && target_beats + run as f64 * per_measure < EXACT_BEATS
            {
                run
            } else {
                1
            };
            target_beats += bars as f64 * per_measure;
            current_measure += bars;
        }
        if current_measure == target_measure && 1.0 < target_beat {
            target_beats += target_beat - 1.0;
        }

        target_beats
    }

    /// The bar a quarter-note beat position (0 at bar 1 beat 1, not
    /// negative) falls in: its number, the beats into it, and the beats it
    /// holds. The walk stops at a bar of no length, or when the position is
    /// not finite (it would never be reached).
    ///
    /// Counted a run of same-signature bars at a time where that is exact
    /// (see [`exact_eighths`]), bar by bar where it is not, to the same
    /// bar and beat either way.
    fn bar_at(&self, beats: f64) -> (u32, f64, f64) {
        let mut remaining = beats;
        let mut measure: u32 = 1;
        loop {
            let per_measure = self.at_measure(measure).beats_per_measure();
            if per_measure <= 0.0 || remaining < per_measure || !remaining.is_finite() {
                return (measure, remaining, per_measure);
            }
            let bars = if exact_eighths(per_measure) && remaining < EXACT_BEATS {
                // Never past the bar the position is in: the quotient
                // rounds up to a whole number only from within half an ulp
                // of it, and two exact values a whole ulp apart are further
                // than that; the check is for form's sake.
                let run = self
                    .next_boundary(measure)
                    .map_or(u32::MAX - measure, |b| b - measure)
                    .max(1);
                let mut bars = ((remaining / per_measure).floor() as u32).clamp(1, run);
                if remaining - bars as f64 * per_measure < 0.0 {
                    bars -= 1;
                }
                bars.max(1)
            } else {
                1
            };
            remaining -= bars as f64 * per_measure;
            measure += bars;
        }
    }

    /// The (measure, beat) of a quarter-note beat position, snapped; bar 1
    /// for one before it.
    fn measure_beat_at(&self, beats: f64) -> (u32, f64) {
        let (measure, into, _) = self.bar_at(snap_beats(beats.max(0.0)));
        (measure, 1.0 + into)
    }

    /// Measures elapsed (0 at bar 1 beat 1, fractional within a bar) at a
    /// quarter-note beat position; before bar 1, in bars of the initial
    /// time signature.
    fn measures_at(&self, beats: f64) -> f64 {
        if beats < 0.0 {
            return beats / self.initial.beats_per_measure();
        }
        let (measure, into, per_measure) = self.bar_at(beats);
        if per_measure <= 0.0 {
            return (measure - 1) as f64;
        }
        (measure - 1) as f64 + into / per_measure
    }

    /// The quarter-note beat position at a measure position (the inverse of
    /// [`Metres::measures_at`]).
    fn beats_at_measures(&self, measures: f64) -> f64 {
        if measures < 0.0 {
            return measures * self.initial.beats_per_measure();
        }
        let whole = measures.floor();
        let bar = whole as u32 + 1;
        let per_measure = self.at_measure(bar).beats_per_measure();
        let beat_in_bar = 1.0 + (measures - whole) * per_measure;
        self.beats_at(bar, beat_in_bar)
    }
}

/// The tempo map as `TempoMap::new` walked it, so that many positions can
/// be read off without walking the changes again for each: the state at
/// bar 1 and just past each change, in time order, and the metres as the
/// beat grid has them. A change lands exactly where it was resolved to,
/// and a position converted one way and back lands where a cue at that
/// position fires.
#[derive(Debug, Clone)]
struct Segments {
    /// The time of each change, as `states[1..]` are reached.
    change_times: Vec<Duration>,
    states: Vec<SegmentState>,
    metres: Metres,
}

impl Segments {
    /// The state at bar 1.
    fn at_bar_one(&self) -> &SegmentState {
        &self.states[0]
    }

    /// The state in force at a score time: that past the last change at or
    /// before it.
    fn state_at(&self, time: Duration) -> &SegmentState {
        let past = self
            .change_times
            .iter()
            .take_while(|at| **at <= time)
            .count();
        &self.states[past]
    }

    /// The quarter-note beat position (0 at bar 1 beat 1) of a score time,
    /// integrating through gradual transitions; negative before bar 1, at
    /// the starting tempo. The inverse of [`Segments::time_at`].
    fn beats_at(&self, time: Duration) -> f64 {
        let bar_one = self.at_bar_one();
        if time < bar_one.time {
            return -steady_beats(bar_one.bpm, (bar_one.time - time).as_secs_f64());
        }
        self.state_at(time).beats_at(time)
    }

    /// The score time of a quarter-note beat position (0 at bar 1 beat 1);
    /// before bar 1, at the starting tempo.
    fn time_at(&self, beats: f64) -> Duration {
        let bar_one = self.at_bar_one();
        if beats < 0.0 {
            return bar_one
                .time
                .saturating_sub(duration_from_secs_saturating(steady_secs(
                    bar_one.bpm,
                    -beats,
                )));
        }
        let past = self.states[1..]
            .iter()
            .take_while(|state| state.beats <= beats)
            .count();
        self.states[past].time_at(beats)
    }
}

/// A musical length, converted to time by [`TempoMap::span`].
#[derive(Debug, Clone, Copy)]
enum Span {
    Beats(f64),
    Measures(f64),
}

/// Tempo map that tracks tempo and time signature changes over time
#[derive(Debug, Clone)]
pub struct TempoMap {
    /// Starting offset in seconds
    pub start_offset: Duration,
    /// Initial BPM
    pub initial_bpm: f64,
    /// Initial time signature
    pub initial_time_signature: TimeSignature,
    /// Sorted list of tempo changes (by time)
    pub changes: Vec<TempoChange>,
    /// The map as `new` walked it (see [`Segments`]). A map is not changed
    /// after `new`.
    segments: Segments,
}

impl TempoMap {
    /// Create a new TempoMap, resolving all measure/beat positions to absolute time
    pub fn new(
        start_offset: Duration,
        initial_bpm: f64,
        initial_time_signature: TimeSignature,
        changes: Vec<TempoChange>,
    ) -> Self {
        // Resolve all measure/beat positions to absolute time
        // We need to process changes sequentially, converting each measure/beat using
        // the tempo state accumulated so far, each with the state just past it.
        let mut resolved: Vec<(TempoChange, SegmentState)> = Vec::with_capacity(changes.len());
        // The metre changes resolved so far, as the beat grid has them.
        let mut metres = Metres::new(initial_time_signature);

        // Time-positioned changes in time order, bar-positioned ones in bar
        // order, merged as they are resolved: each step takes whichever comes
        // first in time from where the last left off, so every change is
        // reached through the tempo (and any ramp) of all those before it.
        let (mut timed, barred): (Vec<_>, Vec<_>) = changes
            .into_iter()
            .partition(|change| matches!(change.position, TempoChangePosition::Time(_)));
        timed.sort_by_key(|change| change.position.absolute_time());
        let mut barred: Vec<(u32, f64, TempoChange)> = barred
            .into_iter()
            .filter_map(|change| match change.position {
                TempoChangePosition::MeasureBeat(m, b) => Some((m, b, change)),
                TempoChangePosition::Time(_) => None,
            })
            .collect();
        barred.sort_by(|a, b| measure_beat_order((a.0, a.1), (b.0, b.1)));
        let mut timed = std::collections::VecDeque::from(timed);
        let mut barred = std::collections::VecDeque::from(barred);

        let bar_one = SegmentState {
            beats: 0.0,
            time: start_offset,
            bpm: initial_bpm,
            ramp: None,
            metre: initial_time_signature,
        };
        let mut state = bar_one;

        loop {
            // Where the next bar-positioned change falls from here, as the
            // beat grid counts its bar, integrating through any
            // still-in-progress gradual transition.
            let next_barred = barred.front().map(|(m, b, _)| metres.beats_at(*m, *b));
            let timed_first = match (timed.front(), next_barred) {
                (Some(change), Some(beats)) => {
                    change.position.absolute_time().unwrap_or(start_offset) <= state.time_at(beats)
                }
                (next_timed, _) => next_timed.is_some(),
            };

            let (change, at) = if timed_first {
                let Some(change) = timed.pop_front() else {
                    break;
                };
                let t = change.position.absolute_time().unwrap_or(start_offset);
                (change, ChangeAt::Time(t))
            } else {
                let (Some((_, _, change)), Some(beats)) = (barred.pop_front(), next_barred) else {
                    break;
                };
                (change, ChangeAt::Beats(beats))
            };

            // Create resolved change, preserving original measure/beat if it was one
            // Use the original_measure_beat from the change if it exists, otherwise extract from position
            let original_measure_beat = change.original_measure_beat.or(match &change.position {
                TempoChangePosition::MeasureBeat(m, b) => Some((*m, *b)),
                TempoChangePosition::Time(_) => None,
            });
            // Its bar, when it has one, places it -- a time-positioned change
            // that carries its measure and beat too -- else its time.
            let placed = match original_measure_beat {
                Some((m, b)) => ChangeAt::Beats(metres.beats_at(m, b)),
                None => at,
            };

            // The pending changes at the same position (before they are
            // resolved): time-positioned ones at the same time, bar-positioned
            // ones at the same beat.
            let next = state.through(placed, &change, |reached| {
                let absolute_time = match at {
                    ChangeAt::Time(t) => t,
                    ChangeAt::Beats(_) => reached.time,
                };
                let beats = reached.beats;
                let metres = &metres;
                timed
                    .iter()
                    .take_while(move |pending| {
                        pending.position.absolute_time() == Some(absolute_time)
                    })
                    .chain(
                        barred
                            .iter()
                            .take_while(move |(m, b, _)| metres.beats_at(*m, *b) <= beats + 1e-9)
                            .map(|(_, _, pending)| pending),
                    )
            });
            let absolute_time = match at {
                ChangeAt::Time(t) => t,
                ChangeAt::Beats(_) => next.time,
            };

            let resolved_change = TempoChange {
                position: TempoChangePosition::Time(absolute_time),
                original_measure_beat,
                bpm: change.bpm,
                time_signature: change.time_signature,
                transition: change.transition,
            };

            // A change's own metre does not move it: one at beat 1 governs
            // from its bar on, one mid-bar from the next.
            if let Some(new_ts) = change.time_signature {
                let (m, b) =
                    original_measure_beat.unwrap_or_else(|| metres.measure_beat_at(next.beats));
                metres.add(m, b, new_ts);
            }
            resolved.push((resolved_change, next));
            state = next;
        }

        // Sort by absolute time (now all are Time positions)
        resolved.sort_by_key(|(change, _)| change.position.absolute_time().unwrap_or_default());
        let (changes, states): (Vec<_>, Vec<_>) = resolved.into_iter().unzip();
        TempoMap {
            start_offset,
            initial_bpm,
            initial_time_signature,
            segments: Segments {
                change_times: changes
                    .iter()
                    .map(|change| change.position.absolute_time().unwrap_or(start_offset))
                    .collect(),
                states: std::iter::once(bar_one).chain(states).collect(),
                metres,
            },
            changes,
        }
    }

    /// Convert a measure/beat position to absolute time with an offset.
    /// `measure_offset` moves the position itself (score measure to playback
    /// measure); `offset_secs` shifts the tempo map the way it shifts cue
    /// times, so the position's time is shifted by it too.
    pub fn measure_to_time_with_offset(
        &self,
        measure: u32,
        beat: f64,
        measure_offset: u32,
        offset_secs: f64,
    ) -> Option<Duration> {
        // Measures and beats are 1-indexed
        if measure < 1 || beat < 1.0 {
            return None;
        }
        let offset_duration = Duration::from_secs_f64(offset_secs);
        let segments = &self.segments;
        let target_beats = segments.metres.beats_at(measure + measure_offset, beat);
        Some(
            segments
                .time_at(target_beats)
                .saturating_add(offset_duration),
        )
    }

    /// Convert an absolute time to a (measure, beat) position, as the beat
    /// grid counts it: through all tempo changes and ramps before it, in the
    /// bars the time signature changes make.
    pub fn time_to_measure_beat(&self, target_time: Duration) -> (u32, f64) {
        let segments = &self.segments;
        segments
            .metres
            .measure_beat_at(segments.beats_at(target_time))
    }

    /// An absolute time as the `@measure/beat` position reports show it,
    /// the beat to two decimals: `@3/1.00`.
    pub fn position_label(&self, at: Duration) -> String {
        let (measure, beat) = self.time_to_measure_beat(at);
        position_label_for(measure, beat)
    }

    /// Get BPM at a given time (accounting for tempo changes)
    /// If offset_secs is provided, it's added to tempo change times to account for timeline shifts
    ///
    /// The tempo the beat walk has there: inside a gradual transition, the
    /// curve at that point, started from the tempo in force when the change
    /// was reached (mid-ramp, if a ramp was still running).
    pub fn bpm_at_time(&self, time: Duration, offset_secs: f64) -> f64 {
        let Some(score_time) = time.checked_sub(Duration::from_secs_f64(offset_secs)) else {
            return self.initial_bpm;
        };
        self.segments.state_at(score_time).bpm_at(score_time)
    }

    /// Seconds that `measures` bars take at the tempo and metre in force at
    /// `anchor` (score time), as a show's `offset N measures` counts them:
    /// at that one steady tempo, so an offset issued after a tempo change
    /// does not undo the change by integrating back through it.
    pub(crate) fn offset_duration(&self, measures: u32, anchor: Duration) -> f64 {
        let beats_per_measure = self.time_signature_at_time(anchor, 0.0).beats_per_measure();
        let seconds_per_beat = 60.0 / self.bpm_at_time(anchor, 0.0);
        // In this order of operations, as the cue parser always had it: a
        // stored offset must come out bit for bit the same.
        measures as f64 * beats_per_measure * seconds_per_beat
    }

    /// Get time signature at a given time
    /// If offset_secs is provided, it's added to tempo change times to account for timeline shifts
    ///
    /// As the beat grid has it: the signature of the bar the time falls in,
    /// so a change anchored mid-bar governs from the next bar.
    pub fn time_signature_at_time(&self, time: Duration, offset_secs: f64) -> TimeSignature {
        let Some(score_time) = time.checked_sub(Duration::from_secs_f64(offset_secs)) else {
            return self.initial_time_signature;
        };
        let segments = &self.segments;
        if score_time < self.start_offset {
            // Before bar 1 there are no bars: the signature the changes
            // reached by then have set.
            return segments.state_at(score_time).metre;
        }
        let (measure, _) = segments
            .metres
            .measure_beat_at(segments.beats_at(score_time));
        segments.metres.at_measure(measure)
    }

    /// The time signature the changes up to and including a score time have
    /// set -- the metre a ramp in measures counts in, whether or not a
    /// barline has passed since (`SegmentState::metre`). For a change
    /// anchored mid-bar this is the signature it sets, where
    /// [`Self::time_signature_at_time`] still answers the bar's.
    // Read by the web UI's rules crate (`crates/mtrack-rules-wasm`), which
    // compiles this file as its own; the player has no caller yet.
    #[allow(dead_code)]
    pub(crate) fn time_signature_set_at(&self, time: Duration) -> TimeSignature {
        self.segments.state_at(time).metre
    }

    /// The gradual transition in progress at a score time, if one is: when
    /// it ends and the tempo it reaches. Read by the web UI's rules crate
    /// for the timeline's tempo lane; the player has no caller.
    #[allow(dead_code)]
    pub(crate) fn transition_at(&self, time: Duration) -> Option<(Duration, f64)> {
        let state = self.segments.state_at(time);
        let ramp = state.ramp?;
        let elapsed = ramp.elapsed_secs + time.saturating_sub(state.time).as_secs_f64();
        // Its end, reached through the time's nanoseconds, is not in it.
        (ramp.total_secs - elapsed > 1e-9).then(|| {
            (
                state.time.saturating_add(duration_from_secs_saturating(
                    ramp.total_secs - ramp.elapsed_secs,
                )),
                ramp.new_bpm,
            )
        })
    }

    /// The measures from `from` to `to` (score times), as the position
    /// walk counts them, fractional within a bar: [`Self::beats_between`]
    /// in bars of the metres between. Read by the web UI's rules crate; the
    /// player has no caller.
    #[allow(dead_code)]
    pub(crate) fn measures_between(&self, from: Duration, to: Duration) -> f64 {
        let segments = &self.segments;
        snap_beats(
            segments.metres.measures_at(segments.beats_at(to))
                - segments.metres.measures_at(segments.beats_at(from)),
        )
    }

    /// The time signature in effect at a measure (1-indexed), as the beat
    /// grid has it: a change anchored mid-bar governs from the next bar.
    pub(crate) fn time_signature_at_measure(&self, measure: u32) -> TimeSignature {
        self.segments.metres.at_measure(measure)
    }

    /// The beat grid's beats from bar 1 on, without end: each one's
    /// measure, its beat in the bar (1-based, one per denominator note, so
    /// a 6/8 bar has six) and its time. A bar holds the beats of its own
    /// signature ([`Self::time_signature_at_measure`]), the one that placed
    /// its beats. What the click track's grid and the light-show
    /// timeline's bar and beat lines are.
    pub fn grid_beats(&self) -> impl Iterator<Item = (u32, u32, Duration)> + '_ {
        let metres = &self.segments.metres;
        (1..=u32::MAX).flat_map(move |measure| {
            let metre = metres.at_measure(measure);
            let step = 4.0 / metre.denominator as f64;
            (0..metre.grid_beats_per_measure()).map(move |k| {
                let beats = metres.beats_at(measure, 1.0 + k as f64 * step);
                (measure, k + 1, self.segments.time_at(beats))
            })
        })
    }

    /// The lines of [`Self::grid_beats`] with each beat in `parts` even
    /// parts (at least one): each line's measure, its beat, its part of the
    /// beat (0 on the beat), the beat a cue there is written at
    /// (`@measure/beat` counts quarter notes, so 6/8's second beat is `1.5`)
    /// and its time.
    pub fn grid_parts(
        &self,
        parts: u32,
    ) -> impl Iterator<Item = (u32, u32, u32, f64, Duration)> + '_ {
        let parts = parts.max(1);
        let metres = &self.segments.metres;
        (1..=u32::MAX).flat_map(move |measure| {
            let metre = metres.at_measure(measure);
            let step = 4.0 / metre.denominator as f64;
            (0..metre.grid_beats_per_measure()).flat_map(move |k| {
                (0..parts).map(move |part| {
                    let written = 1.0 + (k as f64 + part as f64 / parts as f64) * step;
                    let beats = metres.beats_at(measure, written);
                    (measure, k + 1, part, written, self.segments.time_at(beats))
                })
            })
        })
    }

    /// Convert a duration in beats to absolute Duration at a given time.
    ///
    /// Computed as a position problem, like [`TempoMap::measures_to_duration`]:
    /// the beat position at `at_time`, plus `beats`, converted back to time
    /// through the same walk cue positions use. So an effect lasting up to the
    /// next cue ends exactly where that cue starts -- not a nanosecond either
    /// side, which a separately rounded start and length could miss by (#534) --
    /// and gradual transitions are integrated as cue positions integrate them.
    /// `offset_secs` shifts the tempo map the way it shifts cue times.
    pub fn beats_to_duration(&self, beats: f64, at_time: Duration, offset_secs: f64) -> Duration {
        self.span(Span::Beats(beats), at_time, offset_secs, true)
    }

    /// Convert a duration in measures to absolute Duration at a given time.
    ///
    /// Computed as a position problem: the measure position at `at_time`, plus
    /// `measures`, converted back to time through the same walk cue positions
    /// use. So a duration integrates through gradual transitions and time
    /// signature changes exactly as `@bar/beat` does, and an effect lasting
    /// "one bar" from a downbeat ends on the next downbeat even inside a
    /// ritardando (#526). `offset_secs` shifts the tempo map the way it shifts
    /// cue times: the conversion runs in score time, `at_time - offset_secs`.
    pub fn measures_to_duration(
        &self,
        measures: f64,
        at_time: Duration,
        offset_secs: f64,
    ) -> Duration {
        self.span(Span::Measures(measures), at_time, offset_secs, true)
    }

    /// The beats from `from` to `to` (score times), as the position walk
    /// counts them: through every tempo change and ramp between. What
    /// [`Self::beats_to_duration`] lays from `from` back to `to`.
    pub(crate) fn beats_between(&self, from: Duration, to: Duration) -> f64 {
        let segments = &self.segments;
        snap_beats(segments.beats_at(to) - segments.beats_at(from))
    }

    /// How long the `beats` before `end` last: the same position walk as
    /// [`Self::beats_to_duration`], run backwards from `end`.
    pub fn beats_before(&self, beats: f64, end: Duration) -> Duration {
        self.span(Span::Beats(beats), end, 0.0, false)
    }

    /// How long the `measures` before `end` last: the same position walk as
    /// [`Self::measures_to_duration`], run backwards from `end`.
    pub fn measures_before(&self, measures: f64, end: Duration) -> Duration {
        self.span(Span::Measures(measures), end, 0.0, false)
    }

    /// How long `length` lasts from `at` (`forward`) or up to it, as a
    /// position problem: the beat position at `at`, moved by the length (in
    /// beats, or in bars of the metres there), converted back to time through
    /// the walk cue positions use. `offset_secs` shifts the tempo map the way
    /// it shifts cue times: the conversion runs in score time.
    fn span(&self, length: Span, at: Duration, offset_secs: f64, forward: bool) -> Duration {
        let segments = &self.segments;
        let score_at = at.saturating_sub(Duration::from_secs_f64(offset_secs.max(0.0)));
        let from = snap_beats(segments.beats_at(score_at));
        let sign = if forward { 1.0 } else { -1.0 };
        let to = snap_beats(match length {
            Span::Beats(beats) => from + sign * beats,
            Span::Measures(measures) => segments
                .metres
                .beats_at_measures(segments.metres.measures_at(from) + sign * measures),
        });
        let at_to = segments.time_at(to);
        if forward {
            at_to.saturating_sub(score_at)
        } else {
            score_at.saturating_sub(at_to)
        }
    }

    /// The times of a MIDI beat clock's pulses, 24 to the quarter note, from
    /// the start of the song up to `until`.
    ///
    /// Bar 1 falls on a pulse, and the pulses follow every tempo change and
    /// ramp from there. Any time before bar 1 (a count-in, a lead-in) pulses
    /// at the starting tempo, in phase with it, so gear following the clock
    /// is already on the beat when bar 1 comes.
    pub fn beat_clock_ticks(&self, until: Duration) -> Vec<Duration> {
        const PULSES_PER_QUARTER: f64 = 24.0;
        // A bound for a degenerate map: an hour at 300 BPM is ~430k pulses.
        const MAX_PULSES: usize = 2_000_000;

        let mut ticks = Vec::new();
        if !self.initial_bpm.is_finite() || self.initial_bpm <= 0.0 {
            return ticks;
        }
        let states = &self.segments.states;

        // The lead-in is whole bars at the starting tempo: gear counts beats,
        // and bars, from the first pulse after Start, so bar 1 must be a whole
        // number of bars of pulses in, and of quarters. What is left over before the first
        // whole bar has no pulses. Snapped first, so a count-in of exactly
        // whole bars that floating point puts a hair short keeps its first.
        let interval = steady_secs(self.initial_bpm, 1.0) / PULSES_PER_QUARTER;
        let bar_pulses = ((self.initial_time_signature.beats_per_measure() * PULSES_PER_QUARTER)
            .round() as usize)
            .max(1);
        let start = self.start_offset.as_secs_f64();
        let lead_bars = (start / (bar_pulses as f64 * interval) + 1e-9).floor() as usize;
        // And whole quarters: gear knows nothing of the song's meter and
        // counts its beats in them, so a bar of 7/8 rounds down to three.
        let quarter = PULSES_PER_QUARTER as usize;
        let lead = (lead_bars.saturating_mul(bar_pulses) / quarter * quarter).min(MAX_PULSES);
        for k in (1..=lead).rev() {
            let at = (start - k as f64 * interval).max(0.0);
            if at < until.as_secs_f64() {
                ticks.push(Duration::from_secs_f64(at));
            }
        }

        // Pulses only move forward, so the segment each falls in does too.
        let mut segment = 0;
        for k in 0..MAX_PULSES {
            let beats = k as f64 / PULSES_PER_QUARTER;
            while states
                .get(segment + 1)
                .is_some_and(|next| next.beats <= beats)
            {
                segment += 1;
            }
            let at = states[segment].time_at(beats);
            if at >= until {
                break;
            }
            ticks.push(at);
        }
        ticks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_duration_multiplies_in_the_cue_parsers_order() {
        // The product's order of operations is the one the stored offsets
        // of every show so far were computed in; another order differs in
        // the last ulp at some tempos.
        let tm = TempoMap::new(Duration::ZERO, 169.0, TimeSignature::new(4, 4), vec![]);
        let secs = tm.offset_duration(6, Duration::ZERO);
        assert_eq!(secs.to_bits(), (6.0 * 4.0 * (60.0 / 169.0_f64)).to_bits());
    }

    mod metres_walk_tests {
        use super::*;

        /// The bar walk one bar at a time, as `Metres::bar_at` had it.
        fn bar_at_one_by_one(metres: &Metres, beats: f64) -> (u32, f64, f64) {
            let mut remaining = beats;
            let mut measure: u32 = 1;
            loop {
                let per_measure = metres.at_measure(measure).beats_per_measure();
                if per_measure <= 0.0 || remaining < per_measure || !remaining.is_finite() {
                    return (measure, remaining, per_measure);
                }
                remaining -= per_measure;
                measure += 1;
            }
        }

        /// The beat count one bar at a time, as `Metres::beats_at` had it.
        fn beats_at_one_by_one(metres: &Metres, target_measure: u32, target_beat: f64) -> f64 {
            let mut target_beats = 0.0;
            let mut current_measure: u32 = 1;
            let mut current_beat_in_measure = 1.0;
            while current_measure < target_measure
                || (current_measure == target_measure && current_beat_in_measure < target_beat)
            {
                if current_measure == target_measure {
                    target_beats += target_beat - current_beat_in_measure;
                    break;
                }
                let per = metres.at_measure(current_measure).beats_per_measure();
                target_beats += per - (current_beat_in_measure - 1.0);
                current_measure += 1;
                current_beat_in_measure = 1.0;
            }
            target_beats
        }

        fn metres() -> Metres {
            let mut metres = Metres::new(TimeSignature::new(4, 4));
            metres.add(5, 1.0, TimeSignature::new(7, 8));
            metres.add(9, 2.5, TimeSignature::new(3, 4));
            metres.add(40, 1.0, TimeSignature::new(5, 16));
            metres.add(40, 3.0, TimeSignature::new(12, 8));
            metres
        }

        #[test]
        fn bars_counted_at_once_land_where_bars_counted_one_by_one_do() {
            // Bit for bit, at positions of every kind: whole bars, snapped
            // millionths, and the noise a time conversion leaves.
            let metres = metres();
            let mut positions: Vec<f64> = Vec::new();
            for i in 0..4000 {
                let beats = i as f64 * 0.731;
                positions.push(beats);
                positions.push(snap_beats(beats));
                positions.push(beats * (1.0 + f64::EPSILON * i as f64));
                positions.push(i as f64 * 3.5);
            }
            positions.extend([0.0, 1e6, 2.0_f64.powi(20), f64::INFINITY, f64::NAN]);
            for beats in positions {
                let (m, into, per) = metres.bar_at(beats);
                let (m1, into1, per1) = bar_at_one_by_one(&metres, beats);
                assert_eq!((m, per), (m1, per1), "bar at {beats}");
                assert_eq!(into.to_bits(), into1.to_bits(), "beats into bar at {beats}");
            }
            for measure in 0..3000 {
                for beat in [0.5, 1.0, 1.25, 2.0, 3.999_999, 4.0, 6.5] {
                    let a = metres.beats_at(measure, beat);
                    let b = beats_at_one_by_one(&metres, measure, beat);
                    assert_eq!(a.to_bits(), b.to_bits(), "beats at {measure}/{beat}");
                }
            }
        }

        #[test]
        fn bars_of_any_denominator_count_as_bars_counted_one_by_one_do() {
            // A light show's signature may have any denominator: a bar of
            // 4/3 or 7/7 is not a whole number of eighths, and the sum of
            // bars past it is no longer exact, so from there the count goes
            // one bar at a time.
            let mut odd = Vec::new();
            for (n, d) in [(4, 3), (7, 7), (5, 64)] {
                let mut metres = Metres::new(TimeSignature::new(4, 4));
                metres.add(2, 1.0, TimeSignature::new(n, d));
                metres.add(3, 1.0, TimeSignature::new(4, 4));
                metres.add(500, 2.0, TimeSignature::new(n, d));
                metres.add(900, 1.0, TimeSignature::new(3, 4));
                odd.push(metres);
            }
            let mut differ = 0;
            for metres in &odd {
                // The one-bar walk's sum, bar by bar in its order of
                // operations, carried from one measure to the next.
                let mut one_by_one: f64 = 0.0;
                for measure in 1..20_000 {
                    if metres.beats_at(measure, 2.5).to_bits() != (one_by_one + 1.5).to_bits() {
                        differ += 1;
                    }
                    if measure % 500 == 0 {
                        assert_eq!(
                            one_by_one.to_bits(),
                            beats_at_one_by_one(metres, measure, 1.0).to_bits()
                        );
                        let at = measure as f64 * 1.37;
                        let (m, into, per) = metres.bar_at(at);
                        let (m1, into1, per1) = bar_at_one_by_one(metres, at);
                        assert_eq!((m, into.to_bits(), per), (m1, into1.to_bits(), per1));
                    }
                    one_by_one += metres.at_measure(measure).beats_per_measure() - 0.0;
                }
            }
            assert_eq!(differ, 0, "beat counts differing from the one-bar walk");
        }
    }

    mod beat_clock_ticks_tests {
        use super::*;

        const PULSE_120: f64 = 0.5 / 24.0;

        fn map(start: Duration, bpm: f64, changes: Vec<TempoChange>) -> TempoMap {
            TempoMap::new(start, bpm, TimeSignature::new(4, 4), changes)
        }

        fn secs(ticks: &[Duration]) -> Vec<f64> {
            ticks.iter().map(Duration::as_secs_f64).collect()
        }

        /// 24 pulses to the quarter note at the map's tempo, from the start
        /// of the song and short of `until`.
        #[test]
        fn a_steady_tempo_pulses_evenly_up_to_the_end() {
            let ticks = secs(
                &map(Duration::ZERO, 120.0, vec![]).beat_clock_ticks(Duration::from_millis(990)),
            );
            assert_eq!(ticks.len(), 48, "{ticks:?}");
            for (k, at) in ticks.iter().enumerate() {
                assert!(
                    (at - k as f64 * PULSE_120).abs() < 1e-6,
                    "pulse {k} at {at}"
                );
            }
        }

        /// A count-in before bar 1 pulses at the starting tempo, in whole
        /// bars: gear counting from the first pulse after Start has bar 1 on
        /// a downbeat. What is left over before them has no pulses.
        #[test]
        fn time_before_bar_one_pulses_in_whole_bars() {
            // At 120 BPM in 4/4 a bar is 2 s and 96 pulses.
            for (start_ms, lead_bars) in [(300, 0), (2_000, 1), (2_137, 1), (4_999, 2), (5_000, 2)]
            {
                let start = Duration::from_millis(start_ms);
                let ticks = map(start, 120.0, vec![]).beat_clock_ticks(Duration::from_secs(8));
                let bar_one = ticks
                    .iter()
                    .position(|at| *at == start)
                    .expect("a pulse on bar 1");
                assert_eq!(bar_one, lead_bars * 96, "start {start_ms}ms");
                let first = start.as_secs_f64() - lead_bars as f64 * 2.0;
                assert!(
                    (ticks[0].as_secs_f64() - first).abs() < 1e-6,
                    "start {start_ms}ms"
                );
                for pair in secs(&ticks).windows(2) {
                    assert!((pair[1] - pair[0] - PULSE_120).abs() < 1e-6, "{pair:?}");
                }
            }
        }

        /// A count-in in a meter whose bar is not whole quarters keeps gear's
        /// quarter grid: bar 1 lands on a quarter from the first pulse.
        #[test]
        fn an_odd_meters_count_in_keeps_whole_quarters() {
            // 7/8 at 120 BPM: a bar is 3.5 quarters, 1.75 s, 84 pulses.
            for (start_ms, lead) in [(1_750, 72), (3_500, 168), (5_250, 240)] {
                let start = Duration::from_millis(start_ms);
                let ticks = TempoMap::new(start, 120.0, TimeSignature::new(7, 8), vec![])
                    .beat_clock_ticks(Duration::from_secs(8));
                let bar_one = ticks
                    .iter()
                    .position(|at| *at == start)
                    .expect("a pulse on bar 1");
                assert_eq!(bar_one, lead, "start {start_ms}ms");
                assert_eq!(bar_one % 24, 0);
            }
        }

        /// A count-in of exactly whole bars starts with a pulse at zero, at
        /// any tempo: floating point putting it a hair short must not drop
        /// a bar.
        #[test]
        fn a_count_in_of_whole_bars_pulses_from_zero() {
            for bpm in [60.0, 90.0, 100.0, 120.0, 133.0, 140.0, 150.0, 170.0, 180.0] {
                for bars in 1..=8u32 {
                    let start = Duration::from_secs_f64(bars as f64 * 4.0 * 60.0 / bpm);
                    let ticks = map(start, bpm, vec![]).beat_clock_ticks(Duration::from_secs(40));
                    assert!(
                        ticks[0] < Duration::from_micros(1),
                        "{bpm} BPM, {bars} bars: {:?}",
                        ticks[0]
                    );
                    for pair in ticks.windows(2) {
                        assert!(pair[1] > pair[0], "{bpm} BPM, {bars} bars: {pair:?}");
                    }
                }
            }
        }

        /// A tempo change lands on a pulse and the pulses after it run at
        /// the new tempo.
        #[test]
        fn a_tempo_change_retunes_the_pulses_from_the_change() {
            let ticks = secs(
                &map(
                    Duration::ZERO,
                    120.0,
                    vec![TempoChange {
                        position: TempoChangePosition::Time(Duration::from_secs(5)),
                        original_measure_beat: None,
                        bpm: Some(180.0),
                        time_signature: None,
                        transition: TempoTransition::Snap,
                    }],
                )
                .beat_clock_ticks(Duration::from_secs(7)),
            );
            // Ten beats at 120 BPM: the change is pulse 240.
            assert!((ticks[240] - 5.0).abs() < 1e-6, "{}", ticks[240]);
            assert!((ticks[240] - ticks[239] - PULSE_120).abs() < 1e-6);
            let pulse_180 = 60.0 / 180.0 / 24.0;
            assert!((ticks[241] - ticks[240] - pulse_180).abs() < 1e-6);
            assert!((ticks.last().unwrap() - ticks[ticks.len() - 2] - pulse_180).abs() < 1e-6);
        }

        /// Through a ramp the pulses speed up steadily, and every 24th one
        /// falls on the beat the tempo map (and the lighting) puts there.
        #[test]
        fn a_ramp_is_followed_pulse_by_pulse_and_stays_on_the_beat() {
            let tempo = map(
                Duration::from_millis(250),
                120.0,
                vec![TempoChange {
                    position: TempoChangePosition::Time(Duration::from_secs(2)),
                    original_measure_beat: None,
                    bpm: Some(180.0),
                    time_signature: None,
                    transition: TempoTransition::Beats(8.0, TransitionCurve::Linear),
                }],
            );
            let all = tempo.beat_clock_ticks(Duration::from_secs(10));
            // Pulses from bar 1 on: the lead-in is 12 of them.
            let lead = all
                .iter()
                .take_while(|at| **at < Duration::from_millis(250))
                .count();
            let ticks = secs(&all[lead..]);
            for pair in ticks.windows(2) {
                assert!(pair[1] > pair[0], "{pair:?}");
            }
            let gaps: Vec<f64> = ticks.windows(2).map(|p| p[1] - p[0]).collect();
            let first = gaps.first().unwrap();
            let last = gaps.last().unwrap();
            assert!((first - PULSE_120).abs() < 1e-6);
            assert!((last - 60.0 / 180.0 / 24.0).abs() < 1e-6);
            for pair in gaps.windows(2) {
                assert!(pair[1] <= pair[0] + 5e-9, "a ramp up slowed down: {pair:?}");
            }
            for quarter in (0..ticks.len()).step_by(24) {
                let beat = quarter / 24;
                let on_beat = tempo
                    .measure_to_time_with_offset(
                        beat as u32 / 4 + 1,
                        (beat % 4) as f64 + 1.0,
                        0,
                        0.0,
                    )
                    .unwrap()
                    .as_secs_f64();
                assert!(
                    (ticks[quarter] - on_beat).abs() < 1e-6,
                    "beat {beat}: pulse at {}, beat at {on_beat}",
                    ticks[quarter]
                );
            }
        }

        /// Pulses are in quarter notes whatever the bar: 6/8 does not change
        /// their spacing, only where the bars fall.
        #[test]
        fn the_metre_does_not_change_the_pulse() {
            let ticks = secs(
                &TempoMap::new(Duration::ZERO, 120.0, TimeSignature::new(6, 8), vec![])
                    .beat_clock_ticks(Duration::from_secs(1)),
            );
            for pair in ticks.windows(2) {
                assert!((pair[1] - pair[0] - PULSE_120).abs() < 1e-6, "{pair:?}");
            }
        }

        /// Snaps, ramps in beats and in bars, and metre changes: every pulse
        /// is where the tempo map's own beat-to-time walk puts its position.
        #[test]
        fn every_pulse_is_where_the_tempo_map_puts_it() {
            let changes = (1..40)
                .map(|i| TempoChange {
                    position: TempoChangePosition::Time(Duration::from_secs(i * 10)),
                    original_measure_beat: None,
                    bpm: Some(100.0 + (i % 7) as f64 * 10.0),
                    time_signature: (i % 5 == 0).then(|| TimeSignature::new(7, 8)),
                    transition: match i % 3 {
                        0 => TempoTransition::Beats(4.0, TransitionCurve::Linear),
                        1 => TempoTransition::Measures(2.0, TransitionCurve::Linear),
                        _ => TempoTransition::Snap,
                    },
                })
                .collect();
            let tempo = TempoMap::new(
                Duration::from_secs(2),
                120.0,
                TimeSignature::new(4, 4),
                changes,
            );
            let ticks = tempo.beat_clock_ticks(Duration::from_secs(420));
            let segments = &tempo.segments;
            let lead = ticks
                .iter()
                .take_while(|at| **at < Duration::from_secs(2))
                .count();
            assert!(ticks.len() > 20_000, "{}", ticks.len());
            for (k, at) in ticks[lead..].iter().enumerate() {
                assert_eq!(*at, segments.time_at(k as f64 / 24.0), "pulse {k}");
            }
        }

        /// No time, no pulses.
        #[test]
        fn nothing_to_play_has_no_pulses() {
            assert!(
                map(Duration::ZERO, 120.0, vec![])
                    .beat_clock_ticks(Duration::ZERO)
                    .is_empty()
            );
        }
    }

    // ── TimeSignature ──────────────────────────────────────────────

    #[test]
    fn time_signature_4_4() {
        let ts = TimeSignature::new(4, 4);
        assert!((ts.beats_per_measure() - 4.0).abs() < f64::EPSILON);
    }

    #[test]
    fn time_signature_3_4() {
        let ts = TimeSignature::new(3, 4);
        assert!((ts.beats_per_measure() - 3.0).abs() < f64::EPSILON);
    }

    #[test]
    fn time_signature_6_8() {
        // 6/8 = 6 * 4/8 = 3 quarter-note beats
        let ts = TimeSignature::new(6, 8);
        assert!((ts.beats_per_measure() - 3.0).abs() < f64::EPSILON);
    }

    #[test]
    fn time_signature_7_8() {
        // 7/8 = 7 * 4/8 = 3.5 quarter-note beats
        let ts = TimeSignature::new(7, 8);
        assert!((ts.beats_per_measure() - 3.5).abs() < f64::EPSILON);
    }

    #[test]
    fn time_signature_2_2() {
        // 2/2 = 2 * 4/2 = 4 quarter-note beats
        let ts = TimeSignature::new(2, 2);
        assert!((ts.beats_per_measure() - 4.0).abs() < f64::EPSILON);
    }

    // ── parse_signature_in ──────────────────────────────────────────

    #[test]
    fn a_signature_parses_in_either_range() {
        for range in [SignatureRange::Song, SignatureRange::Light] {
            for (raw, (n, d)) in [
                ("4/4", (4, 4)),
                ("7/8", (7, 8)),
                (" 6 / 8 ", (6, 8)),
                ("  4/4  ", (4, 4)),
                ("5/4", (5, 4)),
            ] {
                assert_eq!(
                    parse_signature_in(raw, range),
                    Ok(TimeSignature::new(n, d)),
                    "{raw:?} in {range:?}"
                );
            }
            for raw in ["44", "4/4/4", "abc/4", "", "/", "0/4", "3/0"] {
                assert!(
                    parse_signature_in(raw, range).is_err(),
                    "{raw:?} in {range:?}"
                );
            }
        }
    }

    /// A song's range is a numerator up to 64 over a power of two up to
    /// 32, with the errors its config has always given; a light show's
    /// takes the rest, bar a zero or a denominator over 64.
    #[test]
    fn a_songs_signature_range_is_narrower_than_a_light_shows() {
        for raw in ["4/3", "65/4", "4/64"] {
            assert!(
                parse_signature_in(raw, SignatureRange::Song).is_err(),
                "{raw:?}"
            );
            assert!(
                parse_signature_in(raw, SignatureRange::Light).is_ok(),
                "{raw:?}"
            );
        }
        for raw in ["1/65", "1/4294967295"] {
            assert!(
                parse_signature_in(raw, SignatureRange::Light).is_err(),
                "{raw:?}"
            );
        }
        assert_eq!(
            parse_signature_in("1/4294967295", SignatureRange::Light).unwrap_err(),
            "time signature \"1/4294967295\" has denominator 4294967295; \
             the most it may be is 64"
        );
        let song = |raw| parse_signature_in(raw, SignatureRange::Song).unwrap_err();
        assert_eq!(song("0/4"), "time signature numerator 0 out of range");
        assert_eq!(
            song("4/3"),
            "time signature denominator 3 must be a power of two up to 32"
        );
        assert_eq!(
            song("44"),
            "time signature \"44\" must be numerator/denominator"
        );
        assert_eq!(song("x/4"), "invalid time signature numerator in \"x/4\"");
        assert_eq!(song("4/x"), "invalid time signature denominator in \"4/x\"");
    }

    // ── TransitionCurve::bpm_at ────────────────────────────────────

    #[test]
    fn linear_bpm_at_start() {
        assert!((TransitionCurve::Linear.bpm_at(0.0, 120.0, 180.0) - 120.0).abs() < f64::EPSILON);
    }

    #[test]
    fn linear_bpm_at_end() {
        assert!((TransitionCurve::Linear.bpm_at(1.0, 120.0, 180.0) - 180.0).abs() < f64::EPSILON);
    }

    #[test]
    fn linear_bpm_at_midpoint() {
        assert!((TransitionCurve::Linear.bpm_at(0.5, 120.0, 180.0) - 150.0).abs() < f64::EPSILON);
    }

    #[test]
    fn linear_bpm_clamped_below_zero() {
        // t < 0 should clamp to 0
        assert!((TransitionCurve::Linear.bpm_at(-0.5, 100.0, 200.0) - 100.0).abs() < f64::EPSILON);
    }

    #[test]
    fn linear_bpm_clamped_above_one() {
        // t > 1 should clamp to 1
        assert!((TransitionCurve::Linear.bpm_at(1.5, 100.0, 200.0) - 200.0).abs() < f64::EPSILON);
    }

    #[test]
    fn linear_bpm_deceleration() {
        // BPM decreasing
        assert!((TransitionCurve::Linear.bpm_at(0.5, 200.0, 100.0) - 150.0).abs() < f64::EPSILON);
    }

    // ── SegmentRamp::beats_in_secs ──────────────────────────────────

    /// A ramp from `old` to `new` BPM over `total` seconds, `elapsed` in.
    fn ramp(old: f64, new: f64, total: f64, elapsed: f64) -> SegmentRamp {
        SegmentRamp {
            old_bpm: old,
            new_bpm: new,
            total_secs: total,
            elapsed_secs: elapsed,
            curve: TransitionCurve::Linear,
        }
    }

    #[test]
    fn beats_in_secs_constant_bpm() {
        // When old_bpm == new_bpm, this reduces to bpm * dt / 60
        let beats = ramp(120.0, 120.0, 4.0, 0.0).beats_in_secs(2.0, 120.0);
        // 120 bpm for 2 seconds = 4 beats
        assert!((beats - 4.0).abs() < 1e-9);
    }

    #[test]
    fn beats_in_secs_full_transition() {
        // Full transition from 60 to 120 bpm over 4 seconds
        // integral of (60 + 60*t/4)/60 from 0 to 4 = integral of (1 + t/4) from 0 to 4
        // = [t + t^2/8] from 0 to 4 = 4 + 16/8 = 4 + 2 = 6
        let beats = ramp(60.0, 120.0, 4.0, 0.0).beats_in_secs(4.0, 120.0);
        assert!((beats - 6.0).abs() < 1e-9);
    }

    #[test]
    fn beats_in_secs_half_transition() {
        // First 2 seconds of a 4-second transition from 60 to 120 bpm
        // integral of (60 + 60*t/4)/60 from 0 to 2 = integral of (1 + t/4) from 0 to 2
        // = [t + t^2/8] from 0 to 2 = 2 + 4/8 = 2 + 0.5 = 2.5
        let beats = ramp(60.0, 120.0, 4.0, 0.0).beats_in_secs(2.0, 120.0);
        assert!((beats - 2.5).abs() < 1e-9);
    }

    // ── TransitionCurve::beats_in_remaining_transition ──────────────

    #[test]
    fn beats_in_remaining_from_start() {
        // From start to end should equal beats_in_secs for the full duration
        let full = ramp(60.0, 120.0, 4.0, 0.0).beats_in_secs(4.0, 120.0);
        let remaining =
            TransitionCurve::Linear.beats_in_remaining_transition(60.0, 120.0, 4.0, 0.0);
        assert!((full - remaining).abs() < 1e-9);
    }

    #[test]
    fn beats_in_remaining_from_midpoint() {
        // Second half of transition: from elapsed=2 to total=4
        // integral of (60 + 60*t/4)/60 from 2 to 4
        // = [t + t^2/8] from 2 to 4 = (4+2) - (2+0.5) = 6 - 2.5 = 3.5
        let remaining =
            TransitionCurve::Linear.beats_in_remaining_transition(60.0, 120.0, 4.0, 2.0);
        assert!((remaining - 3.5).abs() < 1e-9);
    }

    // ── TransitionCurve::solve_duration_for_beats ────────────────────

    #[test]
    fn solve_duration_constant_bpm() {
        // Constant 120 bpm: 4 beats should take 2 seconds
        let dt = TransitionCurve::Linear
            .solve_duration_for_beats(120.0, 120.0, 4.0, 0.0, 4.0)
            .unwrap();
        assert!((dt - 2.0).abs() < 1e-6);
    }

    #[test]
    fn solve_duration_round_trip() {
        // beats_in_secs -> secs_for_beats should round-trip, from the start
        // of a ramp and from part way in.
        for elapsed in [0.0, 2.5] {
            let ramp = ramp(80.0, 160.0, 8.0, elapsed);
            let beats = ramp.beats_in_secs(3.0, 160.0);
            let dt_output = ramp.secs_for_beats(beats, 160.0);
            assert!((3.0 - dt_output).abs() < 1e-6, "{elapsed} in: {dt_output}");
        }
    }

    /// A near-flat ramp's `a` is tiny but over the linear cut-off; the
    /// solve keeps its precision there rather than cancelling (#638).
    #[test]
    fn a_near_flat_ramp_solves_without_cancelling() {
        let (old, new, beats) = (60.000001, 60.0, 16.0);
        let curve = TransitionCurve::Linear;
        let total = curve.duration_for_beats(old, new, beats);
        let solved = curve
            .solve_duration_for_beats(old, new, total, 0.0, beats)
            .unwrap();
        assert!((solved - total).abs() < 1e-9, "{solved} vs {total}");
        // Part way in, too.
        let part = ramp(old, new, total, 4.0).secs_for_beats(6.0, new);
        let back = ramp(old, new, total, 4.0).beats_in_secs(part, new);
        assert!((back - 6.0).abs() < 1e-9, "{back}");
        assert!((part - 6.0).abs() < 1e-6, "{part}");
    }

    #[test]
    fn solve_duration_zero_bpm_returns_none() {
        // Both BPMs zero should return None
        let result = TransitionCurve::Linear.solve_duration_for_beats(0.0, 0.0, 4.0, 0.0, 1.0);
        assert!(result.is_none());
    }

    /// Beats a ramp down never reaches have no time on its curve: the
    /// curve says so, rather than guessing from an average tempo, and the
    /// ramp settles at the new tempo for the beats past its end.
    #[test]
    fn beats_past_a_ramps_reach_are_timed_at_the_settled_tempo() {
        // 120 to 60 BPM over 4 s covers 6 beats; 100 beats are past it.
        assert!(
            TransitionCurve::Linear
                .solve_duration_for_beats(120.0, 60.0, 4.0, 0.0, 100.0)
                .is_none()
        );
        let secs = ramp(120.0, 60.0, 4.0, 0.0).secs_for_beats(100.0, 60.0);
        assert!((secs - (4.0 + 94.0)).abs() < 1e-9, "{secs}");
    }

    // ── TempoChangePosition ─────────────────────────────────────────

    #[test]
    fn tempo_change_position_time() {
        let pos = TempoChangePosition::Time(Duration::from_secs(5));
        assert_eq!(pos.absolute_time(), Some(Duration::from_secs(5)));
    }

    #[test]
    fn tempo_change_position_measure_beat() {
        let pos = TempoChangePosition::MeasureBeat(4, 1.0);
        assert_eq!(pos.absolute_time(), None);
    }

    // ── TempoMap basics ─────────────────────────────────────────────

    fn simple_tempo_map(bpm: f64) -> TempoMap {
        TempoMap::new(Duration::ZERO, bpm, TimeSignature::new(4, 4), vec![])
    }

    #[test]
    fn bpm_at_time_no_changes() {
        let map = simple_tempo_map(120.0);
        assert!((map.bpm_at_time(Duration::from_secs(10), 0.0) - 120.0).abs() < f64::EPSILON);
    }

    #[test]
    fn time_signature_at_time_no_changes() {
        let map = simple_tempo_map(120.0);
        assert_eq!(
            map.time_signature_at_time(Duration::from_secs(10), 0.0),
            TimeSignature::new(4, 4)
        );
    }

    #[test]
    fn bpm_at_time_with_snap_change() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(5)),
                original_measure_beat: None,
                bpm: Some(180.0),
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        // Before the change
        assert!((map.bpm_at_time(Duration::from_secs(3), 0.0) - 120.0).abs() < f64::EPSILON);
        // After the change
        assert!((map.bpm_at_time(Duration::from_secs(6), 0.0) - 180.0).abs() < f64::EPSILON);
    }

    #[test]
    fn time_signature_change() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(8)),
                original_measure_beat: None,
                bpm: None,
                time_signature: Some(TimeSignature::new(3, 4)),
                transition: TempoTransition::Snap,
            }],
        );
        assert_eq!(
            map.time_signature_at_time(Duration::from_secs(3), 0.0),
            TimeSignature::new(4, 4)
        );
        assert_eq!(
            map.time_signature_at_time(Duration::from_secs(10), 0.0),
            TimeSignature::new(3, 4)
        );
    }

    // ── TempoMap::beats_to_duration ──────────────────────────────────

    #[test]
    fn beats_to_duration_constant_tempo() {
        let map = simple_tempo_map(120.0);
        // 4 beats at 120 bpm = 2 seconds
        let dur = map.beats_to_duration(4.0, Duration::ZERO, 0.0);
        assert!((dur.as_secs_f64() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn beats_to_duration_across_tempo_change() {
        let map = TempoMap::new(
            Duration::ZERO,
            60.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(2)),
                original_measure_beat: None,
                bpm: Some(120.0),
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        // 3 beats starting at t=0: 60 bpm = 1 beat/sec
        // First 2 beats take 2 seconds (reaching tempo change at t=2)
        // Then 1 beat at 120 bpm = 0.5 seconds
        // Total = 2.5 seconds
        let dur = map.beats_to_duration(3.0, Duration::ZERO, 0.0);
        assert!((dur.as_secs_f64() - 2.5).abs() < 1e-6);
    }

    #[test]
    fn beats_to_duration_starting_after_change() {
        let map = TempoMap::new(
            Duration::ZERO,
            60.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(2)),
                original_measure_beat: None,
                bpm: Some(120.0),
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        // 4 beats starting at t=5 (after the tempo change to 120 bpm)
        // 4 beats at 120 bpm = 2 seconds
        let dur = map.beats_to_duration(4.0, Duration::from_secs(5), 0.0);
        assert!((dur.as_secs_f64() - 2.0).abs() < 1e-6);
    }

    // ── TempoMap::beats_before / measures_before ──────────────────────

    #[test]
    fn beats_and_measures_before_count_back_through_changes() {
        // 60 bpm to t=2, then 120 bpm.
        let map = TempoMap::new(
            Duration::ZERO,
            60.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(2)),
                original_measure_beat: None,
                bpm: Some(120.0),
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        // From t=3: the 2 beats after the change (1 s), then 1 at 60 bpm.
        let three_beats = map.beats_before(3.0, Duration::from_secs(3));
        assert!(
            (three_beats.as_secs_f64() - 2.0).abs() < 1e-6,
            "{three_beats:?}"
        );
        // Bar 2 starts at t=4 (four beats at 60); one bar back from t=6 is
        // 4 beats at 120 = 2 s.
        let bar = map.measures_before(1.0, Duration::from_secs(6));
        assert!((bar.as_secs_f64() - 2.0).abs() < 1e-6, "{bar:?}");
        // Counting back and forward agree.
        let forward = map.measures_to_duration(1.0, Duration::from_secs(6) - bar, 0.0);
        assert_eq!(forward, bar);
    }

    // ── TempoMap::measures_to_duration ────────────────────────────────

    #[test]
    fn measures_to_duration_constant_tempo_4_4() {
        let map = simple_tempo_map(120.0);
        // 2 measures of 4/4 at 120 bpm = 8 beats = 4 seconds
        let dur = map.measures_to_duration(2.0, Duration::ZERO, 0.0);
        assert!((dur.as_secs_f64() - 4.0).abs() < 1e-9);
    }

    /// The Jotunheim tempo block from #526: 12/8 at 169, a snap to 150 at
    /// bar 3, and a one-measure ramp to `ramp_to` at bar 5.
    fn ramp_map(ramp_to: f64) -> TempoMap {
        TempoMap::new(
            Duration::from_millis(35),
            169.0,
            TimeSignature::new(12, 8),
            vec![
                TempoChange {
                    position: TempoChangePosition::MeasureBeat(3, 1.0),
                    original_measure_beat: None,
                    bpm: Some(150.0),
                    time_signature: None,
                    transition: TempoTransition::Snap,
                },
                TempoChange {
                    position: TempoChangePosition::MeasureBeat(5, 1.0),
                    original_measure_beat: None,
                    bpm: Some(ramp_to),
                    time_signature: None,
                    transition: TempoTransition::Measures(1.0, TransitionCurve::Linear),
                },
            ],
        )
    }

    fn bar(map: &TempoMap, measure: u32, offset_secs: f64) -> Duration {
        map.measure_to_time_with_offset(measure, 1.0, 0, 0.0)
            .unwrap()
            + Duration::from_secs_f64(offset_secs)
    }

    fn assert_close(got: Duration, want: Duration, what: &str) {
        let diff = (got.as_secs_f64() - want.as_secs_f64()).abs();
        assert!(diff < 1e-6, "{what}: got {got:?}, want {want:?}");
    }

    /// #526: one measure started on the downbeat of a ramp bar ends on the
    /// next downbeat -- for a ritardando and an accelerando, in measures and
    /// in the equivalent beats, with and without an offset.
    #[test]
    fn a_measure_inside_a_ramp_ends_on_the_next_downbeat() {
        for ramp_to in [100.0, 200.0] {
            let map = ramp_map(ramp_to);
            for offset in [0.0, 2.4] {
                let start = bar(&map, 5, offset);
                let next = bar(&map, 6, offset);
                assert_close(
                    start + map.measures_to_duration(1.0, start, offset),
                    next,
                    &format!("1 measure, ramp to {ramp_to}, offset {offset}"),
                );
                assert_close(
                    start + map.beats_to_duration(6.0, start, offset),
                    next,
                    &format!("6 beats, ramp to {ramp_to}, offset {offset}"),
                );
                // Two measures from mid-bar 4 cross the snap-free bar 4 tail,
                // the ramp bar, and land half-way through bar 6.
                let from = map.measure_to_time_with_offset(4, 4.0, 0, 0.0).unwrap()
                    + Duration::from_secs_f64(offset);
                let to = map.measure_to_time_with_offset(6, 4.0, 0, 0.0).unwrap()
                    + Duration::from_secs_f64(offset);
                assert_close(
                    from + map.measures_to_duration(2.0, from, offset),
                    to,
                    &format!("2 measures across the ramp, ramp to {ramp_to}, offset {offset}"),
                );
            }
        }
    }

    /// A tempo that is no tempo gives a beat position that is not a
    /// number; a length in measures from it answers rather than walking
    /// bars for ever looking for it.
    #[test]
    fn a_length_in_measures_at_no_tempo_does_not_hang() {
        let map = simple_tempo_map(f64::NAN);
        map.measures_to_duration(1.0, Duration::from_secs(1), 0.0);
        map.measures_before(1.0, Duration::from_secs(1));
    }

    #[test]
    fn measures_to_duration_fractional() {
        let map = simple_tempo_map(120.0);
        // 0.5 measures of 4/4 at 120 bpm = 2 beats = 1 second
        let dur = map.measures_to_duration(0.5, Duration::ZERO, 0.0);
        assert!((dur.as_secs_f64() - 1.0).abs() < 1e-9);
    }

    // ── TempoMap::measure_to_time_with_offset ────────────────────────

    #[test]
    fn measure_to_time_measure_1_beat_1() {
        let map = simple_tempo_map(120.0);
        // Measure 1, beat 1, no offset = start_offset = 0
        let t = map.measure_to_time_with_offset(1, 1.0, 0, 0.0).unwrap();
        assert!((t.as_secs_f64() - 0.0).abs() < 1e-9);
    }

    #[test]
    fn measure_to_time_measure_2_beat_1() {
        let map = simple_tempo_map(120.0);
        // Measure 2, beat 1 = 4 beats at 120 bpm = 2 seconds
        let t = map.measure_to_time_with_offset(2, 1.0, 0, 0.0).unwrap();
        assert!((t.as_secs_f64() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn measure_to_time_measure_1_beat_3() {
        let map = simple_tempo_map(120.0);
        // Measure 1, beat 3 = 2 beats at 120 bpm = 1 second
        let t = map.measure_to_time_with_offset(1, 3.0, 0, 0.0).unwrap();
        assert!((t.as_secs_f64() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn measure_to_time_with_start_offset() {
        let map = TempoMap::new(
            Duration::from_secs(1),
            120.0,
            TimeSignature::new(4, 4),
            vec![],
        );
        // Measure 1, beat 1 with start_offset=1s
        let t = map.measure_to_time_with_offset(1, 1.0, 0, 0.0).unwrap();
        assert!((t.as_secs_f64() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn measure_to_time_invalid_measure_zero() {
        let map = simple_tempo_map(120.0);
        assert!(map.measure_to_time_with_offset(0, 1.0, 0, 0.0).is_none());
    }

    #[test]
    fn measure_to_time_invalid_beat_below_one() {
        let map = simple_tempo_map(120.0);
        assert!(map.measure_to_time_with_offset(1, 0.5, 0, 0.0).is_none());
    }

    /// `offset_secs` shifts the whole map: a position after a change, at a
    /// bar or at a time, is that much later. (It used to shift only the
    /// placement of time-positioned changes, by the offset's worth of beats
    /// on the unshifted map, and leave the position itself unshifted.)
    #[test]
    fn measure_to_time_with_offset_secs_shifts_the_position() {
        for position in [
            TempoChangePosition::MeasureBeat(3, 1.0),
            TempoChangePosition::Time(Duration::from_secs(4)),
        ] {
            let map = TempoMap::new(
                Duration::ZERO,
                120.0,
                TimeSignature::new(4, 4),
                vec![snap_change(position.clone(), Some(60.0), None)],
            );
            // Bars 1-2 at 120 are 4 s, bars 3-4 at 60 are 8 s; bar 5 is 2 s
            // later under an offset of 2 s.
            for (offset, want) in [(0.0, 12.0), (2.0, 14.0)] {
                let bar5 = map.measure_to_time_with_offset(5, 1.0, 0, offset).unwrap();
                assert!(
                    (bar5.as_secs_f64() - want).abs() < 1e-9,
                    "{position:?} offset {offset}: {bar5:?}"
                );
            }
        }
    }

    #[test]
    fn measure_to_time_with_measure_offset() {
        let map = simple_tempo_map(120.0);
        // Measure 1 with offset 2 → effective playback measure 3
        // = 8 beats at 120 bpm = 4 seconds
        let t = map.measure_to_time_with_offset(1, 1.0, 2, 0.0).unwrap();
        assert!((t.as_secs_f64() - 4.0).abs() < 1e-9);
    }

    // ── TempoMap construction with MeasureBeat positions ─────────────

    #[test]
    fn tempo_map_resolves_measure_beat_to_time() {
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
        // Measure 3 beat 1 at 120 bpm 4/4 = 8 beats = 4 seconds
        let change_time = map.changes[0].position.absolute_time().unwrap();
        assert!((change_time.as_secs_f64() - 4.0).abs() < 1e-6);
        // After the change
        assert!((map.bpm_at_time(Duration::from_secs(5), 0.0) - 60.0).abs() < f64::EPSILON);
    }

    // ── TempoMap with offset_secs ────────────────────────────────────

    #[test]
    fn bpm_at_time_with_offset() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(5)),
                original_measure_beat: None,
                bpm: Some(60.0),
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        // Without offset, change at t=5: at t=4 we should still be at 120
        assert!((map.bpm_at_time(Duration::from_secs(4), 0.0) - 120.0).abs() < f64::EPSILON);
        // With offset=3, change shifts to t=8: at t=6 we should still be at 120
        assert!((map.bpm_at_time(Duration::from_secs(6), 3.0) - 120.0).abs() < f64::EPSILON);
        // With offset=3, at t=9 we should be at 60
        assert!((map.bpm_at_time(Duration::from_secs(9), 3.0) - 60.0).abs() < f64::EPSILON);
    }

    // ── Multiple tempo changes ────────────────────────────────────────

    #[test]
    fn multiple_snap_tempo_changes() {
        let map = TempoMap::new(
            Duration::ZERO,
            60.0,
            TimeSignature::new(4, 4),
            vec![
                TempoChange {
                    position: TempoChangePosition::Time(Duration::from_secs(4)),
                    original_measure_beat: None,
                    bpm: Some(120.0),
                    time_signature: None,
                    transition: TempoTransition::Snap,
                },
                TempoChange {
                    position: TempoChangePosition::Time(Duration::from_secs(8)),
                    original_measure_beat: None,
                    bpm: Some(60.0),
                    time_signature: None,
                    transition: TempoTransition::Snap,
                },
            ],
        );
        assert!((map.bpm_at_time(Duration::from_secs(2), 0.0) - 60.0).abs() < f64::EPSILON);
        assert!((map.bpm_at_time(Duration::from_secs(6), 0.0) - 120.0).abs() < f64::EPSILON);
        assert!((map.bpm_at_time(Duration::from_secs(10), 0.0) - 60.0).abs() < f64::EPSILON);
    }

    #[test]
    fn beats_to_duration_across_multiple_changes() {
        let map = TempoMap::new(
            Duration::ZERO,
            60.0, // 1 beat/sec
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(2)),
                original_measure_beat: None,
                bpm: Some(60.0), // same BPM (no change, effectively)
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        // 4 beats at constant 60 bpm = 4 seconds
        let dur = map.beats_to_duration(4.0, Duration::ZERO, 0.0);
        assert!((dur.as_secs_f64() - 4.0).abs() < 1e-6);
    }

    // ── bpm_at_time: Beats transition ───────────────────────────────

    #[test]
    fn bpm_at_time_during_beats_transition() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(2)),
                original_measure_beat: None,
                bpm: Some(60.0),
                time_signature: None,
                transition: TempoTransition::Beats(8.0, TransitionCurve::Linear),
            }],
        );
        // Before change: should be 120
        let bpm_before = map.bpm_at_time(Duration::from_secs(1), 0.0);
        assert!((bpm_before - 120.0).abs() < f64::EPSILON);

        // After transition completes: should be 60
        let bpm_after = map.bpm_at_time(Duration::from_secs(20), 0.0);
        assert!((bpm_after - 60.0).abs() < f64::EPSILON);
    }

    // ── bpm_at_time: with offset_secs shifting change ──────────────

    #[test]
    fn bpm_at_time_with_offset_shifts_change() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(4)),
                original_measure_beat: None,
                bpm: Some(60.0),
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        // Without offset: at t=5, should be 60bpm (after change at t=4)
        let bpm_no_offset = map.bpm_at_time(Duration::from_secs(5), 0.0);
        assert!((bpm_no_offset - 60.0).abs() < f64::EPSILON);

        // With offset=2: change shifts to t=6, so at t=5 still 120bpm
        let bpm_with_offset = map.bpm_at_time(Duration::from_secs(5), 2.0);
        assert!((bpm_with_offset - 120.0).abs() < f64::EPSILON);
    }

    // ── time_signature_at_time: with ts change ──────────────────────

    #[test]
    fn time_signature_at_time_with_change() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs(5)),
                original_measure_beat: None,
                bpm: None,
                time_signature: Some(TimeSignature::new(3, 4)),
                transition: TempoTransition::Snap,
            }],
        );
        let ts_before = map.time_signature_at_time(Duration::from_secs(3), 0.0);
        assert_eq!(ts_before, TimeSignature::new(4, 4));

        let ts_after = map.time_signature_at_time(Duration::from_secs(6), 0.0);
        assert_eq!(ts_after, TimeSignature::new(3, 4));
    }

    // ── TempoMap::new: sorting and resolution ───────────────────────

    #[test]
    fn tempo_map_sorts_changes_by_time() {
        // Changes given out of order should be sorted
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                TempoChange {
                    position: TempoChangePosition::Time(Duration::from_secs(8)),
                    original_measure_beat: None,
                    bpm: Some(180.0),
                    time_signature: None,
                    transition: TempoTransition::Snap,
                },
                TempoChange {
                    position: TempoChangePosition::Time(Duration::from_secs(4)),
                    original_measure_beat: None,
                    bpm: Some(60.0),
                    time_signature: None,
                    transition: TempoTransition::Snap,
                },
            ],
        );
        // Should respect ordering: 120 -> 60 at t=4 -> 180 at t=8
        let bpm_5 = map.bpm_at_time(Duration::from_secs(5), 0.0);
        assert!((bpm_5 - 60.0).abs() < f64::EPSILON);
        let bpm_9 = map.bpm_at_time(Duration::from_secs(9), 0.0);
        assert!((bpm_9 - 180.0).abs() < f64::EPSILON);
    }

    // ── Changes before bar 1 / mid-bar metre changes ─────────────────

    fn snap_change(
        position: TempoChangePosition,
        bpm: Option<f64>,
        time_signature: Option<TimeSignature>,
    ) -> TempoChange {
        TempoChange {
            position,
            original_measure_beat: None,
            bpm,
            time_signature,
            transition: TempoTransition::Snap,
        }
    }

    /// A time-positioned change before bar 1 counts as at bar 1, and the
    /// beat walks do not panic on it.
    #[test]
    fn a_timed_change_with_its_bar_is_placed_at_the_bar() {
        // Its measure and beat place it, not its time: bar 2 beat 3 is
        // 3.75 s in, so 3.1 s, before it is reached, reads as its bar.
        let map = TempoMap::new(
            Duration::from_secs_f64(1.5),
            160.0,
            TimeSignature::new(4, 4),
            vec![TempoChange {
                position: TempoChangePosition::Time(Duration::from_secs_f64(3.1)),
                original_measure_beat: Some((2, 3.0)),
                bpm: Some(120.0),
                time_signature: None,
                transition: TempoTransition::Snap,
            }],
        );
        assert_eq!(
            map.time_to_measure_beat(Duration::from_secs_f64(3.1)),
            (2, 3.0)
        );
    }

    #[test]
    fn a_time_change_before_bar_one_counts_as_at_bar_one() {
        let map = TempoMap::new(
            Duration::from_secs(5),
            120.0,
            TimeSignature::new(4, 4),
            vec![snap_change(
                TempoChangePosition::Time(Duration::from_secs(2)),
                Some(140.0),
                None,
            )],
        );
        // Bar 2 is a bar of 140 BPM after bar 1 at 5s.
        let bar2 = map.measure_to_time_with_offset(2, 1.0, 0, 0.0).unwrap();
        assert!(
            (bar2.as_secs_f64() - (5.0 + 4.0 * 60.0 / 140.0)).abs() < 1e-9,
            "{bar2:?}"
        );
        assert!(!map.beat_clock_ticks(Duration::from_secs(10)).is_empty());
    }

    /// `bpm_at_time` reads the tempo the beat walk has: a ramp that starts
    /// inside another starts from the tempo the walk reached it at (it used
    /// to be read a nanosecond before the change), and a ramp change before
    /// bar 1 runs from bar 1, where the walk starts it (it used to run from
    /// the change's own time, and be over by bar 1).
    #[test]
    fn bpm_at_time_reads_the_walk() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                ramp_change(
                    TempoChangePosition::MeasureBeat(2, 1.0),
                    180.0,
                    TempoTransition::Beats(8.0, TransitionCurve::Linear),
                ),
                ramp_change(
                    TempoChangePosition::MeasureBeat(3, 1.0),
                    60.0,
                    TempoTransition::Beats(4.0, TransitionCurve::Linear),
                ),
            ],
        );
        let bar3 = map.changes[1].position.absolute_time().unwrap();
        let second = map.segments.states[2].ramp.unwrap();
        assert_eq!(map.bpm_at_time(bar3, 0.0), second.old_bpm);
        assert!(second.old_bpm > 120.0 && second.old_bpm < 180.0);
        let mid = bar3 + Duration::from_secs_f64(second.total_secs / 2.0);
        assert!((map.bpm_at_time(mid, 0.0) - (second.old_bpm + 60.0) / 2.0).abs() < 1e-6);

        // A 4-beat ramp from 120 to 60 at 2 s, with bar 1 at 5 s: it runs
        // from 5 s, over 8/3 s.
        let early = TempoMap::new(
            Duration::from_secs(5),
            120.0,
            TimeSignature::new(4, 4),
            vec![ramp_change(
                TempoChangePosition::Time(Duration::from_secs(2)),
                60.0,
                TempoTransition::Beats(4.0, TransitionCurve::Linear),
            )],
        );
        assert_eq!(early.bpm_at_time(Duration::from_secs(1), 0.0), 120.0);
        assert_eq!(early.bpm_at_time(Duration::from_secs(5), 0.0), 120.0);
        assert!((early.bpm_at_time(Duration::from_millis(6_333), 0.0) - 90.0).abs() < 0.1);
        assert_eq!(early.bpm_at_time(Duration::from_secs(8), 0.0), 60.0);
    }

    /// A ramp written at the same instant as a snap starts from the snapped
    /// tempo, the one the beat walk has at the change (it used to be read a
    /// nanosecond before the change, and ramp from the tempo before the
    /// snap).
    #[test]
    fn a_ramp_beside_a_snap_starts_from_the_snapped_tempo() {
        let map = TempoMap::new(
            Duration::ZERO,
            200.0,
            TimeSignature::new(4, 4),
            vec![
                snap_change(
                    TempoChangePosition::Time(Duration::from_secs(6)),
                    Some(120.0),
                    None,
                ),
                ramp_change(
                    TempoChangePosition::Time(Duration::from_secs(6)),
                    90.0,
                    TempoTransition::Beats(8.0, TransitionCurve::Linear),
                ),
            ],
        );
        // 8 beats from 120 to 90 average 105: 32/7 s; a second in, the ramp
        // is 7/32 of the way from 120 to 90.
        assert_eq!(map.bpm_at_time(Duration::from_secs(6), 0.0), 120.0);
        let at7 = map.bpm_at_time(Duration::from_secs(7), 0.0);
        assert!((at7 - 113.4375).abs() < 1e-6, "{at7}");
    }

    /// A time's beat position is read by the one walk lengths and cue
    /// positions use: a bar-positioned change at its written beats, a
    /// time-positioned one placed through them, exactly where `TempoMap::new`
    /// put it. (Reading it off the changes' resolved times instead placed a
    /// bar-positioned change a few nanoseconds' worth of beats off.) A time
    /// before bar 1 is still bar 1 to the grid, and still a negative beat
    /// position to a length.
    #[test]
    fn a_time_is_placed_by_the_walk_lengths_use() {
        let map = TempoMap::new(
            Duration::from_millis(250),
            169.0,
            TimeSignature::new(4, 4),
            vec![
                snap_change(TempoChangePosition::MeasureBeat(3, 1.0), Some(150.0), None),
                snap_change(
                    TempoChangePosition::Time(Duration::from_secs(7)),
                    Some(100.0),
                    None,
                ),
            ],
        );
        let segments = &map.segments;
        let timed = map.changes[1].position.absolute_time().unwrap();
        assert_eq!(segments.beats_at(timed), segments.states[2].beats);
        // Bar 3 at 0.25 + 480/169 s; 5 s is the rest of that at 150.
        let at5 = segments.beats_at(Duration::from_secs(5));
        let want = 8.0 + (5.0 - 0.25 - 480.0 / 169.0) * 2.5;
        assert!((at5 - want).abs() < 1e-9, "{at5}");
        assert_eq!(
            map.time_to_measure_beat(Duration::from_millis(100)),
            (1, 1.0)
        );
        // One beat from 100 ms counts the lead-in at the starting tempo:
        // 60/169 s, not the 150 ms to bar 1 and then a beat.
        let beat = map.beats_to_duration(1.0, Duration::from_millis(100), 0.0);
        assert!((beat.as_secs_f64() - 60.0 / 169.0).abs() < 1e-9, "{beat:?}");
    }

    /// A metre change anchored mid-bar governs from the next bar (as the
    /// beat grid, the clock and `time_signature_at_measure` have it). A
    /// later tempo change then takes effect where the grid puts its bar,
    /// for `bpm_at_time` too.
    #[test]
    fn bpm_at_time_agrees_with_the_grid_after_a_mid_bar_metre_change() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                snap_change(
                    TempoChangePosition::MeasureBeat(2, 3.0),
                    None,
                    Some(TimeSignature::new(3, 4)),
                ),
                snap_change(TempoChangePosition::MeasureBeat(4, 1.0), Some(60.0), None),
            ],
        );
        // Bar 1 (4) + bar 2 (4, the change is mid-bar) + bar 3 (3) = 11 beats.
        let bar4 = map.measure_to_time_with_offset(4, 1.0, 0, 0.0).unwrap();
        assert!((bar4.as_secs_f64() - 5.5).abs() < 1e-9, "{bar4:?}");
        // Clock pulses still at 120 just before bar 4.
        let ticks = map.beat_clock_ticks(Duration::from_secs(7));
        let gap = ticks
            .windows(2)
            .find(|w| w[1] > Duration::from_millis(5300))
            .unwrap();
        assert!(((gap[1] - gap[0]).as_secs_f64() - 0.5 / 24.0).abs() < 1e-6);
        // ... and bpm_at_time agrees, either side of bar 4.
        assert_eq!(map.bpm_at_time(Duration::from_millis(5250), 0.0), 120.0);
        assert_eq!(map.bpm_at_time(Duration::from_millis(5600), 0.0), 60.0);
    }

    /// Bar-positioned changes after a time-positioned one are reached at the
    /// tempo it set, not at the tempo before it.
    #[test]
    fn a_bar_change_after_a_time_change_counts_through_its_tempo() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                snap_change(
                    TempoChangePosition::Time(Duration::from_secs(10)),
                    Some(60.0),
                    None,
                ),
                snap_change(TempoChangePosition::MeasureBeat(20, 1.0), Some(100.0), None),
            ],
        );
        // 10s at 120 is bar 6; bars 6 to 19 are 56 beats at 60.
        let resolved = map.changes[1].position.absolute_time().unwrap();
        assert!((resolved.as_secs_f64() - 66.0).abs() < 1e-9, "{resolved:?}");
        let bar20 = map.measure_to_time_with_offset(20, 1.0, 0, 0.0).unwrap();
        assert!((bar20.as_secs_f64() - 66.0).abs() < 1e-9, "{bar20:?}");
        assert_eq!(map.bpm_at_time(Duration::from_secs(65), 0.0), 60.0);
        assert_eq!(map.bpm_at_time(Duration::from_millis(66_500), 0.0), 100.0);
    }

    /// A time-positioned change later than a bar-positioned one is taken in
    /// time order, after it, rather than ahead of every bar-positioned
    /// change (which counted bar 3 back from 30s and panicked).
    #[test]
    fn changes_resolve_in_time_order_whatever_their_positions() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                snap_change(
                    TempoChangePosition::Time(Duration::from_secs(30)),
                    Some(140.0),
                    None,
                ),
                snap_change(TempoChangePosition::MeasureBeat(3, 1.0), Some(100.0), None),
            ],
        );
        let times: Vec<_> = map
            .changes
            .iter()
            .map(|change| change.position.absolute_time().unwrap())
            .collect();
        assert_eq!(times, vec![Duration::from_secs(4), Duration::from_secs(30)]);
        assert_eq!(map.bpm_at_time(Duration::from_secs(10), 0.0), 100.0);
        assert_eq!(map.bpm_at_time(Duration::from_secs(31), 0.0), 140.0);
        // Bar 3 at 4s; 26s at 100 is 43 1/3 beats on, then 140.
        let bar16 = map.measure_to_time_with_offset(16, 1.0, 0, 0.0).unwrap();
        let expected = 30.0 + (60.0 - 8.0 - 26.0 * 100.0 / 60.0) * 60.0 / 140.0;
        assert!((bar16.as_secs_f64() - expected).abs() < 1e-9, "{bar16:?}");
    }

    /// A time-positioned change inside a ramp is placed through the ramp,
    /// and the grid takes it at its own time, as the tempo map does.
    #[test]
    fn a_time_change_after_a_ramp_counts_through_the_ramp() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                TempoChange {
                    position: TempoChangePosition::MeasureBeat(1, 1.0),
                    original_measure_beat: None,
                    bpm: Some(60.0),
                    time_signature: None,
                    transition: TempoTransition::Beats(4.0, TransitionCurve::Linear),
                },
                snap_change(
                    TempoChangePosition::Time(Duration::from_secs(10)),
                    Some(100.0),
                    None,
                ),
                snap_change(TempoChangePosition::MeasureBeat(20, 1.0), Some(80.0), None),
            ],
        );
        // The ramp spans its 4 beats in 8/3s (an average of 90 BPM); then
        // 22/3s at 60 is 22/3 beats, so 10s is beat 34/3; bar 20 (beat 76)
        // is 194/3 beats on at 100: 38.8s.
        let resolved = map.changes[2].position.absolute_time().unwrap();
        assert!((resolved.as_secs_f64() - 48.8).abs() < 1e-6, "{resolved:?}");
        let bar20 = map.measure_to_time_with_offset(20, 1.0, 0, 0.0).unwrap();
        assert!((bar20.as_secs_f64() - 48.8).abs() < 1e-6, "{bar20:?}");
        // The clock pulses at 100 from 10s.
        let ticks = map.beat_clock_ticks(Duration::from_secs(12));
        let gap = ticks
            .windows(2)
            .find(|w| w[0] >= Duration::from_millis(10_001))
            .unwrap();
        assert!(((gap[1] - gap[0]).as_secs_f64() - 0.6 / 24.0).abs() < 1e-6);
    }

    /// The time signature a mid-bar change sets holds from the next bar,
    /// where the grid starts counting in it.
    #[test]
    fn time_signature_at_time_follows_a_mid_bar_change_from_the_next_bar() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![snap_change(
                TempoChangePosition::MeasureBeat(2, 3.0),
                None,
                Some(TimeSignature::new(3, 4)),
            )],
        );
        let at = |ms| map.time_signature_at_time(Duration::from_millis(ms), 0.0);
        assert_eq!(at(2_500), TimeSignature::new(4, 4));
        assert_eq!(at(3_200), TimeSignature::new(4, 4));
        assert_eq!(at(4_000), TimeSignature::new(3, 4));
        assert_eq!(at(5_000), TimeSignature::new(3, 4));
    }

    /// A time-positioned signature change after a ramp is placed in the bar
    /// its beat position falls in, counted through the ramp.
    #[test]
    fn a_time_signature_change_after_a_ramp_is_placed_through_the_ramp() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                TempoChange {
                    position: TempoChangePosition::MeasureBeat(1, 1.0),
                    original_measure_beat: None,
                    bpm: Some(60.0),
                    time_signature: None,
                    transition: TempoTransition::Beats(4.0, TransitionCurve::Linear),
                },
                snap_change(
                    TempoChangePosition::Time(Duration::from_millis(7_500)),
                    None,
                    Some(TimeSignature::new(3, 4)),
                ),
            ],
        );
        // The ramp covers its 4 beats in 8/3s, then 29/6s at 60: beat
        // 53/6, which is bar 3 beat 11/6, so 3/4 governs from bar 4 (beat
        // 12, at 32/3s).
        let (m, b) = map.time_to_measure_beat(Duration::from_millis(7_500));
        assert_eq!(m, 3);
        assert!((b - 11.0 / 6.0).abs() < 1e-6, "{b}");
        let bar4 = map.measure_to_time_with_offset(4, 1.0, 0, 0.0).unwrap();
        let bar5 = map.measure_to_time_with_offset(5, 1.0, 0, 0.0).unwrap();
        assert!((bar4.as_secs_f64() - 32.0 / 3.0).abs() < 1e-6, "{bar4:?}");
        assert!((bar5.as_secs_f64() - 41.0 / 3.0).abs() < 1e-6, "{bar5:?}");
        let at = |ms| map.time_signature_at_time(Duration::from_millis(ms), 0.0);
        assert_eq!(at(10_600), TimeSignature::new(4, 4));
        assert_eq!(at(10_700), TimeSignature::new(3, 4));
    }

    /// Before the start, a signature change at bar 1 has not happened yet;
    /// one positioned in time before the start has, from its time.
    #[test]
    fn time_signature_before_the_start_is_what_the_changes_so_far_set() {
        let signature_change = |position| {
            TempoMap::new(
                Duration::from_secs(3),
                120.0,
                TimeSignature::new(6, 8),
                vec![snap_change(position, None, Some(TimeSignature::new(2, 2)))],
            )
        };
        let at = |map: &TempoMap, ms| map.time_signature_at_time(Duration::from_millis(ms), 0.0);
        let at_bar_one = signature_change(TempoChangePosition::MeasureBeat(1, 1.0));
        assert_eq!(at(&at_bar_one, 0), TimeSignature::new(6, 8));
        assert_eq!(at(&at_bar_one, 2_000), TimeSignature::new(6, 8));
        assert_eq!(at(&at_bar_one, 3_000), TimeSignature::new(2, 2));
        let before = signature_change(TempoChangePosition::Time(Duration::from_secs(1)));
        assert_eq!(at(&before, 500), TimeSignature::new(6, 8));
        assert_eq!(at(&before, 1_000), TimeSignature::new(2, 2));
        assert_eq!(at(&before, 4_000), TimeSignature::new(2, 2));
    }

    /// With the map shifted by an offset, a mid-bar signature change still
    /// waits for the (shifted) next barline.
    #[test]
    fn time_signature_at_time_waits_for_the_next_bar_under_an_offset() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![snap_change(
                TempoChangePosition::MeasureBeat(2, 3.0),
                None,
                Some(TimeSignature::new(3, 4)),
            )],
        );
        let at = |ms| map.time_signature_at_time(Duration::from_millis(ms), 10.0);
        assert_eq!(at(12_500), TimeSignature::new(4, 4));
        assert_eq!(at(13_200), TimeSignature::new(4, 4));
        assert_eq!(at(14_000), TimeSignature::new(3, 4));
    }

    /// A ramp in measures on a change that sets the signature too is sized
    /// in that signature, when the map is resolved and when it is walked
    /// afterwards alike: one bar of 3/4 from 120 to 60 is 2 s, so bar 4 is
    /// at 7 s.
    #[test]
    fn a_ramp_in_measures_counts_its_own_changes_signature() {
        let map = TempoMap::new(
            Duration::ZERO,
            120.0,
            TimeSignature::new(4, 4),
            vec![
                TempoChange {
                    position: TempoChangePosition::MeasureBeat(2, 1.0),
                    original_measure_beat: None,
                    bpm: Some(60.0),
                    time_signature: Some(TimeSignature::new(3, 4)),
                    transition: TempoTransition::Measures(1.0, TransitionCurve::Linear),
                },
                snap_change(TempoChangePosition::MeasureBeat(4, 1.0), Some(200.0), None),
            ],
        );
        let resolved = map.changes[1].position.absolute_time().unwrap();
        assert!((resolved.as_secs_f64() - 7.0).abs() < 1e-9, "{resolved:?}");
        let bar4 = map.measure_to_time_with_offset(4, 1.0, 0, 0.0).unwrap();
        assert_eq!(bar4, resolved);
        assert_eq!(map.bpm_at_time(Duration::from_millis(4_500), 0.0), 60.0);
        assert_eq!(map.bpm_at_time(Duration::from_secs(7), 0.0), 200.0);
    }

    /// A ramp in measures sized in the signature set at its position, by
    /// its own change or another at the same position, listed before or
    /// after it.
    #[test]
    fn a_ramp_in_measures_counts_a_signature_set_beside_it_in_either_order() {
        let ramp = TempoChange {
            position: TempoChangePosition::MeasureBeat(5, 1.0),
            original_measure_beat: None,
            bpm: Some(100.0),
            time_signature: None,
            transition: TempoTransition::Measures(2.0, TransitionCurve::Linear),
        };
        let metre = snap_change(
            TempoChangePosition::MeasureBeat(5, 1.0),
            None,
            Some(TimeSignature::new(3, 4)),
        );
        let ramp_ends = |changes| {
            let map = TempoMap::new(Duration::ZERO, 120.0, TimeSignature::new(4, 4), changes);
            // Bar 5 at 8s; a ramp of 2 bars of 3/4 spans 6 beats at an
            // average of 110: 36/11s, ending at about 11.273s.
            let bpm = map.bpm_at_time(Duration::from_millis(11_300), 0.0);
            let mid = map.bpm_at_time(Duration::from_millis(11_250), 0.0);
            let bar7 = map.measure_to_time_with_offset(7, 1.0, 0, 0.0).unwrap();
            (bpm, mid, bar7)
        };
        let ramp_first = ramp_ends(vec![ramp.clone(), metre.clone()]);
        let metre_first = ramp_ends(vec![metre, ramp]);
        assert_eq!(ramp_first.0, 100.0);
        assert!(ramp_first.1 > 100.0, "{ramp_first:?}");
        assert_eq!(ramp_first.0, metre_first.0);
        assert!((ramp_first.1 - metre_first.1).abs() < 1e-9);
        assert!(
            (ramp_first.2.as_secs_f64() - metre_first.2.as_secs_f64()).abs() < 1e-9,
            "{ramp_first:?} {metre_first:?}"
        );
    }

    // ── Ramp length: "over N beats" spans exactly N beats ───────────

    /// Every curve a ramp can take. The match fails to compile when a curve
    /// is added, so the ramp tests below cover it too.
    fn all_curves() -> Vec<TransitionCurve> {
        let all = vec![TransitionCurve::Linear];
        for curve in &all {
            match curve {
                TransitionCurve::Linear => {}
            }
        }
        all
    }

    fn ramp_change(
        position: TempoChangePosition,
        bpm: f64,
        transition: TempoTransition,
    ) -> TempoChange {
        TempoChange {
            position,
            original_measure_beat: None,
            bpm: Some(bpm),
            time_signature: None,
            transition,
        }
    }

    fn secs(time: Duration) -> f64 {
        time.as_secs_f64()
    }

    /// A ramp over N beats ends exactly N beats after it starts, at the
    /// target tempo, for every curve; the grid, the clock and the tempo
    /// lookup all agree on where it ends.
    #[test]
    fn a_ramp_over_n_beats_spans_exactly_n_beats() {
        for curve in all_curves() {
            for (from, to) in [
                (120.0, 180.0),
                (180.0, 120.0),
                (90.0, 140.0),
                (100.0, 100.0),
            ] {
                for beats in [1.0, 4.0, 6.5, 8.0] {
                    let what = format!("{curve:?} {from}->{to} over {beats}");
                    let map = TempoMap::new(
                        Duration::from_millis(500),
                        from,
                        TimeSignature::new(4, 4),
                        vec![ramp_change(
                            TempoChangePosition::MeasureBeat(3, 1.0),
                            to,
                            TempoTransition::Beats(beats, curve),
                        )],
                    );
                    let start = map.changes[0].position.absolute_time().unwrap();
                    assert!(
                        (secs(start) - (0.5 + 8.0 * 60.0 / from)).abs() < 1e-9,
                        "{what}"
                    );
                    let length = curve.duration_for_beats(from, to, beats);
                    // The curve covers exactly N beats in that time.
                    assert!(
                        (curve.beats_in_remaining_transition(from, to, length, 0.0) - beats).abs()
                            < 1e-9,
                        "{what}"
                    );
                    let end = secs(start) + length;

                    // Time to beats: N beats on at the end.
                    let segments = &map.segments;
                    let covered =
                        segments.beats_at(Duration::from_secs_f64(end)) - segments.beats_at(start);
                    assert!((covered - beats).abs() < 1e-6, "{what}: {covered}");
                    // Beats to time: beat 8 + N is the end, and the beats
                    // after it are at the target tempo.
                    let at_end = segments.time_at(8.0 + beats);
                    assert!((secs(at_end) - end).abs() < 1e-6, "{what}: {at_end:?}");
                    let later = segments.time_at(8.0 + beats + 4.0);
                    assert!(
                        (secs(later) - (end + 4.0 * 60.0 / to)).abs() < 1e-6,
                        "{what}: {later:?}"
                    );
                    // The tempo reaches the target exactly there.
                    let after = map.bpm_at_time(Duration::from_secs_f64(end + 1e-6), 0.0);
                    assert!((after - to).abs() < 1e-9, "{what}: {after}");
                    if from != to {
                        let before = map.bpm_at_time(Duration::from_secs_f64(end - 1e-3), 0.0);
                        assert!((before - to).abs() > 1e-3, "{what}: {before}");
                    }
                    // The clock's pulse for beat 8 + N falls at the end.
                    let ticks = map.beat_clock_ticks(Duration::from_secs_f64(end + 1.0));
                    let lead = ticks.iter().filter(|t| **t < start).count() - (8 * 24);
                    let pulse = ticks[lead + ((8.0 + beats) * 24.0) as usize];
                    assert!((secs(pulse) - end).abs() < 1e-6, "{what}: {pulse:?}");
                }
            }
        }
    }

    /// A ramp over N measures spans exactly the beats in those measures, in
    /// the metre at its position: it ends on the barline N bars on.
    #[test]
    fn a_ramp_over_n_measures_spans_exactly_those_bars() {
        for curve in all_curves() {
            for ts in [
                TimeSignature::new(4, 4),
                TimeSignature::new(3, 4),
                TimeSignature::new(6, 8),
                TimeSignature::new(7, 8),
            ] {
                for (from, to) in [(120.0, 180.0), (169.0, 100.0)] {
                    let what = format!("{curve:?} {ts:?} {from}->{to}");
                    let map = TempoMap::new(
                        Duration::ZERO,
                        from,
                        ts,
                        vec![ramp_change(
                            TempoChangePosition::MeasureBeat(3, 1.0),
                            to,
                            TempoTransition::Measures(2.0, curve),
                        )],
                    );
                    let per_bar = ts.beats_per_measure();
                    let bar3 = 2.0 * per_bar * 60.0 / from;
                    let bar5 = bar3 + curve.duration_for_beats(from, to, 2.0 * per_bar);
                    let bar6 = bar5 + per_bar * 60.0 / to;
                    assert!((secs(bar(&map, 3, 0.0)) - bar3).abs() < 1e-9, "{what}");
                    assert!((secs(bar(&map, 5, 0.0)) - bar5).abs() < 1e-6, "{what}");
                    assert!((secs(bar(&map, 6, 0.0)) - bar6).abs() < 1e-6, "{what}");
                    let at_bar5 = map.bpm_at_time(Duration::from_secs_f64(bar5 + 1e-6), 0.0);
                    assert!((at_bar5 - to).abs() < 1e-9, "{what}: {at_bar5}");
                    let (m, b) = map.time_to_measure_beat(Duration::from_secs_f64(bar5 + 1e-7));
                    assert_eq!(m, 5, "{what}");
                    assert!((b - 1.0).abs() < 1e-5, "{what}: {b}");
                }
            }
        }
    }

    /// A change written after a ramp lands on its own bar: the bars the
    /// ramp spans are whole bars, so nothing after it drifts.
    #[test]
    fn a_change_after_a_ramp_lands_on_its_written_bar() {
        for curve in all_curves() {
            let map = TempoMap::new(
                Duration::ZERO,
                120.0,
                TimeSignature::new(4, 4),
                vec![
                    ramp_change(
                        TempoChangePosition::MeasureBeat(3, 1.0),
                        180.0,
                        TempoTransition::Beats(8.0, curve),
                    ),
                    snap_change(TempoChangePosition::MeasureBeat(7, 1.0), Some(90.0), None),
                ],
            );
            // Bar 3 at 4s; 8 beats from 120 to 180 average 150: 3.2s, so
            // bar 5 at 7.2s; two bars at 180 put bar 7 at 9.8667s.
            let bar7 = 7.2 + 8.0 * 60.0 / 180.0;
            let change = map.changes[1].position.absolute_time().unwrap();
            assert!((secs(change) - bar7).abs() < 1e-6, "{curve:?} {change:?}");
            assert!((secs(bar(&map, 5, 0.0)) - 7.2).abs() < 1e-6, "{curve:?}");
            assert!((secs(bar(&map, 7, 0.0)) - bar7).abs() < 1e-6, "{curve:?}");
            let bar8 = bar7 + 4.0 * 60.0 / 90.0;
            assert!((secs(bar(&map, 8, 0.0)) - bar8).abs() < 1e-6, "{curve:?}");
            let (m, b) = map.time_to_measure_beat(change);
            assert_eq!(m, 7, "{curve:?}");
            assert!((b - 1.0).abs() < 1e-6, "{curve:?}: {b}");
            assert_eq!(map.bpm_at_time(change, 0.0), 90.0);
        }
    }

    /// Time to bar and beat and back, and spans in beats forward and back,
    /// land where they started all through a ramp.
    #[test]
    fn time_and_beats_round_trip_through_a_ramp() {
        for curve in all_curves() {
            for to in [180.0, 70.0] {
                let map = TempoMap::new(
                    Duration::from_millis(250),
                    120.0,
                    TimeSignature::new(4, 4),
                    vec![ramp_change(
                        TempoChangePosition::MeasureBeat(2, 3.0),
                        to,
                        TempoTransition::Beats(7.0, curve),
                    )],
                );
                for ms in (0..12_000).step_by(137) {
                    let t = Duration::from_millis(250 + ms);
                    let (m, b) = map.time_to_measure_beat(t);
                    let back = map.measure_to_time_with_offset(m, b, 0, 0.0).unwrap();
                    assert!(
                        (secs(back) - secs(t)).abs() < 1e-6,
                        "{curve:?} to {to} at {t:?}: bar {m} beat {b} is {back:?}"
                    );
                    let span = map.beats_to_duration(2.5, t, 0.0);
                    let back = map.beats_before(2.5, t + span);
                    assert!(
                        (secs(back) - secs(span)).abs() < 1e-6,
                        "{curve:?} to {to} at {t:?}: {span:?} vs {back:?}"
                    );
                }
            }
        }
    }

    /// Snaps and steady tempos time exactly as they always have: only a
    /// ramp's own length changed.
    #[test]
    fn snaps_and_steady_tempos_time_as_before() {
        let map = TempoMap::new(
            Duration::from_secs(1),
            120.0,
            TimeSignature::new(4, 4),
            vec![
                snap_change(TempoChangePosition::MeasureBeat(3, 1.0), Some(150.0), None),
                snap_change(
                    TempoChangePosition::MeasureBeat(5, 1.0),
                    Some(100.0),
                    Some(TimeSignature::new(3, 4)),
                ),
                snap_change(
                    TempoChangePosition::Time(Duration::from_secs(20)),
                    Some(60.0),
                    None,
                ),
            ],
        );
        // Bar 3 at 1 + 8 * 0.5 = 5s; bar 5 at 5 + 8 * 0.4 = 8.2s; bar 7 at
        // 8.2 + 6 * 0.6 = 11.8s.
        assert_eq!(secs(bar(&map, 1, 0.0)), 1.0);
        assert!((secs(bar(&map, 3, 0.0)) - 5.0).abs() < 1e-9);
        assert!((secs(bar(&map, 5, 0.0)) - 8.2).abs() < 1e-9);
        assert!((secs(bar(&map, 7, 0.0)) - 11.8).abs() < 1e-9);
        // 20s is 11.8s past bar 5 at 100: 19 2/3 beats, bar 11 beat 2 2/3.
        let (m, b) = map.time_to_measure_beat(Duration::from_secs(20));
        assert_eq!(m, 11);
        assert!((b - (1.0 + 59.0 / 3.0 - 18.0)).abs() < 1e-6, "{b}");
        // Bar 12 is 1 1/3 beats on at 60.
        assert!((secs(bar(&map, 12, 0.0)) - (20.0 + 4.0 / 3.0)).abs() < 1e-6);
        assert_eq!(map.bpm_at_time(Duration::from_secs(6), 0.0), 150.0);
        assert_eq!(map.bpm_at_time(Duration::from_secs(21), 0.0), 60.0);

        // A ramp to the tempo it starts at times as a steady tempo.
        for curve in all_curves() {
            let steady = TempoMap::new(
                Duration::ZERO,
                120.0,
                TimeSignature::new(4, 4),
                vec![ramp_change(
                    TempoChangePosition::MeasureBeat(2, 1.0),
                    120.0,
                    TempoTransition::Measures(2.0, curve),
                )],
            );
            for m in 1..10 {
                assert!(
                    (secs(bar(&steady, m, 0.0)) - (m - 1) as f64 * 2.0).abs() < 1e-9,
                    "{curve:?} bar {m}"
                );
            }
        }
    }
}
