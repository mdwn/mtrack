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
pub(crate) const DEFAULT_THREAD_PRIORITY: u8 = 70;

/// The variable that sets the real-time threads' priority (0-99).
pub const THREAD_PRIORITY_VAR: &str = "MTRACK_THREAD_PRIORITY";

/// The variable that, set, keeps the real-time threads off real-time
/// scheduling.
pub const DISABLE_RT_AUDIO_VAR: &str = "MTRACK_DISABLE_RT_AUDIO";

/// Reads [`THREAD_PRIORITY_VAR`] once; used when building the callback so we don't touch env in the hot path.
pub fn callback_thread_priority() -> ThreadPriorityValue {
    parse_thread_priority(std::env::var(THREAD_PRIORITY_VAR).ok().as_deref())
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
    flag_value(std::env::var(name).ok().as_deref())
}

/// Whether a flag's value turns it on: `1`, `true`, `yes` or `on`, in any
/// case. Unset is off.
fn flag_value(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v == "1"
            || v.eq_ignore_ascii_case("true")
            || v.eq_ignore_ascii_case("yes")
            || v.eq_ignore_ascii_case("on")
    })
}

/// Returns whether we should attempt RT scheduling for real-time threads.
/// Default: enabled. Advanced users can opt out with MTRACK_DISABLE_RT_AUDIO=1.
pub fn rt_audio_enabled() -> bool {
    rt_enabled_from(std::env::var(DISABLE_RT_AUDIO_VAR).ok().as_deref())
}

/// Whether real-time scheduling is on, given [`DISABLE_RT_AUDIO_VAR`]'s value.
fn rt_enabled_from(disable: Option<&str>) -> bool {
    !flag_value(disable)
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
    fn a_flag_is_on_for_1_true_yes_or_on_in_any_case() {
        for val in [
            "1", "true", "TRUE", "True", "yes", "YES", "Yes", "on", "ON", "On",
        ] {
            assert!(flag_value(Some(val)), "expected on for {val:?}");
        }
        for val in ["0", "false", "no", "off", "", "maybe"] {
            assert!(!flag_value(Some(val)), "expected off for {val:?}");
        }
        assert!(!flag_value(None));
    }

    #[test]
    fn real_time_is_on_unless_the_disable_flag_is_set() {
        assert!(rt_enabled_from(None));
        assert!(rt_enabled_from(Some("0")));
        assert!(!rt_enabled_from(Some("1")));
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
    fn promote_with_rt_enabled() {
        let prio = ThreadPriorityValue::try_from(47u8).unwrap();
        let mut priority_set = false;

        // Exercise the RT path (may fail to set RT policy in test env, that's fine)
        promote_to_realtime(prio, true, &mut priority_set);
        assert!(priority_set);
    }
}
