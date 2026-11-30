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

use thread_priority::{ThreadPriority, ThreadPriorityValue, set_current_thread_priority};
use tracing::info;

/// Default crossplatform thread priority (0-99) when MTRACK_THREAD_PRIORITY is unset.
/// On Linux SCHED_FIFO this maps directly to the RT priority (range 1-99).
/// On macOS SCHED_FIFO the valid range is 15-47, so this value is clamped at call time.
const DEFAULT_THREAD_PRIORITY: u8 = 70;

/// Reads MTRACK_THREAD_PRIORITY (0-99) once; used when building the callback so we don't touch env in the hot path.
pub fn callback_thread_priority() -> ThreadPriorityValue {
    parse_thread_priority(std::env::var("MTRACK_THREAD_PRIORITY").ok().as_deref())
}

/// Parses a thread priority value from an optional string (0-99).
/// Returns the default priority if the value is missing, unparseable, or out of range.
fn parse_thread_priority(value: Option<&str>) -> ThreadPriorityValue {
    value
        .and_then(|v| {
            let n = v.parse::<u8>().ok()?;
            (n < 100).then(|| ThreadPriorityValue::try_from(n).ok())?
        })
        .unwrap_or_else(|| ThreadPriorityValue::try_from(DEFAULT_THREAD_PRIORITY).unwrap())
}

pub(crate) fn env_flag(name: &str) -> bool {
    std::env::var(name)
        .ok()
        .map(|v| {
            v == "1"
                || v.eq_ignore_ascii_case("true")
                || v.eq_ignore_ascii_case("yes")
                || v.eq_ignore_ascii_case("on")
        })
        .unwrap_or(false)
}

/// Returns whether we should attempt RT scheduling for real-time threads.
/// Default: enabled. Advanced users can opt out with MTRACK_DISABLE_RT_AUDIO=1.
pub fn rt_audio_enabled() -> bool {
    !env_flag("MTRACK_DISABLE_RT_AUDIO")
}

