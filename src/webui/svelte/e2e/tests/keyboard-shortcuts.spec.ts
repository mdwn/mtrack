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

import { test, expect, type Page } from "@playwright/test";
import { stubPlayerService } from "../support/grpc";

test.describe("Keyboard Shortcuts", () => {
  test.beforeEach(async ({ page }) => {
    await page.goto("/#/");
    // Wait for the Watch stream to deliver playback state
    await expect(page.locator(".playback-card__title")).toContainText(
      "Test Song Alpha",
    );
  });

  test("space bar triggers play via gRPC", async ({ page }) => {
    await stubPlayerService(page);

    const requestPromise = page.waitForRequest(
      (req) =>
        req.url().includes("player.v1.PlayerService") &&
        // The stage stream is open on the page; a call is the other.
        !req.url().endsWith("/WatchStage"),
    );
    await page.keyboard.press("Space");
    await requestPromise;
  });

  test("right arrow triggers next via gRPC", async ({ page }) => {
    await stubPlayerService(page);

    const requestPromise = page.waitForRequest((req) =>
      req.url().includes("Next"),
    );
    await page.keyboard.press("ArrowRight");
    await requestPromise;
  });

  test("left arrow triggers previous via gRPC", async ({ page }) => {
    await stubPlayerService(page);

    const requestPromise = page.waitForRequest((req) =>
      req.url().includes("Previous"),
    );
    await page.keyboard.press("ArrowLeft");
    await requestPromise;
  });

  // A shortcut that wrongly fired would send its call at once, from the key
  // press: so absence is read after a press that must send one (Next), whose
  // request then follows any the first press made.
  async function pressNext(page: Page) {
    const next = page.waitForRequest((req) => req.url().endsWith("/Next"));
    await page.keyboard.press("ArrowRight");
    await next;
  }

  const TRANSPORT = ["Play", "Pause", "Stop", "Next", "Previous"];

  test("space bar does not trigger when typing in input", async ({ page }) => {
    const calls: string[] = [];
    await stubPlayerService(page, { onCall: (method) => calls.push(method) });

    // A text field on the dashboard itself, where the shortcuts are live.
    await page.evaluate(() => {
      const input = document.createElement("input");
      input.id = "typing";
      document.body.appendChild(input);
      input.focus();
    });
    await page.keyboard.press("Space");
    await page.locator("#typing").blur();

    await pressNext(page);
    expect(calls.filter((m) => TRANSPORT.includes(m))).toEqual(["Next"]);
  });

  test("Ctrl+S prevents the browser's save on the config page", async ({
    page,
  }) => {
    await page.goto("/#/config");
    await expect(
      page.getByRole("heading", { name: "Hardware Profiles" }),
    ).toBeVisible();

    // Registered after the page's own handler, so it sees what that did.
    await page.evaluate(() => {
      window.addEventListener("keydown", (e) => {
        if (e.ctrlKey && e.key === "s") {
          (window as unknown as { savePrevented: boolean }).savePrevented =
            e.defaultPrevented;
        }
      });
    });
    await page.keyboard.press("Control+s");
    expect(
      await page.evaluate(
        () => (window as unknown as { savePrevented?: boolean }).savePrevented,
      ),
    ).toBe(true);
  });

  test("shortcuts do not trigger on non-dashboard pages", async ({ page }) => {
    const calls: string[] = [];
    await stubPlayerService(page, { onCall: (method) => calls.push(method) });

    await page.goto("/#/config");
    await expect(
      page.getByRole("heading", { name: "Hardware Profiles" }),
    ).toBeVisible();
    await page.keyboard.press("Space");
    await page.keyboard.press("ArrowLeft");

    await page.goto("/#/");
    await expect(page.locator(".playback-card__title")).toContainText(
      "Test Song Alpha",
    );
    await pressNext(page);
    expect(calls.filter((m) => TRANSPORT.includes(m))).toEqual(["Next"]);
  });
});
