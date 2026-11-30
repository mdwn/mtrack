<!-- *     * Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
     *
     * This program is free software: you can redistribute it and/or modify it under
     * the terms of the GNU General Public License as published by the Free Software
     * Foundation, version 3.
     *
     * This program is distributed in the hope that it will be useful, but WITHOUT
     * ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
     * FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
     *
     * You should have received a copy of the GNU General Public License along with
     * this program. If not, see <https://www.gnu.org/licenses/>.
     *
     * -->
<script lang="ts">
  import type { AmbientMode } from "../../gen/rules/mtrack_rules";
  import { Code, ConnectError } from "@connectrpc/connect";
  import { playbackStore } from "../../lib/ws/stores";
  import { playerClient } from "../../lib/grpc/client";
  import { sectionColor } from "../../lib/sectionColors";
  import { rules } from "../../lib/rules";
  import BeatIndicator from "./BeatIndicator.svelte";
  import { formatFadeLength } from "../../lib/util/format";
  import { describeNext, loopEndFade } from "../../lib/nextUp";
  import { t } from "svelte-i18n";
  import { get } from "svelte/store";

  let errorMsg = $state("");
  let errorTimer: ReturnType<typeof setTimeout> | null = null;
  let loading = $state(false);

  function showError(msg: string) {
    errorMsg = msg;
    if (errorTimer) clearTimeout(errorTimer);
    errorTimer = setTimeout(() => (errorMsg = ""), 8000);
  }

  function dismissError() {
    if (errorTimer) clearTimeout(errorTimer);
    errorMsg = "";
  }

  async function play() {
    loading = true;
    try {
      await playerClient.play({});
    } catch (e) {
      console.error("play failed:", e);
      showError(get(t)("playback.error.play"));
    } finally {
      loading = false;
    }
  }

  async function pauseOrStop(action: "pause" | "stop") {
    loading = true;
    try {
      if (action === "pause") await playerClient.pause({});
      else await playerClient.stop({});
    } catch (e) {
      console.error(action + " failed:", e);
      showError(get(t)("playback.error." + action));
    } finally {
      loading = false;
    }
  }

  async function next() {
    loading = true;
    try {
      await playerClient.next({});
    } catch (e) {
      if (e instanceof ConnectError && e.code === Code.OutOfRange) {
        // Already at end — silent.
      } else {
        console.error("next failed:", e);
        showError(get(t)("playback.error.next"));
      }
    } finally {
      loading = false;
    }
  }

  async function previous() {
    loading = true;
    try {
      await playerClient.previous({});
    } catch (e) {
      if (e instanceof ConnectError && e.code === Code.OutOfRange) {
        // Already at start — silent.
      } else {
        console.error("previous failed:", e);
        showError(get(t)("playback.error.prev"));
      }
    } finally {
      loading = false;
    }
  }

  // Ambient mode is a show control, like transport: open while locked.
  /** Ambient light's modes, from the player's own list. */
  const ambientModes = rules.ambient_modes();

  async function setAmbientMode(mode: AmbientMode) {
    try {
      await playerClient.setAmbientMode({ mode });
    } catch (e) {
      console.error("set ambient mode failed:", e);
      showError(get(t)("playback.error.ambientMode"));
    }
  }

  async function loopSection(name: string) {
    try {
      await playerClient.loopSection({ sectionName: name });
    } catch (e) {
      console.error("loop section failed:", e);
      showError(get(t)("playback.error.loopSection"));
    }
  }

  async function seekToMs(ms: number) {
    const duration = $playbackStore.song_duration_ms;
    if (duration <= 0) return;
    const clamped = Math.max(0, Math.min(ms, duration));
    try {
      await playerClient.seek({
        position: {
          seconds: BigInt(Math.floor(clamped / 1000)),
          nanos: Math.round((clamped % 1000) * 1e6),
        },
      });
    } catch (e) {
      console.error("seek failed:", e);
      showError(get(t)("playback.error.seek"));
    }
  }

  async function seekToSection(name: string) {
    try {
      await playerClient.seekToSection({ sectionName: name });
    } catch (e) {
      console.error("seek to section failed:", e);
      showError(get(t)("playback.error.seek"));
    }
  }

  function onScrubClick(e: MouseEvent) {
    if ($playbackStore.song_duration_ms <= 0) return;
    const rect = (e.currentTarget as HTMLElement).getBoundingClientRect();
    if (rect.width <= 0) return;
    const frac = (e.clientX - rect.left) / rect.width;
    seekToMs(frac * $playbackStore.song_duration_ms);
  }

  function onScrubKeydown(e: KeyboardEvent) {
    if ($playbackStore.song_duration_ms <= 0) return;
    if (e.code !== "ArrowLeft" && e.code !== "ArrowRight") return;
    e.preventDefault();
    // Keep the global next/prev shortcuts from also firing.
    e.stopPropagation();
    const base = $playbackStore.is_playing
      ? $playbackStore.elapsed_ms
      : ($playbackStore.pending_start_ms ?? $playbackStore.elapsed_ms);
    seekToMs(base + (e.code === "ArrowLeft" ? -5000 : 5000));
  }

  // A pilot hint is surfaced from shortly before its audio/anchor until it
  // has passed. Hints whose display windows touch (a label followed by its
  // countdown) form a group that stays visible together, with only the live
  // one highlighted, so a tight sequence doesn't overwrite its predecessors.
  const HINT_LEAD_MS = 5000;
  // Label-only hints have no audio window; highlight them briefly at their
  // anchor instead.
  const HINT_LABEL_LIVE_MS = 1000;
  let visibleHints = $derived.by(() => {
    const hints = $playbackStore.pilot_hints;
    if (hints.length === 0) return [];
    const elapsed = $playbackStore.elapsed_ms;
    const windows = [...hints]
      .sort((a, b) => a.at_ms - b.at_ms)
      .map((hint) => {
        const liveFrom = hint.has_audio
          ? Math.min(hint.start_ms, hint.at_ms)
          : hint.at_ms;
        const liveTo = hint.has_audio
          ? Math.max(hint.end_ms, hint.at_ms)
          : hint.at_ms + HINT_LABEL_LIVE_MS;
        return {
          hint,
          liveFrom,
          liveTo,
          visibleFrom: Math.min(liveFrom, hint.at_ms - HINT_LEAD_MS),
        };
      });
    // Hand the highlight off as soon as the next hint goes live.
    for (let i = 0; i < windows.length - 1; i++) {
      windows[i].liveTo = Math.min(
        windows[i].liveTo,
        Math.max(windows[i + 1].liveFrom, windows[i].liveFrom),
      );
    }
    // Chain overlapping display windows into groups; a group is visible from
    // its first lead-in until its last live window ends.
    const groups = [];
    for (const w of windows) {
      const group = groups[groups.length - 1];
      if (group && w.visibleFrom <= group.to) {
        group.members.push(w);
        group.to = Math.max(group.to, w.liveTo);
      } else {
        groups.push({ from: w.visibleFrom, to: w.liveTo, members: [w] });
      }
    }
    const active = groups.find((g) => elapsed >= g.from && elapsed <= g.to);
    if (!active) return [];
    return active.members.map((w) => ({
      ...w.hint,
      live: elapsed >= w.liveFrom && elapsed <= w.liveTo,
    }));
  });

  /** What comes after this song and how it will arrive. */
  let nextUp = $derived(describeNext($playbackStore.next, $t));

  /** Ambient light as the status read it; `null` without a DMX engine or
   * when the read did not answer. */
  let ambient = $derived(
    $playbackStore.ambient && "state" in $playbackStore.ambient
      ? $playbackStore.ambient
      : null,
  );

  /** Whether the status's read of ambient light did not answer. */
  let ambientUnread = $derived(!!$playbackStore.ambient && ambient === null);

  /** Whole seconds until an auto-play song starts, rounded up. */
  let autoPlaySeconds = $derived(
    Math.ceil(($playbackStore.auto_play?.starts_in_ms ?? 0) / 1000),
  );

  /** Whole seconds until an ending song's fade is over, rounded up. */
  let endingSeconds = $derived(
    Math.ceil(($playbackStore.ending?.remaining_ms ?? 0) / 1000),
  );

  let pendingStartPct = $derived(
    !$playbackStore.is_playing &&
      $playbackStore.pending_start_ms != null &&
      $playbackStore.song_duration_ms > 0
      ? ($playbackStore.pending_start_ms / $playbackStore.song_duration_ms) *
          100
      : null,
  );

  /** The active section's display color, matching its timeline slot. */
  let activeSectionColor = $derived.by(() => {
    const active = $playbackStore.active_section;
    if (!active) return undefined;
    const index = $playbackStore.available_sections.findIndex(
      (s) => s.name === active.name,
    );
    if (index < 0) return undefined;
    return sectionColor(
      $playbackStore.available_sections[index].color ?? undefined,
      index,
    );
  });

  async function stopSectionLoop() {
    try {
      await playerClient.stopSectionLoop({});
    } catch (e) {
      console.error("stop section loop failed:", e);
      showError(get(t)("playback.error.stopSectionLoop"));
    }
  }

  function handleKeydown(e: KeyboardEvent) {
    if (
      window.location.hash !== "#/" &&
      window.location.hash !== "" &&
      window.location.hash !== "#"
    )
      return;
    const tag = (e.target as HTMLElement)?.tagName;
    if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;

    switch (e.code) {
      case "Space":
        e.preventDefault();
        if (e.repeat || loading) return;
        if ($playbackStore.is_playing) pauseOrStop("pause");
        else play();
        break;
      case "ArrowRight":
        e.preventDefault();
        next();
        break;
      case "ArrowLeft":
        e.preventDefault();
        previous();
        break;
    }
  }

  // A looping song playing with a fade out ends over it on Next at the
  // last entry or Previous at the first, so those stay pressable there;
  // without one the press would only cut it, and they stay off (#579).
  let loopEnd = $derived(
    $playbackStore.is_playing ? loopEndFade($playbackStore.next) : null,
  );
  // Whether Previous and Next have an entry to move to, as the player says.
  let ends = $derived({
    atFirst: $playbackStore.playlist_at_first,
    atLast: $playbackStore.playlist_at_last,
  });
  let atFirst = $derived(ends.atFirst);
  let atLast = $derived(ends.atLast);
  let canPrev = $derived(
    $playbackStore.playlist_songs.length > 0 && (!atFirst || !!loopEnd),
  );
  let canNext = $derived(
    $playbackStore.playlist_songs.length > 0 && (!atLast || !!loopEnd),
  );

  let progressPct = $derived(
    $playbackStore.song_duration_ms > 0
      ? ($playbackStore.elapsed_ms / $playbackStore.song_duration_ms) * 100
      : 0,
  );

  let sectionRegions = $derived.by(() => {
    const grid = $playbackStore.beat_grid;
    const dur = $playbackStore.song_duration_ms;
    const sections = $playbackStore.available_sections;
    const active = $playbackStore.active_section;
    if (!grid || dur <= 0 || sections.length === 0) return [];

    return sections.map((s, i) => {
      // `end_measure` is exclusive (config::Section) — adding one drew every
      // region a measure too long. The beat offsets are what make a boundary
      // beat-precise; ignoring them put the region up to half a measure away
      // from where the active-section highlight actually flips.
      // A boundary the grid does not hold (the song's end, one measure past
      // the last) sits at the end of the strip.
      const ms = (measure: number, beat: number) =>
        (rules.grid_query(grid, { measure, beat })?.secs ?? dur / 1000) * 1000;
      const startPct = (ms(s.start_measure, s.start_beat ?? 1) / dur) * 100;
      const endPct = (ms(s.end_measure, s.end_beat ?? 1) / dur) * 100;
      const isActive = active?.name === s.name;
      // The editor's colour for it: its own, or the palette's.
      const color = sectionColor(s.color ?? undefined, i);
      return {
        name: s.name,
        startPct,
        widthPct: endPct - startPct,
        color,
        isActive,
      };
    });
  });

  /** The measure and whole beat at the playhead, from the player's grid;
   * nothing during the count-in (measure 0), which no position names. */
  let currentBeatInfo = $derived.by(() => {
    const grid = $playbackStore.beat_grid;
    if (!grid) return null;
    const at = rules.grid_query(grid, {
      secs: $playbackStore.elapsed_ms / 1000,
    });
    return at && at.measure > 0
      ? { measure: at.measure, beat: Math.floor(at.beat) }
      : null;
  });
