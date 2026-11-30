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
use parking_lot::{Condvar, Mutex};
use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};
use std::time::Duration;

/// Drop guard for the readiness channel.
///
/// Wraps a `Sender<()>` and guarantees that exactly one message is sent — either
/// explicitly via [`send`] or automatically on [`Drop`]. This prevents deadlocks
/// in the `play_files` ready-wait loop when a subsystem returns early without
/// signaling readiness.
///
/// [`send`]: ReadyGuard::send
pub struct ReadyGuard {
    tx: Option<std::sync::mpsc::Sender<()>>,
}

impl ReadyGuard {
    /// Creates a new guard that will send on drop if not already sent.
    pub fn new(tx: std::sync::mpsc::Sender<()>) -> Self {
        Self { tx: Some(tx) }
    }

    /// Explicitly send the ready signal, consuming the inner sender.
    ///
    /// Subsequent calls and the `Drop` impl are no-ops.
    pub fn send(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for ReadyGuard {
    fn drop(&mut self) {
        self.send();
    }
}

/// Bundles the playback synchronization state passed to `play_from` / `play`.
/// Includes the cancel handle, clock, ready signal, start time, and loop control.
pub struct PlaybackSync {
    pub cancel_handle: CancelHandle,
    pub ready_tx: ReadyGuard,
    pub clock: crate::clock::PlaybackClock,
    pub start_time: Duration,
    pub loop_control: LoopControl,
}

/// Plays a song as a mock device does: ready at once, the clock's start
/// waited for, then `remaining` slept through on a thread, cut short by a
/// cancel. `stopping` runs as soon as playback is known to be over, before
/// the thread is joined, so a caller's "playing" flag is down by the time
/// a stop returns.
pub(crate) fn mock_play(
    sync: PlaybackSync,
    remaining: Duration,
    stopping: impl FnOnce(),
) -> Result<(), String> {
    let PlaybackSync {
        cancel_handle,
        ready_tx,
        clock,
        ..
    } = sync;
    let (sleep_tx, sleep_rx) = std::sync::mpsc::channel::<()>();
    let finished = Arc::new(AtomicBool::new(false));
    let join_handle = {
        let cancel_handle = cancel_handle.clone();
        let finished = finished.clone();
        std::thread::spawn(move || {
            let mut ready_tx = ready_tx;
            ready_tx.send();
            clock.wait_for_start_or_cancel(&cancel_handle);
            if !cancel_handle.is_cancelled() {
                let _ = sleep_rx.recv_timeout(remaining);
            }
            // Expire at the end of playback, or at once on a cancel.
            finished.store(true, Ordering::Relaxed);
            cancel_handle.notify();
        })
    };
    cancel_handle.wait(finished);
    stopping();
    // Wakes a playback cut short; one that ran to its end has already
    // dropped the receiver, and is no error.
    let _ = sleep_tx.send(());
    join_handle
        .join()
        .map_err(|_| "Error while joining thread!".to_string())
}

/// How the song a loop break moves to fades in under the one fading out.
#[derive(Clone, Debug)]
pub struct StartFade {
    /// The song it is for: another song started instead does not fade in.
    pub song: String,
    pub fade: crate::songs::ResolvedFade,
}

/// A loop break's fade-out in progress (a playlist `fade_out`).
#[derive(Clone, Debug)]
pub struct BreakFade {
    /// When the break came.
    pub started: std::time::Instant,
    /// How long the audio fades.
    pub length: Duration,
    pub curve: crate::audio::crossfade::CrossfadeCurve,
    /// Tracks that cut at once instead.
    pub exclude: Vec<String>,
}

/// Bundles the shared loop-control state threaded through audio, MIDI, and DMX
/// `play_from` / `play` methods.
#[derive(Clone)]
pub struct LoopControl {
    /// Shared flag to break out of the whole-song loop gracefully.
    pub loop_break: Arc<AtomicBool>,
    /// Active section loop bounds (shared with player).
    pub active_section: Arc<parking_lot::RwLock<Option<crate::player::SectionBounds>>>,
    /// Shared flag to break out of a section loop.
    pub section_loop_break: Arc<AtomicBool>,
    /// A loop break's fade-out (a playlist `fade_out`), set by the player as it
    /// breaks the loop.
    pub break_fade: Arc<parking_lot::Mutex<Option<BreakFade>>>,
    /// The sources fading out after a loop break, which a stop cuts.
    pub break_fade_ids: Arc<parking_lot::Mutex<Vec<u64>>>,
    /// How the song fades in under a song a loop break is fading out (a
    /// playlist `fade_in`), set by the player as it breaks the loop and taken
    /// by the audio device as the song starts.
    pub start_fade: Arc<parking_lot::Mutex<Option<StartFade>>>,
    /// This playback's section loop jumps, as they are committed to: by the
    /// audio when it plays any, by a thread of their own otherwise. The
    /// notes, lights and beat clock follow them, so none can decide a
    /// moment before or after the others.
    pub section_jumps: Arc<SectionJumpLog>,
    /// The lighting palette the song plays in, decided as it starts and
    /// not changed while it plays: the slots overridden by the song, and by
    /// the playlist entry it plays from. Any slot not named is the show's
    /// default.
    pub palette: Arc<std::collections::HashMap<String, crate::lighting::effects::Color>>,
}

/// A playback's section loop jumps, in order, as they are committed to. Each
/// follower reads it with a [`JumpCursor`] of its own.
#[derive(Default)]
pub struct SectionJumpLog {
    jumps: parking_lot::Mutex<Jumps>,
    /// Who commits the jumps: nobody yet, the audio, or the playback's own
    /// publisher. One only, whatever happens to the audio at the start.
    publisher: std::sync::atomic::AtomicU8,
    /// The playback's clock and start position: the timeline the jumps are
    /// timed on, read to know which have fallen due.
    timeline: parking_lot::Mutex<Option<(crate::clock::PlaybackClock, Duration)>>,
    /// Set once whoever commits the jumps has stopped playing: no more will
    /// come. Until then the followers follow, even past the end of their own
    /// notes or cues, since a section armed late, or one looping past them,
    /// takes them back.
    closed: AtomicBool,
}

/// The jumps of a [`SectionJumpLog`], with what they have put back counted
/// as they come, and how many were due by the latest time asked about, so
/// a status poll does not walk them all.
#[derive(Default)]
struct Jumps {
    list: Vec<crate::section_loop::SectionJump>,
    /// The time the jumps up to and including each put back, in all.
    put_back: Vec<Duration>,
    /// The latest time asked about, and how many jumps had fallen due by it.
    due: Option<(Duration, usize)>,
}

impl Jumps {
    fn push(&mut self, jump: crate::section_loop::SectionJump) {
        let total = self.put_back.last().copied().unwrap_or_default() + jump.amount();
        self.put_back.push(total);
        self.list.push(jump);
    }

    /// How many jumps have fallen due by `at`: those from the first up to
    /// one that falls later. Counted on from the latest time asked about,
    /// when `at` is no earlier, as it is for the playback's own clock.
    fn due_by(&mut self, at: Duration) -> usize {
        let mut due = match self.due {
            Some((asked, due)) if asked <= at => due,
            _ => 0,
        };
        while self.list.get(due).is_some_and(|jump| jump.at <= at) {
            due += 1;
        }
        self.due = Some((at, due));
        due
    }

    /// The time the first `due` jumps put back.
    fn put_back(&self, due: usize) -> Duration {
        due.checked_sub(1)
            .map_or(Duration::ZERO, |last| self.put_back[last])
    }
}

/// Who commits a playback's section loop jumps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumpPublisherRole {
    Audio = 1,
    Fallback = 2,
}

impl SectionJumpLog {
    /// Takes on committing the jumps, unless another has already: true if
    /// `role` has it now.
    pub fn claim(&self, role: JumpPublisherRole) -> bool {
        use std::sync::atomic::Ordering;
        match self
            .publisher
            .compare_exchange(0, role as u8, Ordering::AcqRel, Ordering::Acquire)
        {
            Ok(_) => true,
            Err(current) => current == role as u8,
        }
    }

