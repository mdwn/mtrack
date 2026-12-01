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
// What an editor counts as saved (#845): only what a save sent. An edit
// made while a save is in flight stays, and stays unsaved; a section of the
// Config page with edits of its own is not read over by another section's
// save; and the browser's leave prompt asks about every section the in-app
// one does.

import { test, expect, type Page } from "@playwright/test";
import {
  ConfigService,
  PlayerService,
} from "../../src/gen/player/v1/player_pb";
import { CONFIG_STORE } from "../mock-server/test-data";
import { getConfigReply, savedReply } from "../support/config-rpc";
import { mockRpc, type RpcMock } from "../support/rpc";
import { PlaylistEditorPage } from "../pages/playlist-editor.page.js";
import { capturePlaylistPut } from "../support/playlists";

const CONFIG_YAML = `songs: songs
profiles:
  - hostname: test-host
    audio:
      device: default
samples: {}
metronome:
  enabled: true
  volume: 0.8
`;

async function openConfig(page: Page): Promise<RpcMock> {
  const rpc = await mockRpc(page);
  rpc.unary(
    PlayerService.method.getConfig,
    getConfigReply({ ...CONFIG_STORE, yaml: CONFIG_YAML }),
  );
  await page.goto("/#/config");
  await expect(page.locator(".metronome-defaults")).toBeVisible();
  return rpc;
}

/** Holds each call to `method` until `release` is called; `reached`
 *  resolves once one is held. */
async function hold(
  page: Page,
  method: string,
  service = "PlayerService",
): Promise<{ release: () => void; reached: Promise<void> }> {
  let release!: () => void;
  let arrived!: () => void;
  const gate = new Promise<void>((resolve) => (release = resolve));
  const reached = new Promise<void>((resolve) => (arrived = resolve));
  await page.route(`**/player.v1.${service}/${method}`, async (route) => {
    arrived();
    await gate;
    await route.fallback();
  });
  return { release, reached };
}

test("an edit made while a profile save is in flight stays, unsaved", async ({
  page,
}) => {
  const rpc = await openConfig(page);
  // The save answers with the config as it was sent.
  rpc.unary(
    PlayerService.method.updateProfile,
    savedReply({
      yaml: CONFIG_YAML.replace("test-host", "sent-host"),
      checksum: "after-save",
    }),
  );
  const held = await hold(page, "UpdateProfile");

  await page.locator(".profile-row", { hasText: "test-host" }).click();
  const hostname = page.locator("#profile-hostname");
  await hostname.fill("sent-host");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await held.reached;
  // Typed while the save is held.
  await hostname.fill("typed-during-save");
  held.release();

  await expect(page.locator(".save-msg")).toContainText("Saved");
  await expect(hostname).toHaveValue("typed-during-save");
  await expect(page.getByText("Unsaved")).toBeVisible();
});

test("a samples save does not read over unsaved metronome edits", async ({
  page,
}) => {
  const rpc = await openConfig(page);
  // Answered with the config as the server has it: volume 0.8.
  rpc.unary(
    ConfigService.method.updateSamples,
    savedReply({ yaml: CONFIG_YAML, checksum: "after-save" }),
  );
  const master = page
    .locator(".metronome-defaults .master-volume")
    .getByRole("textbox");
  await master.fill("0.5");
  await master.dispatchEvent("change");

  const voices = page.getByRole("spinbutton", { name: /Max Sample Voices/ });
  await voices.fill("8");
  await voices.dispatchEvent("change");
  await page.getByRole("button", { name: "Save Samples" }).click();
  await expect
    .poll(() => rpc.calls(ConfigService.method.updateSamples).length)
    .toBe(1);
  await expect(
    page.getByRole("button", { name: "Save Samples" }),
  ).toBeDisabled();

  await expect(master).toHaveValue("0.50");
  await expect(
    page.getByRole("button", { name: "Save Metronome" }),
  ).toBeEnabled();
});

test("leaving with only a metronome edit asks first", async ({ page }) => {
  await openConfig(page);
  const master = page
    .locator(".metronome-defaults .master-volume")
    .getByRole("textbox");
  await master.fill("0.5");
  await master.dispatchEvent("change");

  const asked = new Promise<string>((resolve) =>
    page.once("dialog", async (dialog) => {
      resolve(dialog.type());
      await dialog.dismiss();
    }),
  );
  await page.close({ runBeforeUnload: true });
  expect(await asked).toBe("beforeunload");
});