</script>

<svelte:window onkeydown={handleKeydown} />

<section
  class="card card--hero playback-card"
  aria-label={$t("playback.title")}
>
  <div class="playback-card__corner" aria-hidden="true">
    <span class="pixeq__cell pixeq__cell--cyan"></span>
    <span class="pixeq__cell"></span>
    <span class="pixeq__cell pixeq__cell--pink"></span>
    <span class="pixeq__cell pixeq__cell--cyan"></span>
    <span class="pixeq__cell pixeq__cell--pink"></span>
    <span class="pixeq__cell"></span>
    <span class="pixeq__cell"></span>
    <span class="pixeq__cell pixeq__cell--cyan"></span>
    <span class="pixeq__cell pixeq__cell--pink"></span>
    <span class="pixeq__cell"></span>
    <span class="pixeq__cell pixeq__cell--cyan"></span>
    <span class="pixeq__cell"></span>
  </div>

  <div class="playback-card__body">
    <div
      class="overline playback-card__state"
      class:playback-card__state--playing={$playbackStore.is_playing}
    >
      <span class="playback-card__dot" aria-hidden="true">
        {#if $playbackStore.is_playing}●{:else}■{/if}
      </span>
      {#if $playbackStore.is_playing}
        {$t("playback.playing")}
      {:else if $playbackStore.is_paused}
        {$t("playback.paused")}
      {:else}
        {$t("playback.stopped")}
      {/if}
      {#if $playbackStore.looping}
        <span class="badge badge--ctrl">LOOP</span>
      {/if}
      {#if ambientUnread}
        <span class="badge" data-testid="ambient-badge">
          {$t("playback.ambientUnread")}
        </span>
      {/if}
      {#if ambient && ambient.state !== "off"}
        <span
          class="badge"
          data-testid="ambient-badge"
          title={ambient.show ?? ""}
        >
          {ambient.state === "playing"
            ? $t("playback.ambientPlaying")
            : ambient.state === "pending"
              ? $t("playback.ambientPending")
              : $t(
                  "playback.ambientUnavailable",
                )}{#if ambient.source && ambient.state !== "unavailable"}<span
              class="playback-card__ambient-source"
              data-testid="ambient-source"
            >
              {` · ${$t(`playback.ambientSource.${ambient.source}`)}`}
            </span>{/if}
        </span>
      {/if}
      {#if ambient}
        <div
          class="playback-card__ambient-mode"
          role="group"
          aria-label={$t("playback.ambientMode")}
          title={$t("playback.ambientModeHint")}
          data-testid="ambient-mode"
        >
          {#each ambientModes as mode (mode)}
            <button
              type="button"
              class="playback-card__ambient-btn"
              class:active={ambient.mode === mode}
              aria-pressed={ambient.mode === mode}
              data-testid={`ambient-mode-${mode}`}
              onclick={() => setAmbientMode(mode)}
            >
              {$t(`playback.ambientModes.${mode}`)}
            </button>
          {/each}
        </div>
      {/if}
    </div>

    {#if !$playbackStore.is_playing && $playbackStore.auto_play}
      <div
        class="playback-card__auto-play"
        role="status"
        data-testid="auto-play-countdown"
      >
        {#if autoPlaySeconds > 0}
          {$t("playback.autoPlayStarting", {
            values: {
              song: $playbackStore.auto_play.song,
              seconds: autoPlaySeconds,
            },
          })}
        {:else}
          {$t("playback.autoPlayStartingNow", {
            values: { song: $playbackStore.auto_play.song },
          })}
        {/if}
        <span class="playback-card__auto-play-hint">
          {$t("playback.autoPlayCancelHint")}
        </span>
      </div>
    {/if}

    {#if !$playbackStore.is_playing && $playbackStore.ending}
      <div
        class="playback-card__auto-play"
        role="status"
        data-testid="ending-fade"
      >
        {$t("playback.endingFade", {
          values: {
            song: $playbackStore.ending.song,
            seconds: endingSeconds,
          },
        })}
        <span class="playback-card__auto-play-hint">
          {$t("playback.endingCutHint")}
        </span>
      </div>
    {/if}

    <div class="playback-card__head">
      <div class="playback-card__heading">
        <h2 class="playback-card__title">
          {$playbackStore.song_name || $t("playback.noSong")}
        </h2>
        <div class="mono playback-card__meta">
          {#if $playbackStore.tracks.length > 0}
            {$playbackStore.tracks.length} tracks
          {/if}
          {#if $playbackStore.tempo}
            · {Math.round($playbackStore.tempo.bpm)} BPM {$playbackStore.tempo
              .time_signature[0]}/{$playbackStore.tempo.time_signature[1]}
          {/if}
          {#if currentBeatInfo}
            · beat {currentBeatInfo.beat} / measure {currentBeatInfo.measure}
          {/if}
          <BeatIndicator />
        </div>
        {#if nextUp}
          <div class="playback-card__next" data-testid="next-up">
            {nextUp}
          </div>
        {/if}
      </div>
      <div class="playback-card__transport">
        <button
          class="btn-icon-circle"
          onclick={previous}
          disabled={($playbackStore.is_playing && !$playbackStore.looping) ||
            loading ||
            !canPrev}
          title={atFirst && loopEnd
            ? $t("playback.prevEndsLoopTooltip", {
                values: { length: formatFadeLength(loopEnd.length) },
              })
            : $t("playback.prevTooltip")}
          aria-label={$t("playback.prev")}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor">
            <path d="M6 5h2v14H6zM20 5L9 12l11 7V5z" />
          </svg>
        </button>
        <button
          class="btn-icon-circle"
          onclick={() => pauseOrStop("stop")}
          disabled={loading ||
            (!$playbackStore.is_playing &&
              $playbackStore.pending_start_ms == null &&
              !$playbackStore.ending &&
              !$playbackStore.auto_play)}
          title={$t("playback.stopTooltip")}
          aria-label={$t("playback.stop")}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor">
            <rect x="6" y="6" width="12" height="12" rx="1" />
          </svg>
        </button>
        <button
          class="btn-play"
          class:btn-play--playing={$playbackStore.is_playing}
          onclick={$playbackStore.is_playing
            ? () => pauseOrStop("pause")
            : play}
          disabled={loading}
          title={$playbackStore.is_playing
            ? $t("playback.pauseTooltip")
            : $t("playback.playTooltip")}
          aria-label={$playbackStore.is_playing
            ? $t("playback.pause")
            : $t("playback.play")}
        >
          {#if $playbackStore.is_playing}
            <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor">
              <rect x="6" y="5" width="4" height="14" rx="1" /><rect
                x="14"
                y="5"
                width="4"
                height="14"
                rx="1"
              />
            </svg>
          {:else}
            <svg width="20" height="20" viewBox="0 0 24 24" fill="currentColor">
              <path d="M8 5v14l11-7z" />
            </svg>
          {/if}
        </button>
        <button
          class="btn-icon-circle"
          onclick={next}
          disabled={($playbackStore.is_playing && !$playbackStore.looping) ||
            loading ||
            !canNext}
          title={$t("playback.nextTooltip")}
          aria-label={$t("playback.next")}
        >
          <svg width="16" height="16" viewBox="0 0 24 24" fill="currentColor">
            <path d="M16 5h2v14h-2zM4 5l11 7L4 19V5z" />
          </svg>
        </button>
      </div>
    </div>

    <div class="playback-card__progress">
      <span class="mono playback-card__time">
        {rules.clock($playbackStore.elapsed_ms / 1000, 0)}
      </span>
      <div
        class="scrub scrub--seekable"
        class:scrub--playing={$playbackStore.is_playing}
        role="slider"
        tabindex="0"
        aria-valuenow={progressPct}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-label={$t("playback.songProgress")}
        title={$t("playback.seekTooltip")}
        onclick={onScrubClick}
        onkeydown={onScrubKeydown}
      >
        {#each sectionRegions as region (region.name)}
          <div
            class="scrub__region"
            class:scrub__region--active={region.isActive}
            style:left="{region.startPct}%"
            style:width="{region.widthPct}%"
            style:--section-color={region.color}
            title={region.name}
          ></div>
        {/each}
        {#if $playbackStore.song_duration_ms > 0}
          {#each $playbackStore.pilot_hints as hint (hint.label + hint.at_ms)}
            <div
              class="scrub__hint"
              style:left="{(hint.at_ms / $playbackStore.song_duration_ms) *
                100}%"
              title={hint.label}
            ></div>
          {/each}
        {/if}
        <div class="scrub__fill" style:width="{progressPct}%"></div>
        {#if pendingStartPct != null}
          <div
            class="scrub__pending"
            style:left="{pendingStartPct}%"
            title={rules.clock(
              ($playbackStore.pending_start_ms ?? 0) / 1000,
              0,
            )}
          ></div>
        {/if}
      </div>
      <span class="mono playback-card__time">
        {rules.clock($playbackStore.song_duration_ms / 1000, 0)}
      </span>
    </div>

    <!-- The hint row stays mounted whenever the song has pilot hints, so
         the card doesn't resize every time a label comes and goes. -->
    {#if $playbackStore.pilot_hints.length > 0}
      <div
        class="mono playback-card__hint"
        class:playback-card__hint--idle={visibleHints.length === 0 ||
          !$playbackStore.is_playing}
      >
        <span aria-hidden="true">🎙</span>
        {#if $playbackStore.is_playing}
          {#each visibleHints as hint (hint.label + hint.at_ms)}
            <span
              class="playback-card__hint-label"
              class:playback-card__hint-label--live={hint.live}
            >
              {hint.label}
            </span>
          {/each}
        {/if}
      </div>
    {/if}

    {#if $playbackStore.available_sections.length > 0}
      <div class="playback-card__sections">
        <span class="overline">{$t("playback.sections")}</span>
        {#if $playbackStore.active_section}
          <button
            class="badge badge--pill badge--active section-chip"
            style:--sec-color={activeSectionColor}
            onclick={stopSectionLoop}
            title={$t("playback.stopLoop")}
          >
            <span aria-hidden="true">↻</span>
            {$playbackStore.active_section.name}
            <span aria-hidden="true">×</span>
          </button>
        {/if}
        {#each $playbackStore.available_sections as section, i (section.name)}
          {#if !$playbackStore.active_section || $playbackStore.active_section.name !== section.name}
            <span
              class="section-chip-group"
              style:--sec-color={sectionColor(section.color ?? undefined, i)}
            >
              <button
                class="badge badge--pill section-chip section-chip--grouped"
                onclick={() => seekToSection(section.name)}
                title="m{section.start_measure}-{section.end_measure} — {$t(
                  'playback.seekToSection',
                )}"
              >
                {section.name}
              </button>
              <button
                class="section-chip-loop"
                onclick={() => loopSection(section.name)}
                disabled={!$playbackStore.is_playing}
                title={$t("playback.loopSectionTooltip")}
                aria-label="{$t('playback.loopSectionTooltip')}: {section.name}"
              >
                ↻
              </button>
            </span>
          {/if}
        {/each}
      </div>
    {/if}

    {#if errorMsg}
      <div class="playback-card__error" role="alert">
        <span>{errorMsg}</span>
        <button
          class="error-dismiss-btn"
          onclick={dismissError}
          aria-label={$t("common.dismiss")}
        >
          ×
        </button>
      </div>
    {/if}
  </div>
</section>

<style>
  .playback-card {
    position: relative;
    overflow: hidden;
    padding: 0;
    margin-bottom: 24px;
  }
  .playback-card__corner {
    position: absolute;
    top: 14px;
    right: 18px;
    display: grid;
    grid-template-columns: repeat(4, 6px);
    grid-template-rows: repeat(3, 6px);
    gap: 2px;
    opacity: 0.6;
    pointer-events: none;
  }
  .playback-card__corner :global(.pixeq__cell) {
    width: 6px;
    height: 6px;
    border-radius: 1px;
    background: var(--nc-gray-300);
  }
  :global(.nc--dark) .playback-card__corner :global(.pixeq__cell) {
    background: var(--nc-gray-700);
  }
  .playback-card__body {
    padding: 28px;
  }
  .playback-card__state {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    color: var(--nc-fg-3);
  }
  .playback-card__state--playing {
    color: var(--nc-pink-600);
  }
  .playback-card__auto-play {
    margin-top: 6px;
    font-family: var(--nc-font-mono);
    font-size: 13px;
    color: var(--nc-cyan-600);
  }
  :global(.nc--dark) .playback-card__auto-play {
    color: var(--nc-cyan-300);
  }
  .playback-card__next {
    margin-top: 4px;
    font-size: 13px;
    color: var(--nc-fg-3);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .playback-card__auto-play-hint {
    margin-left: 8px;
    color: var(--nc-fg-3);
  }
  .playback-card__ambient-source {
    font-weight: 400;
  }
  .playback-card__ambient-mode {
    display: inline-flex;
    border: 1px solid var(--nc-border-2);
    border-radius: 6px;
    overflow: hidden;
  }
  .playback-card__ambient-btn {
    border: none;
    background: var(--card-bg);
    color: var(--nc-fg-3);
    font-family: var(--nc-font-sans);
    font-size: 10px;
    font-weight: 700;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    padding: 4px 8px;
    cursor: pointer;
  }
  .playback-card__ambient-btn + .playback-card__ambient-btn {
    border-left: 1px solid var(--nc-border-2);
  }
  .playback-card__ambient-btn.active {
    background: var(--nc-cyan-600);
    color: var(--card-bg);
  }
  :global(.nc--dark) .playback-card__state--playing {
    color: var(--nc-pink-300);
  }
  .playback-card__dot {
    font-size: 9px;
    line-height: 1;
  }
  .playback-card__head {
    display: flex;
    align-items: flex-end;
    justify-content: space-between;
    margin-top: 6px;
    gap: 24px;
    flex-wrap: wrap;
  }
  .playback-card__heading {
    flex: 1;
    min-width: 0;
  }
  .playback-card__title {
    font-family: var(--nc-font-display);
    font-weight: 800;
    font-size: 36px;
    line-height: 1.05;
    letter-spacing: -0.02em;
    color: var(--nc-fg-1);
    margin: 0;
    overflow-wrap: break-word;
    word-break: break-word;
  }
  .playback-card__meta {
    margin-top: 8px;
    color: var(--nc-fg-3);
  }
  .playback-card__transport {
    display: flex;
    gap: 8px;
    align-items: center;
  }
  .btn-icon-circle {
    width: 36px;
    height: 36px;
    border-radius: 999px;
    border: 1px solid var(--nc-border-2);
    background: var(--card-bg);
    color: var(--nc-fg-1);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition:
      background var(--nc-dur-fast) var(--nc-ease),
      border-color var(--nc-dur-fast) var(--nc-ease);
  }
  .btn-icon-circle:hover:not(:disabled) {
    background: var(--nc-bg-2);
    border-color: var(--nc-fg-3);
  }
  .btn-icon-circle:disabled {
    opacity: 0.35;
    cursor: not-allowed;
  }
  .btn-play {
    width: 48px;
    height: 48px;
    border-radius: 999px;
    border: 1px solid var(--nc-cyan-500);
    background: var(--nc-cyan-400);
    color: var(--nc-ink);
    cursor: pointer;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    transition:
      background var(--nc-dur-fast) var(--nc-ease),
      border-color var(--nc-dur-fast) var(--nc-ease),
      transform var(--nc-dur-fast) var(--nc-ease);
  }
  .btn-play:hover:not(:disabled) {
    background: var(--nc-cyan-500);
  }
  .btn-play--playing {
    background: var(--nc-pink-400);
    border-color: var(--nc-pink-500);
  }
  .btn-play--playing:hover:not(:disabled) {
    background: var(--nc-pink-500);
  }
  .btn-play:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .playback-card__progress {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-top: 24px;
  }
  .playback-card__time {
    font-family: var(--nc-font-mono);
    font-size: 12px;
    color: var(--nc-fg-3);
    min-width: 44px;
  }
  .playback-card__time:last-child {
    text-align: right;
  }
  .scrub {
    flex: 1;
    position: relative;
    height: 8px;
    background: var(--nc-bg-3);
    border-radius: 999px;
    overflow: hidden;
  }
  .scrub__fill {
    position: absolute;
    inset: 0;
    background: var(--nc-cyan-400);
    width: 0%;
    border-radius: 999px;
    transition: width 0.2s linear;
    z-index: 2;
  }
  .scrub--playing .scrub__fill {
    background: var(--nc-pink-400);
  }
  .scrub__region {
    position: absolute;
    top: 0;
    height: 100%;
    z-index: 1;
    background: color-mix(in srgb, var(--section-color) 18%, transparent);
    border-left: 1px solid
      color-mix(in srgb, var(--section-color) 40%, transparent);
    border-right: 1px solid
      color-mix(in srgb, var(--section-color) 40%, transparent);
  }
  .scrub__region--active {
    background: color-mix(in srgb, var(--section-color) 40%, transparent);
    border-left-color: color-mix(
      in srgb,
      var(--section-color) 70%,
      transparent
    );
    border-right-color: color-mix(
      in srgb,
      var(--section-color) 70%,
      transparent
    );
  }
  .scrub--seekable {
    cursor: pointer;
  }
  .scrub--seekable:focus-visible {
    outline: 2px solid var(--nc-cyan-400);
    outline-offset: 2px;
  }
  .scrub__pending {
    position: absolute;
    top: -2px;
    bottom: -2px;
    width: 3px;
    margin-left: -1px;
    background: var(--nc-cyan-400);
    border-radius: 1px;
    z-index: 3;
  }
  .scrub__hint {
    position: absolute;
    top: -3px;
    width: 2px;
    height: 6px;
    margin-left: -1px;
    background: var(--nc-amber-fg);
    border-radius: 1px;
    z-index: 3;
    pointer-events: none;
  }
  .playback-card__hint {
    margin-top: 10px;
    font-size: 13px;
    color: var(--nc-fg-3);
    display: flex;
    align-items: baseline;
    gap: 10px;
    flex-wrap: wrap;
    /* Reserve one line of height even with no labels on screen. */
    min-height: 1.5em;
  }
  .playback-card__hint--idle {
    opacity: 0.35;
  }
  .playback-card__hint-label {
    transition: color var(--nc-dur-fast) var(--nc-ease);
  }
  .playback-card__hint-label--live {
    color: var(--nc-amber-fg);
    font-weight: 600;
  }

  .playback-card__sections {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 18px;
    flex-wrap: wrap;
  }
  .section-chip {
    cursor: pointer;
    border: 1px solid
      color-mix(in srgb, var(--sec-color, var(--nc-fg-3)) 55%, transparent);
    background: color-mix(
      in srgb,
      var(--sec-color, var(--nc-fg-3)) 14%,
      var(--nc-bg-2)
    );
    color: var(--nc-fg-2);
    transition:
      background var(--nc-dur-fast) var(--nc-ease),
      color var(--nc-dur-fast) var(--nc-ease),
      border-color var(--nc-dur-fast) var(--nc-ease);
  }
  .section-chip:hover:not(:disabled) {
    background: color-mix(
      in srgb,
      var(--sec-color, var(--nc-fg-3)) 28%,
      var(--nc-bg-2)
    );
    color: var(--nc-fg-1);
  }
  .section-chip:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
  .section-chip-group {
    display: inline-flex;
    align-items: stretch;
  }
  .section-chip--grouped {
    border-top-right-radius: 0;
    border-bottom-right-radius: 0;
    border-right: none;
  }
  .section-chip-loop {
    cursor: pointer;
    border: 1px solid
      color-mix(in srgb, var(--sec-color, var(--nc-fg-3)) 55%, transparent);
    border-top-right-radius: 999px;
    border-bottom-right-radius: 999px;
    background: color-mix(
      in srgb,
      var(--sec-color, var(--nc-fg-3)) 14%,
      var(--nc-bg-2)
    );
    color: var(--nc-fg-2);
    font-size: 12px;
    line-height: 1;
    padding: 0 8px 0 6px;
    transition:
      background var(--nc-dur-fast) var(--nc-ease),
      color var(--nc-dur-fast) var(--nc-ease);
  }
  .section-chip-loop:hover:not(:disabled) {
    background: color-mix(
      in srgb,
      var(--sec-color, var(--nc-fg-3)) 28%,
      var(--nc-bg-2)
    );
    color: var(--nc-fg-1);
  }
  .section-chip-loop:disabled {
    cursor: not-allowed;
    opacity: 0.55;
  }
  .badge--pill.badge--active.section-chip {
    background: var(--sec-color, var(--nc-cyan-400));
    border-color: var(--sec-color, var(--nc-cyan-500));
    color: var(--nc-ink);
  }
  .badge--pill.badge--active.section-chip:hover:not(:disabled) {
    background: color-mix(
      in srgb,
      var(--sec-color, var(--nc-cyan-500)) 85%,
      black
    );
    color: var(--nc-ink);
  }

  .playback-card__error {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin-top: 16px;
    font-size: 13px;
    color: var(--nc-error);
    background: rgba(232, 75, 75, 0.12);
    border: 1px solid rgba(232, 75, 75, 0.4);
    border-radius: var(--nc-radius-sm);
    padding: 8px 12px;
  }
  .error-dismiss-btn {
    background: none;
    border: none;
    color: inherit;
    cursor: pointer;
    font-size: 18px;
    line-height: 1;
    padding: 0 4px;
    opacity: 0.7;
  }
  .error-dismiss-btn:hover {
    opacity: 1;
  }

  @media (max-width: 720px) {
    .playback-card__body {
      padding: 20px;
    }
    .playback-card__title {
      font-size: 26px;
    }
    .playback-card__head {
      gap: 16px;
    }
    .playback-card__transport {
      width: 100%;
      justify-content: flex-end;
    }
  }
</style>