    /// Sets the playback's clock and start position, which the jumps are
    /// timed on.
    pub fn set_timeline(&self, clock: crate::clock::PlaybackClock, start_time: Duration) {
        *self.timeline.lock() = Some((clock, start_time));
    }

    /// The time the jumps fallen due by now put back, and how many they are:
    /// read on the playback's own clock, the jumps' timeline. None due before
    /// it has started.
    pub fn put_back_now(&self) -> (Duration, usize) {
        self.now()
            .map_or((Duration::ZERO, 0), |now| self.put_back_by(now))
    }

    /// Where the playback is on its timeline (the start position plus its
    /// clock), once its clock has started.
    pub fn now(&self) -> Option<Duration> {
        self.timeline
            .lock()
            .as_ref()
            .filter(|(clock, _)| clock.has_started())
            .map(|(clock, start_time)| *start_time + clock.elapsed())
    }

    /// The time the jumps falling due by `at` (on the playback timeline) put
    /// back, and how many they are.
    pub fn put_back_by(&self, at: Duration) -> (Duration, usize) {
        let mut jumps = self.jumps.lock();
        let due = jumps.due_by(at);
        (jumps.put_back(due), due)
    }

    /// Where in the song playback is at `at` on the playback timeline, by
    /// the jumps fallen due by then: `at` before any, and from the latest's
    /// target on after one.
    pub fn song_position(&self, at: Duration) -> Duration {
        let mut jumps = self.jumps.lock();
        let due = jumps.due_by(at);
        due.checked_sub(1)
            .map_or(at, |latest| jumps.list[latest].song_position(at))
    }

