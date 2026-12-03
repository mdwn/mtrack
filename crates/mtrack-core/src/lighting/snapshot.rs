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
//! A light engine's state as the stage views draw it: each fixture's
//! channel bytes as they go out on the wire, its cells, its strobe rate and,
//! for a mover, where it points ([`PoseSnapshot`]). The one reading of an
//! [`EffectEngine`]'s state for the player's live stream, an offline
//! evaluation (`lighting::evaluate`) and a fixture test's bytes laid over
//! the show ([`apply_test_overlay`]), so the three cannot draw a fixture
//! differently.

mod pose;

pub use pose::PoseSnapshot;

use std::collections::HashMap;

use crate::lighting::EffectEngine;
use crate::lighting::channels::{fine_name, mirror_name};
use crate::lighting::effects::FixtureState;
use crate::lighting::names::{self, Name};

/// Pre-computed fixture display state: all channels at 0-255.
///
/// `PartialEq` so a push-based consumer can tell a real change from a sampler
/// tick that produced the same values — an idle rig must not wake subscribers
/// twenty times a second.
#[derive(Clone, Debug, PartialEq)]
pub struct FixtureSnapshot {
    pub name: Name,
    pub channels: crate::lighting::names::NameMap<u8>,
    /// Per-cell values (design §17.4), by cell name, only while a
    /// per-cell effect drives at least one cell of this fixture; empty
    /// otherwise, when every cell shows the fixture's own channels.
    pub cells: crate::lighting::names::NameMap<crate::lighting::names::NameMap<u8>>,
    /// The rate the fixture is strobing at, in hertz, when it is: its
    /// strobe byte read back through its own strobe rule
    /// ([`FixtureInfo::strobe_hz`](crate::lighting::effects::FixtureInfo::strobe_hz)),
    /// which the bytes alone do not say, and — on a single-instant
    /// snapshot only ([`StrobeRates::Instant`]: an evaluation, the
    /// preview) — the rate of the software strobe flashing a fixture that
    /// has no strobe channel, whose bytes show that instant's phase, or in
    /// the preview the level beneath the strobe
    /// ([`SoftwareStrobes`](crate::lighting::evaluate::SoftwareStrobes)).
    /// The live stream ([`StrobeRates::Live`]) leaves a software strobe
    /// out: its bytes flip on and off on the stream itself, and a view
    /// that gated them again would flash twice over. `None` when the
    /// fixture is not strobing. The stage views flash at this.
    pub strobe_hz: Option<f64>,
}

/// Which strobe rates a snapshot's [`FixtureSnapshot::strobe_hz`] says:
/// the one rule for where a software strobe's rate is carried. The MCP
/// `get_fixture_state` tool and the evaluate CLI snapshot the engine the
/// `Instant` way (the same `evaluate::snapshot`); their JSON serialises
/// the bytes only, so the rate changes nothing they say. Mid-crossfade on
/// the `Instant` path a software strobe's rate snaps from the outgoing
/// song's to the incoming one's at half way, while its bytes lerp — a
/// rate cannot be halfway between two strobes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrobeRates {
    /// The live state stream: a strobe channel's rate only. A software
    /// strobe's bytes flip on the stream frame by frame already.
    Live,
    /// A single instant (an evaluation, the preview): a strobe channel's
    /// rate and a software strobe's, since the bytes of one instant do not
    /// flash.
    Instant,
}

/// A fixture test's output as the stage views see it: the bytes the
/// universe's output thread lays over the show's frame.
#[derive(Clone, Debug, PartialEq)]
pub struct TestOverlay {
    pub universe: u16,
    /// 1-based DMX channel and value.
    pub channels: Vec<(u16, u8)>,
}