test("text typed while a song's config is saved stays, unsaved", async ({
  page,
}) => {
  const rpc = await mockRpc(page);
  rpc.unary(ConfigService.method.saveSongConfig, {});
  const held = await hold(page, "SaveSongConfig", "ConfigService");
  await page.goto("/#/songs/Test%20Song%20Alpha");
  await page.locator(".tab", { hasText: "Config" }).click();
  const editor = page.locator(".config-editor");
  const original = await editor.inputValue();

  await editor.fill(`${original}# sent\n`);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await held.reached;
  await editor.fill(`${original}# sent\n# typed during the save\n`);
  held.release();

  await expect
    .poll(() => rpc.calls(ConfigService.method.saveSongConfig).length)
    .toBe(1);
  expect(rpc.calls(ConfigService.method.saveSongConfig)[0].yaml).not.toContain(
    "typed during",
  );
  await expect(editor).toHaveValue(/typed during the save/);
  // Still unsaved: leaving asks first.
  const asked = new Promise<string>((resolve) =>
    page.once("dialog", async (dialog) => {
      resolve(dialog.type());
      await dialog.dismiss();
    }),
  );
  await page.close({ runBeforeUnload: true });
  expect(await asked).toBe("beforeunload");
});

test("a song taken out of a playlist while it is saved stays, unsaved", async ({
  page,
}) => {
  const playlists = new PlaylistEditorPage(page);
  await playlists.goto();
  const bodies = await capturePlaylistPut(page);
  const held = await hold(page, "SavePlaylist");
  await playlists.selectPlaylist("setlist");
  const add = () =>
    playlists
      .availableSongs()
      .first()
      .locator('.btn-icon[title="Add"]')
      .click();
  await add();
  const sentCount = await playlists.playlistSongs().count();
  await playlists.saveButton.click();
  await held.reached;
  // Taken out while the save is held.
  await playlists
    .playlistSongs()
    .first()
    .getByRole("button", { name: "Remove" })
    .click();
  held.release();

  await expect.poll(() => bodies.length).toBe(1);
  expect(bodies[0].songs).toHaveLength(sentCount);
  await expect(playlists.playlistSongs()).toHaveCount(sentCount - 1);
  await expect(playlists.saveButton).toBeEnabled();
});

test("a profile lighting edit made while Groups saves stays, unsaved", async ({
  page,
}) => {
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
    PlayerService.method.updateProfile,
    savedReply({ yaml, checksum: "two" }),
  );
  const held = await hold(page, "UpdateProfile");
  await page.goto("/#/lighting/groups");
  const show = page.locator("#lighting-ambient-show");
  await show.fill("lighting/sent.light");
  await show.press("Enter");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await held.reached;
  await show.fill("lighting/typed-during.light");
  await show.press("Enter");
  held.release();

  await expect
    .poll(() => rpc.calls(PlayerService.method.updateProfile).length)
    .toBe(1);
  await expect(show).toHaveValue("lighting/typed-during.light");
  await expect(
    page.getByRole("button", { name: "Save", exact: true }),
  ).toBeEnabled();
});

test("a profile save answered after another profile is opened keeps that one's edits", async ({
  page,
}) => {
  const yaml = `songs: songs
profiles:
  - hostname: first-host
    audio:
      device: default
  - hostname: second-host
    audio:
      device: default
samples: {}
`;
  const rpc = await mockRpc(page);
  rpc.unary(
    PlayerService.method.getConfig,
    getConfigReply({ ...CONFIG_STORE, yaml }),
  );
  rpc.unary(
    PlayerService.method.updateProfile,
    savedReply({
      yaml: yaml.replace("first-host", "first-saved"),
      checksum: "after-save",
    }),
  );
  const held = await hold(page, "UpdateProfile");
  await page.goto("/#/config");
  const hostname = page.locator("#profile-hostname");

  await page.locator(".profile-row", { hasText: "first-host" }).click();
  await hostname.fill("first-saved");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await held.reached;
  // The second profile, opened and edited while the first is saved.
  await page.getByRole("button", { name: "Back" }).click();
  const discard = page
    .locator('[role="dialog"]')
    .getByRole("button", { name: "Confirm" });
  if (await discard.isVisible()) await discard.click();
  await page.locator(".profile-row", { hasText: "second-host" }).click();
  await hostname.fill("second-edited");
  held.release();

  await expect
    .poll(() => rpc.calls(PlayerService.method.updateProfile).length)
    .toBe(1);
  await expect(hostname).toHaveValue("second-edited");
  await expect(page.getByText("Unsaved").first()).toBeVisible();
});
