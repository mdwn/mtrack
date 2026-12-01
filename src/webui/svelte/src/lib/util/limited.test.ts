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
import { limited } from "./limited";

describe("limited", () => {
  it("runs no more than its limit at once, the rest in order", async () => {
    const run = limited(2);
    let active = 0;
    let most = 0;
    const order: number[] = [];
    const gates: (() => void)[] = [];
    const tasks = [0, 1, 2, 3].map((i) =>
      run(async () => {
        active++;
        most = Math.max(most, active);
        order.push(i);
        await new Promise<void>((resolve) => gates.push(resolve));
        active--;
        return i;
      }),
    );
    // Two start; the others wait.
    await Promise.resolve();
    expect(order).toEqual([0, 1]);
    while (gates.length) {
      gates.shift()!();
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    expect(await Promise.all(tasks)).toEqual([0, 1, 2, 3]);
    expect(order).toEqual([0, 1, 2, 3]);
    expect(most).toBe(2);
  });

  it("frees its place when a task fails", async () => {
    const run = limited(1);
    await expect(run(() => Promise.reject(new Error("no")))).rejects.toThrow(
      "no",
    );
    expect(await run(async () => "next")).toBe("next");
  });
});
