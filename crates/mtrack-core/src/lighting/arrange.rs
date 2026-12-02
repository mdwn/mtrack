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
//! Arranging a selection of a venue's fixtures on the plan: align on a line,
//! space evenly, mirror across the centre, nudge. Pure functions over each
//! fixture's name, position and rotation, in stage space
//! ([`super::geometry`]: meters, +x stage-left, +y upstage); each returns the
//! new positions (and, mirrored, rotations), rounded to the millimeter, for
//! the caller to write through `edit::venue`'s `set_fixture`. Z is never
//! touched. The web UI's venue inspector calls these through the rules
//! WebAssembly module, and the Nonchord hub calls them as they are.

use serde::{Deserialize, Serialize};

use super::geometry::Vec3;

/// A fixture as arranging sees it.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify), tsify(missing_as_null))]
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Placed {
    pub name: String,
    pub position: Vec3,
    /// Its mounting rotation in degrees, when it has one. Only mirroring
    /// changes it; a result leaves it out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "tsify", tsify(optional))]
    pub rotation: Option<Vec3>,
}

/// The axis a selection is strung along.
#[cfg_attr(feature = "tsify", derive(tsify::Tsify))]
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    /// Across the stage: a row.
    X,
    /// Up and down the stage: a column.
    Y,
}

impl Axis {
    fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
        }
    }
}

/// `v` rounded as the page rounds a number (JavaScript's `Math.round`:
/// the nearest whole, a half up), to `places` per unit, never negative
/// zero. Not `floor(x + 0.5)`, which rounds 0.49999999999999994 up: the
/// sum is 1 in floating point.
pub(crate) fn round_to(v: f64, places: f64) -> f64 {
    let x = v * places;
    let floor = x.floor();
    let whole = if x - floor >= 0.5 { floor + 1.0 } else { floor };
    let r = whole / places;
    if r == 0.0 { 0.0 } else { r }
}

/// `v` to the millimeter.
fn mm(v: f64) -> f64 {
    round_to(v, 1000.0)
}

/// The axis the selection is strung along: y when it spreads further
/// upstage than across (a side column), else x (a row).
pub fn dominant_axis(items: &[Placed]) -> Axis {
    let spread = |i: usize| {
        let values = items.iter().map(|p| p.position[i]);
        let max = values.clone().fold(f64::NEG_INFINITY, f64::max);
        let min = values.fold(f64::INFINITY, f64::min);
        max - min
    };
    if !items.is_empty() && spread(1) > spread(0) {
        Axis::Y
    } else {
        Axis::X
    }
}

/// Aligns the selection on its line: a column gets the mean x, a row the
/// mean y. Fewer than two are left as they are.
pub fn align_on_line(items: &[Placed]) -> Vec<Placed> {
    if items.len() < 2 {
        return items.to_vec();
    }
    // A column (strung along y) is aligned in x, a row (along x) in y.
    let across = match dominant_axis(items) {
        Axis::Y => 0,
        Axis::X => 1,
    };
    let mean = items.iter().map(|p| p.position[across]).sum::<f64>() / items.len() as f64;
    items
        .iter()
        .map(|p| {
            let mut position = p.position;
            position[across] = mm(mean);
            Placed {
                name: p.name.clone(),
                position,
                rotation: None,
            }
        })
        .collect()
}

/// Spaces the selection evenly along its dominant axis: the two extremes
/// stay, and the rest are spread between them in their current order. Fewer
/// than three are left as they are.
pub fn space_evenly(items: &[Placed]) -> Vec<Placed> {
    if items.len() < 3 {
        return items.to_vec();
    }
    let axis = dominant_axis(items).index();
    let mut order: Vec<(usize, f64)> = items
        .iter()
        .enumerate()
        .map(|(i, p)| (i, p.position[axis]))
        .collect();
    order.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
    let first = order[0].1;
    let step = (order[order.len() - 1].1 - first) / (order.len() - 1) as f64;
    let mut out: Vec<Placed> = items
        .iter()
        .map(|p| Placed {
            name: p.name.clone(),
            position: p.position,
            rotation: None,
        })
        .collect();
    for (rank, (i, _)) in order.into_iter().enumerate() {
        out[i].position[axis] = mm(first + step * rank as f64);
    }
    out
}

