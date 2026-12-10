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

// The dashboard's arrivals card and the line above every page: the player's
// sentences as GetDelivery gives them, and its buttons' calls.
import { test, expect } from "@playwright/test";
import { PlayerService } from "../../src/gen/player/v1/player_pb";
import { mockRpc } from "../support/rpc";

const ARRIVED =
  "v15 has arrived. From the hub · sent Tue 17:20 by Alex · changes Hold On and Neon.";
const RULE = "Nothing on this rig changes until someone takes it.";
const WAITING =
  "This rig takes v15 when Hold On ends. It keeps playing v14 until then.";

/** A rig on v14 to which v15 has arrived. */
function arrived() {
  return {
    format: 1,
    plays: 14n,
    arrived: { version: 15n, source: "the hub", whole: true },
    lines: [
      { part: "plays", text: "This rig plays v14.", actions: [] },
      {
        part: "arrival",
        text: ARRIVED,
        actions: [
          { kind: "take", label: "Take v15" },
          { kind: "not_now", label: "Not now" },
        ],
      },
      { part: "arrival", text: RULE, actions: [] },
    ],
  };
}

/** The same rig, the take waiting for Hold On to end. */
function waiting() {
  return {
    ...arrived(),
    waitsForSong: true,
    playing: "Hold On",
    lines: [
      { part: "plays", text: "This rig plays v14.", actions: [] },
      {
        part: "arrival",
        text: WAITING,
        actions: [{ kind: "cancel", label: "Cancel" }],
      },
    ],
  };
}

test("the card says what arrived, and Take asks the player to take it", async ({
  page,
}) => {
  const rpc = await mockRpc(page);
  let taken = false;
  rpc.unary(PlayerService.method.getDelivery, () =>
    taken ? waiting() : arrived(),
  );
  rpc.unary(PlayerService.method.take, () => {
    taken = true;
    return {
      waitsForSong: true,
      version: 15n,
      message: WAITING,
      delivery: waiting(),
    };
  });
  await page.goto("/");
  const card = page.getByRole("region", { name: "Arrivals" });
  await expect(card).toContainText("This rig plays v14.");
  await expect(card).toContainText(ARRIVED);
  await expect(card).toContainText(RULE);

  await card.getByRole("button", { name: "Take v15" }).click();
  expect(rpc.calls(PlayerService.method.take)).toHaveLength(1);
  await expect(
    card.locator(".delivery-card__line", { hasText: WAITING }),
  ).toBeVisible();
  await expect(card.getByRole("button", { name: "Cancel" })).toBeVisible();
});

test("Not now puts the arrival away and keeps what the rig plays", async ({
  page,
}) => {
  const rpc = await mockRpc(page);
  rpc.unary(PlayerService.method.getDelivery, arrived());
  await page.goto("/");
  const card = page.getByRole("region", { name: "Arrivals" });
  await card.getByRole("button", { name: "Not now" }).click();
  await expect(card).toContainText("This rig plays v14.");
  await expect(card).not.toContainText(ARRIVED);
  expect(rpc.calls(PlayerService.method.take)).toHaveLength(0);
  await expect
    .poll(() => rpc.calls(PlayerService.method.notNow).length)
    .toBe(1);
  expect(rpc.calls(PlayerService.method.notNow)[0]).toMatchObject({
    version: 15n,
  });
});

test("the line above another page says what arrived and leads to the card", async ({
  page,
}) => {
  const rpc = await mockRpc(page);
  rpc.unary(PlayerService.method.getDelivery, arrived());
  await page.goto("/#/songs");
  const line = page.locator(".arrivals-line");
  await expect(line).toHaveText(ARRIVED);
  await line.getByRole("link").click();
  await expect(page.getByRole("region", { name: "Arrivals" })).toBeVisible();
});

test("a player that says nothing of deliveries shows no card", async ({
  page,
}) => {
  await page.goto("/");
  await expect(page.locator(".card").first()).toBeVisible();
  await expect(page.getByRole("region", { name: "Arrivals" })).toHaveCount(0);
  await expect(page.locator(".arrivals-line")).toHaveCount(0);
});
