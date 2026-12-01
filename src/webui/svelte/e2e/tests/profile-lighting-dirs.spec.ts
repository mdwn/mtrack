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
// A profile's empty lighting directory means the player's default, for
// whatever host the profile is for (#845). The panel used to ask for no
// directory, which the server reads as this host's: a profile for another
// host was offered this host's venues.

import { test, expect } from "@playwright/test";
import {
  LightingService,
  PlayerService,
} from "../../src/gen/player/v1/player_pb";
import { getConfigReply } from "../support/config-rpc";
import { venueListReply } from "../support/lighting-rpc";
import { mockRpc } from "../support/rpc";

test("a profile with no venues directory lists the default one's venues", async ({
  page,
}) => {
  // A profile for this host with lighting and no directories of its own.
  const yaml = `songs: songs
profiles:
  - hostname: test-host
    dmx:
      universes: []
      lighting:
        current_venue: test-venue
`;
  const rpc = await mockRpc(page);
  rpc.unary(
    PlayerService.method.getConfig,
    getConfigReply({ yaml, checksum: "one" }),
  );
  rpc.unary(
    LightingService.method.listVenues,
    venueListReply({ venues: {}, owners: {}, errors: [], versions: {} }),
  );
  await page.goto("/#/lighting/groups");
  await expect(page.getByTestId("lighting-ambient")).toBeVisible();

  await expect
    .poll(() => rpc.calls(LightingService.method.listVenues).length)
    .toBeGreaterThan(0);
  const dirs = rpc
    .calls(LightingService.method.listVenues)
    .map((call) => call.dir);
  expect(dirs).toContain("lighting/venues");
  expect(dirs).not.toContain(undefined);
});
