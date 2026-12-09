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
import { describe, expect, it } from "vitest";
import { create } from "@bufbuild/protobuf";
import {
  DeliveryArrivedSchema,
  DeliveryLineSchema,
  DeliverySchema,
} from "../gen/player/v1/player_pb";
import { arrivalLine, visibleLines } from "./deliveryLines";

function delivery(waits = false) {
  return create(DeliverySchema, {
    plays: 14n,
    waitsForSong: waits,
    arrived: create(DeliveryArrivedSchema, { version: 15n, whole: true }),
    lines: [
      create(DeliveryLineSchema, {
        part: "plays",
        text: "This rig plays v14.",
      }),
      create(DeliveryLineSchema, {
        part: "arrival",
        text: "v15 has arrived. From the hub.",
      }),
      create(DeliveryLineSchema, {
        part: "arrival",
        text: "Nothing on this rig changes until someone takes it.",
      }),
    ],
  });
}

describe("the delivery's lines", () => {
  it("are all shown until Not now", () => {
    expect(visibleLines(delivery(), null)).toHaveLength(3);
    expect(arrivalLine(delivery(), null)).toBe(
      "v15 has arrived. From the hub.",
    );
  });

  it("put the arrival away on Not now for that version only", () => {
    expect(visibleLines(delivery(), 15n).map((l) => l.text)).toEqual([
      "This rig plays v14.",
    ]);
    expect(arrivalLine(delivery(), 15n)).toBeNull();
    expect(visibleLines(delivery(), 14n)).toHaveLength(3);
  });

  it("keep a take that waits in sight whatever Not now said", () => {
    expect(visibleLines(delivery(true), 15n)).toHaveLength(3);
  });

  it("are none before the first read", () => {
    expect(visibleLines(null, null)).toEqual([]);
    expect(arrivalLine(null, null)).toBeNull();
  });
});
