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
import { whileShown } from "./shown";

/** A window that takes the page events a test sends. */
function page() {
  const target = new EventTarget();
  const send = (type: string, persisted = false) => {
    const event = new Event(type) as Event & { persisted: boolean };
    event.persisted = persisted;
    target.dispatchEvent(event);
  };
  return { win: target as unknown as Window, send };
}

describe("whileShown", () => {
  it("ends on pagehide and starts again when the page comes back from the cache", () => {
    const { win, send } = page();
    const signals: AbortSignal[] = [];
    let hidden = 0;
    const close = whileShown(
      (signal) => signals.push(signal),
      () => hidden++,
      win,
    );
    expect(signals).toHaveLength(1);

    send("pagehide");
    expect(signals[0].aborted).toBe(true);
    expect(hidden).toBe(1);

    // A first show of a page not from the cache starts nothing more.
    send("pageshow", false);
    expect(signals).toHaveLength(1);

    send("pageshow", true);
    expect(signals).toHaveLength(2);
    expect(signals[1].aborted).toBe(false);

    close();
    expect(signals[1].aborted).toBe(true);
    // Closed for good: nothing starts again.
    send("pageshow", true);
    expect(signals).toHaveLength(2);
  });

  it("starts once for a pageshow while it is open", () => {
    const { win, send } = page();
    const signals: AbortSignal[] = [];
    whileShown((signal) => signals.push(signal), undefined, win);
    send("pageshow", true);
    expect(signals).toHaveLength(1);
  });
});
