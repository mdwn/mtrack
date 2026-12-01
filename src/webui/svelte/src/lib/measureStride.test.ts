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
import { measureStride } from "./measureStride";

describe("measureStride", () => {
  const bars = (n: number, ms: number) =>
    Array.from({ length: n }, (_, i) => i * ms);

  it("labels every measure when measures are 32 px or wider", () => {
    expect(measureStride(bars(8, 2000), 0.016)).toBe(1);
  });

  it("doubles until labels are 32 px apart", () => {
    // 2000 ms at 0.005 px/ms is 10 px a measure: 4 measures make 40 px.
    expect(measureStride(bars(8, 2000), 0.005)).toBe(4);
  });

  it("is 1 with fewer than two measures or nothing to measure", () => {
    expect(measureStride([], 1)).toBe(1);
    expect(measureStride([0], 1)).toBe(1);
    expect(measureStride(bars(4, 2000), 0)).toBe(1);
    expect(measureStride([5, 5, 5], 1)).toBe(1);
  });
});