    /// Whether the audio has taken on committing the jumps.
    pub fn claimed_by_audio(&self) -> bool {
        self.publisher.load(std::sync::atomic::Ordering::Acquire) == JumpPublisherRole::Audio as u8
    }

    /// Where in the song the pass crossing out is, while a crossfading
    /// song's latest pass has it playing on under the new one: the part of
    /// the song (its crossfade) that plays only as a pass crosses out.
    pub fn crossing_out(&self) -> Option<Duration> {
        let now = self.now()?;
        let mut jumps = self.jumps.lock();
        let due = jumps.due_by(now);
        let latest = jumps.list.get(due.checked_sub(1)?)?;
        latest.outgoing_position(now).filter(|_| latest.pass)
    }

    /// Whether a jump committed at or after `index` that `pick` picks has
    /// fallen due.
    pub fn due_since(
        &self,
        index: usize,
        pick: impl Fn(&crate::section_loop::SectionJump) -> bool,
    ) -> bool {
        let Some(now) = self.now() else {
            return false;
        };
        let mut jumps = self.jumps.lock();
        let due = jumps.due_by(now);
        jumps
            .list
            .get(index..due)
            .is_some_and(|jumps| jumps.iter().any(pick))
    }

    /// How many jumps have been committed, fallen due or not.
    pub fn committed(&self) -> usize {
        self.jumps.lock().list.len()
    }

    /// Records a jump committed to.
    pub fn push(&self, jump: crate::section_loop::SectionJump) {
        self.jumps.lock().push(jump);
    }

    /// Says no more jumps will come: the audio, or the publisher standing in
    /// for it, has stopped playing.
    pub fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    /// Whether no more jumps will come.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// The jump at `index`, if it has been committed to.
    fn get(&self, index: usize) -> Option<crate::section_loop::SectionJump> {
        self.jumps.lock().list.get(index).cloned()
    }
}

/// A follower's place in a [`SectionJumpLog`]: the jumps it has passed, and
/// the time they have put back.
pub struct JumpCursor {
    log: Arc<SectionJumpLog>,
    next: usize,
    consumed: Duration,
    /// The latest jump passed, which the song position is counted from.
    last: Option<crate::section_loop::SectionJump>,
}

impl JumpCursor {
    pub fn new(log: Arc<SectionJumpLog>) -> Self {
        JumpCursor {
            log,
            next: 0,
            consumed: Duration::ZERO,
            last: None,
        }
    }

    /// The next jump committed to, not yet passed.
    pub fn peek(&self) -> Option<crate::section_loop::SectionJump> {
        self.log.get(self.next)
    }

    /// Passes the next jump if it falls due by `at` on the playback timeline
    /// (the start position plus the clock), giving it.
    pub fn due(&mut self, at: Duration) -> Option<crate::section_loop::SectionJump> {
        let jump = self.peek().filter(|jump| jump.at <= at)?;
        self.next += 1;
        self.consumed += jump.amount();
        self.last = Some(jump.clone());
        Some(jump)
    }

    /// Where in the song playback is at `at` on the playback timeline, by
    /// the jumps passed: `at` itself before any, and from the latest's
    /// target on after one ([`SectionJump::song_position`]).
    ///
    /// [`SectionJump::song_position`]: crate::section_loop::SectionJump::song_position
    pub fn song_position(&self, at: Duration) -> Duration {
        self.last.as_ref().map_or(at, |jump| jump.song_position(at))
    }