/// Lays a fixture test's bytes over the snapshots of the venue fixtures
/// they cover, so the plot and the 3D view show what leaves for olad, not
/// only what the show computed: each covered channel (and fine byte,
/// mirror, cell channel) takes the test's byte, and a covered pan or tilt
/// moves the fixture's pose, decoded through its own channel definitions.
/// A fixture none of whose channels is covered is untouched. Answers the
/// fixtures it touched, sorted.
pub fn apply_test_overlay(
    fixtures: &mut Vec<FixtureSnapshot>,
    poses: &mut crate::lighting::names::NameTable<crate::lighting::effects::Pose>,
    overlay: &TestOverlay,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) -> Vec<String> {
    let bytes: HashMap<u16, u8> = overlay.channels.iter().copied().collect();
    let read = |universe: u16, channel: u16| {
        (universe == overlay.universe)
            .then(|| bytes.get(&channel).copied())
            .flatten()
    };
    let touched = lay_bytes(fixtures, registry, read, Fill::Covered);
    // A covered pan or tilt turns the head.
    poses_from_bytes(poses, &touched, registry, read);
    touched.iter().map(Name::to_string).collect()
}

/// Turns each of `names` to the pan and tilt its bytes (`read`: universe,
/// 1-based channel) say, decoded through its own channel definitions: the
/// one reading of a pose off DMX bytes, for a fixture test's
/// ([`apply_test_overlay`]) and the rig's ([`shown_poses_on_wire`]). A
/// fixture neither of whose coarse pan and tilt bytes is read keeps the
/// pose it has (or has none); one with only one of them read keeps the
/// other axis, at rest where it had no pose.
fn poses_from_bytes<'a>(
    poses: &mut crate::lighting::names::NameTable<crate::lighting::effects::Pose>,
    names: impl IntoIterator<Item = &'a Name>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
    read: impl Fn(u16, u16) -> Option<u8>,
) {
    use crate::lighting::effects::{PhysicalParameter, Pose, degrees_from_bytes};
    for name in names {
        let Some(info) = registry.get(name) else {
            continue;
        };
        let at = |offset: u16| read(info.universe, info.dmx_channel(offset)?);
        let mut pose = poses.get(name).copied().unwrap_or(Pose {
            pan: 0.0,
            tilt: 0.0,
        });
        let mut moved = false;
        for parameter in [PhysicalParameter::Pan, PhysicalParameter::Tilt] {
            let Some(def) = info.channel_defs.get(parameter.name()) else {
                continue;
            };
            let Some(coarse) = at(def.offset) else {
                continue;
            };
            let degrees = degrees_from_bytes(def, parameter, coarse, def.fine.and_then(at));
            match parameter {
                PhysicalParameter::Pan => pose.pan = degrees,
                PhysicalParameter::Tilt => pose.tilt = degrees,
            }
            moved = true;
        }
        if moved {
            poses.insert(*name, pose);
        }
    }
}

/// The poses the rig shows ([`EffectEngine::shown_poses`]), with each
/// mover pose memory has no pose for -- a clear released it, its effect
/// long over -- where the pan and tilt bytes the wire holds point it: the
/// head stays where it was last sent, so its beam is drawn there, as its
/// channels say. A mover pose memory holds keeps that pose (a move's own,
/// at full precision); one no frame has sent a pan or tilt byte rests, as
/// does one on a universe the rig has no output for.
pub fn shown_poses_on_wire(
    engine: &EffectEngine,
) -> crate::lighting::names::NameTable<crate::lighting::effects::Pose> {
    let mut poses = engine.shown_poses().clone();
    let registry = engine.get_fixture_registry();
    let wire = engine.wire();
    // A head on a universe with no output was never sent where pose
    // memory has it: its channels read 0, and it is drawn at rest.
    poses.retain(|name, _| registry.get(name).is_none_or(|info| reaches(wire, info)));
    let unposed: Vec<Name> = registry
        .iter()
        .filter(|(name, info)| info.parent.is_none() && !poses.contains_key(*name))
        .map(|(name, _)| name)
        .collect();
    poses_from_bytes(&mut poses, &unposed, registry, |universe, channel| {
        wire.byte(universe, channel)
    });
    poses
}

/// Which channels of a fixture [`lay_bytes`] lays a byte on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fill {
    /// Those the bytes cover, under every name the wire carries them by:
    /// each channel's, its fine byte's, each mirror's and each cell's. A
    /// fixture test's.
    Covered,
    /// Once the bytes cover any of a fixture's channels, every one, under
    /// the names a snapshot shows -- a fine byte only for a position, as
    /// [`attach_pointing`] names it -- one they do not cover at 0: the
    /// wire's, which holds 0 on a channel no frame has written.
    Fixture,
}

