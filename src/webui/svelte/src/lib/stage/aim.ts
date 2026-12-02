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

import type {
  Aimed,
  Aiming,
  Bearings,
  MoverMountings,
  Vec3,
} from "../../gen/rules/mtrack_rules";
import { rules } from "../rules";

/**
 * Aiming a fixed fixture: the rotation that makes it face a direction or
 * point at a place. The math is mtrack-core's (`lighting::aim`), called
 * through the rules module, so the plan aims exactly as the Nonchord hub
 * does. Degrees, rounded to a tenth; rotation is degrees about X, Y, Z
 * applied in that order, and unrotated a fixture points straight down (-Z).
 * Stage space is meters, +x stage-left, +y upstage, +z up. A mover is aimed
 * by the show, not its mounting: `face` and `aimAt` leave movers alone.
 */

export type { Aimed, Aiming, Bearings };

/** Bearings that face across the deck: the beam's horizontal heading, where
 *  0 is upstage (+y), -90 is stage-left (+x), 90 is stage-right (-x) and 180
 *  is downstage (-y). */
export function bearings(): Bearings {
  return rules.aim_bearings();
}

/** The two mountings a mover is given: hung, or standing. */
export function moverMountings(): MoverMountings {
  return rules.aim_mover_mountings();
}

/** The rotation that faces `bearingDeg` across the deck, tipped `tiltUpDeg`
 *  up from the floor (0 is level, 90 straight up, negative aims down). */
export function faceRotation(bearingDeg: number, tiltUpDeg: number): Vec3 {
  return rules.aim_face_rotation(bearingDeg, tiltUpDeg) ?? [90, 0, 0];
}

/** The rotation that points a fixed fixture's rest beam from `position` at
 *  `target`. Null when the fixture is at the target and there is no
 *  direction to take. */
export function aimRotation(position: Vec3, target: Vec3): Vec3 | null {
  return rules.aim_rotation(position, target) ?? null;
}

/** Where a beam from `position` along `aim` meets the deck, if it points down. */
export function deckFootprint(
  position: Vec3,
  aim: Vec3,
): [number, number] | null {
  return rules.aim_deck_footprint(position, aim) ?? null;
}

/** The selection's fixed fixtures faced `bearingDeg`, tipped `tiltUpDeg`. */
export function face(
  fixtures: Aimed[],
  bearingDeg: number,
  tiltUpDeg: number,
): Aiming {
  return (
    rules.aim_face(fixtures, bearingDeg, tiltUpDeg) ?? {
      rotations: [],
      at_point: [],
      unplaced: [],
    }
  );
}

/** The selection's fixed fixtures each pointed at `target`; those the venue
 *  does not place, or that stand at the target, named. */
export function aimAt(fixtures: Aimed[], target: Vec3): Aiming {
  return (
    rules.aim_at(fixtures, target) ?? {
      rotations: [],
      at_point: [],
      unplaced: [],
    }
  );
}