    /// The time the jumps passed have put back: playback time less this is
    /// the position in the song.
    pub fn consumed(&self) -> Duration {
        self.consumed
    }

    /// Whether another jump may yet come: one committed and not passed, or
    /// the log still open.
    pub fn may_jump(&self) -> bool {
        self.peek().is_some() || !self.log.is_closed()
    }

    /// The log followed.
    pub fn log(&self) -> &Arc<SectionJumpLog> {
        &self.log
    }
}

impl LoopControl {
    /// Creates a new `LoopControl` with all flags in their default (inactive) state.
    pub fn new() -> Self {
        Self {
            loop_break: Arc::new(AtomicBool::new(false)),
            active_section: Arc::new(parking_lot::RwLock::new(None)),
            section_loop_break: Arc::new(AtomicBool::new(false)),
            break_fade: Arc::new(parking_lot::Mutex::new(None)),
            break_fade_ids: Arc::new(parking_lot::Mutex::new(Vec::new())),
            start_fade: Arc::new(parking_lot::Mutex::new(None)),
            section_jumps: Arc::new(SectionJumpLog::default()),
            palette: Arc::default(),
        }
    }
}

impl LoopControl {
    /// A `LoopControl` for a playback nothing commits loop jumps for: its
    /// log closed from the start, so the lights and notes end with their
    /// own content, as a song without loops does.
    #[cfg(test)]
    pub fn without_jumps() -> Self {
        let loop_control = Self::new();
        loop_control.section_jumps.close();
        loop_control
    }
}

impl Default for LoopControl {
    fn default() -> Self {
        Self::new()
    }
}

/// Represents the current cancel state.
#[derive(PartialEq)]
enum CancelState {
    Untouched,
    /// Cancelled deliberately, by `stop()`, a seek, or a loop break. Whoever
    /// asked for it is responsible for the player-side cleanup.
    Cancelled,
    /// Cancelled by playback itself because it could not continue — the audio
    /// device disappearing mid-song. Nobody is waiting to clean up after this
    /// one, so the cleanup task has to do it.
    CancelledByFailure,
}

/// A cancel handle is passed to the device during a play operation. It's the player's responsibility
/// to respect a cancel request.
#[derive(Clone)]
pub struct CancelHandle {
    /// A boolean that should be set to true if the underlying operation should be cancelled.
    cancelled: Arc<Mutex<CancelState>>,
    /// Whether `cancelled` has left `Untouched`, mirrored for a lock-free
    /// [`CancelHandle::is_cancelled`]: the audio callback reads it for every
    /// source, and must not wait on the mutex a cancel holds as it wakes the
    /// waiters. Set under the mutex, before they are woken.
    cancelled_flag: Arc<AtomicBool>,
    /// The condvar will handle notification of cancelling.
    condvar: Arc<Condvar>,
    /// Held while the audio schedules a loop jump, and while a loop break
    /// fades the playback out and says it is breaking: a jump is either
    /// scheduled before the break, and made under its fade, or not at all.
    jumps: Arc<Mutex<()>>,
    /// Set, lock-free, where a failure cannot take the lock a cancel does
    /// (the audio callback, when a track's source fails): the playback's
    /// watch turns it into a failure cancel.
    failure_flagged: Arc<AtomicBool>,
}

impl CancelHandle {
    /// Creates a new cancel handle.
    pub fn new() -> CancelHandle {
        CancelHandle {
            cancelled: Arc::new(Mutex::new(CancelState::Untouched)),
            cancelled_flag: Arc::new(AtomicBool::new(false)),
            condvar: Arc::new(Condvar::new()),
            jumps: Arc::new(Mutex::new(())),
            failure_flagged: Arc::new(AtomicBool::new(false)),
        }
    }
}

impl Default for CancelHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelHandle {
    /// Returns true if the device process has been cancelled, for either reason.
    ///
    /// Every subsystem loop polls this to know it should wind up, and that is
    /// true whichever way the cancellation came about — only the player-side
    /// cleanup cares about the difference.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled_flag.load(Ordering::Acquire)
    }

