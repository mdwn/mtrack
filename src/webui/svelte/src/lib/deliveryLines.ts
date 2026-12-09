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
// Which of the delivery's lines the page shows: apart from the calls, so
// it is tested without a page.
import type { Delivery, DeliveryLine } from "../gen/player/v1/player_pb";

/** The lines to show: all of them, but for the arrival's while Not now
 *  holds for the version that has arrived. */
export function visibleLines(
  shown: Delivery | null,
  notNow: bigint | null,
): DeliveryLine[] {
  if (!shown) return [];
  const putAway =
    notNow !== null && shown.arrived?.version === notNow && !shown.waitsForSong;
  return shown.lines.filter((line) => !(putAway && line.part === "arrival"));
}

/** The one line the page's top strip says: the arrival's first, while
 *  there is one to show. */
export function arrivalLine(
  shown: Delivery | null,
  notNow: bigint | null,
): string | null {
  const line = visibleLines(shown, notNow).find((l) => l.part === "arrival");
  return line ? line.text : null;
}
