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
  /* eslint-disable @typescript-eslint/no-explicit-any */
  import type {
    EntryFades,
    FadeConfig,
    PlaylistDetail,
    PlaylistInfo,
  } from "../gen/rules/mtrack_rules";
  import {
    fetchPlaylists,
    fetchPlaylist,
    savePlaylist,
    deletePlaylist,
    activatePlaylist,
    type AutoPlay,
    type PlaylistAmbient,
  } from "../lib/api/config";
  import { playbackStore } from "../lib/ws/stores";
  import { guardUnsaved } from "../lib/dirtyGuard";
  import { entrySummary } from "../lib/playlistEntry";
  import FadeFields from "../components/playlists/FadeFields.svelte";
  import AmbientFields from "../components/playlists/AmbientFields.svelte";
  import PaletteStrip from "../components/palette/PaletteStrip.svelte";
  import SlotOverrides from "../components/palette/SlotOverrides.svelte";
  import {
    resolvePlaylist,
    songColors,
    unknownOverrides,
  } from "../lib/palette/resolve";
  import { t } from "svelte-i18n";
  import { get } from "svelte/store";

  interface Props {
    currentHash: string;
  }

  let { currentHash }: Props = $props();

  // Parse: #/playlists/PlaylistName
  let routePlaylist = $derived.by(() => {
    const prefix = "#/playlists/";
    if (currentHash.startsWith(prefix) && currentHash.length > prefix.length) {
      return decodeURIComponent(currentHash.slice(prefix.length));
    }
    return null;
  });

  let playlists = $state<PlaylistInfo[]>([]);
  let selected = $state<string | null>(null);
  let detail = $state<PlaylistDetail | null>(null);
  let editSongs = $state<string[]>([]);
  /** Each song's auto play, kept in step with `editSongs`. */
  let editAutoPlay = $state<AutoPlay[]>([]);
  /** Each song's fades, kept in step with `editSongs`. */
  let editFades = $state<EntryFades[]>([]);
  /** Each song's ambient light, kept in step with `editSongs`: null for the
   *  playlist's, false for none, or its own. */
  let editEntryAmbient = $state<PlaylistAmbient[]>([]);
  /** Each song's palette overrides, kept in step with `editSongs`. */
  let editEntryPalette = $state<Record<string, string>[]>([]);
  /** The slot whose transitions panel is open. */
  let openTransitions = $state<number | null>(null);
  let editAmbient = $state<PlaylistAmbient>(null);
  let loading = $state(true);
  let error = $state("");
  let saving = $state(false);
  let dirty = $state(false);
  let newName = $state("");
  let showNewInput = $state(false);
  let searchQuery = $state("");
  let confirmDelete = $state<string | null>(null);
  let dragIndex = $state<number | null>(null);
  let dragOverIndex = $state<number | null>(null);
  let slotIdCounter = 0;
  let editSlotIds = $state<number[]>([]);

  function assignSlotIds(songs: string[]) {
    editSlotIds = songs.map(() => slotIdCounter++);
  }

  let availableSongs = $derived(
    detail
      ? detail.available_songs.filter(
          (s) =>
            !editSongs.includes(s) &&
            s.toLowerCase().includes(searchQuery.toLowerCase()),
        )
      : [],
  );

  /** Every entry with the colors it plays in: the show's, the song's, then
   *  the entry's own. */
  let strip = $derived(
    resolvePlaylist(editSongs, detail?.song_palettes ?? {}, editEntryPalette),
  );
  /** Whether any song has a palette to show: with none the strip and the
   *  color settings have nothing to say. */
  let hasPalettes = $derived(
    strip.some(
      (e) => e.palette.slots.length > 0 || e.palette.unknown.length > 0,
    ),
  );

  function setEntryPalette(index: number, overrides: Record<string, string>) {
    editEntryPalette = editEntryPalette.map((p, i) =>
      i === index ? overrides : p,
    );
    dirty = true;
  }

  async function loadPlaylists() {
    try {
      loading = true;
      error = "";
      playlists = await fetchPlaylists();
    } catch (e: any) {
      error = e.message;
    } finally {
      loading = false;
    }
  }

  /** Selection flows one way: clicks write the URL, and `applySelection`
   * follows it (via the URL-sync effect). Two-way sync between `selected`
   * and the hash used to ping-pong rapid clicks into an infinite fetch
   * loop through trailing hashchange events. */
  async function selectPlaylist(name: string) {
    // Just write the URL; the URL-sync effect drives `applySelection`. The
    // global navigation guard (App.svelte#onHashChange) already prompts to
    // discard unsaved edits on this cross-scope hash change, so a local
    // check here would double-prompt (with different wording).
    window.location.hash = `#/playlists/${encodeURIComponent(name)}`;
  }

  async function applySelection(name: string) {
    // Commit before the async fetch so the URL-sync effect sees a
    // consistent state; a newer selection supersedes the fetch below.
    selected = name;
    searchQuery = "";
    try {
      error = "";
      const fetched = await fetchPlaylist(name);
      if (selected !== name) return;
      detail = fetched;
      editSongs = [...fetched.songs];
      editAutoPlay = fetched.songs.map(
        (_, i) => fetched.auto_play?.[i] ?? null,
      );
      editFades = fetched.songs.map((_, i) => ({
        fade_out: fetched.fades?.[i]?.fade_out ?? null,
        fade_in: fetched.fades?.[i]?.fade_in ?? null,
      }));
      editEntryAmbient = fetched.songs.map(
        (_, i) => fetched.entry_ambient?.[i] ?? null,
      );
      editEntryPalette = fetched.songs.map((_, i) => ({
        ...(fetched.entry_palette?.[i] ?? {}),
      }));
      openTransitions = null;
      editAmbient = fetched.ambient ?? null;
      assignSlotIds(editSongs);
      dirty = false;
    } catch (e: any) {
      // Keep the failed state consistent: `selected` was committed up front,
      // so clear the (now stale) detail/songs/dirty too, else the header shows
      // the new name over the previous playlist's body. Guarded so a newer
      // selection's fetch isn't clobbered.
      if (selected === name) {
        error = e.message;
        detail = null;
        editSongs = [];
        editAutoPlay = [];
        editFades = [];
        editEntryAmbient = [];
        editEntryPalette = [];
        editAmbient = null;
        dirty = false;
      }
    }
  }

  async function handleSave() {
    if (!selected) return;
    if ($playbackStore.locked) {
      error = get(t)("common.locked");
      return;
    }
    try {
      saving = true;
      error = "";
      // The edits as sent: one made while the save is in flight keeps the
      // editor dirty, unsaved.
      const edits = () =>
        JSON.stringify([
          editSongs,
          editAutoPlay,
          editFades,
          editEntryAmbient,
          editEntryPalette,
          editAmbient,
        ]);
      const sent = edits();
      const saved = selected;
      await savePlaylist(selected, editSongs, {
        auto_play: editAutoPlay,
        fades: editFades,
        entry_ambient: editEntryAmbient,
        entry_palette: editEntryPalette,
        ambient: editAmbient,
      });
      // Another playlist opened meanwhile has its own state: leave it.
      if (selected === saved) dirty = edits() !== sent;
      await loadPlaylists();
      // Re-fetch to get updated available_songs
      detail = await fetchPlaylist(selected);
    } catch (e: any) {
      error = e.message;
    } finally {
      saving = false;
    }
  }

  async function handleActivate(name: string) {
    try {
      error = "";
      await activatePlaylist(name);
      await loadPlaylists();
    } catch (e: any) {
      error = e.message;
    }
  }

  async function handleDelete(name: string) {
    if ($playbackStore.locked) {
      error = get(t)("common.locked");
      return;
    }
    try {
      error = "";
      await deletePlaylist(name);
      if (selected === name) {
        selected = null;
        detail = null;
        editSongs = [];
        editAutoPlay = [];
        editFades = [];
        editEntryAmbient = [];
        editEntryPalette = [];
        editSlotIds = [];
      }
      confirmDelete = null;
      await loadPlaylists();
    } catch (e: any) {
      error = e.message;
    }
  }

  async function handleCreate() {
    const name = newName.trim();
    if (!name) return;
    if ($playbackStore.locked) {
      error = get(t)("common.locked");
      return;
    }
    try {
      error = "";
      await savePlaylist(name, [], {}, true);
      newName = "";
      showNewInput = false;
      await loadPlaylists();
      await selectPlaylist(name);
    } catch (e: any) {
      error = e.message;
    }
  }

  function addSong(song: string) {
    editSongs = [...editSongs, song];
    editAutoPlay = [...editAutoPlay, null];
    editFades = [...editFades, { fade_out: null, fade_in: null }];
    editEntryAmbient = [...editEntryAmbient, null];
    editEntryPalette = [...editEntryPalette, {}];
    editSlotIds = [...editSlotIds, slotIdCounter++];
    dirty = true;
  }

  function removeSong(index: number) {
    editSongs = editSongs.filter((_, i) => i !== index);
    editAutoPlay = editAutoPlay.filter((_, i) => i !== index);
    editFades = editFades.filter((_, i) => i !== index);
    editEntryAmbient = editEntryAmbient.filter((_, i) => i !== index);
    editEntryPalette = editEntryPalette.filter((_, i) => i !== index);
    editSlotIds = editSlotIds.filter((_, i) => i !== index);
    dirty = true;
  }

  function moveSong(from: number, to: number) {
    if (to < 0 || to >= editSongs.length) return;
    const songs = [...editSongs];
    const ids = [...editSlotIds];
    const autoPlay = [...editAutoPlay];
    const fades = [...editFades];
    const entryAmbient = [...editEntryAmbient];
    const entryPalette = [...editEntryPalette];
    const [item] = songs.splice(from, 1);
    const [id] = ids.splice(from, 1);
    const [ap] = autoPlay.splice(from, 1);
    const [fade] = fades.splice(from, 1);
    const [amb] = entryAmbient.splice(from, 1);
    const [pal] = entryPalette.splice(from, 1);
    songs.splice(to, 0, item);
    ids.splice(to, 0, id);
    autoPlay.splice(to, 0, ap);
    fades.splice(to, 0, fade);
    entryAmbient.splice(to, 0, amb);
    entryPalette.splice(to, 0, pal);
    editSongs = songs;
    editSlotIds = ids;
    editAutoPlay = autoPlay;
    editFades = fades;
    editEntryAmbient = entryAmbient;
    editEntryPalette = entryPalette;
    dirty = true;
  }

  function setAutoPlay(index: number, value: AutoPlay) {
    editAutoPlay = editAutoPlay.map((ap, i) => (i === index ? value : ap));
    dirty = true;
  }

  /** A gap typed in: empty starts the song at once. */
  function setAutoPlayGap(index: number, gap: string) {
    setAutoPlay(index, gap ? gap : true);
  }

  function setFade(
    index: number,
    kind: keyof EntryFades,
    value: FadeConfig | null,
  ) {
    editFades = editFades.map((f, i) =>
      i === index ? { ...f, [kind]: value } : f,
    );
    dirty = true;
  }

  function setEntryAmbient(index: number, value: PlaylistAmbient) {
    editEntryAmbient = editEntryAmbient.map((a, i) =>
      i === index ? value : a,
    );
    dirty = true;
  }

  /** A row's settings in short, for its closed transitions button. */
  function rowSummary(i: number): string {
    const tr = get(t);
    return entrySummary(
      {
        fades: editFades[i],
        autoPlay: editAutoPlay[i],
        ambient: editEntryAmbient[i],
        palette: editEntryPalette[i],
      },
      tr,
    );
  }

  function setPlaylistAmbient(value: PlaylistAmbient) {
    editAmbient = value;
    dirty = true;
  }

  function handleDragStart(e: DragEvent, index: number) {
    dragIndex = index;
    if (e.dataTransfer) {
      e.dataTransfer.effectAllowed = "move";
      e.dataTransfer.setData("text/plain", String(index));
    }
  }

  function handleDragOver(e: DragEvent, index: number) {
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    dragOverIndex = index;
  }

  function handleDrop(e: DragEvent, targetIndex: number) {
    e.preventDefault();
    if (dragIndex === null || dragIndex === targetIndex) return;

    const songs = [...editSongs];
    const ids = [...editSlotIds];
    const autoPlay = [...editAutoPlay];
    const fades = [...editFades];
    const entryAmbient = [...editEntryAmbient];
    const entryPalette = [...editEntryPalette];
    const [moved] = songs.splice(dragIndex, 1);
    const [movedId] = ids.splice(dragIndex, 1);
    const [movedAp] = autoPlay.splice(dragIndex, 1);
    const [movedFade] = fades.splice(dragIndex, 1);
    const [movedAmb] = entryAmbient.splice(dragIndex, 1);
    const [movedPal] = entryPalette.splice(dragIndex, 1);
    songs.splice(targetIndex, 0, moved);
    ids.splice(targetIndex, 0, movedId);
    autoPlay.splice(targetIndex, 0, movedAp);
    fades.splice(targetIndex, 0, movedFade);
    entryAmbient.splice(targetIndex, 0, movedAmb);
    entryPalette.splice(targetIndex, 0, movedPal);
    editSongs = songs;
    editSlotIds = ids;
    editAutoPlay = autoPlay;
    editFades = fades;
    editEntryAmbient = entryAmbient;
    editEntryPalette = entryPalette;
    dirty = true;
    dragIndex = null;
    dragOverIndex = null;
  }

  function handleDragEnd() {
    dragIndex = null;
    dragOverIndex = null;
  }

  loadPlaylists();

  // The URL is the source of truth for the selection (deep links, back
  // navigation, and in-page clicks all funnel through it).
  $effect(() => {
    if (loading || !routePlaylist || selected === routePlaylist) return;
    const match = playlists.find((p) => p.name === routePlaylist);
    if (match && !match.reserved) {
      applySelection(match.name);
    }
  });

  $effect(() => guardUnsaved(() => dirty, get(t)("playlists.discardUnsaved")));