    /// Holds off the playback's loop jumps until the guard is dropped: the
    /// audio takes it to schedule one, a loop break to fade and break
    /// between them.
    pub fn hold_jumps(&self) -> parking_lot::MutexGuard<'_, ()> {
        self.jumps.lock()
    }

    /// Whether `other` is a clone of this handle: the same playback.
    pub fn same_as(&self, other: &CancelHandle) -> bool {
        Arc::ptr_eq(&self.cancelled, &other.cancelled)
    }

    /// Waits for the cancel handle to be cancelled or for finished to be set to true.
    pub fn wait(&self, finished: Arc<AtomicBool>) {
        let mut guard = self.cancelled.lock();
        self.condvar.wait_while(&mut guard, |cancelled| {
            *cancelled == CancelState::Untouched && !finished.load(Ordering::Relaxed)
        });
    }

    /// Waits for the cancel handle to be cancelled or for finished to be set to true,
    /// with a timeout. Returns `true` if the condition was met, `false` if timed out.
    pub fn wait_with_timeout(
        &self,
        finished: Arc<AtomicBool>,
        timeout: std::time::Duration,
    ) -> bool {
        let mut guard = self.cancelled.lock();
        let result = self.condvar.wait_while_for(
            &mut guard,
            |cancelled| *cancelled == CancelState::Untouched && !finished.load(Ordering::Relaxed),
            timeout,
        );
        !result.timed_out()
    }

    /// Notifies the cancel handle to see if this the song has been cancelled or if the
    /// particular element has finished.
    ///
    /// Acquires the mutex before signaling so the notification cannot be lost
    /// between a waiter's predicate check and its condvar sleep.
    pub fn notify(&self) {
        let _guard = self.cancelled.lock();
        self.condvar.notify_all();
    }

    /// Cancel the device process.
    pub fn cancel(&self) {
        let mut cancel_state = self.cancelled.lock();
        if *cancel_state == CancelState::Untouched {
            *cancel_state = CancelState::Cancelled;
            self.cancelled_flag.store(true, Ordering::Release);
            // Signal directly — we already hold the mutex.
            self.condvar.notify_all();
        }
    }

    /// Cancels because playback cannot continue, rather than because anyone
    /// asked it to.
    ///
    /// Distinct from [`CancelHandle::cancel`] because the two want opposite
    /// cleanup. A deliberate cancel is issued by `stop()`, which clears the
    /// player's `join` and `play_start_time` itself and may already have started
    /// a *new* playback — so the cleanup task must not touch that state. A
    /// failure cancel has nobody behind it, so the cleanup task is the only
    /// thing that will ever clear it.
    ///
    /// Telling them apart by "was there also an error?" is not enough: a
    /// deliberately cancelled playback can report an error on its way out, and
    /// treating that as a failure lets the cleanup clobber the playback a seek
    /// has just started.
    pub fn cancel_due_to_failure(&self) {
        let mut cancel_state = self.cancelled.lock();
        if *cancel_state == CancelState::Untouched {
            *cancel_state = CancelState::CancelledByFailure;
            self.cancelled_flag.store(true, Ordering::Release);
            self.condvar.notify_all();
        }
    }

    /// Says, without a lock or an allocation, that part of the playback
    /// failed: for the audio callback, which may do neither. Whoever watches
    /// the playback ([`CancelHandle::failure_flagged`]) then cancels it with
    /// [`CancelHandle::cancel_due_to_failure`].
    pub fn flag_failure(&self) {
        self.failure_flagged.store(true, Ordering::Release);
    }

    /// Whether [`CancelHandle::flag_failure`] was called.
    pub fn failure_flagged(&self) -> bool {
        self.failure_flagged.load(Ordering::Acquire)
    }

    /// Whether cancellation came from playback failing rather than from a
    /// deliberate stop, seek, or loop break.
    pub fn cancelled_due_to_failure(&self) -> bool {
        *self.cancelled.lock() == CancelState::CancelledByFailure
    }
}

#[cfg(test)]
mod test {
    use std::thread;

    use super::*;

    #[test]
    fn the_log_tells_a_pass_crossing_out_and_whose_jumps_are_due() {
        use crate::section_loop::SectionJump;
        let secs = Duration::from_secs;
        let log = SectionJumpLog::default();
        let clock = crate::clock::PlaybackClock::wall();
        clock.start();
        // On the timeline at 97s: a pass at 96s with a 4s crossfade is 1s
        // into crossing out; a section's jump comes later.
        log.set_timeline(clock, secs(97));
        log.push(SectionJump {
            at: secs(96),
            from: secs(96),
            to: Duration::ZERO,
            overlap: secs(4),
            pass: true,
        });
        let out = log.crossing_out().expect("crossing out");
        assert!(out >= secs(97) && out < secs(98), "{out:?}");
        // The pass is due, but it is not the section's own jump.
        assert!(log.due_since(0, |jump| jump.pass));
        assert!(!log.due_since(0, |jump| !jump.pass));
        assert!(!log.due_since(1, |_| true), "none due since it");
        log.push(SectionJump {
            at: secs(500),
            from: secs(10),
            to: secs(5),
            overlap: Duration::ZERO,
            pass: false,
        });
        assert!(!log.due_since(1, |_| true), "committed, not yet due");
    }

