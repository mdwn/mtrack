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

import { test, expect } from "@playwright/test";
import { stubPlayerService } from "../support/grpc";
import { sendWatch } from "../support/watch";
import { PLAYBACK_STATE } from "../mock-server/test-data";

let testCounter = 0;

test.describe("Playback State Transitions", () => {
  let wsId: string;

  test.beforeEach(async ({ page }) => {
    // Generate a unique wsId for this test to isolate Watch messages.
    // The worker index keeps ids unique across parallel workers, whose
    // per-worker counters can otherwise collide within the same millisecond.
    wsId = `playback-${test.info().parallelIndex}-${++testCounter}-${Date.now()}`;

    // Intercept gRPC calls so play/stop don't fail
    await stubPlayerService(page, { reply: "framed" });

    await page.goto(`/?wsId=${wsId}#/`);
    await expect(page.locator(".playback-card__title")).toContainText(
      "Test Song Alpha",
    );
  });

  test("initial state shows stopped", async ({ page }) => {
    await expect(page.locator(".playback-card__state")).toContainText(
      /stopped/i,
    );
    await expect(page.getByRole("button", { name: "Play" })).toBeVisible();
  });

  test("play button becomes pause when playing", async ({ page }) => {
    // Click play
    await page.getByRole("button", { name: "Play" }).click();

    // Simulate server responding with playing state
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 1000,
      song_name: "Test Song Alpha",
      song_duration_ms: 180000,
      playlist_name: "setlist",
      playlist_position: 0,
      playlist_at_first: true,
      playlist_at_last: false,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [
        { name: "kick", output_channels: [0, 1] },
        { name: "snare", output_channels: [2, 3] },
        { name: "bass", output_channels: [4, 5] },
      ],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    // Status should change to playing
    await expect(page.locator(".playback-card__state")).toContainText(
      /playing/i,
    );
    // Play button should become Pause; the dedicated Stop button becomes enabled.
    const pause = page
      .locator(".playback-card__body")
      .getByRole("button", { name: "Pause" });
    await expect(pause).toBeVisible();
    const request = page.waitForRequest((req) => req.url().endsWith("/Pause"));
    await pause.click();
    await request;
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: false,
      is_paused: true,
      pending_start_ms: 1000,
      elapsed_ms: 1000,
    });
    await expect(page.locator(".playback-card__state")).toContainText(
      /paused/i,
    );
    await expect(page.getByRole("button", { name: "Stop" })).toBeEnabled();
  });

  test("progress bar updates during playback", async ({ page }) => {
    // Send playing state at 50% progress
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 90000,
      song_name: "Test Song Alpha",
      song_duration_ms: 180000,
      playlist_name: "setlist",
      playlist_position: 0,
      playlist_at_first: true,
      playlist_at_last: false,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    // Progress bar should reflect ~50%. The bar is there before the state
    // sent lands (at 0), so its value is waited for, not read once.
    const progressBar = page.locator(".scrub");
    await expect
      .poll(async () => Number(await progressBar.getAttribute("aria-valuenow")))
      .toBeGreaterThan(40);
    expect(
      Number(await progressBar.getAttribute("aria-valuenow")),
    ).toBeLessThan(60);
  });

  test("next song changes current song", async ({ page }) => {
    // Verify Next button is enabled before clicking
    await expect(page.getByRole("button", { name: "Next" })).toBeEnabled();
    await page.getByRole("button", { name: "Next" }).click();

    // Wait for the gRPC call to finish (Play button re-enables after loading)
    await expect(page.getByRole("button", { name: "Play" })).toBeEnabled();

    // Simulate server advancing to next song
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: false,
      elapsed_ms: 0,
      song_name: "Test Song Beta",
      song_duration_ms: 240000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [
        { name: "guitar", output_channels: [0, 1] },
        { name: "vocals", output_channels: [2, 3] },
      ],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    await expect(page.locator(".playback-card__title")).toContainText(
      "Test Song Beta",
    );
  });

  test("stop returns to stopped state", async ({ page }) => {
    // First put into playing state
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 5000,
      song_name: "Test Song Alpha",
      song_duration_ms: 180000,
      playlist_name: "setlist",
      playlist_position: 0,
      playlist_at_first: true,
      playlist_at_last: false,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();
    await page.getByRole("button", { name: "Stop" }).click();

    // Simulate server stopping
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: false,
      elapsed_ms: 0,
      song_name: "Test Song Alpha",
      song_duration_ms: 180000,
      playlist_name: "setlist",
      playlist_position: 0,
      playlist_at_first: true,
      playlist_at_last: false,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    await expect(page.locator(".playback-card__state")).toContainText(
      /stopped/i,
    );
    await expect(page.getByRole("button", { name: "Play" })).toBeVisible();
  });

  test("playing state updates page title with song name", async ({ page }) => {
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 1000,
      song_name: "Test Song Alpha",
      song_duration_ms: 180000,
      playlist_name: "setlist",
      playlist_position: 0,
      playlist_at_first: true,
      playlist_at_last: false,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    // Title should show the play symbol and song name
    await expect(page).toHaveTitle(/▶.*Test Song Alpha/, { timeout: 5000 });
  });

  test("playlist position highlights correct song", async ({ page }) => {
    // Move to second song
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: false,
      elapsed_ms: 0,
      song_name: "Test Song Beta",
      song_duration_ms: 240000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    const currentSong = page.locator(".playlist-card__row--active");
    await expect(currentSong).toContainText("Test Song Beta");
  });

  test("section chips appear when playing song with sections", async ({
    page,
  }) => {
    // Send playing state with available_sections.
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 1000,
      song_name: "Test Song Beta",
      song_duration_ms: 240000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
      available_sections: [
        { name: "verse", start_measure: 1, end_measure: 4 },
        { name: "chorus", start_measure: 5, end_measure: 8 },
      ],
      active_section: null,
    });

    // Section chips render inline directly on the playback card — no menu.
    await expect(
      page.locator(".section-chip", { hasText: "verse" }),
    ).toBeVisible();
    await expect(
      page.locator(".section-chip", { hasText: "chorus" }),
    ).toBeVisible();
  });

  test("section loop buttons disabled when not playing", async ({ page }) => {
    // Stopped state with sections — seek chips stay enabled (they set the
    // pending start position) but loop buttons are disabled.
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: false,
      elapsed_ms: 0,
      song_name: "Test Song Beta",
      song_duration_ms: 240000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
      available_sections: [{ name: "verse", start_measure: 1, end_measure: 4 }],
      active_section: null,
    });

    const chip = page.locator(".section-chip", { hasText: "verse" });
    await expect(chip).toBeVisible();
    await expect(chip).toBeEnabled();
    await expect(page.locator(".section-chip-loop")).toBeDisabled();
  });

  test("active section chip shows name and is the only active chip", async ({
    page,
  }) => {
    // Send playing state with an active section loop.
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 3000,
      song_name: "Test Song Beta",
      song_duration_ms: 240000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
      available_sections: [
        { name: "verse", start_measure: 1, end_measure: 4 },
        { name: "chorus", start_measure: 5, end_measure: 8 },
      ],
      active_section: { name: "verse", start_ms: 0, end_ms: 8000 },
    });

    const activeChip = page.locator(".section-chip.badge--active");
    await expect(activeChip).toBeVisible();
    await expect(activeChip).toContainText("verse");
    // Clicking the active chip stops the section loop.
    await expect(activeChip).toHaveAttribute("title", /stop loop/i);
  });

  test("section chips hidden when no sections available", async ({ page }) => {
    // Playing but no sections.
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 1000,
      song_name: "Test Song Alpha",
      song_duration_ms: 180000,
      playlist_name: "setlist",
      playlist_position: 0,
      playlist_at_first: true,
      playlist_at_last: false,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
      available_sections: [],
      active_section: null,
    });

    await expect(page.locator(".section-chip")).toHaveCount(0);
  });

  test("section regions render on progress bar with beat grid", async ({
    page,
  }) => {
    // Send playing state with sections AND a beat grid so regions can be computed.
    // 8 measures at 120bpm, 4 beats per measure = 32 beats over 16 seconds.
    const beats: number[] = [];
    for (let i = 0; i < 32; i++) {
      beats.push(i * 0.5); // 120bpm = 0.5s per beat
    }
    const measure_starts = [0, 4, 8, 12, 16, 20, 24, 28]; // every 4 beats

    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 1000,
      song_name: "Test Song Beta",
      song_duration_ms: 16000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
      beat_grid: { beats, measure_starts },
      available_sections: [
        { name: "verse", start_measure: 1, end_measure: 4 },
        { name: "chorus", start_measure: 5, end_measure: 8 },
      ],
      active_section: null,
    });

    // Two section regions should appear inside the progress bar.
    const regions = page.locator(".scrub__region");
    await expect(regions).toHaveCount(2);

    // Verify they have title attributes for tooltip.
    await expect(regions.nth(0)).toHaveAttribute("title", "verse");
    await expect(regions.nth(1)).toHaveAttribute("title", "chorus");
  });

  test("section regions not rendered without beat grid", async ({ page }) => {
    // Sections present but no beat grid — regions should not render.
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 1000,
      song_name: "Test Song Beta",
      song_duration_ms: 240000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
      beat_grid: null,
      available_sections: [{ name: "verse", start_measure: 1, end_measure: 4 }],
      active_section: null,
    });

    await expect(page.locator(".scrub__region")).toHaveCount(0);
  });

  test("active section region gets highlighted class", async ({ page }) => {
    const beats: number[] = [];
    for (let i = 0; i < 32; i++) {
      beats.push(i * 0.5);
    }
    const measure_starts = [0, 4, 8, 12, 16, 20, 24, 28];

    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 3000,
      song_name: "Test Song Beta",
      song_duration_ms: 16000,
      playlist_name: "setlist",
      playlist_position: 1,
      playlist_at_first: false,
      playlist_at_last: true,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
      beat_grid: { beats, measure_starts },
      available_sections: [
        { name: "verse", start_measure: 1, end_measure: 4 },
        { name: "chorus", start_measure: 5, end_measure: 8 },
      ],
      active_section: { name: "verse", start_ms: 0, end_ms: 8000 },
    });

    // The active section should have the highlight class.
    const activeRegions = page.locator(".scrub__region--active");
    await expect(activeRegions).toHaveCount(1);
    await expect(activeRegions).toHaveAttribute("title", "verse");

    // The other section should not have the active class.
    const allRegions = page.locator(".scrub__region");
    await expect(allRegions).toHaveCount(2);
  });

  test("elapsed time updates in progress display", async ({ page }) => {
    await sendWatch(page, wsId, {
      ...PLAYBACK_STATE,
      is_playing: true,
      elapsed_ms: 65000,
      song_name: "Test Song Alpha",
      song_duration_ms: 180000,
      playlist_name: "setlist",
      playlist_position: 0,
      playlist_at_first: true,
      playlist_at_last: false,
      playlist_songs: ["Test Song Alpha", "Test Song Beta"],
      tracks: [],
      available_playlists: ["all_songs", "setlist"],
      persisted_playlist_name: "setlist",
      locked: false,
    });

    // Should show elapsed time (1:05) in the first time readout (elapsed).
    await expect(page.locator(".playback-card__time").first()).toContainText(
      "1:05",
    );
  });
});