/// Each named byte of a fixture on the wire ([`FixtureInfo::wire_names`]):
/// every channel's own byte, its fine byte, and each mirror's and its fine
/// byte, under the names a snapshot gives them. A fine byte is named by
/// every reading only for a position.
///
/// [`FixtureInfo::wire_names`]: crate::lighting::effects::FixtureInfo::wire_names
fn wire_names(
    info: &crate::lighting::effects::FixtureInfo,
) -> Vec<crate::lighting::effects::WireName> {
    use crate::lighting::channels::is_position_channel;
    let mut names = Vec::new();
    for (channel, def) in &info.channel_defs {
        let position = is_position_channel(&channel);
        names.push((channel, def.offset, true));
        if let Some(fine) = def.fine {
            names.push((Name::of(&fine_name(&channel)), fine, position));
        }
        for ((mirror, coarse), fine) in mirror_sections(&channel, def) {
            names.push((Name::of(&mirror), coarse, true));
            if let Some((mirror_fine, fine)) = fine {
                names.push((Name::of(&mirror_fine), fine, position));
            }
        }
    }
    names
}

/// Lays bytes read off DMX channels (`read`: universe, 1-based channel)
/// over the snapshots of the fixtures `registry` patches there, a fixture
/// with no snapshot yet getting one: the one reading of a fixture's
/// channels off the wire, for the bytes it holds ([`attach_wire`]) and a
/// fixture test's laid over them ([`apply_test_overlay`]). A pixel
/// fixture's cells are drawn on their own (`cells`) where one differs
/// from what its fixture's channels show, each from what it shows now.
/// Answers the fixtures it touched, sorted.
fn lay_bytes<'a>(
    fixtures: &mut Vec<FixtureSnapshot>,
    registry: impl IntoIterator<Item = (Name, &'a crate::lighting::effects::FixtureInfo)>,
    read: impl Fn(u16, u16) -> Option<u8>,
    fill: Fill,
) -> Vec<Name> {
    let mut touched = Vec::new();
    for (name, info) in registry {
        if info.parent.is_some() {
            continue;
        }
        let at = |offset: u16| read(info.universe, info.dmx_channel(offset)?);
        // Each named byte this reading names: all of them, or all but the
        // fine bytes that are not a position's.
        let names = info
            .wire_names(wire_names)
            .iter()
            .filter(|(_, _, always)| *always || fill == Fill::Covered);
        // Whether any byte a name or a cell would read is there: a fixture
        // the bytes cover is, by its first channel as a rule.
        let covered = info
            .cells
            .iter()
            .any(|cell| cell.channels.values().any(|def| at(def.offset).is_some()))
            || names.clone().any(|(_, offset, _)| at(*offset).is_some());
        if !covered {
            continue;
        }
        let unread = match fill {
            Fill::Covered => None,
            Fill::Fixture => Some(0),
        };
        // Snapshots are kept in name order, so one is found by halving;
        // a list that is not falls back to looking at each.
        let found = fixtures
            .binary_search_by(|f| f.name.as_str().cmp(name.as_str()))
            .ok()
            .or_else(|| fixtures.iter().position(|f| f.name == name));
        let snapshot = match found {
            Some(i) => &mut fixtures[i],
            None => {
                let at = fixtures.partition_point(|f| f.name.as_str() < name.as_str());
                fixtures.insert(
                    at,
                    FixtureSnapshot {
                        strobe_hz: None,
                        name,
                        channels: crate::lighting::names::NameMap::with_capacity(
                            info.channel_defs.len(),
                        ),
                        cells: Default::default(),
                    },
                );
                &mut fixtures[at]
            }
        };
        if !info.cells.is_empty() {
            let cell_bytes: Vec<(&str, Name, u8)> = info
                .cells
                .iter()
                .flat_map(|cell| {
                    cell.channels.iter().filter_map(|(channel, def)| {
                        Some((cell.name.as_str(), channel, at(def.offset).or(unread)?))
                    })
                })
                .collect();
            // Every cell is drawn on its own once any differs from its
            // fixture, each starting from what it shows now.
            if snapshot.cells.is_empty()
                && cell_bytes.iter().any(|(_, channel, b)| {
                    snapshot.channels.get(*channel).copied().unwrap_or(0) != *b
                })
            {
                for cell in &info.cells {
                    let values = cell
                        .channels
                        .keys()
                        .filter_map(|c| snapshot.channels.get(c).map(|v| (c, *v)))
                        .collect();
                    snapshot.cells.insert(cell.name, values);
                }
            }
            if !snapshot.cells.is_empty() {
                for (cell, channel, b) in cell_bytes {
                    if let Some(values) = snapshot.cells.get_mut(cell) {
                        values.insert(channel, b);
                    }
                }
            }
        }
        for &(channel, offset, _) in names {
            if let Some(b) = at(offset).or(unread) {
                snapshot.channels.insert(channel, b);
            }
        }
        touched.push(name);
    }
    touched.sort();
    touched
}