/// A rotation reflected across x = 0: with M = diag(-1, 1, 1), the mounting
/// Rz·Ry·Rx becomes M·Rz·Ry·Rx·M = Rz(-z)·Ry(-y)·Rx(x), so `(rx, -ry, -rz)`.
/// A perimeter's left side (110, 0, -90) becomes (110, 0, 90).
pub fn mirror_rotation(rotation: Vec3) -> Vec3 {
    let flip = |v: f64| if v == 0.0 { 0.0 } else { -v };
    [rotation[0], flip(rotation[1]), flip(rotation[2])]
}

/// Mirrors each fixture about the centre line x = 0, and its aim with it: a
/// fixture that had a rotation gets the reflected one, one without stays
/// without.
pub fn mirror_across_centre(items: &[Placed]) -> Vec<Placed> {
    items
        .iter()
        .map(|p| Placed {
            name: p.name.clone(),
            position: [mm(-p.position[0]), p.position[1], p.position[2]],
            rotation: p.rotation.map(mirror_rotation),
        })
        .collect()
}

/// Moves the selection by (dx, dy) meters.
pub fn nudge(items: &[Placed], dx: f64, dy: f64) -> Vec<Placed> {
    items
        .iter()
        .map(|p| Placed {
            name: p.name.clone(),
            position: [
                mm(p.position[0] + dx),
                mm(p.position[1] + dy),
                p.position[2],
            ],
            rotation: None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(name: &str, position: Vec3) -> Placed {
        Placed {
            name: name.to_string(),
            position,
            rotation: None,
        }
    }

    /// The house rig as measured: two bricks per side, four across the
    /// front.
    fn house() -> Vec<Placed> {
        vec![
            at("Brick1", [-5.3, 3.87, 0.0]),
            at("Brick2", [-5.39, 1.325, 0.0]),
            at("Brick3", [-3.69, 0.01, 0.0]),
            at("Brick4", [-1.0, 0.03, 0.0]),
            at("Brick5", [1.5, 0.0, 0.0]),
            at("Brick6", [3.69, 0.02, 0.0]),
            at("Brick7", [6.8, 1.325, 0.0]),
            at("Brick8", [6.91, 3.87, 0.0]),
        ]
    }

    fn side(names: &[&str]) -> Vec<Placed> {
        house()
            .into_iter()
            .filter(|p| names.contains(&p.name.as_str()))
            .collect()
    }

    fn by_name(items: &[Placed], name: &str) -> Vec3 {
        items.iter().find(|p| p.name == name).unwrap().position
    }

    #[test]
    fn align_on_the_measured_sides_puts_them_at_x_minus_5_345_and_6_855() {
        let left = align_on_line(&side(&["Brick1", "Brick2"]));
        let right = align_on_line(&side(&["Brick7", "Brick8"]));
        assert_eq!(by_name(&left, "Brick1"), [-5.345, 3.87, 0.0]);
        assert_eq!(by_name(&left, "Brick2"), [-5.345, 1.325, 0.0]);
        assert_eq!(by_name(&right, "Brick7"), [6.855, 1.325, 0.0]);
        assert_eq!(by_name(&right, "Brick8"), [6.855, 3.87, 0.0]);
    }

    #[test]
    fn the_dominant_axis_decides_a_row_aligns_in_y_and_z_is_untouched() {
        let row: Vec<Placed> = side(&["Brick3", "Brick4", "Brick5", "Brick6"])
            .into_iter()
            .map(|mut p| {
                p.position[2] = 4.0;
                p
            })
            .collect();
        assert_eq!(dominant_axis(&row), Axis::X);
        let out = align_on_line(&row);
        assert!(out.iter().all(|p| p.position[1] == 0.015));
        assert!(out.iter().all(|p| p.position[2] == 4.0));
        let xs: Vec<f64> = out.iter().map(|p| p.position[0]).collect();
        assert_eq!(xs, [-3.69, -1.0, 1.5, 3.69]);
    }

    #[test]
    fn space_evenly_on_the_front_row_makes_2_46_m_gaps() {
        let out = space_evenly(&side(&["Brick3", "Brick4", "Brick5", "Brick6"]));
        let xs: Vec<f64> = out.iter().map(|p| p.position[0]).collect();
        assert_eq!(xs, [-3.69, -1.23, 1.23, 3.69]);
        let ys: Vec<f64> = out.iter().map(|p| p.position[1]).collect();
        assert_eq!(ys, [0.01, 0.03, 0.0, 0.02]);
    }

    #[test]
    fn space_evenly_keeps_the_extremes_and_works_in_current_order() {
        let items = vec![
            at("b", [1.0, 0.0, 0.0]),
            at("a", [0.0, 0.0, 0.0]),
            at("c", [10.0, 0.0, 0.0]),
            at("d", [9.0, 0.0, 0.0]),
        ];
        let out = space_evenly(&items);
        let names: Vec<&str> = out.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["b", "a", "c", "d"]);
        assert_eq!(by_name(&out, "a")[0], 0.0);
        assert_eq!(by_name(&out, "b")[0], 3.333);
        assert_eq!(by_name(&out, "d")[0], 6.667);
        assert_eq!(by_name(&out, "c")[0], 10.0);
    }

    #[test]
    fn space_evenly_needs_three() {
        let two = vec![at("a", [0.0, 0.0, 0.0]), at("b", [5.0, 0.0, 0.0])];
        assert_eq!(space_evenly(&two), two);
        let column = vec![
            at("a", [0.0, 0.0, 0.0]),
            at("b", [0.0, 1.0, 0.0]),
            at("c", [0.0, 6.0, 0.0]),
        ];
        let ys: Vec<f64> = space_evenly(&column)
            .iter()
            .map(|p| p.position[1])
            .collect();
        assert_eq!(ys, [0.0, 3.0, 6.0]);
    }

    #[test]
    fn mirror_negates_x_and_reflects_the_aim() {
        let out = mirror_across_centre(&house());
        assert_eq!(by_name(&out, "Brick1"), [5.3, 3.87, 0.0]);
        assert_eq!(by_name(&out, "Brick7"), [-6.8, 1.325, 0.0]);
        assert_eq!(mirror_across_centre(&out), house());
        assert_eq!(
            mirror_across_centre(&[at("m", [0.0, 1.0, 2.0])])[0].position,
            [0.0, 1.0, 2.0]
        );
        let aimed = |name: &str, rotation: Vec3| Placed {
            rotation: Some(rotation),
            ..at(name, [1.0, 1.0, 0.0])
        };
        let out = mirror_across_centre(&[
            aimed("left", [110.0, 0.0, -90.0]),
            aimed("front", [110.0, 0.0, 0.0]),
            aimed("tilted", [30.0, 15.0, 45.0]),
            at("bare", [2.0, 1.0, 0.0]),
        ]);
        assert_eq!(out[0].rotation, Some([110.0, 0.0, 90.0]));
        assert_eq!(out[1].rotation, Some([110.0, 0.0, 0.0]));
        assert_eq!(out[2].rotation, Some([30.0, -15.0, -45.0]));
        assert_eq!(out[3].rotation, None);
        assert_eq!(
            mirror_rotation(mirror_rotation([30.0, 15.0, 45.0])),
            [30.0, 15.0, 45.0]
        );
    }

    #[test]
    fn nudge_moves_by_the_step_without_float_dust() {
        let out = nudge(&[at("n", [0.3, 1.1, 3.0])], 0.1, -0.1);
        assert_eq!(out[0].position, [0.4, 1.0, 3.0]);
        let out = nudge(&[at("n", [0.0, 0.0, 0.0])], -1.0, 1.0);
        assert_eq!(out[0].position, [-1.0, 1.0, 0.0]);
    }

    #[test]
    fn halves_round_up_as_the_page_rounded_them() {
        assert_eq!(round_to(-0.0005, 1000.0), 0.0);
        assert_eq!(round_to(0.0005, 1000.0), 0.001);
        assert_eq!(round_to(-2.5, 1.0), -2.0);
        assert!(round_to(-0.0001, 1000.0).is_sign_positive());
        // Math.round(0.49999999999999994) is 0.
        assert_eq!(round_to(0.49999999999999994, 1.0), 0.0);
        assert_eq!(round_to(2.5, 1.0), 3.0);
    }
}
