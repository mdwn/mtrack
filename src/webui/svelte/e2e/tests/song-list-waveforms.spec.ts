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
// The song list reads a song's waveform as its row comes into view, not
// every song's at once (#845): an uncached one decodes all of the song's
// audio on the player, which may be playing.

import { test, expect } from "@playwright/test";
import {
  ConfigService,
  PlayerService,
} from "../../src/gen/player/v1/player_pb";
import { SONGS } from "../mock-server/test-data";
import { waveformReply } from "../support/config-rpc";
import { listSongsReply } from "../support/library-rpc";
import { mockRpc } from "../support/rpc";

test("waveforms are read as their rows come into view", async ({ page }) => {
  await page.setViewportSize({ width: 1200, height: 700 });
  const template = SONGS.songs[0];
  const songs = Array.from({ length: 80 }, (_, i) => ({
    ...template,
    name: `Song ${String(i).padStart(2, "0")}`,
  }));
  const rpc = await mockRpc(page);
  rpc.unary(
    PlayerService.method.listSongs,
    listSongsReply({ ...SONGS, songs, failures: [] }),
  );
  rpc.unary(ConfigService.method.getSongWaveform, (request) =>
    waveformReply({
      song_name: request.name,
      tracks: [{ name: "t", peaks: [0.5, 0.5] }],
    }),
  );
  const asked = () =>
    rpc.calls(ConfigService.method.getSongWaveform).map((c) => c.name);

  await page.goto("/#/songs");
  await expect(page.getByText("Song 00")).toBeVisible();
  await expect.poll(() => asked().length).toBeGreaterThan(0);
  // The rows in view (and a little past), not the whole library.
  const first = asked().length;
  expect(first).toBeLessThan(songs.length);
  expect(asked()).not.toContain("Song 79");

  await page.getByText("Song 79").scrollIntoViewIfNeeded();
  await expect.poll(() => asked()).toContain("Song 79");
});
