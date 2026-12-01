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

/** The fewest pixels between two labeled measures. */
const MIN_LABEL_GAP = 32;

/** Every how many measures the section timeline labels one (and draws its
 *  major line, and snaps a section edge to): the smallest power of two that
 *  keeps labels `MIN_LABEL_GAP` pixels apart at the mean measure length, so
 *  labeled measures stay musically meaningful. The ruler, the waveform lanes
 *  and the section bar share it, so their lines and labels line up. */
export function measureStride(
  measureTimesMs: number[],
  pixelsPerMs: number,
): number {
  if (measureTimesMs.length < 2) return 1;
  const meanGapMs =
    (measureTimesMs[measureTimesMs.length - 1] - measureTimesMs[0]) /
    (measureTimesMs.length - 1);
  const meanGapPx = meanGapMs * pixelsPerMs;
  if (!(meanGapPx > 0)) return 1;
  let stride = 1;
  while (meanGapPx * stride < MIN_LABEL_GAP) stride *= 2;
  return stride;
}
