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
//! Aiming a fixed fixture: the mounting rotation that makes it face a
//! direction, or point at a place. Pure math in degrees, rounded to a tenth,
//! by the mounting convention (`lighting::effects::rest_beam`): a rotation is
//! degrees about X, Y, Z applied in that order, and unrotated a fixture
//! points straight down (-Z). Stage space is meters, +x stage-left, +y
//! upstage, +z up ([`super::geometry`]).
//!
//! A mover (a fixture that can pan or tilt: the `pan_tilt` capability,
//! `lighting::fit::FitFixture::is_mover`) is aimed by the show, not by its
//! mounting: [`face`] and [`aim_at`] leave movers alone, and a mover is only
//! ever mounted hung or standing ([`MOVER_MOUNTINGS`]). The results are
//! written through `edit::venue`'s `set_fixture`. The web UI's venue
//! inspector calls these through the rules WebAssembly module, and the
//! Nonchord hub calls them as they are.

use serde::{Deserialize, Serialize};

use super::arrange::round_to;
use super::geometry::Vec3;

/// The headings a fixture can be faced across the deck by name, as
/// bearings: the beam's horizontal heading in degrees, where 0 is upstage
/// (+y), -90 stage-left (+x), 90 stage-right (-x) and 180 downstage (-y).
#[cfg_attr(feature = "tsify", derive(tsify::Tsify))]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bearings {
    pub stage_left: f64,
    pub stage_right: f64,
    pub upstage: f64,
    pub downstage: f64,
}

/// The named headings' bearings.
pub const BEARINGS: Bearings = Bearings {
    stage_left: -90.0,
    stage_right: 90.0,
    upstage: 0.0,
    downstage: 180.0,
};

/// The two mountings a mover is given.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify))]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct MoverMountings {
    /// Hung from a truss, upside down.
    pub hung: Vec3,
    /// Standing on the deck.
    pub standing: Vec3,
}

/// A mover's two mountings.
pub const MOVER_MOUNTINGS: MoverMountings = MoverMountings {
    hung: [0.0, 0.0, 180.0],
    standing: [180.0, 0.0, 0.0],
};

/// `v` to a tenth of a degree, never negative zero.
fn round1(v: f64) -> f64 {
    round_to(v, 10.0)
}

/// The rotation that faces `bearing` across the deck, tipped `tilt_up`
/// degrees up from the floor (0 is level, 90 straight up, negative aims
/// down): `(90 + tilt, 0, bearing)`. Unrotated points down, so 90 about X
/// is level.
pub fn face_rotation(bearing: f64, tilt_up: f64) -> Vec3 {
    [round1(90.0 + tilt_up), 0.0, round1(bearing)]
}

/// The rotation that points a fixed fixture's rest beam from `position` at
/// `target`: `a = acos(-d.z)` about X, `b = atan2(-d.x, d.y)` about Z, with
/// `d` the unit vector from the fixture to the target. `None` when the
/// fixture is at the target and there is no direction to take.
pub fn aim_rotation(position: Vec3, target: Vec3) -> Option<Vec3> {
    let dx = target[0] - position[0];
    let dy = target[1] - position[1];
    let dz = target[2] - position[2];
    let len = (dx * dx + dy * dy + dz * dz).sqrt();
    if len < 1e-9 {
        return None;
    }
    let a = (-dz / len).clamp(-1.0, 1.0).acos().to_degrees();
    let b = (-dx).atan2(dy).to_degrees();
    Some([round1(a), 0.0, round1(b)])
}

/// Where a beam from `position` along `aim` meets the deck, if it points
/// down.
pub fn deck_footprint(position: Vec3, aim: Vec3) -> Option<[f64; 2]> {
    if aim[2] >= -1e-4 {
        return None;
    }
    let t = position[2] / -aim[2];
    Some([position[0] + aim[0] * t, position[1] + aim[1] * t])
}

/// A fixture as aiming sees it.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Aimed {
    pub name: String,
    /// Where it hangs; `None` when the venue does not place it.
    pub position: Option<Vec3>,
    /// Whether it pans or tilts, so is aimed by the show, not its mounting.
    pub mover: bool,
}

/// What aiming a selection does: the new rotation of each fixture it aims,
/// and the fixtures it could not, and why.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Aiming {
    /// Each fixture aimed, and its rotation, in the selection's order.
    pub rotations: Vec<(String, Vec3)>,
    /// Fixtures standing at the point, with no direction to take.
    pub at_point: Vec<String>,
    /// Fixtures the venue does not place.
    pub unplaced: Vec<String>,
}