/// Each fixture's channels at the bytes the rig holds ([`Wire`]): a
/// channel nothing drives any more holds the last byte it was sent -- a
/// gobo or a zoom an effect over left set -- and the state says so, as
/// it does for one something drives. A fixture no frame has written a
/// byte of is left as the state has it; one patched on a universe the
/// rig has no output for reads 0 on every channel, as nothing reaches it.
///
/// [`Wire`]: crate::lighting::engine::Wire
fn attach_wire(
    fixtures: &mut Vec<FixtureSnapshot>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
    wire: &crate::lighting::engine::Wire,
) {
    lay_bytes(
        fixtures,
        registry,
        |universe, channel| wire.byte(universe, channel),
        Fill::Fixture,
    );
    // A fixture nothing reaches is dark on every channel, and strobes not.
    let unreached: crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo> =
        registry
            .iter()
            .filter(|(_, info)| !reaches(wire, info))
            .map(|(name, info)| (name, info.clone()))
            .collect();
    if unreached.is_empty() {
        return;
    }
    lay_bytes(fixtures, &unreached, |_, _| Some(0), Fill::Fixture);
    for snapshot in fixtures.iter_mut() {
        if unreached.contains_key(snapshot.name) {
            snapshot.strobe_hz = None;
        }
    }
}

/// Whether `info`'s universe has an output ([`Wire::outputs_to`]): a
/// fixture patched on one that does not is sent nothing, whatever the
/// show computes for it.
///
/// [`Wire::outputs_to`]: crate::lighting::engine::Wire::outputs_to
fn reaches(
    wire: &crate::lighting::engine::Wire,
    info: &crate::lighting::effects::FixtureInfo,
) -> bool {
    wire.outputs_to(info.universe)
}

/// Adds every fixture of `registry` that `fixtures` has no snapshot of,
/// each channel at 0, under the names [`attach_wire`] gives a fixture's
/// channels -- one reading, [`lay_bytes`], of a fixture whose every byte
/// is 0 -- so a fixture nothing touched names its channels as one the
/// rig wrote does. A cell's sub-fixture is its fixture's, not one of its
/// own.
pub fn fill_dark_fixtures(
    fixtures: &mut Vec<FixtureSnapshot>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) {
    // Only the fixtures with no snapshot are read: on a frame where every
    // fixture has one, none is.
    let held: std::collections::HashSet<Name> = fixtures.iter().map(|f| f.name).collect();
    let missing: Vec<(Name, &crate::lighting::effects::FixtureInfo)> = registry
        .iter()
        .filter(|(name, info)| info.parent.is_none() && !held.contains(name))
        .collect();
    if missing.is_empty() {
        fixtures.sort_by_key(|a| a.name);
        return;
    }
    let mut dark = Vec::new();
    lay_bytes(
        &mut dark,
        missing.iter().copied(),
        |_, _| Some(0),
        Fill::Fixture,
    );
    // A fixture with no channels at all is still there, dark.
    for (name, _) in missing {
        if !dark.iter().any(|d: &FixtureSnapshot| d.name == name) {
            dark.push(FixtureSnapshot {
                strobe_hz: None,
                name,
                channels: Default::default(),
                cells: Default::default(),
            });
        }
    }
    fixtures.extend(dark);
    fixtures.sort_by_key(|a| a.name);
}

/// The farthest a beam footprint is drawn from its fixture, meters: a
/// near-level beam would otherwise land off the plot.
const MAX_THROW_M: f64 = 40.0;

