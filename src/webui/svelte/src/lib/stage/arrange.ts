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

import type { Placed, Vec3 } from "../../gen/rules/mtrack_rules";
import { rules } from "../rules";

/**
 * Arranging a selection on the plan: align, space, mirror, nudge. The rules
 * are mtrack-core's (`lighting::arrange`), called through the rules module,
 * so the plan arranges exactly as the Nonchord hub does: pure functions over
 * `{name, position, rotation?}` that return the new positions, which the
 * caller writes through the venue save. Meters, +x stage-left, +y upstage;
 * results are rounded to the millimeter. Z is never touched. A selection the
 * module cannot read (a position that is not three numbers) comes back as it
 * was.
 */

export type { Placed };

/** The axis the selection is strung along: y when it spreads further upstage
 *  than across (a side column), else x (a row). */
export function dominantAxis(items: Placed[]): "x" | "y" {
  return rules.arrange_axis(items) ?? "x";
}

/** Aligns the selection on its line: a column gets the mean x, a row the mean
 *  y. */
export function alignOnLine(items: Placed[]): Placed[] {
  return rules.arrange_align(items) ?? items;
}

/** Spaces the selection evenly along its dominant axis: the two extremes stay
 *  and the rest are spread between them in their current order. */
export function spaceEvenly(items: Placed[]): Placed[] {
  return rules.arrange_space(items) ?? items;
}

/** A rotation reflected across x = 0: `(rx, -ry, -rz)`. */
export function mirrorRotation(rotation: Vec3): Vec3 {
  return rules.arrange_mirror_rotation(rotation) ?? rotation;
}

/** Mirrors each fixture about the centre line x = 0, and its aim with it. */
export function mirrorAcrossCentre(items: Placed[]): Placed[] {
  return rules.arrange_mirror(items) ?? items;
}

/** Moves the selection by (dx, dy) meters. */
export function nudge(items: Placed[], dx: number, dy: number): Placed[] {
  return rules.arrange_nudge(items, dx, dy) ?? items;
}