/// Promotes the current thread to real-time priority.
///
/// Sets a high crossplatform priority and, on Unix systems, requests SCHED_FIFO
/// real-time scheduling. On macOS, the priority is clamped to the valid SCHED_FIFO
/// range (15-47). Used by both the audio callback thread and the MIDI beat clock thread.
///
/// The `priority_set` flag prevents redundant calls (e.g. in the audio callback which
/// fires repeatedly).
pub fn promote_to_realtime(
    priority: ThreadPriorityValue,
    rt_enabled: bool,
    priority_set: &mut bool,
) {
    if *priority_set {
        return;
    }
    let tp = ThreadPriority::Crossplatform(priority);
    let _ = set_current_thread_priority(tp);

    #[cfg(unix)]
    if rt_enabled {
        use thread_priority::unix::{
            RealtimeThreadSchedulePolicy, ThreadSchedulePolicy, set_thread_priority_and_policy,
            thread_native_id,
        };

        // On macOS, SCHED_FIFO priorities must be in 15..=47. Clamp the crossplatform
        // value to that range so users don't have to worry about platform differences.
        #[cfg(target_os = "macos")]
        let tp = {
            let raw: u8 = priority.into();
            let clamped = raw.clamp(15, 47);
            ThreadPriority::Crossplatform(ThreadPriorityValue::try_from(clamped).unwrap())
        };

        let tid = thread_native_id();
        match set_thread_priority_and_policy(
            tid,
            tp,
            ThreadSchedulePolicy::Realtime(RealtimeThreadSchedulePolicy::Fifo),
        ) {
            Ok(()) => {
                info!("Enabled RT SCHED_FIFO for real-time thread");
            }
            Err(e) => {
                // On macOS, CoreAudio callback threads use Mach THREAD_TIME_CONSTRAINT_POLICY
                // and don't support POSIX SCHED_FIFO. The crossplatform priority set above is
                // sufficient, so log at debug level rather than warn.
                #[cfg(target_os = "macos")]
                tracing::debug!(
                    error = %e,
                    "SCHED_FIFO unavailable (expected on macOS CoreAudio threads)"
                );
                #[cfg(not(target_os = "macos"))]
                tracing::warn!(
                    error = %e,
                    "Failed to set RT SCHED_FIFO for real-time thread"
                );
            }
        }
    }

    *priority_set = true;
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn env_flag_true_values() {
        for val in &[
            "1", "true", "TRUE", "True", "yes", "YES", "Yes", "on", "ON", "On",
        ] {
            // FIXME: Audit that the environment access only happens in single-threaded code.
            unsafe { std::env::set_var("MTRACK_TEST_FLAG", val) };
            assert!(env_flag("MTRACK_TEST_FLAG"), "expected true for {:?}", val);
        }
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::remove_var("MTRACK_TEST_FLAG") };
    }

    #[test]
    fn env_flag_false_values() {
        for val in &["0", "false", "no", "off", "", "maybe"] {
            // FIXME: Audit that the environment access only happens in single-threaded code.
            unsafe { std::env::set_var("MTRACK_TEST_FLAG_F", val) };
            assert!(
                !env_flag("MTRACK_TEST_FLAG_F"),
                "expected false for {:?}",
                val
            );
        }
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::remove_var("MTRACK_TEST_FLAG_F") };
    }

    #[test]
    fn env_flag_unset() {
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::remove_var("MTRACK_TEST_FLAG_UNSET") };
        assert!(!env_flag("MTRACK_TEST_FLAG_UNSET"));
    }

    #[test]
    fn parse_priority_default() {
        let prio = parse_thread_priority(None);
        assert_eq!(
            prio,
            ThreadPriorityValue::try_from(DEFAULT_THREAD_PRIORITY).unwrap()
        );
    }

    #[test]
    fn parse_priority_custom() {
        let prio = parse_thread_priority(Some("50"));
        assert_eq!(prio, ThreadPriorityValue::try_from(50u8).unwrap());
    }

    #[test]
    fn parse_priority_zero() {
        let prio = parse_thread_priority(Some("0"));
        assert_eq!(prio, ThreadPriorityValue::try_from(0u8).unwrap());
    }

    #[test]
    fn parse_priority_max_valid() {
        let prio = parse_thread_priority(Some("99"));
        assert_eq!(prio, ThreadPriorityValue::try_from(99u8).unwrap());
    }

    #[test]
    fn parse_priority_out_of_range() {
        // 100 is out of range (0-99), should fall back to default.
        let prio = parse_thread_priority(Some("100"));
        assert_eq!(
            prio,
            ThreadPriorityValue::try_from(DEFAULT_THREAD_PRIORITY).unwrap()
        );
    }

    #[test]
    fn parse_priority_invalid_string() {
        let prio = parse_thread_priority(Some("not_a_number"));
        assert_eq!(
            prio,
            ThreadPriorityValue::try_from(DEFAULT_THREAD_PRIORITY).unwrap()
        );
    }

    #[test]
    fn parse_priority_empty_string() {
        let prio = parse_thread_priority(Some(""));
        assert_eq!(
            prio,
            ThreadPriorityValue::try_from(DEFAULT_THREAD_PRIORITY).unwrap()
        );
    }

    #[test]
    fn promote_to_realtime_idempotent() {
        let prio = ThreadPriorityValue::try_from(47u8).unwrap();
        let mut priority_set = false;

        promote_to_realtime(prio, false, &mut priority_set);
        assert!(priority_set);

        // Second call should be a no-op (the flag is already set).
        promote_to_realtime(prio, false, &mut priority_set);
        assert!(priority_set);
    }

    #[test]
    fn callback_thread_priority_respects_env() {
        // Run sequentially in one test to avoid racing on MTRACK_THREAD_PRIORITY.
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::remove_var("MTRACK_THREAD_PRIORITY") };
        let _prio = callback_thread_priority(); // Should not panic with default.

        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::set_var("MTRACK_THREAD_PRIORITY", "42") };
        let prio = callback_thread_priority();
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::remove_var("MTRACK_THREAD_PRIORITY") };
        assert_eq!(prio, ThreadPriorityValue::try_from(42u8).unwrap());
    }

    #[test]
    fn rt_audio_enabled_respects_env() {
        // Run both checks sequentially in one test to avoid racing on
        // MTRACK_DISABLE_RT_AUDIO with parallel test threads.
        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::remove_var("MTRACK_DISABLE_RT_AUDIO") };
        assert!(rt_audio_enabled(), "should be enabled when env var unset");

        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::set_var("MTRACK_DISABLE_RT_AUDIO", "1") };
        assert!(!rt_audio_enabled(), "should be disabled when env var is 1");

        // FIXME: Audit that the environment access only happens in single-threaded code.
        unsafe { std::env::remove_var("MTRACK_DISABLE_RT_AUDIO") };
    }

    #[test]
    fn promote_with_rt_enabled() {
        let prio = ThreadPriorityValue::try_from(47u8).unwrap();
        let mut priority_set = false;

        // Exercise the RT path (may fail to set RT policy in test env, that's fine)
        promote_to_realtime(prio, true, &mut priority_set);
        assert!(priority_set);
    }
}
