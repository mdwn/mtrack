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
  import { ConnectError } from "@connectrpc/connect";
  import { onDestroy } from "svelte";
  /* eslint-disable @typescript-eslint/no-explicit-any */
  import {
    fetchLightingFile,
    saveLightingFile,
    deleteLightingFile,
    validateLighting,
    fetchLightingGroups,
  } from "../../lib/api/config";
  import {
    fetchWaveform,
    uploadTrack,
    importFileToSong,
  } from "../../lib/api/songs";
  import type {
    Include,
    LightFile,
    LightShow,
    Sequence,
    TempoSection,
  } from "../../lib/lighting/types";
  import { tempoSourceOf } from "../../lib/lighting/timeline-state";
  import { absoluteTimestamp, emptyCue } from "../../lib/lighting/types";
  import { rules } from "../../lib/rules";
  import { layerNames } from "../../lib/lighting/layers";
  import type {
    IncludeSource,
    Layout,
    PlayDeclined,
    SongInfo,
    TempoSource,
    TrackPeaks,
  } from "../../gen/rules/mtrack_rules";
  import TimelineEditor from "../lighting/timeline/TimelineEditor.svelte";
  import PalettePanel from "../lighting/PalettePanel.svelte";
  import {
    mergeSlots,
    ownSlots,
    providePalette,
    provideSequenceParams,
    type SlotColor,
  } from "../../lib/lighting/palette";
  import { configToSection } from "../../lib/tempoConvert";
  import LightingSummary from "../lighting/LightingSummary.svelte";
  import { isPhone } from "../../lib/util/media";
  import FileUpload from "./FileUpload.svelte";
  import FileBrowser from "./FileBrowser.svelte";
  import {
    isLightShowFile,
    isMidiFile,
    midiAccept,
    withoutExtension,
  } from "../../lib/util/paths";
  import { t } from "svelte-i18n";
  import { showConfirm, showPrompt } from "../../lib/dialog.svelte";
  import { playerClient } from "../../lib/grpc/client";
  import { playbackStore, watchConnected } from "../../lib/ws/stores";
  import { create } from "@bufbuild/protobuf";
  import { DurationSchema } from "@bufbuild/protobuf/wkt";
  import { get } from "svelte/store";

  interface LoadedLightFile {
    path: string;
    raw: string;
    parsed: LightFile;
    parseError?: string;
  }

  interface Props {
    song: SongInfo;
    onreload: () => void;
    dirty?: boolean;
    onchange?: () => void;
    onaddlightfile?: (path: string) => void;
    onremovelightfile?: (path: string) => void;
    /** The song's `tempo:` block, offered as a copy source in the
     * lighting tempo editor. */
    songTempo?: import("../../lib/api/songs").TempoConfig | null;
    /** Where to put the timeline's cursor when it opens, in milliseconds. */
    initialCursorMs?: number | null;
    /** The palette slots the song's files declare (their own and those of
     *  the files they include), with their defaults, as edited: what the
     *  song's palette overrides are offered against. */
    declaredSlots?: SlotColor[] | null;
  }

  let {
    song,
    onreload,
    dirty = $bindable(false),
    onchange,
    onaddlightfile,
    onremovelightfile,
    songTempo = null,
    initialCursorMs = null,
    // Written for the parent that binds it; never read back here.
    declaredSlots = $bindable(),
  }: Props = $props();

  let error = $state("");
  let tab = $state<"timeline" | "raw">("timeline");

  let lightFiles = $state<LoadedLightFile[]>([]);
  let waveformTracks = $state<TrackPeaks[]>([]);
  let mergedLightFile = $state<LightFile>({ sequences: [], shows: [] });
  /** The files the song's light files include, fetched for the player's
   *  layout (which reads them as the player would off the disk). */
  let includeSources = $state<IncludeSource[]>([]);
  let rawFileIndex = $state(0);
  let rawContent = $state("");
  let validationResult = $state<{ valid: boolean; errors?: string[] } | null>(
    null,
  );
  let venueGroups = $state<string[]>([]);
  /** Why the cue-target group list is empty, when it is empty for a reason:
   *  an unloadable player config would otherwise show an empty autocomplete
   *  with nothing said. */
  let venueGroupsError = $state("");
  let pendingDeletes = $state<string[]>([]);
  let sequenceNames = $derived(mergedLightFile.sequences.map((s) => s.name));

  /** The palette slots the song's files declare: each file's own block,
   *  and those of the files they include (which merge into the includer).
   *  The first to declare a slot sets its color. */
  let paletteSlots = $derived.by(() => {
    const own = lightFiles
      .filter((lf) => !lf.parseError)
      .map((lf) => ownSlots(lf.parsed));
    const included = includeSources.map((inc) =>
      inc.source === undefined
        ? []
        : ownSlots(rules.document(inc.source, inc.path).document ?? emptyFile),
    );
    return mergeSlots(...own, ...included);
  });
  const emptyFile: LightFile = { sequences: [], shows: [] };
  providePalette(() => paletteSlots);
  provideSequenceParams(() =>
    Object.fromEntries(
      mergedLightFile.sequences.map((s) => [s.name, s.params ?? []]),
    ),
  );
  /** Whether the files are loaded: until they are, the slots are not
   *  the song's to report. */
  let filesLoaded = $state(false);
  $effect(() => {
    if (filesLoaded) declaredSlots = paletteSlots;
  });
  let uploading = $state(false);
  let showMidiDmxModal = $state(false);
  let showFileBrowser = $state(false);

  // Playback state derived from the `Watch` playback store
  let pbState = $state(get(playbackStore));
  // Released when the editor goes, not when the effect below is cleaned up:
  // that runs again whenever a state it read changes, and the lock would
  // then stay as the first status left it.
  const unsubPlayback = playbackStore.subscribe((v) => (pbState = v));
  onDestroy(unsubPlayback);

  // Client-side interpolation for smooth playhead
  let lastKnownMs = $state(0);
  let lastUpdateTime = $state(0);
  let interpolatedMs = $state<number | null>(null);
  let rafId = 0;

  $effect(() => {
    const isOurSong = pbState.is_playing && pbState.song_name === song.name;
    if (isOurSong) {
      lastKnownMs = pbState.elapsed_ms;
      lastUpdateTime = performance.now();
      startInterpolation();
    } else {
      stopInterpolation();
      interpolatedMs = null;
    }
  });

  function startInterpolation() {
    if (rafId) return;
    function tick() {
      const now = performance.now();
      const elapsed = now - lastUpdateTime;
      // Cap interpolation drift to 2s — beyond that, hold at lastKnownMs
      // until the next playback update arrives (prevents large jumps on reconnect).
      const capped = Math.min(elapsed, 2000);
      interpolatedMs = Math.min(
        lastKnownMs + capped,
        song.duration_ms || Infinity,
      );
      rafId = requestAnimationFrame(tick);
    }
    rafId = requestAnimationFrame(tick);
  }

  function stopInterpolation() {
    if (rafId) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
  }

  let isPlaying = $derived(
    pbState.is_playing && pbState.song_name === song.name,
  );
  let playheadMs = $derived(isPlaying ? interpolatedMs : null);

  async function playFromMs(ms: number) {
    // Auto-save if dirty
    if (dirty) {
      try {
        await saveLightingFiles("files");
      } catch (e) {
        error = `Auto-save failed: ${e instanceof Error ? e.message : e}`;
        return;
      }
    }

    // If already playing, stop first then play from new position
    if (pbState.is_playing) {
      try {
        await playerClient.stop({});
        // Brief wait for stop to complete
        await new Promise((r) => setTimeout(r, 100));
      } catch {
        // Ignore stop errors (might not be playing)
      }
    }

    try {
      const seconds = BigInt(Math.floor(ms / 1000));
      const nanos = Math.round((ms % 1000) * 1_000_000);
      await playerClient.playSongFrom({
        songName: song.name,
        startTime: create(DurationSchema, { seconds, nanos }),
      });
    } catch (e) {
      // The player names why a play was declined by key.
      const declined =
        e instanceof ConnectError
          ? e.metadata.get(rules.play_declined_key())
          : null;
      if (declined === ("already_playing" satisfies PlayDeclined)) {
        error = "Another song is playing. Stop it first.";
      } else {
        error = `Playback failed: ${e instanceof Error ? e.message : e}`;
      }
    }
  }

  async function stopPlayback() {
    try {
      await playerClient.stop({});
    } catch (e) {
      console.error("stop failed:", e);
    }
  }

  async function loadVenueGroups() {
    try {
      const groups = await fetchLightingGroups();
      venueGroups = groups.map((g) => g.name).sort();
      venueGroupsError = "";
    } catch (e: any) {
      venueGroups = [];
      venueGroupsError = e?.message ?? String(e);
    }
  }

  /** Where `file`, a name inside the song's folder, is under the songs
   * root. Every `path` in [[lightFiles]] is one of these: the lighting API
   * takes them, and the server lists the song's files that way. The
   * song.yaml entry is the bare `file`; the parent strips the folder. */
  function rootPath(file: string): string {
    return song.base_dir ? `${song.base_dir}/${file}` : file;
  }

  /** The file a song without lighting gets, named after the song. */
  function defaultLightFilePath(): string {
    const stem = song.name.replace(/[^a-zA-Z0-9_-]/g, "_") || "show";
    return rootPath(`${stem}.light`);
  }

  /** What a song without lighting opens with: one empty show, so the
   * timeline has a lane. It is not a file until something is put in it. */
  function placeholderLightFile(): LightFile {
    return { sequences: [], shows: [{ name: "Main", cues: [] }] };
  }

  /** The file as written, read by the player's own grammar; what the
   *  editor cannot hold (a file that does not parse, or defines what the
   *  show editor does not edit) is an error. */
  function parseLightFile(raw: string, path: string): LightFile {
    const read = rules.document(raw, path);
    if (read.error !== undefined || !read.document) {
      throw new Error(read.error ?? "could not read the file");
    }
    return read.document;
  }

  /** The song's own tempo map, for a file with no tempo block: its
   *  `tempo:` block, else the beat grid of its click track. */
  let songTempoSource = $derived<TempoSource | null>(
    songTempo
      ? { config: songTempo }
      : song.beat_grid
        ? { grid: song.beat_grid }
        : null,
  );

  /** The tempo map the timeline snaps and places against. */
  let tempoSource = $derived(
    tempoSourceOf(mergedLightFile.tempo, songTempoSource),
  );

  /** Why a document is not written: the editor made one the writer
   *  cannot read (never a file's own). */
  const unwritable =
    "the editor's document of this file is not one it can write";

  /** The player's layout of the show as it is being edited: each file
   *  written out and read back by the one parser, with its own path (its
   *  `include`s resolve against its own folder, as the player resolves
   *  them), the files it includes and the song's tempo, as loading the
   *  song would; the files' shows and sequences side by side. */
  let layout = $derived.by(() => {
    const merged: Layout = { shows: [], sequences: [], end_ms: 0 };
    const errors: string[] = [];
    for (const lf of lightFiles) {
      if (lf.parseError) continue;
      const source = rules.document_write(lf.parsed);
      if (source === undefined) {
        errors.push(`${lf.path}: ${unwritable}`);
        continue;
      }
      const laid = rules.layout({
        source,
        path: lf.path,
        layers: $layerNames,
        song_tempo: songTempoSource ?? undefined,
        includes: includeSources,
        until_ms: song.duration_ms || 60000,
      });
      if (laid.error !== undefined) {
        errors.push(
          lightFiles.length > 1 ? `${lf.path}: ${laid.error}` : laid.error,
        );
        continue;
      }
      merged.tempo ??= laid.tempo;
      merged.shows.push(...laid.shows);
      merged.sequences.push(...laid.sequences);
      merged.end_ms = Math.max(merged.end_ms, laid.end_ms);
    }
    if (errors.length > 0) merged.error = errors.join("\n");
    return merged;
  });

  /** The last layout that laid out: what the timeline keeps drawing while
   *  an edit does not lay out, with the error said. */
  let lastGoodLayout = $state<Layout | null>(null);
  $effect(() => {
    if (layout.error === undefined) lastGoodLayout = layout;
  });
  let shownLayout = $derived<Layout>(
    layout.error === undefined
      ? layout
      : { ...(lastGoodLayout ?? layout), error: layout.error },
  );

  /** Fetches every file the loaded files include, and the files those
   *  include, once each; one that cannot be fetched is held with the
   *  reason, so the layout reports the include as the player would. */
  async function loadIncludes() {
    const sources: IncludeSource[] = [];
    const seen: Record<string, true> = {};
    const queue = lightFiles
      .filter((lf) => !lf.parseError)
      .flatMap((lf) => lf.parsed.includes ?? [])
      .map((inc) => inc.path);
    while (queue.length > 0) {
      const path = queue.shift()!;
      if (seen[path]) continue;
      seen[path] = true;
      try {
        const source = await fetchLightingFile(path);
        sources.push({ path, source });
        for (const inc of rules.document(source, path).document?.includes ??
          []) {
          queue.push(inc.path);
        }
      } catch (e: any) {
        sources.push({ path, error: e.message });
      }
    }
    includeSources = sources;
  }

  /** Whether a file has a cue or a sequence in it. */
  function hasContent(lf: LoadedLightFile): boolean {
    return (
      lf.parsed.sequences.length > 0 ||
      lf.parsed.shows.some((s) => s.cues.length > 0)
    );
  }

  /** Whether `lf` is still the placeholder a lighting-less song opened
   * with: not the song's yet, with no cue and no sequence. A tempo alone
   * does not make it a file while another file of the song can carry it
   * (an edit puts the tempo on every file); with no other file it does,
   * as the tempo has to live somewhere. Saving writes an untouched
   * placeholder nowhere, so a song that was only ever opened gets no file. */
  function isUntouchedPlaceholder(lf: LoadedLightFile): boolean {
    if (song.lighting_files.includes(lf.path) || hasContent(lf)) return false;
    if (lf.parsed.tempo == null) return true;
    return lightFiles.some(
      (other) =>
        other !== lf &&
        !other.parseError &&
        (song.lighting_files.includes(other.path) || hasContent(other)),
    );
  }

  async function loadLighting() {
    try {
      error = "";
      dirty = false;
      tab = "timeline";

      const loaded: LoadedLightFile[] = [];
      for (const filePath of song.lighting_files) {
        try {
          const raw = await fetchLightingFile(filePath);
          try {
            const parsed = parseLightFile(raw, filePath);
            loaded.push({ path: filePath, raw, parsed });
          } catch (e: any) {
            loaded.push({
              path: filePath,
              raw,
              parsed: { sequences: [], shows: [] },
              parseError: e.message,
            });
          }
        } catch (e: any) {
          error = `Failed to load ${filePath}: ${e.message}`;
        }
      }
      lightFiles = loaded;

      // If no lighting files exist, create an implicit one so the editor
      // is immediately usable. It only gets written to disk on save.
      if (lightFiles.length === 0) {
        const implicitPath = defaultLightFilePath();
        lightFiles = [
          {
            path: implicitPath,
            raw: "",
            parsed: placeholderLightFile(),
          },
        ];
      }

      rebuildMergedLightFile();
      // The included files' palettes are slots the including file's effects
      // may use.
      if (lightFiles.some((lf) => lf.parsed.includes?.length)) {
        void loadIncludes();
      }
      filesLoaded = true;

      rawFileIndex = 0;
      rawContent = loaded.length > 0 ? loaded[0].raw : "";

      try {
        const wf = await fetchWaveform(song.name);
        waveformTracks = wf.tracks;
      } catch {
        waveformTracks = [];
      }
    } catch (e: any) {
      error = e.message;
    }
  }

  function rebuildMergedLightFile() {
    const allShows: LightShow[] = [];
    const allSequences: Sequence[] = [];
    const allIncludes: Include[] = [];
    let tempo: TempoSection | undefined;

    for (const lf of lightFiles) {
      if (lf.parseError) continue;
      if (!tempo && lf.parsed.tempo) tempo = lf.parsed.tempo;
      allShows.push(...lf.parsed.shows);
      allSequences.push(...lf.parsed.sequences);
      allIncludes.push(...(lf.parsed.includes ?? []));
    }

    mergedLightFile = {
      tempo,
      sequences: allSequences,
      shows: allShows,
      ...(allIncludes.length > 0 ? { includes: allIncludes } : {}),
    };
  }

  function onTimelineChange(lf: LightFile) {
    mergedLightFile = lf;
    dirty = true;
    onchange?.();

    let showOffset = 0;
    let seqOffset = 0;
    for (const loaded of lightFiles) {
      if (loaded.parseError) continue;
      const origShowCount = loaded.parsed.shows.length;
      const origSeqCount = loaded.parsed.sequences.length;

      loaded.parsed = {
        ...(loaded.parsed.includes ? { includes: loaded.parsed.includes } : {}),
        // The timeline holds no palette: the file keeps its own.
        ...(loaded.parsed.palette ? { palette: loaded.parsed.palette } : {}),
        tempo: lf.tempo,
        shows: lf.shows.slice(showOffset, showOffset + origShowCount),
        sequences: lf.sequences.slice(seqOffset, seqOffset + origSeqCount),
      };

      showOffset += origShowCount;
      seqOffset += origSeqCount;
    }

    // If there are no light files yet but we have tempo/shows/sequences to store,
    // auto-create a file so the data is persisted on save.
    const hasOverflow =
      showOffset < lf.shows.length || seqOffset < lf.sequences.length;
    const hasTempoOnly =
      lightFiles.length === 0 && !hasOverflow && lf.tempo != null;

    if (hasOverflow || hasTempoOnly) {
      if (lightFiles.length === 0) {
        const newPath = defaultLightFilePath();
        const shows = lf.shows.slice(showOffset);
        // When auto-creating for tempo-only, add a default show so lanes appear
        if (shows.length === 0) {
          shows.push({ name: "Main", cues: [] });
          // Update the merged file so the timeline renders the new show
          mergedLightFile = { ...lf, shows: [...lf.shows, ...shows] };
        }
        lightFiles = [
          ...lightFiles,
          {
            path: newPath,
            raw: "",
            parsed: {
              tempo: lf.tempo,
              shows,
              sequences: lf.sequences.slice(seqOffset),
            },
          },
        ];
        onaddlightfile?.(newPath);
      } else {
        const first = lightFiles[0];
        if (!first.parseError) {
          first.parsed = {
            ...first.parsed,
            shows: [...first.parsed.shows, ...lf.shows.slice(showOffset)],
            sequences: [
              ...first.parsed.sequences,
              ...lf.sequences.slice(seqOffset),
            ],
          };
        }
      }
    }
  }

  /** A palette edit the player accepted: the file as edited replaces the
   *  loaded one, and the timeline is drawn from it again. */
  function onPaletteChange(index: number, edited: LightFile) {
    const loaded = lightFiles[index];
    if (!loaded || loaded.parseError) return;
    loaded.parsed = edited;
    rebuildMergedLightFile();
    dirty = true;
    onchange?.();
  }

  /** Folds what is typed in the Raw tab into its file, so a save writes
   * it. Text that does not parse fails the save, by name, rather than
   * being left out of it. */
  function flushRaw() {
    if (tab !== "raw") return;
    const lf = lightFiles[rawFileIndex];
    if (!lf || rawContent === lf.raw) return;
    try {
      lf.parsed = parseLightFile(rawContent, lf.path);
    } catch (e: any) {
      throw new Error(`${lf.path.replace(/^.*\//, "")}: ${e.message}`, {
        cause: e,
      });
    }
    lf.raw = rawContent;
    lf.parseError = undefined;
    rebuildMergedLightFile();
    void loadIncludes();
  }

  /** The file as a save writes it: its edits written over the text it
   *  was read from, so only what was edited changes and an untouched file
   *  is as it was. `undefined` when the editor's document is unwritable. */
  function savedText(lf: LoadedLightFile): string | undefined {
    return rules.document_write_over(lf.raw, lf.path, lf.parsed);
  }

  async function writeLightFile(lf: LoadedLightFile) {
    const content = savedText(lf);
    if (content === undefined) throw new Error(`${lf.path}: ${unwritable}`);
    await saveLightingFile(lf.path, content);
    lf.raw = content;
  }

  /** Saves the song's lighting files around the song.yaml save, in two
   * calls by the parent's Save button. "before" the config save: files
   * not yet the song's are written and registered, so the reload that
   * save starts finds them on disk. "after" it: files the song already
   * had are written, checked against the tempo the saved config loads
   * them with, and removed files are deleted, their entries gone from
   * the config by then. A failure in either leaves the rest for a retry.
   * "files", for the auto-save before a play-from, writes every file
   * and deletes nothing: the config still names the removed ones. */
  export async function saveLightingFiles(phase: "before" | "after" | "files") {
    if (phase !== "after") {
      flushRaw();
      for (const lf of lightFiles) {
        if (lf.parseError || isUntouchedPlaceholder(lf)) continue;
        if (song.lighting_files.includes(lf.path)) continue;
        onaddlightfile?.(lf.path);
        await writeLightFile(lf);
      }
    }
    if (phase !== "before") {
      for (const lf of lightFiles) {
        if (lf.parseError || !song.lighting_files.includes(lf.path)) continue;
        await writeLightFile(lf);
      }
    }
    if (phase === "after") {
      while (pendingDeletes.length > 0) {
        await deleteLightingFile(pendingDeletes[0]);
        pendingDeletes = pendingDeletes.slice(1);
      }
    }
    if (phase !== "before") dirty = pendingDeletes.length > 0;
  }

  function switchToRaw() {
    if (lightFiles.length > 0 && !lightFiles[rawFileIndex]?.parseError) {
      rawContent =
        savedText(lightFiles[rawFileIndex]) ?? lightFiles[rawFileIndex].raw;
    }
    tab = "raw";
  }

  function switchToTimeline() {
    if (tab === "raw" && lightFiles.length > 0) {
      try {
        const parsed = parseLightFile(
          rawContent,
          lightFiles[rawFileIndex].path,
        );
        lightFiles[rawFileIndex].parsed = parsed;
        lightFiles[rawFileIndex].raw = rawContent;
        lightFiles[rawFileIndex].parseError = undefined;
        rebuildMergedLightFile();
        void loadIncludes();
      } catch (e: any) {
        error = `Parse error: ${e.message}. Fix in Raw DSL tab.`;
        return;
      }
    }
    tab = "timeline";
  }

  function onRawInput(e: Event) {
    rawContent = (e.target as HTMLTextAreaElement).value;
    dirty = true;
    onchange?.();
    validationResult = null;
  }

  function selectRawFile(index: number) {
    if (lightFiles[rawFileIndex] && !lightFiles[rawFileIndex].parseError) {
      try {
        lightFiles[rawFileIndex].parsed = parseLightFile(
          rawContent,
          lightFiles[rawFileIndex].path,
        );
        lightFiles[rawFileIndex].raw = rawContent;
      } catch {
        // Keep old
      }
    }
    rawFileIndex = index;
    const lf = lightFiles[index];
    // With the edits made to it since, as switching to the raw tab shows it.
    if (!lf) rawContent = "";
    else if (lf.parseError) rawContent = lf.raw;
    else rawContent = savedText(lf) ?? lf.raw;
  }

  async function handleValidate() {
    try {
      validationResult = await validateLighting(
        rawContent,
        song.name,
        lightFiles[rawFileIndex]?.path,
      );
    } catch (e: any) {
      validationResult = { valid: false, errors: [e.message] };
    }
  }

  async function addLightFile() {
    if (pbState.locked) {
      error = $t("common.locked");
      return;
    }
    const name = await showPrompt($t("songLighting.addDslPrompt"));
    if (!name) return;
    // A name, in the song's folder: no path in it.
    if (/[\\/]/.test(name) || name === "..") {
      error = $t("songLighting.badFileName");
      return;
    }
    // A light show file in any case (`songs::FileKind`): `Show.LIGHT` is
    // kept as named, as the player reads it.
    const fileName = isLightShowFile(name) ? name : `${name}.light`;
    const showName = withoutExtension(fileName);
    // One show of the file's name, with an empty cue at 0, as the player's
    // writer writes it.
    const defaultContent =
      rules.document_write({
        sequences: [],
        shows: [{ name: showName, cues: [emptyCue(absoluteTimestamp(0))] }],
      }) ?? "";

    const fullPath = rootPath(fileName);
    // The song's own name is the placeholder's; naming the first file so
    // fills the placeholder in. Any other file already there stays.
    const existing = lightFiles.findIndex((lf) => lf.path === fullPath);
    if (existing >= 0 && !isUntouchedPlaceholder(lightFiles[existing])) {
      error = $t("songLighting.fileExists", { values: { name: fileName } });
      return;
    }

    try {
      const parsed = parseLightFile(defaultContent, fullPath);
      // Inherit tempo from current merged state so it isn't lost
      if (mergedLightFile.tempo && !parsed.tempo) {
        parsed.tempo = mergedLightFile.tempo;
      }
      const entry = { path: fullPath, raw: defaultContent, parsed };
      lightFiles =
        existing >= 0
          ? lightFiles.map((lf, i) => (i === existing ? entry : lf))
          : [...lightFiles, entry];
      rebuildMergedLightFile();
      onaddlightfile?.(fullPath);
      dirty = true;
      onchange?.();
    } catch (e: any) {
      error = e.message;
    }
  }

  async function removeLightFile(index: number) {
    const lf = lightFiles[index];
    if (!lf) return;
    if (pbState.locked) {
      error = $t("common.locked");
      return;
    }
    const confirmed = await showConfirm(
      $t("songLighting.confirmRemove", {
        values: { name: lf.path.replace(/^.*\//, "") },
      }),
    );
    if (!confirmed) return;

    pendingDeletes = [...pendingDeletes, lf.path];
    onremovelightfile?.(lf.path);
    lightFiles = lightFiles.filter((_, i) => i !== index);
    rebuildMergedLightFile();
    dirty = true;
    onchange?.();
  }

  async function handleFileUpload(files: File[], mode: "dsl" | "midi") {
    uploading = true;
    try {
      for (const file of files) {
        let fileName = file.name;
        if (mode === "midi" && !fileName.startsWith("dmx_")) {
          fileName = `dmx_${fileName}`;
        }
        const renamedFile = new File([file], fileName, { type: file.type });
        await uploadTrack(song.name, renamedFile);
      }
      onreload();
    } catch (err: any) {
      error = err.message;
    } finally {
      uploading = false;
    }
  }

  async function handleBrowseImport(paths: string[]) {
    showFileBrowser = false;
    if (paths.length === 0) return;
    try {
      for (const path of paths) {
        let filename = path.split("/").pop() ?? path;
        if (!filename.startsWith("dmx_") && isMidiFile(filename)) {
          filename = `dmx_${filename}`;
        }
        await importFileToSong(song.name, path, filename);
      }
      onreload();
    } catch (err: any) {
      error = err.message;
    }
  }

  let initialized = false;
  $effect(() => {
    // Only run once on mount — not on every state change.
    if (initialized) return;
    initialized = true;
    loadLighting();
    loadVenueGroups();
    return () => {
      stopInterpolation();
    };
  });
</script>

<div class="lighting-section">
  {#if !$watchConnected}
    <div class="warn-banner">
      {$t("songLighting.notConnected")}
    </div>
  {/if}
  {#if error}
    <div class="error-banner">
      {error}
      <button class="error-dismiss" onclick={() => (error = "")}>
        &#10005;
      </button>
    </div>
  {/if}

  <div class="detail-toolbar">
    <div class="tab-btns">
      <button
        class="tab-btn"
        class:active={tab === "timeline"}
        onclick={switchToTimeline}
      >
        {$t("songLighting.timeline")}
      </button>
      <button
        class="tab-btn"
        class:active={tab === "raw"}
        onclick={switchToRaw}
      >
        {$t("songLighting.rawDsl")}
      </button>
    </div>

    <div class="file-info">
      {$t("songLighting.dslCount", { values: { count: lightFiles.length } })}
      {#if song.midi_dmx_files.length > 0}
        {$t("songLighting.midiDmxCount", {
          values: { count: song.midi_dmx_files.length },
        })}
      {/if}
      <button class="btn btn-sm" onclick={addLightFile}>
        {$t("songLighting.addDsl")}
      </button>
      <button class="btn btn-sm" onclick={() => (showMidiDmxModal = true)}>
        {$t("songLighting.midiDmxBtn")}
      </button>
    </div>
  </div>

  {#if lightFiles.length > 0}
    <div class="light-file-list">
      {#each lightFiles as lf, i (lf.path)}
        <div class="light-file-entry">
          <span class="light-file-name" title={lf.path}>
            {lf.path.replace(/^.*\//, "")}
          </span>
          {#if lf.parseError}
            <span class="light-file-error" title={lf.parseError}>
              {$t("songLighting.parseError")}
            </span>
          {/if}
          <button
            class="light-file-remove"
            title={$t("songLighting.removeFile")}
            onclick={() => removeLightFile(i)}
          >
            &#10005;
          </button>
        </div>
      {/each}
    </div>
  {/if}

  {#if lightFiles.some((f) => f.parseError)}
    <div class="error-banner">
      {$t("songLighting.parseErrors")}
    </div>
  {/if}

  {#if tab === "timeline"}
    {#if $isPhone}
      <LightingSummary lightFile={mergedLightFile} />
    {:else}
      {#if venueGroupsError}
        <div class="error-banner" data-testid="venue-groups-error">
          {venueGroupsError}
        </div>
      {/if}
      {#if shownLayout.error !== undefined}
        <div class="error-banner" data-testid="layout-error">
          {shownLayout.error}
        </div>
      {/if}
      <details class="palette-card" data-testid="palette-card">
        <summary>
          {$t("palette.title")}
          <span class="palette-count" data-testid="palette-count">
            {paletteSlots.length}
          </span>
        </summary>
        <p class="palette-hint">{$t("palette.hint")}</p>
        {#each lightFiles as lf, i (lf.path)}
          {#if !lf.parseError}
            <PalettePanel
              file={lf.parsed}
              fileName={lightFiles.length > 1 ? lf.path : undefined}
              idPrefix={`palette-${i}`}
              onchange={(edited) => onPaletteChange(i, edited)}
            />
          {/if}
        {/each}
      </details>
      <TimelineEditor
        lightFile={mergedLightFile}
        layout={shownLayout}
        {tempoSource}
        groups={venueGroups}
        {sequenceNames}
        songDurationMs={song.duration_ms}
        {waveformTracks}
        songName={song.name}
        hasBeatGrid={!!song.beat_grid}
        hasMidi={song.has_midi}
        songTempo={songTempo ? (configToSection(songTempo) ?? null) : null}
        {initialCursorMs}
        {isPlaying}
        {playheadMs}
        onchange={onTimelineChange}
        onplay={playFromMs}
        onstop={stopPlayback}
      />
    {/if}
  {:else if tab === "raw"}
    <div class="raw-editor">
      {#if lightFiles.length > 1}
        <div class="raw-file-tabs">
          {#each lightFiles as lf, i (lf.path)}
            <button
              class="raw-file-tab"
              class:active={rawFileIndex === i}
              class:has-error={!!lf.parseError}
              onclick={() => selectRawFile(i)}
            >
              {lf.path}
            </button>
          {/each}
        </div>
      {:else if lightFiles.length === 1}
        <div class="raw-file-label">{lightFiles[0].path}</div>
      {:else}
        <p class="muted">{$t("songLighting.noLightFiles")}</p>
      {/if}

      {#if lightFiles.length > 0}
        <textarea
          class="raw-textarea"
          value={rawContent}
          oninput={onRawInput}
          spellcheck="false"></textarea>
        <div class="raw-actions">
          <button class="btn btn-sm" onclick={handleValidate}>
            {$t("common.validate")}
          </button>
          {#if validationResult}
            {#if validationResult.valid}
              <span class="validation-ok">{$t("common.valid")}</span>
            {:else}
              <div class="validation-errors">
                {#each validationResult.errors ?? [] as err, i (i)}
                  <div class="validation-error">{err}</div>
                {/each}
              </div>
            {/if}
          {/if}
        </div>
      {/if}
    </div>
  {/if}
</div>

{#if showMidiDmxModal}
  <div
    class="modal-overlay"
    onclick={() => (showMidiDmxModal = false)}
    onkeydown={(e) => e.key === "Escape" && (showMidiDmxModal = false)}
    role="dialog"
    aria-label="MIDI DMX Files"
    tabindex="-1"
  >
    <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
    <div
      class="modal"
      onclick={(e) => e.stopPropagation()}
      onkeydown={(e) => e.stopPropagation()}
      role="document"
    >
      <div class="modal-header">
        <h3>{$t("songLighting.midiDmxFiles")}</h3>
        <span class="modal-song">{song.name}</span>
        <button class="btn btn-sm" onclick={() => (showMidiDmxModal = false)}>
          {$t("common.close")}
        </button>
      </div>
      <div class="modal-body">
        {#if song.midi_dmx_files.length > 0}
          <div class="modal-section">
            <span class="modal-section-label">
              {$t("songLighting.currentFiles")}
            </span>
            <div class="midi-dmx-files">
              {#each song.midi_dmx_files as lf (lf)}
                <span class="midi-dmx-file" title={lf}>
                  {lf.replace(/^.*\//, "")}
                </span>
              {/each}
            </div>
          </div>
        {:else}
          <p class="muted">{$t("songLighting.noMidiDmxFiles")}</p>
        {/if}
        <div class="modal-section">
          <span class="modal-section-label">{$t("songLighting.upload")}</span>
          <FileUpload
            accept={midiAccept()}
            label={uploading
              ? $t("common.uploading")
              : $t("songLighting.dropMidiDmx")}
            onupload={(files) => handleFileUpload(files, "midi")}
          />
        </div>
        <div class="modal-section">
          <span class="modal-section-label">
            {$t("songLighting.importFromFs")}
          </span>
          <button class="btn" onclick={() => (showFileBrowser = true)}>
            {$t("songLighting.browseServer")}
          </button>
        </div>
      </div>
    </div>
  </div>
{/if}

{#if showFileBrowser}
  <div class="modal-overlay">
    <div class="modal modal-browser">
      <FileBrowser
        filter={["midi"]}
        onselect={handleBrowseImport}
        oncancel={() => (showFileBrowser = false)}
      />
    </div>
  </div>
{/if}

<style>
  .palette-card {
    margin-bottom: 12px;
    padding: 8px 12px;
    border: 1px solid var(--card-border);
    border-radius: var(--nc-radius-md);
    background: var(--inset-bg);
  }
  .palette-card summary {
    cursor: pointer;
    font-family: var(--nc-font-sans);
    font-weight: 700;
    font-size: 11px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--nc-fg-2);
  }
  .palette-count {
    margin-left: 6px;
    font-family: var(--nc-font-mono);
    color: var(--nc-fg-1);
  }
  .palette-hint {
    margin: 8px 0;
    font-size: 13px;
    color: var(--nc-fg-2);
  }
  .lighting-section {
    display: flex;
    flex-direction: column;
    gap: 12px;
    min-height: calc(100vh - 280px);
  }
  .light-file-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .light-file-entry {
    display: flex;
    align-items: center;
    gap: 4px;
    font-size: 12px;
    font-family: var(--mono);
    color: var(--text-muted);
    background: rgba(255, 255, 255, 0.04);
    padding: 2px 6px;
    border-radius: 3px;
    border: 1px solid var(--border);
  }
  .light-file-name {
    max-width: 200px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .light-file-error {
    color: var(--red);
    font-size: 11px;
  }
  .light-file-remove {
    background: none;
    border: none;
    color: var(--text-muted);
    cursor: pointer;
    font-size: 12px;
    padding: 0 2px;
    opacity: 0.5;
    line-height: 1;
  }
  .light-file-remove:hover {
    opacity: 1;
    color: var(--red);
  }
  .warn-banner {
    background: rgba(234, 179, 8, 0.15);
    color: #eab308;
    padding: 6px 12px;
    border-radius: 6px;
    font-size: 13px;
  }
  .error-banner {
    background: rgba(220, 38, 38, 0.15);
    color: #ef4444;
    padding: 8px 12px;
    border-radius: 6px;
    font-size: 14px;
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .error-dismiss {
    background: none;
    border: none;
    color: inherit;
    cursor: pointer;
    font-size: 15px;
    padding: 0 4px;
    margin-left: 8px;
    opacity: 0.7;
  }
  .error-dismiss:hover {
    opacity: 1;
  }
  .detail-toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    row-gap: 8px;
    flex-wrap: wrap;
  }
  .tab-btns {
    display: flex;
    gap: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
  }
  .tab-btn {
    background: var(--bg-input);
    border: none;
    color: var(--text-muted);
    font-size: 13px;
    padding: 4px 12px;
    cursor: pointer;
  }
  .tab-btn.active {
    background: var(--accent);
    color: white;
  }
  .tab-btn:not(.active):hover {
    background: rgba(255, 255, 255, 0.06);
  }
  .file-info {
    font-size: 13px;
    color: var(--text-muted);
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .muted {
    color: var(--text-muted);
    font-size: 14px;
  }
  .raw-editor {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .raw-file-tabs {
    display: flex;
    gap: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    overflow: hidden;
    align-self: flex-start;
  }
  .raw-file-tab {
    background: var(--bg-input);
    border: none;
    border-right: 1px solid var(--border);
    color: var(--text-muted);
    font-size: 12px;
    padding: 4px 10px;
    cursor: pointer;
    font-family: var(--mono);
  }
  .raw-file-tab:last-child {
    border-right: none;
  }
  .raw-file-tab.active {
    background: var(--accent);
    color: white;
  }
  .raw-file-tab.has-error {
    color: var(--red);
  }
  .raw-file-label {
    font-size: 12px;
    font-family: var(--mono);
    color: var(--text-muted);
    padding: 4px 0;
  }
  .raw-textarea {
    min-height: 300px;
    background: var(--bg-input);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    color: var(--text);
    font-family: var(--mono);
    font-size: 14px;
    padding: 12px;
    resize: vertical;
    tab-size: 4;
    line-height: 1.5;
  }
  .raw-textarea:focus {
    border-color: var(--border-focus);
    outline: none;
  }
  .raw-actions {
    display: flex;
    align-items: flex-start;
    gap: 8px;
  }
  .validation-ok {
    color: var(--green);
    font-size: 14px;
    padding: 4px 0;
  }
  .validation-errors {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .validation-error {
    color: var(--red);
    font-size: 13px;
    font-family: var(--mono);
  }
  .modal-overlay {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    bottom: 0;
    background: rgba(0, 0, 0, 0.6);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: 200;
    padding: 24px;
  }
  .modal {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: var(--radius-lg);
    width: 100%;
    max-width: 560px;
    max-height: 80vh;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }
  .modal-browser {
    max-width: 700px;
  }
  .modal-header {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 12px 16px;
    border-bottom: 1px solid var(--border);
  }
  .modal-header h3 {
    margin: 0;
    font-size: 15px;
  }
  .modal-song {
    font-size: 13px;
    color: var(--text-muted);
    flex: 1;
  }
  .modal-body {
    padding: 16px;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .modal-section {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .modal-section-label {
    font-size: 12px;
    color: var(--text-muted);
    text-transform: uppercase;
    letter-spacing: 0.5px;
    font-weight: 600;
  }
  .midi-dmx-files {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
  }
  .midi-dmx-file {
    font-size: 12px;
    font-family: var(--mono);
    color: var(--text-muted);
    background: rgba(255, 255, 255, 0.04);
    padding: 2px 6px;
    border-radius: 3px;
    border: 1px solid var(--border);
  }
</style>