/// The selection's fixed fixtures faced `bearing` across the deck, tipped
/// `tilt_up` up from the floor ([`face_rotation`]). Movers are left alone;
/// placed or not, a fixed fixture faces the same way.
pub fn face(fixtures: &[Aimed], bearing: f64, tilt_up: f64) -> Aiming {
    let rotation = face_rotation(bearing, tilt_up);
    Aiming {
        rotations: fixtures
            .iter()
            .filter(|f| !f.mover)
            .map(|f| (f.name.clone(), rotation))
            .collect(),
        ..Aiming::default()
    }
}

/// The selection's fixed fixtures each pointed at `target`
/// ([`aim_rotation`]). Movers are left alone; a fixture the venue does not
/// place, or one at the target, is named and not aimed.
pub fn aim_at(fixtures: &[Aimed], target: Vec3) -> Aiming {
    let mut aiming = Aiming::default();
    for fixture in fixtures.iter().filter(|f| !f.mover) {
        let Some(position) = fixture.position else {
            aiming.unplaced.push(fixture.name.clone());
            continue;
        };
        match aim_rotation(position, target) {
            Some(rotation) => aiming.rotations.push((fixture.name.clone(), rotation)),
            None => aiming.at_point.push(fixture.name.clone()),
        }
    }
    aiming
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::effects::rest_beam;

    #[test]
    fn the_docs_worked_example() {
        assert_eq!(
            aim_rotation([0.09, -0.1, 0.0], [0.7, 1.9, 1.5]),
            Some([125.7, 0.0, -17.0])
        );
    }

    #[test]
    fn a_fixture_at_the_target_has_no_aim_and_straight_down_or_up_no_bearing() {
        assert_eq!(aim_rotation([1.0, 2.0, 3.0], [1.0, 2.0, 3.0]), None);
        assert_eq!(
            aim_rotation([0.0, 0.0, 3.0], [0.0, 0.0, 0.0]),
            Some([0.0, 0.0, 0.0])
        );
        assert_eq!(
            aim_rotation([0.0, 0.0, 0.0], [0.0, 0.0, 3.0]),
            Some([180.0, 0.0, 0.0])
        );
    }

    #[test]
    fn the_perimeter_rig_faces_in_tipped_20_degrees_up() {
        assert_eq!(
            face_rotation(BEARINGS.stage_left, 20.0),
            [110.0, 0.0, -90.0]
        );
        assert_eq!(face_rotation(BEARINGS.upstage, 20.0), [110.0, 0.0, 0.0]);
        assert_eq!(
            face_rotation(BEARINGS.stage_right, 20.0),
            [110.0, 0.0, 90.0]
        );
        assert_eq!(face_rotation(BEARINGS.downstage, -30.0), [60.0, 0.0, 180.0]);
        // The beam heads where the bearing says: stage-left is +x.
        let beam = rest_beam(face_rotation(BEARINGS.stage_left, 0.0));
        assert!(
            (beam[0] - 1.0).abs() < 1e-9 && beam[1].abs() < 1e-9,
            "{beam:?}"
        );
    }

    #[test]
    fn an_aimed_rotation_s_rest_beam_lands_on_the_target() {
        let (from, to) = ([1.0, -2.0, 6.0], [-1.5, 3.0, 0.0]);
        let beam = rest_beam(aim_rotation(from, to).unwrap());
        let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
        let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        for i in 0..3 {
            assert!((beam[i] - d[i] / len).abs() < 0.01, "{beam:?}");
        }
    }

    #[test]
    fn a_hung_mover_s_rest_beam_falls_to_the_deck_under_it() {
        assert_eq!(
            deck_footprint([1.0, 2.0, 5.0], rest_beam(MOVER_MOUNTINGS.hung)),
            Some([1.0, 2.0])
        );
        assert_eq!(
            deck_footprint([1.0, 2.0, 5.0], rest_beam([90.0, 0.0, 0.0])),
            None
        );
    }

    #[test]
    fn a_selection_is_aimed_but_its_movers_and_what_cannot_be() {
        let fixture = |name: &str, position: Option<Vec3>, mover: bool| Aimed {
            name: name.to_string(),
            position,
            mover,
        };
        let selection = [
            fixture("brick", Some([0.09, -0.1, 0.0]), false),
            fixture("mover", Some([0.0, 0.0, 5.0]), true),
            fixture("unplaced", None, false),
            fixture("there", Some([0.7, 1.9, 1.5]), false),
        ];
        let aimed = aim_at(&selection, [0.7, 1.9, 1.5]);
        assert_eq!(
            aimed.rotations,
            [("brick".to_string(), [125.7, 0.0, -17.0])]
        );
        assert_eq!(aimed.unplaced, ["unplaced"]);
        assert_eq!(aimed.at_point, ["there"]);
        let faced = face(&selection, BEARINGS.upstage, 20.0);
        let names: Vec<&str> = faced.rotations.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["brick", "unplaced", "there"]);
        assert!(faced.rotations.iter().all(|(_, r)| *r == [110.0, 0.0, 0.0]));
    }
}
