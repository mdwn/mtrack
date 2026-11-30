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
//! The checks, and the order they run in.

pub mod devices;
pub mod dmx_output;
pub mod lighting;
pub mod midi_output;
pub mod persistence;
pub mod playback;
pub mod startup;
pub mod subsystems;

use std::future::Future;
use std::pin::Pin;

use crate::outcome::CheckOutcome;

/// One verification, and enough about it to report it well.
pub struct Check {
    pub area: &'static str,
    pub name: &'static str,
    /// What a failure of this check would mean, shown alongside the failure.
    pub description: &'static str,
    pub run: fn() -> Pin<Box<dyn Future<Output = CheckOutcome>>>,
}

macro_rules! entry {
    ($area:expr_2021, $name:expr_2021, $desc:expr_2021, $path:path) => {
        Check {
            area: $area,
            name: $name,
            description: $desc,
            run: || Box::pin($path()),
        }
    };
}

/// Checks whose sabotage breaks the *world* the assertion observes, rather than
/// substituting the value it reads.
///
/// The distinction matters and is easy to lose. A world-level control breaks an
/// input and requires the check to notice; a predicate-level one swaps the
/// string or number the assertion compares. The second proves the assertion is
/// wired up and reachable, but **cannot detect the class of vacuity that
/// motivated the self-test**: if such a check were later made vacuous the way
/// `bogus_*_device_degrades_gracefully` was -- reading a value that is the same
/// whatever mtrack does -- a predicate-level control would still score
/// "assertion fired", because it replaces the value after the read.
///
/// The weaker class is the *default*: anything absent from this list counts as
/// predicate-level, so a new check, or one whose control is later weakened, is
/// treated as weak evidence until someone deliberately promotes it. Listing the
/// weak ones instead would let an omission overstate the score.
///
/// Absences are usually deliberate trade-offs.
/// `configured_midi_device_transmits` is predicate-level because its
/// world-level control pointed the profile at a bogus device and timed out
/// during startup, never reaching the assertion;
/// `plays_a_song_to_completion` because making a transport clock misbehave
/// needs a broken player. The self-test prints how many of its passes rest on
/// this class rather than burying it in one number.
const WORLD_LEVEL: &[&str] = &[
    "selected_device_actually_streams",
    "probing_the_device_in_use_reports_it_rather_than_failing",
    "a_tested_device_is_still_usable_afterwards",
    "testing_another_device_is_not_confused_for_the_one_in_use",
    "overlapping_device_tests_do_not_fail_each_other",
    "testing_during_playback_refuses_others_and_answers_for_the_one_in_use",
    "stop_halts_playback",
    "playlist_navigation_moves_between_songs",
    "tracks_route_to_their_mapped_channels",
    "beat_clock_is_silent_when_disabled",
    "beat_clock_holds_tempo_after_a_song_stops",
    "beat_clock_is_silent_after_stop_without_persist",
    "beat_clock_bridges_the_gap_between_songs",
    "stale_checksum_is_rejected",
    "active_playlist_persists_across_restart",
    "absent_midi_is_skipped_not_fatal",
    "absent_dmx_is_skipped_not_fatal",
    "bogus_midi_device_degrades_gracefully",
    "bogus_audio_device_degrades_gracefully",
    "unopenable_audio_device_is_distinguished_from_a_missing_one",
    "a_rig_with_an_unopenable_device_comes_up_and_can_be_reconfigured",
    "first_profile_wins",
    "generated_show_passes_validation",
    "malformed_show_is_rejected",
    "song_lighting_produces_cues",
    "lighting_effects_activate_during_playback",
    "a_colour_is_the_same_colour_on_an_rgb_par_and_a_cmy_head",
];

/// Whether this check's negative control only substitutes the asserted value.
///
/// Unlisted means predicate-level, so a new check -- or one whose control is
/// later weakened -- is counted as weak evidence until someone says otherwise.
/// Listing the weak ones instead would let an omission silently overstate the
/// score, which is the exact failure this accounting exists to prevent.
pub fn is_predicate_level(name: &str) -> bool {
    !WORLD_LEVEL.contains(&name)
}

/// Names in [`WORLD_LEVEL`] that no longer match a registered check.
///
/// A stale entry credits a check that no longer exists, so it is reported.
/// The opposite direction needs no check: an unlisted name is already treated
/// as the weaker class.
pub fn stale_world_level_entries() -> Vec<&'static str> {
    let names: Vec<&str> = all().into_iter().map(|c| c.name).collect();
    WORLD_LEVEL
        .iter()
        .filter(|p| !names.contains(p))
        .copied()
        .collect()
}