/// Computes the pose snapshots from the engine's pose memory and the
/// registered fixtures' placement. Every placed fixture has one (design
/// §18, decision 4): a fixture nothing has moved sits at rest, pointing
/// down its mounting's −Z, which for a static fixture is simply where it
/// points.
pub fn compute_pose_snapshots(
    poses: &crate::lighting::names::NameTable<crate::lighting::effects::Pose>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) -> Vec<PoseSnapshot> {
    let rest = crate::lighting::effects::Pose {
        pan: 0.0,
        tilt: 0.0,
    };
    let at_rest = registry.iter().filter_map(|(name, fixture)| {
        (fixture.position.is_some() && fixture.parent.is_none() && !poses.contains_key(name))
            .then_some((name, &rest))
    });
    let mut out: Vec<PoseSnapshot> = poses
        .iter()
        .chain(at_rest)
        .filter_map(|(name, pose)| {
            let fixture = registry.get(name)?;
            let rotation = fixture.rotation.unwrap_or([0.0; 3]);
            let calibration = fixture.calibration();
            let aim = calibration.direction(rotation, *pose);
            // The beam leaves the lens, a head's length from the mounting
            // point and moving with the pose.
            let lens = calibration.origin(rotation, *pose);
            let floor = fixture.position.and_then(|p| {
                let p = [p[0] + lens[0], p[1] + lens[1], p[2] + lens[2]];
                if aim[2] >= -1e-6 || p[2] <= 0.0 {
                    return None;
                }
                let t = (-p[2] / aim[2]).min(MAX_THROW_M);
                Some([p[0] + aim[0] * t, p[1] + aim[1] * t])
            });
            Some(PoseSnapshot {
                name,
                pan: pose.pan,
                tilt: pose.tilt,
                aim,
                floor,
            })
        })
        .collect();
    out.sort_by_key(|a| a.name);
    out
}

/// Starts a 20Hz sampler that produces `StateSnapshot` values via a `watch` channel.
///
/// Returns the receiver and a join handle for the sampler task.
/// Converts fixture states into sorted `FixtureSnapshot` values with DMX 0-255 channel values.
/// Each channel shows the byte it goes out as ([`wire_byte`]) where
/// `registry` knows the fixture's channel.
pub fn compute_fixture_snapshots(
    states: &crate::lighting::names::NameTable<FixtureState>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) -> Vec<FixtureSnapshot> {
    let mut snapshots: Vec<FixtureSnapshot> = states
        .iter()
        .map(|(name, state)| {
            let info = registry.get(name);
            let mut channels = HashMap::with_capacity(state.channels.len());

            for (channel_name, channel_state) in &state.channels {
                channels.insert(
                    channel_name,
                    wire_byte(info, channel_name, channel_state.value),
                );
            }

            FixtureSnapshot {
                // A software strobe's rate; a strobe channel's is read
                // from its byte once the registry is at hand.
                strobe_hz: state.strobe_hz,
                name,
                channels: channels.into(),
                cells: Default::default(),
            }
        })
        .collect();

    snapshots.sort_by_key(|a| a.name);
    snapshots
}

/// Snapshots for every fixture the engine holds state for, with a pixel
/// fixture's cells folded in (design §17.4): sub-fixtures (`parent/cell`)
/// are not fixtures of their own here, their state reaches the parent's
/// `cells`. The one builder both the sampler and the evaluators use.
pub fn fixture_snapshots_with_cells(
    states: &crate::lighting::names::NameTable<FixtureState>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
    wire: &crate::lighting::engine::Wire,
    rates: StrobeRates,
) -> Vec<FixtureSnapshot> {
    let mut fixtures = compute_fixture_snapshots(states, registry);
    fixtures.retain(|s| registry.get(s.name).is_none_or(|f| f.parent.is_none()));
    drop_unsent_primaries(&mut fixtures, registry);
    attach_cell_snapshots(&mut fixtures, states, registry);
    attach_pointing(&mut fixtures, states, registry);
    attach_mirrors(&mut fixtures, registry);
    attach_wire(&mut fixtures, registry, wire);
    attach_strobe_rates(&mut fixtures, registry, rates);
    fixtures
}