    /// What the jumps falling due by a time put back, and the song position
    /// then, come out as walking them all from the first would make them,
    /// whatever order the times are asked in, jumps committed meanwhile and
    /// one falling a moment before the jump ahead of it included.
    #[test]
    fn the_log_counts_what_is_due_as_a_walk_from_the_first_does() {
        use crate::section_loop::SectionJump;
        let ms = Duration::from_millis;
        let walk = |jumps: &[SectionJump], at: Duration| {
            jumps
                .iter()
                .take_while(|jump| jump.at <= at)
                .fold((Duration::ZERO, 0), |(time, count), jump| {
                    (time + jump.amount(), count + 1)
                })
        };
        let jump = |at: u64, from: u64, to: u64| SectionJump {
            at: ms(at),
            from: ms(from),
            to: ms(to),
            overlap: Duration::ZERO,
            pass: false,
        };
        let all = [
            jump(18_000, 18_000, 10_000),
            jump(26_000, 18_000, 10_000),
            // Armed past its end a moment after a jump fired early.
            jump(25_990, 17_990, 10_000),
            jump(33_990, 18_000, 10_000),
            jump(50_000, 34_010, 20_000),
        ];
        let log = SectionJumpLog::default();
        let mut pushed = Vec::new();
        let asks = [
            0, 17_999, 18_000, 25_995, 26_000, 26_000, 20_000, 40_000, 33_990, 60_000, 1_000,
            60_000,
        ];
        for (i, ask) in asks.into_iter().enumerate() {
            if let Some(next) = all.get(i / 2)
                && i % 2 == 0
            {
                log.push(next.clone());
                pushed.push(next.clone());
            }
            let at = ms(ask);
            let (put_back, due) = walk(&pushed, at);
            assert_eq!(log.put_back_by(at), (put_back, due), "asked at {ask}ms");
            let position = due
                .checked_sub(1)
                .map_or(at, |latest| pushed[latest].song_position(at));
            assert_eq!(log.song_position(at), position, "asked at {ask}ms");
        }
    }

    #[test]
    fn test_cancel_handle_cancelled() {
        let cancel_handle = CancelHandle::new();
        assert!(!cancel_handle.is_cancelled());

        let join = {
            let cancel_handle = cancel_handle.clone();
            thread::spawn(move || cancel_handle.wait(Arc::new(AtomicBool::new(false))))
        };

        cancel_handle.cancel();
        assert!(join.join().is_ok());
        assert!(cancel_handle.is_cancelled());
    }

    #[test]
    fn test_cancel_handle_finished() {
        let cancel_handle = CancelHandle::new();
        assert!(!cancel_handle.is_cancelled());

        let join = {
            let cancel_handle = cancel_handle.clone();
            thread::spawn(move || cancel_handle.wait(Arc::new(AtomicBool::new(true))))
        };

        assert!(join.join().is_ok());
        assert!(!cancel_handle.is_cancelled());
    }

    #[test]
    fn test_wait_with_timeout_returns_true_when_finished() {
        let cancel_handle = CancelHandle::new();
        let finished = Arc::new(AtomicBool::new(true));
        assert!(cancel_handle.wait_with_timeout(finished, std::time::Duration::from_secs(1)));
    }

    #[test]
    fn test_wait_with_timeout_returns_false_on_timeout() {
        let cancel_handle = CancelHandle::new();
        let finished = Arc::new(AtomicBool::new(false));
        assert!(!cancel_handle.wait_with_timeout(finished, std::time::Duration::from_millis(50)));
    }

    #[test]
    fn test_wait_with_timeout_returns_true_when_cancelled() {
        let cancel_handle = CancelHandle::new();
        let finished = Arc::new(AtomicBool::new(false));

        let join = {
            let cancel_handle = cancel_handle.clone();
            thread::spawn(move || {
                cancel_handle.wait_with_timeout(finished, std::time::Duration::from_secs(10))
            })
        };

        cancel_handle.cancel();
        assert!(join.join().unwrap());
    }