</script>

<div class="playlist-editor">
  <div class="panel list-panel">
    <div class="panel-header">
      <h3>{$t("playlists.title")}</h3>
      <button
        class="btn btn-sm"
        disabled={$playbackStore.locked}
        title={$playbackStore.locked ? $t("common.locked") : null}
        onclick={() => (showNewInput = !showNewInput)}
      >
        {showNewInput ? $t("common.cancel") : $t("playlists.new")}
      </button>
    </div>

    {#if showNewInput}
      <div class="new-playlist-form">
        <input
          type="text"
          class="input"
          placeholder={$t("playlists.namePlaceholder")}
          bind:value={newName}
          onkeydown={(e) => e.key === "Enter" && handleCreate()}
        />
        <button
          class="btn btn-primary btn-sm"
          disabled={$playbackStore.locked}
          title={$playbackStore.locked ? $t("common.locked") : null}
          onclick={handleCreate}
        >
          {$t("common.create")}
        </button>
      </div>
    {/if}

    {#if loading}
      <p class="muted">
        <span class="spinner sm"></span>
        {$t("common.loading")}
      </p>
    {:else if playlists.length === 0}
      <p class="muted">{$t("playlists.noPlaylists")}</p>
    {:else}
      <ul class="playlist-list">
        {#each playlists.filter((p) => !p.reserved) as pl (pl.name)}
          <li class:selected={selected === pl.name}>
            <button
              class="playlist-item"
              onclick={() => selectPlaylist(pl.name)}
            >
              <span class="pl-name">{pl.name}</span>
              <span class="pl-count">
                {$t("playlists.songs", {
                  values: {
                    count:
                      selected === pl.name ? editSongs.length : pl.song_count,
                  },
                })}
              </span>
            </button>
            <div class="pl-actions">
              {#if pl.is_active}
                <span class="badge">{$t("playlists.active")}</span>
              {:else}
                <button
                  class="btn-icon"
                  title={$playbackStore.locked
                    ? $t("common.locked")
                    : $t("playlists.activate")}
                  aria-label={$t("playlists.activate")}
                  disabled={$playbackStore.locked}
                  onclick={() => handleActivate(pl.name)}
                >
                  &#9654;
                </button>
              {/if}
              {#if confirmDelete === pl.name}
                <button
                  class="btn-icon danger"
                  disabled={$playbackStore.locked}
                  onclick={() => handleDelete(pl.name)}
                >
                  {$t("common.confirm")}
                </button>
                <button class="btn-icon" onclick={() => (confirmDelete = null)}>
                  {$t("common.cancel")}
                </button>
              {:else}
                <button
                  class="btn-icon"
                  title={$playbackStore.locked
                    ? $t("common.locked")
                    : $t("common.delete")}
                  aria-label={$t("common.delete")}
                  disabled={$playbackStore.locked}
                  onclick={() => (confirmDelete = pl.name)}
                >
                  &#10005;
                </button>
              {/if}
            </div>
          </li>
        {/each}
      </ul>
    {/if}
  </div>

  <div class="panel detail-panel">
    {#if error}
      <div class="error-banner">
        {error}
        <button class="error-dismiss" onclick={() => (error = "")}>
          &#10005;
        </button>
      </div>
    {/if}

    {#if !selected}
      <p class="muted center">
        {$t("playlists.selectOrCreate")}
      </p>
    {:else if detail}
      <div class="panel-header">
        <h3>{selected}</h3>
        <div class="panel-header__actions">
          {#if dirty && !saving}
            <span class="dirty-flag">{$t("common.unsaved")}</span>
          {/if}
          <button
            class="btn btn-sm"
            class:btn-primary={dirty && !$playbackStore.locked}
            onclick={handleSave}
            disabled={!dirty || saving || $playbackStore.locked}
            title={$playbackStore.locked ? $t("common.locked") : null}
          >
            {saving ? $t("common.saving") : $t("common.save")}
          </button>
        </div>
      </div>

      <div class="ambient-settings" data-testid="playlist-ambient">
        <AmbientFields
          value={editAmbient}
          idPrefix="playlist-ambient"
          label={$t("playlists.ambient")}
          hint={$t("playlists.ambientHint")}
          inheritLabel={$t("playlists.ambientProfile")}
          inheritValue="profile"
          inheritPlaceholder={$t("playlists.ambientInherit")}
          disabled={$playbackStore.locked}
          onchange={setPlaylistAmbient}
        />
      </div>

      {#if hasPalettes}
        <div class="palette-strip-wrap">
          <PaletteStrip
            entries={strip}
            onselect={(i) => (openTransitions = editSlotIds[i])}
          />
        </div>
      {/if}

      <div class="song-columns">
        <div class="song-col">
          <h4>
            {$t("playlists.playlistSongs", {
              values: { count: editSongs.length },
            })}
          </h4>
          {#if editSongs.length === 0}
            <p class="muted">
              {$t("playlists.noSongsInPlaylist")}
            </p>
          {:else}
            <ul class="song-list">
              {#each editSongs as song, i (editSlotIds[i])}
                <li
                  draggable={openTransitions === editSlotIds[i]
                    ? "false"
                    : "true"}
                  class="song-row"
                  ondragstart={(e) => handleDragStart(e, i)}
                  ondragover={(e) => handleDragOver(e, i)}
                  ondrop={(e) => handleDrop(e, i)}
                  ondragend={handleDragEnd}
                  class:drag-over={dragOverIndex === i}
                  style={dragIndex === i ? "opacity: 0.4" : ""}
                >
                  <span class="song-position">{i + 1}.</span>
                  <div class="reorder-btns">
                    <button
                      class="btn-icon small"
                      aria-label={$t("cue.moveUp")}
                      disabled={i === 0}
                      onclick={() => moveSong(i, i - 1)}
                    >
                      &#9650;
                    </button>
                    <button
                      class="btn-icon small"
                      aria-label={$t("cue.moveDown")}
                      disabled={i === editSongs.length - 1}
                      onclick={() => moveSong(i, i + 1)}
                    >
                      &#9660;
                    </button>
                  </div>
                  <span class="song-name">{song}</span>
                  {#if unknownOverrides(detail.song_palettes?.[song], editEntryPalette[i] ?? {}).length > 0}
                    <span
                      class="warn-badge"
                      data-testid="entry-palette-warn"
                      title={$t("palette.unknownSlotHint")}
                    >
                      {$t("palette.unknownSlot")}
                    </span>
                  {/if}
                  <label
                    class="auto-play"
                    title={$t("playlists.autoPlayTooltip")}
                  >
                    <input
                      type="checkbox"
                      data-testid="auto-play-toggle"
                      checked={editAutoPlay[i] !== null}
                      disabled={$playbackStore.locked}
                      onchange={(e) =>
                        setAutoPlay(
                          i,
                          (e.target as HTMLInputElement).checked ? true : null,
                        )}
                    />
                    {$t("playlists.autoPlay")}
                  </label>
                  <button
                    class="transitions-toggle"
                    data-testid="transitions-toggle"
                    aria-expanded={openTransitions === editSlotIds[i]}
                    aria-controls={`transitions-${editSlotIds[i]}`}
                    title={$t("playlists.transitionsTooltip")}
                    onclick={() =>
                      (openTransitions =
                        openTransitions === editSlotIds[i]
                          ? null
                          : editSlotIds[i])}
                  >
                    {rowSummary(i) || $t("playlists.transitions")}
                  </button>
                  <button
                    class="btn-icon"
                    title={$playbackStore.locked
                      ? $t("common.locked")
                      : $t("common.remove")}
                    aria-label={$t("common.remove")}
                    disabled={$playbackStore.locked}
                    onclick={() => removeSong(i)}
                  >
                    &#10005;
                  </button>
                  {#if openTransitions === editSlotIds[i]}
                    <div
                      class="transitions-panel"
                      id={`transitions-${editSlotIds[i]}`}
                      data-testid="transitions-panel"
                    >
                      <section
                        class="transitions-group"
                        data-testid="transitions-before"
                      >
                        <h5>{$t("playlists.beforeThisSong")}</h5>
                        {#if editAutoPlay[i] !== null}
                          <div class="field">
                            <label for={`transitions-${editSlotIds[i]}-gap`}>
                              {$t("playlists.autoPlayGap")}
                            </label>
                            <input
                              id={`transitions-${editSlotIds[i]}-gap`}
                              class="input auto-play-gap"
                              type="text"
                              data-testid="auto-play-gap"
                              aria-label={$t("playlists.autoPlayGapLabel", {
                                values: { song },
                              })}
                              placeholder={$t(
                                "playlists.autoPlayGapPlaceholder",
                              )}
                              value={typeof editAutoPlay[i] === "string"
                                ? editAutoPlay[i]
                                : ""}
                              disabled={$playbackStore.locked}
                              onchange={(e) =>
                                setAutoPlayGap(
                                  i,
                                  (e.target as HTMLInputElement).value.trim(),
                                )}
                            />
                          </div>
                        {/if}
                        <div class="entry-ambient" data-testid="entry-ambient">
                          <AmbientFields
                            value={editEntryAmbient[i] ?? null}
                            idPrefix={`transitions-${editSlotIds[i]}-ambient`}
                            label={$t("playlists.ambient")}
                            hint={$t("playlists.entryAmbientHint")}
                            inheritLabel={$t("playlists.entryAmbientPlaylist")}
                            inheritValue="playlist"
                            inheritPlaceholder={$t(
                              "playlists.entryAmbientInherit",
                            )}
                            disabled={$playbackStore.locked}
                            onchange={(value) => setEntryAmbient(i, value)}
                          />
                        </div>
                        <FadeFields
                          kind="fade_in"
                          value={editFades[i]?.fade_in ?? null}
                          tracks={detail.song_tracks?.[song] ?? []}
                          disabled={$playbackStore.locked}
                          idPrefix={`transitions-${editSlotIds[i]}`}
                          onchange={(value) => setFade(i, "fade_in", value)}
                        />
                      </section>
                      <section
                        class="transitions-group"
                        data-testid="transitions-after"
                      >
                        <h5>{$t("playlists.afterThisSong")}</h5>
                        <FadeFields
                          kind="fade_out"
                          value={editFades[i]?.fade_out ?? null}
                          tracks={detail.song_tracks?.[song] ?? []}
                          disabled={$playbackStore.locked}
                          idPrefix={`transitions-${editSlotIds[i]}`}
                          onchange={(value) => setFade(i, "fade_out", value)}
                        />
                      </section>
                      {#if (detail.song_palettes?.[song]?.slots.length ?? 0) > 0 || Object.keys(editEntryPalette[i] ?? {}).length > 0}
                        <section
                          class="transitions-group"
                          data-testid="transitions-palette"
                        >
                          <h5>{$t("palette.entry.title")}</h5>
                          <span class="field-hint">
                            {$t("palette.entry.hint")}
                          </span>
                          <SlotOverrides
                            slots={songColors(detail.song_palettes?.[song])}
                            overrides={editEntryPalette[i] ?? {}}
                            baseLabel={$t("palette.entry.base")}
                            idPrefix={`transitions-${editSlotIds[i]}-palette`}
                            disabled={$playbackStore.locked}
                            onchange={(value) => setEntryPalette(i, value)}
                          />
                        </section>
                      {/if}
                    </div>
                  {/if}
                </li>
              {/each}
            </ul>
          {/if}
        </div>

        <div class="song-col">
          <h4>{$t("playlists.availableSongs")}</h4>
          <input
            type="text"
            class="input"
            placeholder={$t("playlists.searchSongs")}
            bind:value={searchQuery}
          />
          <ul class="song-list available">
            {#each availableSongs as song (song)}
              <li>
                <span class="song-name">{song}</span>
                <button
                  class="btn-icon"
                  title={$playbackStore.locked
                    ? $t("common.locked")
                    : $t("common.add")}
                  aria-label={$t("common.add")}
                  disabled={$playbackStore.locked}
                  onclick={() => addSong(song)}
                >
                  +
                </button>
              </li>
            {/each}
          </ul>
        </div>
      </div>
    {/if}
  </div>
</div>

<style>
  .playlist-editor {
    display: grid;
    grid-template-columns: 320px 1fr;
    gap: 24px;
    align-items: start;
  }
  .panel {
    border-radius: var(--nc-radius-md);
    background: var(--card-bg);
    border: 1px solid var(--card-border);
    padding: 0;
    overflow: hidden;
  }
  .panel-header {
    padding: 16px 20px;
    border-bottom: 1px solid var(--card-border);
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .panel-header h3 {
    font-family: var(--nc-font-display);
    font-weight: 700;
    font-size: 18px;
    margin: 0;
    color: var(--nc-fg-1);
  }
  .panel-header .btn-sm {
    flex-shrink: 0;
  }
  .ambient-settings {
    padding-top: 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .auto-play {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    color: var(--nc-fg-3);
    white-space: nowrap;
  }
  .warn-badge {
    font-family: var(--nc-font-sans);
    font-weight: 700;
    font-size: 10px;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    padding: 2px 8px;
    border-radius: 999px;
    color: var(--nc-amber-fg);
    border: 1px solid var(--nc-amber-fg);
    white-space: nowrap;
  }
  .palette-strip-wrap {
    padding-top: 16px;
  }
  .auto-play-gap {
    max-width: 120px;
  }
  .song-list li.song-row {
    flex-wrap: wrap;
  }
  .transitions-toggle {
    background: none;
    border: 1px solid var(--card-border);
    border-radius: 999px;
    padding: 2px 10px;
    font-size: 12px;
    color: var(--nc-fg-3);
    cursor: pointer;
    white-space: nowrap;
    max-width: 220px;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .transitions-toggle[aria-expanded="true"] {
    color: var(--nc-fg-1);
    border-color: var(--nc-cyan-400);
  }
  .transitions-panel {
    flex-basis: 100%;
    display: grid;
    /* Stacked: the song list is narrow, and side by side the groups'
       fields were too small to read. */
    grid-template-columns: 1fr;
    gap: 16px;
    padding: 10px 0 4px 34px;
    cursor: default;
  }
  .transitions-group {
    display: flex;
    flex-direction: column;
    gap: 10px;
    min-width: 0;
  }
  .transitions-group h5 {
    margin: 0;
    font-family: var(--nc-font-sans);
    font-weight: 700;
    font-size: 11px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--nc-fg-3);
  }
  .entry-ambient {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  /* The timings wrap rather than shrink past reading. */
  .entry-ambient :global(.field-row-3) {
    grid-template-columns: repeat(auto-fit, minmax(7rem, 1fr));
  }
  @media (max-width: 720px) {
    .transitions-panel {
      padding-left: 0;
    }
  }
  .panel-header__actions {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .dirty-flag {
    font-family: var(--nc-font-mono);
    font-size: 12px;
    color: var(--nc-cyan-600);
  }
  :global(.nc--dark) .dirty-flag {
    color: var(--nc-cyan-300);
  }
  .panel > :global(*:not(.panel-header)) {
    padding-left: 20px;
    padding-right: 20px;
  }
  .panel > :global(:last-child) {
    padding-bottom: 20px;
  }
  .list-panel {
    flex-shrink: 0;
  }
  .detail-panel {
    display: flex;
    flex-direction: column;
    min-height: 480px;
  }
  .new-playlist-form {
    display: flex;
    gap: 8px;
    margin: 16px 0 4px;
  }
  .new-playlist-form .input {
    flex: 1;
  }
  .muted {
    color: var(--nc-fg-2);
    font-size: 14px;
    margin: 16px 0;
  }
  .center {
    text-align: center;
    margin-top: 60px;
  }
  /* Playlist list */
  .playlist-list {
    list-style: none;
    padding: 0;
    margin: 16px 0 0;
  }
  .playlist-list li {
    display: flex;
    align-items: center;
    gap: 4px;
    border-radius: 8px;
    padding: 4px;
    margin-bottom: 4px;
    transition: background var(--nc-dur-fast) var(--nc-ease);
  }
  .playlist-list li:hover {
    background: var(--nc-bg-2);
  }
  .playlist-list li.selected {
    background: rgba(94, 202, 234, 0.12);
    box-shadow: inset 3px 0 0 var(--nc-cyan-400);
  }
  .playlist-item {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    background: none;
    border: none;
    color: var(--nc-fg-1);
    padding: 8px;
    font-family: var(--nc-font-display);
    font-size: 15px;
    font-weight: 600;
    cursor: pointer;
    border-radius: 4px;
    text-align: left;
    min-width: 0;
    width: 100%;
  }
  .pl-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    width: 100%;
  }
  .pl-count {
    color: var(--nc-fg-3);
    font-size: 12px;
    font-family: var(--nc-font-mono);
    font-weight: 400;
  }
  .pl-actions {
    display: flex;
    gap: 2px;
    align-items: center;
    flex-shrink: 0;
    padding-right: 4px;
  }
  .badge {
    font-family: var(--nc-font-sans);
    font-weight: 700;
    font-size: 10px;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    padding: 4px 10px;
    border-radius: 999px;
    background: var(--nc-cyan-400);
    color: var(--nc-ink);
    border: 1px solid var(--nc-cyan-500);
  }
  /* Song columns */
  .song-columns {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 24px;
    margin-top: 16px;
    flex: 1;
    min-height: 0;
  }
  .song-col {
    display: flex;
    flex-direction: column;
    min-height: 0;
    border: 1px solid var(--card-border);
    border-radius: var(--nc-radius-md);
    background: var(--inset-bg);
    padding: 16px;
  }
  .song-col h4 {
    margin: 0 0 12px 0;
    font-family: var(--nc-font-sans);
    font-weight: 700;
    font-size: 11px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--nc-fg-3);
  }
  .song-col .input {
    margin-bottom: 8px;
  }
  .song-list {
    list-style: none;
    padding: 0;
    margin: 0;
    overflow-y: auto;
    flex: 1;
    max-height: 480px;
  }
  .song-list li {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    font-size: 13px;
    border-radius: 6px;
    transition: background var(--nc-dur-fast) var(--nc-ease);
  }
  .song-list li:hover {
    background: var(--nc-bg-2);
  }
  .song-name {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .song-position {
    color: var(--nc-fg-3);
    min-width: 26px;
    text-align: right;
    font-family: var(--nc-font-mono);
    font-size: 12px;
  }
  .reorder-btns {
    display: flex;
    flex-direction: column;
    gap: 0;
  }
  .song-list li[draggable="true"] {
    cursor: grab;
  }
  .song-list li[draggable="true"]:active {
    cursor: grabbing;
  }
  .drag-over {
    border-top: 2px solid var(--nc-cyan-400);
  }

  @media (max-width: 900px) {
    .playlist-editor {
      grid-template-columns: 1fr;
    }
    .song-columns {
      grid-template-columns: 1fr;
    }
  }
  @media (max-width: 720px) {
    .btn-icon.small {
      min-width: 44px;
      min-height: 44px;
      display: inline-flex;
      align-items: center;
      justify-content: center;
    }
  }
</style>