/// Every check, in execution order.
///
/// Ordering is deliberate: cheap structural checks first, so a broken project
/// or an unopenable device is reported before minutes are spent playing audio.
pub fn all() -> Vec<Check> {
    vec![
        entry!(
            "devices",
            "advertised_devices_are_openable",
            "Devices offered by the API must be openable by the player, or the web UI\n  \
             lists devices that fail with \"no device found\" when selected.",
            devices::advertised_devices_are_openable
        ),
        entry!(
            "devices",
            "selected_device_actually_streams",
            "The device the suite plays through must open and run its callback, not\n  \
             merely resolve. A device can advertise itself, accept a name lookup, and\n  \
             still refuse the format.",
            devices::selected_device_actually_streams
        ),
        entry!(
            "devices",
            "selected_output_is_real_hardware",
            "The chosen output must be a real interface, not an ALSA plug node whose\n  \
             advertised channel count is fictional.",
            devices::selected_output_is_real_hardware
        ),
        entry!(
            "devices",
            "a_tested_device_is_still_usable_afterwards",
            "Testing a device must hand the interface back. A leaked handle makes the\n  \
             tested device unopenable until mtrack restarts, so the web UI's Test button\n  \
             would brick exactly the device it just pronounced healthy.",
            devices::a_tested_device_is_still_usable_afterwards
        ),
        entry!(
            "devices",
            "probing_the_device_in_use_reports_it_rather_than_failing",
            "Testing the device the player already holds must report it, not try to reopen\n  \
             it. A second open is refused, so the naive answer calls the working interface\n  \
             broken.",
            devices::probing_the_device_in_use_reports_it_rather_than_failing
        ),
        entry!(
            "devices",
            "testing_another_device_is_not_confused_for_the_one_in_use",
            "Testing a device other than the one in use must actually test it. Waving it\n  \
             through as \"in use\" reports a green result for an interface nobody opened.",
            devices::testing_another_device_is_not_confused_for_the_one_in_use
        ),
        entry!(
            "devices",
            "overlapping_device_tests_do_not_fail_each_other",
            "Two clients testing at once must not make each other report a working device\n  \
             as broken. ALSA refuses a concurrent second open, so the endpoint must\n  \
             serialize.",
            devices::overlapping_device_tests_do_not_fail_each_other
        ),
        entry!(
            "playback",
            "testing_during_playback_refuses_others_and_answers_for_the_one_in_use",
            "Mid-song, testing another device must be refused while the device being\n  \
             played through still answers. The ordering is the point: \"is my output still\n  \
             alive?\" is the question worth asking during a set.",
            devices::testing_during_playback_refuses_others_and_answers_for_the_one_in_use
        ),
        entry!(
            "startup",
            "player_starts_against_detected_hardware",
            "The player must start against a generated config and claim the device.",
            startup::player_starts_against_detected_hardware
        ),
        entry!(
            "startup",
            "generated_project_loads_all_songs",
            "Every generated song must load, or later failures are the harness's fault.",
            startup::generated_project_loads_all_songs
        ),
        entry!(
            "playback",
            "plays_a_song_to_completion",
            "The transport clock must advance monotonically and stop on its own.",
            playback::plays_a_song_to_completion
        ),
        entry!(
            "playback",
            "stop_halts_playback",
            "Stop must take effect mid-song.",
            playback::stop_halts_playback
        ),
        entry!(
            "playback",
            "playlist_navigation_moves_between_songs",
            "Next and previous must move through the playlist.",
            playback::playlist_navigation_moves_between_songs
        ),
        entry!(
            "audio-routing",
            "tracks_route_to_their_mapped_channels",
            "Each track must reach the physical output channel it was mapped to, and\n  \
             no other. Bleed across channels is what track-mapping bugs look like.",
            playback::tracks_route_to_their_mapped_channels
        ),
        entry!(
            "midi-transmit",
            "song_midi_notes_are_transmitted",
            "The notes in a song's MIDI file must appear on the wire, in order.",
            midi_output::song_midi_notes_are_transmitted
        ),
        entry!(
            "midi-transmit",
            "beat_clock_runs_at_the_song_tempo",
            "Beat clock must run at 24 pulses per quarter note at the song's tempo.",
            midi_output::beat_clock_runs_at_the_song_tempo
        ),
        entry!(
            "midi-transmit",
            "beat_clock_is_silent_when_disabled",
            "No timing clock may be transmitted when beat clock is off.",
            midi_output::beat_clock_is_silent_when_disabled
        ),
        entry!(
            "midi-transmit",
            "beat_clock_holds_tempo_after_a_song_stops",
            "With persist_tempo on, the clock must keep running at the song's tempo once\n  \
             the song stops, so downstream gear holds tempo between songs.",
            midi_output::beat_clock_holds_tempo_after_a_song_stops
        ),
        entry!(
            "midi-transmit",
            "beat_clock_is_silent_after_stop_without_persist",
            "With persist_tempo off, the clock must go silent once the song stops. The\n  \
             default must not change.",
            midi_output::beat_clock_is_silent_after_stop_without_persist
        ),
        entry!(
            "midi-transmit",
            "beat_clock_bridges_the_gap_between_songs",
            "Across a song change the clock must neither go silent nor stay at the old\n  \
             song's tempo.",
            midi_output::beat_clock_bridges_the_gap_between_songs
        ),
        entry!(
            "midi-config",
            "configured_midi_device_transmits",
            "The MIDI device in the profile must open and transmit. The byte-level checks\n  \
             use a loopback port, so without this the real interface is never exercised.",
            midi_output::configured_midi_device_transmits
        ),
        entry!(
            "midi-config",
            "midi_beat_clock_persists",
            "A MIDI setting must reach the profile file that owns it and survive a\n  \
             restart, rather than landing where the loader discards it.",
            persistence::midi_beat_clock_persists
        ),
        entry!(
            "midi-config",
            "stale_checksum_is_rejected",
            "Optimistic concurrency must stop two editors overwriting each other.",
            persistence::stale_checksum_is_rejected
        ),
        entry!(
            "persistence",
            "active_playlist_persists_across_restart",
            "The active playlist is documented as persisted; it must survive a restart.",
            persistence::active_playlist_persists_across_restart
        ),
        entry!(
            "subsystems",
            "absent_midi_is_skipped_not_fatal",
            "A profile without MIDI must run without it.",
            subsystems::absent_midi_is_skipped_not_fatal
        ),
        entry!(
            "subsystems",
            "absent_dmx_is_skipped_not_fatal",
            "A profile without DMX must run without it.",
            subsystems::absent_dmx_is_skipped_not_fatal
        ),
        entry!(
            "subsystems",
            "bogus_midi_device_degrades_gracefully",
            "An unresolvable MIDI device must degrade, not panic.",
            subsystems::bogus_midi_device_degrades_gracefully
        ),
        entry!(
            "subsystems",
            "bogus_audio_device_degrades_gracefully",
            "An unresolvable audio device must degrade, not panic.",
            subsystems::bogus_audio_device_degrades_gracefully
        ),
        entry!(
            "subsystems",
            "unopenable_audio_device_is_distinguished_from_a_missing_one",
            "A device that is present but will not open must say so, and must never\n  \
             report connected. Reporting it as missing sends an operator waiting out a\n  \
             retry that can never succeed.",
            subsystems::unopenable_audio_device_is_distinguished_from_a_missing_one
        ),
        entry!(
            "subsystems",
            "a_rig_with_an_unopenable_device_comes_up_and_can_be_reconfigured",
            "A device that will never open must not hold the rig hostage. Everything else\n  \
             must come up, and the config must be fixable from the running player — which\n  \
             is the only way anyone would fix it.",
            subsystems::a_rig_with_an_unopenable_device_comes_up_and_can_be_reconfigured
        ),
        entry!(
            "triggers",
            "disabling_triggers_by_file_takes_effect",
            "Disabling triggers by saving the profile file must disable them.",
            subsystems::disabling_triggers_by_file_takes_effect
        ),
        entry!(
            "triggers",
            "a_reload_during_init_leaves_no_stray_trigger_engine",
            "A reload landing during init must not strand a trigger engine.",
            subsystems::a_reload_during_init_leaves_no_stray_trigger_engine
        ),
        entry!(
            "subsystems",
            "first_profile_wins",
            "The first matching profile must be the one applied.",
            subsystems::first_profile_wins
        ),
        entry!(
            "subsystems",
            "controllers_restart_while_idle",
            "Controllers must come back after a restart, or control is silently lost.",
            subsystems::controllers_restart_while_idle
        ),
        entry!(
            "lighting",
            "generated_show_passes_validation",
            "The generated show must satisfy mtrack's own validator.",
            lighting::generated_show_passes_validation
        ),
        entry!(
            "lighting",
            "malformed_show_is_rejected",
            "A malformed show must be rejected, or validation proves nothing.",
            lighting::malformed_show_is_rejected
        ),
        entry!(
            "lighting",
            "song_lighting_produces_cues",
            "A song's show must produce cues during playback.",
            lighting::song_lighting_produces_cues
        ),
        entry!(
            "lighting",
            "lighting_effects_activate_during_playback",
            "Effects must become active once the show starts.",
            lighting::lighting_effects_activate_during_playback
        ),
        entry!(
            "lighting",
            "show_written_via_api_is_readable",
            "A show written through the API must read back.",
            lighting::show_written_via_api_is_readable
        ),
        entry!(
            "lighting",
            "a_bar_timed_cue_lands_where_the_click_track_says",
            "A bar-timed cue must land where the click track puts the bar.",
            lighting::a_bar_timed_cue_lands_where_the_click_track_says
        ),
        entry!(
            "lighting",
            "a_song_without_lighting_clears_the_previous_timeline",
            "A song with no show must not inherit the last song's cues.",
            lighting::a_song_without_lighting_clears_the_previous_timeline
        ),
        entry!(
            "dmx-output",
            "strobe_lands_in_the_strobe_function",
            "A hardware strobe must land inside the strobe function's DMX range. Below it\n  \
             the fixture reads \"open\" and does not strobe at all.",
            dmx_output::strobe_lands_in_the_strobe_function
        ),
        entry!(
            "dmx-output",
            "a_slow_sweep_is_continuous_across_sixteen_bits",
            "A slow pan sweep must advance the 16-bit value in small steps with the coarse\n  \
             byte never stepping back across a fine rollover; otherwise movers judder.",
            dmx_output::a_slow_sweep_is_continuous_across_sixteen_bits
        ),
        entry!(
            "dmx-output",
            "a_declared_slew_limit_holds_the_sweep",
            "A fixture type's declared max_pan_speed must bound the sweep on the wire, and\n  \
             the mover must keep travelling toward its goal after the cue's duration ends.",
            dmx_output::a_declared_slew_limit_holds_the_sweep
        ),
        entry!(
            "dmx-output",
            "a_focus_point_resolves_through_the_venue",
            "A move to a focus point must put the pan and tilt the pointing math predicts\n  \
             on the wire, through the fixture's position and mounting in the venue.",
            dmx_output::a_focus_point_resolves_through_the_venue
        ),
        entry!(
            "dmx-output",
            "a_per_cell_chase_runs_along_the_bar",
            "A `per: cell` chase must light a pixel bar's cells one at a time on the wire,\n  \
             every cell taking a turn, while the bed's dimmer stays up; the same chase\n  \
             without `per: cell` lights the whole bar at once.",
            dmx_output::a_per_cell_chase_runs_along_the_bar
        ),
        entry!(
            "dmx-output",
            "dimming_below_leaves_the_colour_above_alone",
            "Dimming on a layer must stop at that layer: red on the foreground over a 25%\n  \
             background plays at full on a dimmer-channel par and an RGB-only par alike,\n  \
             while a level on the colour's own layer still dims it (#752).",
            dmx_output::dimming_below_leaves_the_colour_above_alone
        ),
        entry!(
            "dmx-output",
            "palettes_recolour_the_show_on_the_wire",
            "A show's palette slot must play its default, a song's palette must recolour\n  \
             it, and a playlist entry's palette must win over the song's.",
            dmx_output::palettes_recolour_the_show_on_the_wire
        ),
        entry!(
            "dmx-output",
            "a_configured_fourth_layer_plays_on_top",
            "A player configured with four layers must play a show that uses the fourth,\n  \
             with the fourth above the third.",
            dmx_output::a_configured_fourth_layer_plays_on_top
        ),
        entry!(
            "dmx-output",
            "a_colour_is_the_same_colour_on_an_rgb_par_and_a_cmy_head",
            "A colour must look the same on an RGB par and a CMY head: the head's flags\n  \
             exactly the complement of the par's bytes, for hex, named and cmy() colours.",
            dmx_output::a_colour_is_the_same_colour_on_an_rgb_par_and_a_cmy_head
        ),
    ]
}

/// The standard song set: a handful of short tone songs, enough to exercise
/// playlist navigation without making a run take minutes.
pub fn standard_songs() -> Vec<crate::songs::SongSpec> {
    use crate::songs::SongSpec;
    vec![
        SongSpec::tones("E2E Tones A", "e2e-tones-a", 4, 6.0),
        SongSpec::tones("E2E Tones B", "e2e-tones-b", 2, 4.0),
        SongSpec::tones("E2E Short", "e2e-short", 1, 2.0),
    ]
}

/// A project against the detected hardware with the standard song set.
pub fn standard_project() -> Result<crate::project::Project, Box<dyn std::error::Error>> {
    crate::project::ProjectBuilder::new()
        .songs(standard_songs())
        .build()
}