    /// A failure flagged where no lock may be taken is seen by every clone
    /// and cancels nothing until the playback's watch acts on it.
    #[test]
    fn a_flagged_failure_is_shared_and_cancels_nothing_by_itself() {
        let handle = CancelHandle::new();
        let callback_side = handle.clone();
        assert!(!handle.failure_flagged());
        callback_side.flag_failure();
        assert!(handle.failure_flagged());
        assert!(!handle.is_cancelled());
    }

    /// Cancelled either way, the handle says so without its lock, and keeps
    /// telling the two apart.
    #[test]
    fn test_cancel_flag_follows_either_cancel() {
        let deliberate = CancelHandle::new();
        let failed = CancelHandle::new();
        assert!(!deliberate.is_cancelled() && !failed.is_cancelled());
        deliberate.cancel();
        failed.cancel_due_to_failure();
        // A second cancel of the other kind changes nothing.
        deliberate.cancel_due_to_failure();
        failed.cancel();
        assert!(deliberate.is_cancelled() && failed.is_cancelled());
        assert!(!deliberate.cancelled_due_to_failure());
        assert!(failed.cancelled_due_to_failure());
    }

    #[test]
    fn test_cancel_idempotent() {
        let cancel_handle = CancelHandle::new();
        assert!(!cancel_handle.is_cancelled());

        cancel_handle.cancel();
        assert!(cancel_handle.is_cancelled());

        // Second cancel should be a no-op
        cancel_handle.cancel();
        assert!(cancel_handle.is_cancelled());
    }

    #[test]
    fn test_default_impl() {
        let cancel_handle = CancelHandle::default();
        assert!(!cancel_handle.is_cancelled());
    }

    #[test]
    fn test_clone_shares_state() {
        let handle1 = CancelHandle::new();
        let handle2 = handle1.clone();

        assert!(!handle2.is_cancelled());
        handle1.cancel();
        assert!(handle2.is_cancelled());
    }

    #[test]
    fn test_notify_wakes_waiter_when_finished() {
        let cancel_handle = CancelHandle::new();
        let finished = Arc::new(AtomicBool::new(false));

        let join = {
            let cancel_handle = cancel_handle.clone();
            let finished = finished.clone();
            thread::spawn(move || cancel_handle.wait(finished))
        };

        // Set finished and notify
        finished.store(true, Ordering::Relaxed);
        cancel_handle.notify();

        assert!(join.join().is_ok());
        // Should NOT be cancelled — just finished
        assert!(!cancel_handle.is_cancelled());
    }

    #[test]
    fn test_wait_returns_immediately_when_already_cancelled() {
        let cancel_handle = CancelHandle::new();
        cancel_handle.cancel();

        // Wait should return immediately since already cancelled
        let finished = Arc::new(AtomicBool::new(false));
        cancel_handle.wait(finished);
        assert!(cancel_handle.is_cancelled());
    }

    #[test]
    fn test_wait_with_timeout_returns_immediately_when_already_finished() {
        let cancel_handle = CancelHandle::new();
        let finished = Arc::new(AtomicBool::new(true));

        let result = cancel_handle.wait_with_timeout(finished, std::time::Duration::from_millis(1));
        assert!(result);
    }

    #[test]
    fn test_ready_guard_explicit_send() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let mut guard = ReadyGuard::new(tx);
        guard.send();
        assert!(rx.try_recv().is_ok(), "explicit send should deliver");
        // Second send is a no-op.
        guard.send();
        assert!(
            rx.try_recv().is_err(),
            "second send should not deliver again"
        );
    }

    #[test]
    fn test_ready_guard_sends_on_drop() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        {
            let _guard = ReadyGuard::new(tx);
            // guard dropped here without explicit send
        }
        assert!(
            rx.try_recv().is_ok(),
            "drop should send the ready signal automatically"
        );
    }

    #[test]
    fn test_ready_guard_no_double_send_on_drop() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        {
            let mut guard = ReadyGuard::new(tx);
            guard.send();
            // guard dropped here; should not send again
        }
        assert!(rx.try_recv().is_ok(), "explicit send should arrive");
        assert!(
            rx.try_recv().is_err(),
            "drop after explicit send should not send again"
        );
    }
}