/// The byte a snapshot shows for `channel` at `value` (0 to 1): the
/// coarse byte it goes out as on the fixture's channel (a 16-bit
/// channel's high byte, [`coarse_byte`](crate::lighting::effects::coarse_byte)),
/// or an 8-bit channel's byte for a name the fixture has no channel by.
fn wire_byte(
    info: Option<&crate::lighting::effects::FixtureInfo>,
    channel: Name,
    value: f64,
) -> u8 {
    crate::lighting::effects::coarse_byte(
        info.and_then(|info| info.channel_defs.get(channel)),
        value,
    )
}

/// A CMY fixture's colour as the head is sent it: the engine keeps
/// colour in red, green and blue, which such a fixture has no channels
/// for, and sends each driven primary as the flag that removes it
/// ([`FixtureState::cmy_flags`], the one conversion). The snapshot shows
/// the flags as the wire holds them ([`attach_wire`]) and no red, green or
/// blue, so every reading of it -- whether the rig is dark, the colour a
/// stage view draws -- judges the fixture by what it emits.
fn drop_unsent_primaries(
    snapshots: &mut [FixtureSnapshot],
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) {
    for snapshot in snapshots.iter_mut() {
        let Some(info) = registry.get(snapshot.name) else {
            continue;
        };
        if crate::lighting::effects::has_cmy(&info.channel_defs) {
            for rgb in [names::RED, names::GREEN, names::BLUE] {
                snapshot.channels.remove(rgb);
            }
        }
    }
}

/// Reads each fixture's strobe byte back into the rate it means through
/// the fixture's own strobe rule, for a fixture with a strobe channel; a
/// software strobe's rate (no strobe channel) came with the engine's
/// state and stays only where `rates` says so ([`StrobeRates`]). Run
/// again after a test overlay changes the bytes.
pub fn attach_strobe_rates(
    fixtures: &mut [FixtureSnapshot],
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
    rates: StrobeRates,
) {
    for snapshot in fixtures {
        let Some(info) = registry.get(snapshot.name) else {
            continue;
        };
        match snapshot.channels.get("strobe") {
            Some(byte) => snapshot.strobe_hz = info.strobe_hz(*byte),
            None if rates == StrobeRates::Live => snapshot.strobe_hz = None,
            None => {}
        }
    }
}

/// The sections mirrored to `channel`, from the second: each one's name
/// in a snapshot and offset, `{channel}#{n}`, and its fine byte's,
/// `{channel}_fine#{n}`, where it has one.
fn mirror_sections<'a>(
    channel: &'a str,
    def: &'a crate::lighting::types::ChannelDef,
) -> impl Iterator<Item = ((String, u16), Option<(String, u16)>)> + 'a {
    def.mirrors
        .iter()
        .enumerate()
        .map(move |(i, &(coarse, fine))| {
            let n = i + 2;
            (
                (mirror_name(channel, n), coarse),
                fine.map(|fine| (mirror_name(&fine_name(channel), n), fine)),
            )
        })
}

/// The bytes a ganged channel repeats on the wire, named: a channel with
/// mirrors (an LED bar's sections ganged to one colour, a wash's zones)
/// writes every mirror the same byte, and the snapshot
/// says so under `<channel>#2`, `<channel>#3`, ... (and `_fine` likewise),
/// so a state reader sees what the wire carries. A pixel fixture's cells
/// are their own entries already and are not repeated here.
fn attach_mirrors(
    snapshots: &mut [FixtureSnapshot],
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) {
    for snapshot in snapshots.iter_mut() {
        let Some(info) = registry.get(snapshot.name) else {
            continue;
        };
        let cell_owned = |channel: &str| {
            info.cells
                .first()
                .is_some_and(|c| c.channels.contains_key(channel))
        };
        let mut extra = Vec::new();
        for (name, def) in &info.channel_defs {
            if def.mirrors.is_empty() || cell_owned(&name) {
                continue;
            }
            let Some(&coarse) = snapshot.channels.get(name) else {
                continue;
            };
            let fine = snapshot.channels.get(fine_name(&name)).copied();
            for ((mirror, _), mirror_fine) in mirror_sections(&name, def) {
                extra.push((mirror, coarse));
                if let (Some(fine), Some((mirror_fine, _))) = (fine, mirror_fine) {
                    extra.push((mirror_fine, fine));
                }
            }
        }
        for (name, value) in extra {
            // Never over a channel of the fixture's own; `#` is refused in
            // channel names by the parser, so this is belt and braces.
            snapshot.channels.entry(name).or_insert(value);
        }
    }
}

/// Pan and tilt as the bytes on the wire. A move writes physical intents
/// in degrees, not channel values, and they resolve to bytes only on the
/// DMX path — so without this a snapshot of a mover mid-sweep shows no
/// pan or tilt at all, and `evaluate_show` cannot answer "where is it
/// pointing". Resolved through the same code as the wire: coarse byte
/// under the channel's name, fine byte under `<name>_fine` when the
/// channel has one. A ganged channel's mirror bytes repeat these on the
/// wire and have no name of their own here, as for every other channel
/// in a snapshot.
fn attach_pointing(
    snapshots: &mut [FixtureSnapshot],
    states: &crate::lighting::names::NameTable<FixtureState>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) {
    for snapshot in snapshots.iter_mut() {
        let (Some(state), Some(info)) = (states.get(snapshot.name), registry.get(snapshot.name))
        else {
            continue;
        };
        for (channel, resolved) in
            crate::lighting::effects::resolve_physical(&state.physical, &info.channel_defs)
        {
            let (name, fine) = match channel {
                "pan" => (names::PAN, names::PAN_FINE),
                "tilt" => (names::TILT, names::TILT_FINE),
                other => (Name::of(other), Name::of(&fine_name(other))),
            };
            let def = &info.channel_defs[name];
            for (offset, byte) in resolved.bytes {
                if offset == def.offset {
                    snapshot.channels.insert(name, byte);
                } else if Some(offset) == def.fine {
                    snapshot.channels.insert(fine, byte);
                }
            }
        }
    }
}

pub use crate::lighting::channels::is_level_channel;

/// Adds per-cell values to the snapshots of fixtures whose cells carry
/// state of their own this frame (design §17.4): each cell's channels are
/// the fixture's blended with the cell's, as the wire gets them. A fixture
/// none of whose cells has state stays without `cells`; a fixture that
/// has no snapshot yet but a lit cell gets one, its own channels dark.
pub fn attach_cell_snapshots(
    snapshots: &mut Vec<FixtureSnapshot>,
    states: &crate::lighting::names::NameTable<FixtureState>,
    registry: &crate::lighting::names::NameTable<crate::lighting::effects::FixtureInfo>,
) {
    let empty = FixtureState::new();
    let mut parents: Vec<Name> = states
        .keys()
        .filter_map(|name| registry.get(name).and_then(|f| f.parent))
        .collect();
    parents.sort();
    parents.dedup();
    for parent in parents {
        let Some(info) = registry.get(parent) else {
            continue;
        };
        let parent_state = states.get(parent).unwrap_or(&empty);
        let mut cells = crate::lighting::names::NameMap::new();
        for (at, cell) in info.cells.iter().enumerate() {
            // The cell's sub-fixture by the name the engine registered it
            // under; a fixture read before any engine has it, by making it.
            let own = match info.sub_fixtures.get(at) {
                Some(sub) => states.get(sub),
                None => states.get(crate::lighting::effects::cell_fixture_name(
                    &parent, &cell.name,
                )),
            };
            // Each cell channel at the coarse byte it goes out as on the
            // cell's own channel, as the DMX output resolves it.
            let values: crate::lighting::names::NameMap<u8> = parent_state
                .cell_values(cell, own)
                .into_iter()
                .map(|(name, value)| {
                    let byte =
                        crate::lighting::effects::coarse_byte(Some(&cell.channels[&name]), value);
                    (name, byte)
                })
                .collect();
            cells.insert(cell.name, values);
        }
        match snapshots.iter_mut().find(|s| s.name == parent) {
            Some(snapshot) => snapshot.cells = cells,
            None => {
                let at = snapshots.partition_point(|s| s.name < parent);
                snapshots.insert(
                    at,
                    FixtureSnapshot {
                        strobe_hz: None,
                        name: parent,
                        channels: info.channels.keys().map(|name| (name, 0u8)).collect(),
                        cells,
                    },
                );
            }
        }
    }
}
