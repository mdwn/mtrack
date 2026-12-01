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
    AudioDeviceInfo,
    MetronomeSounds,
    MidiDeviceInfo,
  } from "../gen/rules/mtrack_rules";
  import { t } from "svelte-i18n";
  import { get } from "svelte/store";
  import { SvelteSet } from "svelte/reactivity";
  import YAML from "yaml";
  import {
    fetchConfigStore,
    fetchAudioDevices,
    fetchMidiDevices,
    deleteProfile,
    updateSamples,
    updateMetronomeDefaults,
    deleteProfileFile,
    ConflictError,
    type ProfileDraft,
    uploadSampleFile,
  } from "../lib/api/config";
  import type { ProfileFileInfo } from "../gen/rules/mtrack_rules";
  import { fetchSongs } from "../lib/api/songs";
  import { showConfirm, showPrompt } from "../lib/dialog.svelte";
  import { guardUnsaved } from "../lib/dirtyGuard";
  import {
    fileProfileLabel,
    inlineProfileName,
    profileRouteMessage,
    resolveProfileRoute,
    loadProfileFileList,
    readProfileVersioned,
    writeProfile,
  } from "../lib/profileStore";
  import { playbackStore } from "../lib/ws/stores";
  import {
    reloadNotice,
    settleNotice,
    type ReloadNotice,
  } from "../lib/configReload";
  import ProfileCard from "../components/config/ProfileCard.svelte";
  import ProfileEditor from "../components/config/ProfileEditor.svelte";
  import SamplesSection, {
    type SampleBrowseTarget,
  } from "../components/config/SamplesSection.svelte";
  import MetronomeSection from "../components/config/MetronomeSection.svelte";
  import type { SoundRole } from "../lib/metronomePresets";
  import FileBrowser from "../components/songs/FileBrowser.svelte";
  import Tooltip from "../components/config/Tooltip.svelte";

  interface Props {
    currentHash: string;
  }

  let { currentHash }: Props = $props();

  // Parse: #/config, #/config/ProfileName, #/config/ProfileName/section
  let routeProfile = $derived.by(() => {
    const prefix = "#/config/";
    if (!currentHash.startsWith(prefix) || currentHash.length <= prefix.length)
      return null;
    const rest = decodeURIComponent(currentHash.slice(prefix.length));
    const slashIdx = rest.indexOf("/");
    return slashIdx >= 0 ? rest.slice(0, slashIdx) : rest;
  });

  let routeSection = $derived.by(() => {
    const prefix = "#/config/";
    if (!currentHash.startsWith(prefix)) return undefined;
    const rest = decodeURIComponent(currentHash.slice(prefix.length));
    const slashIdx = rest.indexOf("/");
    if (slashIdx < 0) return undefined;
    return rest.slice(slashIdx + 1) as string;
  });

  let configYaml = $state("");
  let checksum = $state("");
  let profiles = $state<ProfileDraft[]>([]);
  let selectedIndex = $state<number | null>(null);
  let isNew = $state(false);
  let loading = $state(true);
  let error = $state("");
  let saving = $state(false);
  let saveMsg = $state("");
  let saveOk = $state(false);
  /** A save's reload waiting for playback to stop, or why it failed. */
  let saveNotice = $state<ReloadNotice | null>(null);

  // A deferred notice goes once the reload it waits for has started.
  $effect(() => {
    const reloads = {
      started: $playbackStore.hardware_reload_started,
      refused: $playbackStore.hardware_reload_refused,
      process: $playbackStore.process_id,
    };
    saveNotice = settleNotice(saveNotice, reloads);
    samplesNotice = settleNotice(samplesNotice, reloads);
    metronomeNotice = settleNotice(metronomeNotice, reloads);
  });
  let dirty = $state(false);
  let audioDevices = $state<AudioDeviceInfo[]>([]);
  let midiDevices = $state<MidiDeviceInfo[]>([]);
  let trackNames = $state<string[]>([]);

  // Suppresses the URL-based auto-select effect after programmatic navigation.
  let suppressAutoSelect = false;

  // File-based profiles mode
  let profilesDir = $state<string | null>(null);
  let profileFiles = $state<ProfileFileInfo[]>([]);
  let selectedFilename = $state<string | null>(null);
  /** The version of the profile file as read; a save made after the file
   *  changed elsewhere is refused. Null for a file not yet written. */
  let fileVersion: string | null = null;

  // Samples file awareness
  let samplesFile = $state<string | null>(null);

  async function loadConfig() {
    try {
      loading = true;
      error = "";
      const snapshot = await fetchConfigStore();
      configYaml = snapshot.yaml;
      checksum = snapshot.checksum;
      parseProfiles();
      if (profilesDir) {
        await loadProfileFiles();
      }
    } catch (e: any) {
      error = e.message;
    } finally {
      loading = false;
    }
  }

  let sampleNames = $state<string[]>([]);
  let samplesMap = $state<Record<string, any>>({});
  let samplesDirty = $state(false);
  let samplesSaving = $state(false);
  let samplesSaveMsg = $state("");
  let samplesNotice = $state<ReloadNotice | null>(null);
  let samplesSaveOk = $state(false);
  let samplesSnapshot = $state("");
  let maxSampleVoices = $state<number | undefined>(undefined);
  let maxSampleVoicesSnapshot = $state<number | undefined>(undefined);

  // Player-wide metronome defaults (mtrack.yaml `metronome.sounds`).
  let metronomeSounds = $state<MetronomeSounds | null>(null);
  let metronomeEnabled = $state(false);
  let metronomeVolume = $state<number | null>(null);
  let metronomeSnapshot = $state("");
  let metronomeDirty = $state(false);
  let metronomeSaving = $state(false);
  let metronomeSaveMsg = $state("");
  let metronomeNotice = $state<ReloadNotice | null>(null);
  let metronomeSaveOk = $state(false);

  // One predicate for in-app navigation and the browser's leave prompt:
  // the prompt's own copy left the metronome out.
  $effect(() =>
    guardUnsaved(
      () => dirty || samplesDirty || metronomeDirty,
      get(t)("config.discardUnsaved"),
    ),
  );

  /** The editors whose edits a re-read of the config leaves as they are:
   *  each holds changes not saved yet. */
  interface Kept {
    profiles?: boolean;
    samples?: boolean;
    metronome?: boolean;
  }

  /** The config's sections into their editors, but those `keep` names,
   *  which keep their edits (and stay dirty). */
  function parseProfiles(keep: Kept = {}) {
    try {
      const parsed = YAML.parse(configYaml);
      profilesDir = parsed?.profiles_dir || null;
      samplesFile = parsed?.samples_file || null;
      if (!profilesDir && !keep.profiles) {
        profiles = parsed?.profiles || [];
      }
      if (!keep.samples) takeSamples(parsed);
      if (!keep.metronome) takeMetronome(parsed);
    } catch {
      profiles = [];
      samplesMap = {};
      sampleNames = [];
      maxSampleVoices = undefined;
      maxSampleVoicesSnapshot = undefined;
    }
  }

  /** The config's sample definitions into the samples editor, clean. */
  function takeSamples(parsed: any) {
    const samples = parsed?.samples;
    if (samples && typeof samples === "object") {
      samplesMap = samples;
      sampleNames = Object.keys(samples).sort();
    } else {
      samplesMap = {};
      sampleNames = [];
    }
    samplesSnapshot = JSON.stringify(samplesMap);
    maxSampleVoices =
      typeof parsed?.max_sample_voices === "number"
        ? parsed.max_sample_voices
        : undefined;
    maxSampleVoicesSnapshot = maxSampleVoices;
    samplesDirty = false;
  }

  /** The config's metronome defaults into their editor, clean. */
  function takeMetronome(parsed: any) {
    metronomeSounds = parsed?.metronome?.sounds ?? null;
    metronomeEnabled = parsed?.metronome?.enabled === true;
    metronomeVolume = parsed?.metronome?.volume ?? null;
    metronomeSnapshot = metronomeState();
    metronomeDirty = false;
  }

  /** The metronome editor's values, as its snapshot holds them. */
  function metronomeState(): string {
    return JSON.stringify([metronomeSounds, metronomeEnabled, metronomeVolume]);
  }

  async function loadProfileFiles() {
    profileFiles = await loadProfileFileList();
  }

  /** What the list says when the route names a profile file that is not
   *  there (deleted, or differing only in case): it is not opened, and no
   *  other file is opened in its place. */
  const routeMissing = $derived(
    profilesDir &&
      routeProfile &&
      !loading &&
      !isNew &&
      selectedFilename === null &&
      !resolveProfileRoute(routeProfile, addressable(profileFiles))
      ? profileRouteMessage(
          routeProfile,
          profileFiles.map((f) => f.file),
          $t,
        )
      : null,
  );

  /** The full file names of the profile files the API can address. */
  function addressable(files: ProfileFileInfo[]): string[] {
    return files.filter((f) => f.addressable).map((f) => f.file);
  }

  async function loadDevices() {
    const [audioResult, midiResult] = await Promise.allSettled([
      fetchAudioDevices(),
      fetchMidiDevices(),
    ]);
    if (audioResult.status === "fulfilled") {
      audioDevices = audioResult.value;
    } else {
      console.error("Failed to load audio devices:", audioResult.reason);
    }
    if (midiResult.status === "fulfilled") {
      midiDevices = midiResult.value;
    } else {
      console.error("Failed to load MIDI devices:", midiResult.reason);
    }
  }

  async function loadTrackNames() {
    try {
      const result = await fetchSongs();
      const names = new SvelteSet<string>();
      for (const song of result.songs) {
        for (const track of song.tracks) {
          names.add(track);
        }
      }
      // Always include special mtrack tracks in the suggestions.
      names.add("mtrack:looping");
      trackNames = [...names].sort();
    } catch (e: any) {
      console.error("Failed to load track names:", e);
    }
  }

  // --- Draft (unsaved new profile) lifecycle ---

  // Marks the current selection as a brand-new unsaved draft and syncs the
  // URL. The selection-sync effect runs once before currentHash catches up
  // with the hashchange event, so suppress that stale cycle — otherwise it
  // clears the fresh selection and its isNew flag.
  function startDraft(urlName: string) {
    isNew = true;
    dirty = false;
    saveMsg = "";
    saveNotice = null;
    saveOk = false;
    suppressAutoSelect = true;
    updateConfigUrl(urlName);
  }

  // Drops an unsaved draft from the inline profiles list so it can't be
  // re-selected and saved via the update path (the backend never had it).
  // File-mode drafts live only in scratch state, so there's nothing to drop.
  function discardDraft() {
    if (isNew && selectedIndex !== null && !profilesDir) {
      profiles.splice(selectedIndex, 1);
    }
  }

  // --- File-based profile operations ---

  async function selectFileProfile(filename: string, section?: string) {
    saving = false;
    saveMsg = "";
    saveNotice = null;
    saveOk = false;
    dirty = false;
    isNew = false;
    try {
      const { profile, version } = await readProfileVersioned(
        { kind: "file", filename },
        [],
      );
      selectedFilename = filename;
      fileVersion = version;
      selectedIndex = 0;
      profiles = [profile];

      updateConfigUrl(filename, section);
    } catch (e: any) {
      error = e.message;
    }
  }

  async function addNewFileProfile() {
    const name = await showPrompt(get(t)("config.profileFilenamePrompt"));
    if (!name) return;
    const empty: ProfileDraft = {};
    profiles = [empty];
    selectedIndex = 0;
    selectedFilename = name;
    fileVersion = null;
    // The draft is addressed by what was typed (`stage.yml`), not its
    // stem, which would resolve to another file (`stage.yaml`).
    startDraft(name);
  }

  async function saveFileProfile() {
    if (selectedIndex === null || !selectedFilename) return;
    if ($playbackStore.locked) {
      saveMsg = get(t)("common.locked");
      return;
    }
    saving = true;
    saveMsg = "";
    saveNotice = null;
    saveOk = false;
    try {
      const index = selectedIndex;
      const file = selectedFilename;
      const sent = JSON.stringify(profiles[index]);
      // A new profile's save is only a create: one reaching a file already
      // there is refused rather than merged into it.
      const written = await writeProfile(
        { kind: "file", filename: selectedFilename },
        profiles[index],
        checksum,
        isNew,
        fileVersion,
      );
      // Another profile opened while the save was in flight keeps its own
      // version and state: this answer is not its.
      if (selectedFilename !== file || selectedIndex !== index) return;
      fileVersion = written.version;

      isNew = false;
      // An edit made while the save was in flight stays unsaved.
      dirty = JSON.stringify(profiles[index]) !== sent;
      showSaved(reloadNotice(written.reload));
      // Select the file the save went to, as listed (a new `stage` is
      // `stage.yaml`), in the same step as the list arrives, so the route
      // names that file and nothing re-selects it, which would clear the
      // saved notice.
      const files = await loadProfileFileList();
      const saved = resolveProfileRoute(selectedFilename, addressable(files));
      profileFiles = files;
      if (saved) {
        selectedFilename = saved;
        if (routeProfile !== saved) updateConfigUrl(saved, routeSection);
      }
    } catch (e: any) {
      if (e instanceof ConflictError && selectedFilename && !isNew) {
        // The profile file changed since it was opened: reload it and leave
        // the change to be made again. (A new profile's save is a create,
        // which has no version to have changed: it is refused because its
        // name reaches a file, and says so, leaving the draft.)
        await selectFileProfile(selectedFilename);
        saveMsg = get(t)("lighting.groups.changedElsewhere");
      } else {
        saveMsg = e.message;
      }
    } finally {
      saving = false;
    }
  }

  async function removeFileProfile() {
    if (!selectedFilename) return;
    if ($playbackStore.locked) {
      saveMsg = get(t)("common.locked");
      return;
    }
    if (!(await showConfirm(get(t)("config.deleteProfile"), { danger: true })))
      return;
    saving = true;
    saveMsg = "";
    saveNotice = null;
    try {
      saveNotice = reloadNotice(await deleteProfileFile(selectedFilename));
      suppressAutoSelect = true;
      selectedIndex = null;
      selectedFilename = null;
      updateConfigUrl();
      isNew = false;
      dirty = false;
      await loadProfileFiles();
    } catch (e: any) {
      saveMsg = e.message;
    } finally {
      saving = false;
    }
  }

  async function goBackFile() {
    if (dirty && !(await showConfirm(get(t)("config.discardUnsaved")))) return;
    suppressAutoSelect = true;
    selectedIndex = null;
    selectedFilename = null;
    isNew = false;
    dirty = false;
    updateConfigUrl();
    saveMsg = "";
    saveNotice = null;
    saveOk = false;
  }

  // --- Inline profile operations ---

  function selectProfile(index: number, section?: string) {
    selectedIndex = index;
    isNew = false;

    dirty = false;
    saveMsg = "";
    saveNotice = null;
    saveOk = false;
    const name = inlineProfileName(profiles[index], index);
    updateConfigUrl(name, section);
  }

  function addNewProfile() {
    const empty: ProfileDraft = {};
    profiles.push(empty);
    selectedIndex = profiles.length - 1;
    startDraft(`Profile #${selectedIndex}`);
  }

  async function goBack() {
    if (dirty && !(await showConfirm(get(t)("config.discardUnsaved")))) return;
    suppressAutoSelect = true;
    discardDraft();
    selectedIndex = null;
    isNew = false;
    dirty = false;
    saveMsg = "";
    saveNotice = null;
    saveOk = false;
    updateConfigUrl();
  }

  function onProfileChange() {
    if (selectedIndex !== null) {
      dirty = true;
    }
  }

  /** Says a profile save was made: "Saved" for a moment, or, when its
   *  hardware reload waits for playback to stop or failed, that notice
   *  until the next save. */
  function showSaved(notice: ReloadNotice | null) {
    saveNotice = notice;
    if (!notice) {
      saveOk = true;
      setTimeout(() => (saveOk = false), 2000);
    }
  }

  /** The config as a save answered it, into the editors that hold no
   *  unsaved edits; `keep` adds those that do because of the save itself
   *  (an edit made while it was in flight). */
  function applySnapshot(
    snapshot: { yaml: string; checksum: string },
    keep: Kept = {},
  ) {
    configYaml = snapshot.yaml;
    checksum = snapshot.checksum;
    parseProfiles({
      profiles: dirty || keep.profiles,
      samples: samplesDirty || keep.samples,
      metronome: metronomeDirty || keep.metronome,
    });
  }

  async function saveProfile() {
    if (selectedIndex === null) return;
    if ($playbackStore.locked) {
      saveMsg = get(t)("common.locked");
      return;
    }
    saving = true;
    saveMsg = "";
    saveNotice = null;
    saveOk = false;
    try {
      const profile = profiles[selectedIndex];
      const index = selectedIndex;
      const sent = JSON.stringify(profile);
      const written = await writeProfile(
        { kind: "inline", index },
        profile,
        checksum,
        isNew,
      );
      // An edit made while the save was in flight stays, unsaved: the
      // answer's config is not read over it. Another profile opened
      // meanwhile keeps its own state.
      if (selectedIndex === index) {
        dirty = JSON.stringify(profiles[index]) !== sent;
      }
      const snapshot = written.snapshot;
      if (snapshot) applySnapshot(snapshot);
      isNew = false;
      showSaved(reloadNotice(written.reload));
    } catch (e: any) {
      saveMsg = e.message;
    } finally {
      saving = false;
    }
  }

  async function removeProfile() {
    if (selectedIndex === null) return;
    if ($playbackStore.locked) {
      saveMsg = get(t)("common.locked");
      return;
    }
    if (!(await showConfirm(get(t)("config.deleteProfile"), { danger: true })))
      return;
    saving = true;
    saveMsg = "";
    saveNotice = null;
    try {
      const snapshot = await deleteProfile(selectedIndex, checksum);
      // The removed profile's edits go with it (the delete was confirmed):
      // the list is read again.
      dirty = false;
      applySnapshot(snapshot);
      saveNotice = reloadNotice(snapshot);
      selectedIndex = null;
      isNew = false;
    } catch (e: any) {
      saveMsg = e.message;
    } finally {
      saving = false;
    }
  }

  function onSamplesChange() {
    samplesDirty =
      JSON.stringify(samplesMap) !== samplesSnapshot ||
      maxSampleVoices !== maxSampleVoicesSnapshot;
    // Update sampleNames for trigger dropdowns
    sampleNames = Object.keys(samplesMap).sort();
  }

  async function saveSamples() {
    if ($playbackStore.locked) {
      samplesSaveMsg = get(t)("common.locked");
      return;
    }
    samplesSaving = true;
    samplesSaveMsg = "";
    samplesNotice = null;
    samplesSaveOk = false;
    try {
      const [sent, sentVoices] = [JSON.stringify(samplesMap), maxSampleVoices];
      const snapshot = await updateSamples(
        samplesMap,
        checksum,
        maxSampleVoices,
      );
      // What was sent is saved; an edit made while it was in flight stays,
      // unsaved, and is not read over.
      samplesSnapshot = sent;
      maxSampleVoicesSnapshot = sentVoices;
      onSamplesChange();
      applySnapshot(snapshot);
      samplesNotice = reloadNotice(snapshot);
      if (!samplesNotice) {
        samplesSaveOk = true;
        setTimeout(() => (samplesSaveOk = false), 2000);
      }
    } catch (e: any) {
      samplesSaveMsg = e.message;
    } finally {
      samplesSaving = false;
    }
  }

  function onMetronomeChange() {
    metronomeDirty = metronomeState() !== metronomeSnapshot;
  }

  async function saveMetronome() {
    if ($playbackStore.locked) {
      metronomeSaveMsg = get(t)("common.locked");
      return;
    }
    metronomeSaving = true;
    metronomeSaveMsg = "";
    metronomeNotice = null;
    metronomeSaveOk = false;
    try {
      const sent = metronomeState();
      const snapshot = await updateMetronomeDefaults(
        metronomeSounds,
        metronomeEnabled,
        metronomeVolume,
        checksum,
      );
      // What was sent is saved; an edit made while it was in flight stays,
      // unsaved, and is not read over.
      metronomeSnapshot = sent;
      onMetronomeChange();
      applySnapshot(snapshot);
      metronomeNotice = reloadNotice(snapshot);
      if (!metronomeNotice) {
        metronomeSaveOk = true;
        setTimeout(() => (metronomeSaveOk = false), 2000);
      }
    } catch (e: any) {
      metronomeSaveMsg = e.message;
    } finally {
      metronomeSaving = false;
    }
  }

  // Metronome sound file browser state
  let metronomeBrowseRole = $state<SoundRole | null>(null);
  let metronomeRef: MetronomeSection | undefined = $state();

  function onMetronomeBrowseSelect(paths: string[]) {
    if (paths.length > 0 && metronomeBrowseRole && metronomeRef) {
      metronomeRef.applyBrowseResult(metronomeBrowseRole, paths[0]);
    }
    metronomeBrowseRole = null;
  }

  // Sample file browser state
  let sampleBrowseTarget = $state<SampleBrowseTarget | null>(null);
  let samplesRef: SamplesSection | undefined = $state();

  function onSampleBrowse(target: SampleBrowseTarget) {
    sampleBrowseTarget = target;
  }

  function onSampleBrowseSelect(paths: string[]) {
    if (paths.length > 0 && sampleBrowseTarget && samplesRef) {
      samplesRef.applyBrowseResult(sampleBrowseTarget, paths[0]);
    }
    sampleBrowseTarget = null;
  }

  function closeSampleBrowser() {
    sampleBrowseTarget = null;
  }

  // Notification file browser state
  import type { NotifBrowseTarget } from "../components/config/NotificationsSection.svelte";

  let notifBrowseTarget = $state<NotifBrowseTarget | null>(null);
  let profileEditorRef: ProfileEditor | undefined = $state();

  function onNotifBrowse(target: NotifBrowseTarget) {
    notifBrowseTarget = target;
  }

  function onNotifBrowseSelect(paths: string[]) {
    if (paths.length > 0 && notifBrowseTarget && profileEditorRef) {
      profileEditorRef.applyNotifBrowseResult(notifBrowseTarget, paths[0]);
    }
    notifBrowseTarget = null;
  }

  function closeNotifBrowser() {
    notifBrowseTarget = null;
  }

  let notifUploading = $state(false);
  let notifUploadMsg = $state("");

  async function onNotifUpload(files: File[]) {
    if (files.length === 0) return;
    if ($playbackStore.locked) {
      notifUploadMsg = get(t)("common.locked");
      return;
    }
    notifUploading = true;
    notifUploadMsg = "";
    try {
      await uploadSampleFile(files[0]);
      notifUploadMsg = get(t)("notifications.uploaded", {
        values: { name: files[0].name },
      });
      setTimeout(() => (notifUploadMsg = ""), 3000);
    } catch (e: unknown) {
      notifUploadMsg = e instanceof Error ? e.message : String(e);
    } finally {
      notifUploading = false;
    }
  }

  function updateConfigUrl(profileName?: string | null, section?: string) {
    if (profileName) {
      const base = `#/config/${encodeURIComponent(profileName)}`;
      window.location.hash = section ? `${base}/${section}` : base;
    } else {
      window.location.hash = "#/config";
    }
  }

  $effect(() => {
    loadConfig();
    loadDevices();
    loadTrackNames();
  });

  function handleKeydown(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && e.key === "s") {
      e.preventDefault();
      if (dirty && !$playbackStore.locked && !saving) {
        if (profilesDir) {
          saveFileProfile();
        } else {
          saveProfile();
        }
      }
    }
  }

  $effect(() => {
    window.addEventListener("keydown", handleKeydown);
    return () => window.removeEventListener("keydown", handleKeydown);
  });

  // Sync selection state with URL (deep-linking, browser nav, nav bar clicks).
  $effect(() => {
    if (loading) return;
    if (suppressAutoSelect) {
      // goBack/goBackFile set this flag — consume it and skip this cycle.
      // The URL will catch up on the next hash change.
      suppressAutoSelect = false;
      return;
    }
    if (!routeProfile) {
      // URL is #/config with no profile — clear selection to show list view.
      if (selectedIndex !== null || selectedFilename !== null) {
        // e.g. browser Back during creation.
        discardDraft();
        selectedIndex = null;
        selectedFilename = null;
        isNew = false;
        dirty = false;
        saveMsg = "";
        saveNotice = null;
        saveOk = false;
      }
      return;
    }
    if (profilesDir) {
      // A draft is never swapped for a file its name reaches (`stage` with
      // `stage.yml` there): its save goes out as a create, which the
      // server refuses, and says so.
      if (isNew) return;
      // File-based: the route names a file by its full file name, or, from
      // an old link, by a stem the server's rule resolves (`.yaml`, else
      // `.yml`).
      const match = resolveProfileRoute(
        routeProfile,
        addressable(profileFiles),
      );
      if (match && selectedFilename !== match) {
        selectFileProfile(match, routeSection);
      }
    } else {
      // Inline: match by hostname or index. Skip re-selecting the current
      // profile — selectProfile resets isNew/dirty, which would turn an
      // unsaved new profile into a bogus update of a nonexistent index.
      const idx = profiles.findIndex(
        (p) =>
          (p.hostname || `Profile #${profiles.indexOf(p)}`) === routeProfile,
      );
      if (idx >= 0 && idx !== selectedIndex) {
        selectProfile(idx, routeSection);
      }
    }
  });
</script>

{#snippet reloadNoticeSpan(notice: ReloadNotice)}
  <span
    class="save-msg"
    class:save-notice={notice.kind !== "failed"}
    class:save-error={notice.kind === "failed"}
    role="status"
  >
    {notice.text}
  </span>
{/snippet}

{#snippet metronomeDefaults()}
  <!-- Player-wide metronome defaults -->
  <div class="samples-top-section">
    <div class="list-header">
      <h2>{$t("config.metronome")}</h2>
      <div class="toolbar-actions">
        {#if metronomeSaveOk}
          <span class="save-msg">{$t("common.saved")}</span>
        {:else if metronomeNotice}
          {@render reloadNoticeSpan(metronomeNotice)}
        {:else if metronomeSaveMsg}
          <span class="save-msg save-error">{metronomeSaveMsg}</span>
        {/if}
        {#if metronomeDirty && !metronomeSaving}
          <span class="dirty-flag">{$t("common.unsaved")}</span>
        {/if}
        <button
          class="btn"
          class:btn-primary={metronomeDirty && !$playbackStore.locked}
          onclick={saveMetronome}
          disabled={metronomeSaving || !metronomeDirty || $playbackStore.locked}
          title={$playbackStore.locked ? $t("common.locked") : null}
        >
          {metronomeSaving ? $t("common.saving") : $t("config.saveMetronome")}
        </button>
      </div>
    </div>
    <MetronomeSection
      bind:this={metronomeRef}
      bind:sounds={metronomeSounds}
      bind:enabled={metronomeEnabled}
      bind:volume={metronomeVolume}
      onchange={onMetronomeChange}
      onbrowse={(role) => (metronomeBrowseRole = role)}
    />
  </div>
{/snippet}

{#if loading}
  <div class="page-placeholder">
    <p><span class="spinner"></span> {$t("config.loadingConfig")}</p>
  </div>
{:else if error}
  <div class="page-placeholder">
    <h2>{$t("common.error")}</h2>
    <p>{error}</p>
    <div class="error-actions">
      <button class="btn" onclick={loadConfig}>{$t("common.retry")}</button>
      <button class="btn" onclick={() => (error = "")}>
        {$t("common.dismiss")}
      </button>
    </div>
  </div>
{:else if profilesDir}
  <!-- File-based profiles mode -->
  {#if selectedIndex !== null && profiles[selectedIndex]}
    <!-- Detail View (file-based) -->
    <div class="detail-view">
      <div class="detail-toolbar">
        <button class="btn" onclick={goBackFile}>{$t("common.back")}</button>
        <span class="detail-title">
          {isNew
            ? $t("config.newProfile")
            : selectedFilename
              ? fileProfileLabel(selectedFilename, profileFiles)
              : "Profile"}{#if dirty}<span
              class="dirty-indicator"
              title={$t("config.unsavedChanges", {
                default: "Unsaved changes",
              })}
            >
              *
            </span>{/if}
        </span>
        <div class="toolbar-actions">
          {#if saveOk}
            <span class="save-msg">{$t("common.saved")}</span>
          {:else if saveNotice}
            {@render reloadNoticeSpan(saveNotice)}
          {:else if saveMsg}
            <span class="save-msg save-error">{saveMsg}</span>
          {/if}
          {#if !isNew}
            <button
              class="btn btn-danger"
              onclick={removeFileProfile}
              disabled={saving || $playbackStore.locked}
              title={$playbackStore.locked ? $t("common.locked") : null}
            >
              {$t("common.delete")}
            </button>
          {/if}
          {#if dirty && !saving}
            <span class="dirty-flag">{$t("common.unsaved")}</span>
          {/if}
          <button
            class="btn"
            class:btn-primary={dirty && !$playbackStore.locked}
            onclick={saveFileProfile}
            disabled={saving || !dirty || $playbackStore.locked}
            title={$playbackStore.locked ? $t("common.locked") : null}
          >
            {saving ? $t("common.saving") : $t("common.save")}
          </button>
        </div>
      </div>

      <ProfileEditor
        bind:this={profileEditorRef}
        bind:profile={profiles[selectedIndex]}
        {audioDevices}
        {midiDevices}
        {trackNames}
        {sampleNames}
        initialSection={routeSection}
        profileName={isNew || !selectedFilename ? undefined : selectedFilename}
        onrefreshDevices={loadDevices}
        onchange={onProfileChange}
        onsectionchange={(section) =>
          updateConfigUrl(selectedFilename ?? undefined, section)}
        onnotifbrowse={onNotifBrowse}
        onnotifupload={onNotifUpload}
        {notifUploadMsg}
        {notifUploading}
      />
    </div>
  {:else}
    <!-- List View (file-based) -->
    <div class="list-view">
      <div class="list-header">
        <h2>{$t("config.hardwareProfiles")}</h2>
        <div class="toolbar-actions">
          {#if saveNotice}
            {@render reloadNoticeSpan(saveNotice)}
          {/if}
          <button
            class="btn btn-primary"
            onclick={addNewFileProfile}
            disabled={$playbackStore.locked}
            title={$playbackStore.locked ? $t("common.locked") : null}
          >
            {$t("config.addProfile")}
          </button>
        </div>
      </div>

      {#if routeMissing}
        <p class="route-missing" role="alert">{routeMissing}</p>
      {/if}
      {#if profileFiles.length === 0}
        <div class="empty-state">
          <p>{$t("config.noProfilesDir")}</p>
          <p>{$t("config.addProfileHint")}</p>
        </div>
      {:else}
        <div class="profile-list">
          {#each profileFiles as pf (pf.file)}
            <button
              class="profile-file-row"
              disabled={!pf.addressable || !!pf.error}
              title={pf.addressable ? null : $t("config.profileNotAddressable")}
              onclick={() => selectFileProfile(pf.file)}
            >
              <span class="pf-name">
                {fileProfileLabel(pf.file, profileFiles)}
              </span>
              {#if pf.error}
                <span class="pf-error">{pf.error}</span>
              {/if}
              {#if pf.hostname}
                <span class="pf-hostname">{pf.hostname}</span>
              {/if}
              <div class="pf-badges">
                {#if pf.has_audio}<span class="pf-badge pf-audio">
                    AUDIO
                  </span>{/if}
                {#if pf.has_midi}<span class="pf-badge pf-midi">MIDI</span>{/if}
                {#if pf.has_dmx}<span class="pf-badge pf-dmx">DMX</span>{/if}
                {#if pf.has_trigger}<span class="pf-badge pf-trigger">
                    TRIGGER
                  </span>{/if}
                {#if pf.has_controllers}<span class="pf-badge pf-ctrl">
                    CTRL
                  </span>{/if}
              </div>
            </button>
          {/each}
        </div>
      {/if}

      <!-- Samples Section -->
      <div class="samples-top-section">
        <div class="list-header">
          <h2>{$t("config.samples")}</h2>
          <div class="toolbar-actions">
            {#if samplesFile}
              <span class="info-badge">
                {$t("config.samplesFromFile", {
                  values: { file: samplesFile },
                })}
              </span>
            {:else}
              {#if samplesSaveOk}
                <span class="save-msg">{$t("common.saved")}</span>
              {:else if samplesNotice}
                {@render reloadNoticeSpan(samplesNotice)}
              {:else if samplesSaveMsg}
                <span class="save-msg save-error">{samplesSaveMsg}</span>
              {/if}
              {#if samplesDirty && !samplesSaving}
                <span class="dirty-flag">{$t("common.unsaved")}</span>
              {/if}
              <button
                class="btn"
                class:btn-primary={samplesDirty && !$playbackStore.locked}
                onclick={saveSamples}
                disabled={samplesSaving ||
                  !samplesDirty ||
                  $playbackStore.locked}
                title={$playbackStore.locked ? $t("common.locked") : null}
              >
                {samplesSaving ? $t("common.saving") : $t("config.saveSamples")}
              </button>
            {/if}
          </div>
        </div>
        {#if samplesFile}
          <div class="info-banner">
            {$t("config.samplesExternalBanner", {
              values: { file: samplesFile },
            })}
          </div>
        {/if}
        <div class="max-voices-field">
          <label for="max-sample-voices">
            {$t("config.maxSampleVoices")}
            <Tooltip text={$t("tooltips.config.maxSampleVoices")} />
          </label>
          <input
            id="max-sample-voices"
            class="input"
            type="number"
            min="1"
            placeholder="32"
            value={maxSampleVoices ?? ""}
            onchange={(e) => {
              const v = (e.target as HTMLInputElement).value;
              maxSampleVoices = v ? parseInt(v) || undefined : undefined;
              onSamplesChange();
            }}
          />
        </div>
        <SamplesSection
          bind:this={samplesRef}
          bind:samples={samplesMap}
          onchange={onSamplesChange}
          onbrowse={onSampleBrowse}
        />
      </div>

      {@render metronomeDefaults()}
    </div>
  {/if}
{:else if selectedIndex !== null && profiles[selectedIndex]}
  <!-- Detail View (inline) -->
  <div class="detail-view">
    <div class="detail-toolbar">
      <button class="btn" onclick={goBack}>{$t("common.back")}</button>
      <span class="detail-title">
        {isNew
          ? $t("config.newProfile")
          : profiles[selectedIndex].hostname ||
            `Profile #${selectedIndex}`}{#if dirty}<span
            class="dirty-indicator"
            title={$t("config.unsavedChanges", { default: "Unsaved changes" })}
          >
            *
          </span>{/if}
      </span>
      <div class="toolbar-actions">
        {#if saveOk}
          <span class="save-msg">{$t("common.saved")}</span>
        {:else if saveNotice}
          {@render reloadNoticeSpan(saveNotice)}
        {:else if saveMsg}
          <span class="save-msg save-error">{saveMsg}</span>
        {/if}
        {#if !isNew}
          <button
            class="btn btn-danger"
            onclick={removeProfile}
            disabled={saving || $playbackStore.locked}
            title={$playbackStore.locked ? $t("common.locked") : null}
          >
            {$t("common.delete")}
          </button>
        {/if}
        {#if dirty && !saving}
          <span class="dirty-flag">{$t("common.unsaved")}</span>
        {/if}
        <button
          class="btn"
          class:btn-primary={dirty && !$playbackStore.locked}
          onclick={saveProfile}
          disabled={saving || !dirty || $playbackStore.locked}
          title={$playbackStore.locked ? $t("common.locked") : null}
        >
          {saving ? $t("common.saving") : $t("common.save")}
        </button>
      </div>
    </div>

    <ProfileEditor
      bind:this={profileEditorRef}
      bind:profile={profiles[selectedIndex]}
      {audioDevices}
      {midiDevices}
      {trackNames}
      {sampleNames}
      initialSection={routeSection}
      profileName={isNew
        ? undefined
        : inlineProfileName(profiles[selectedIndex], selectedIndex)}
      onrefreshDevices={loadDevices}
      onchange={onProfileChange}
      onnotifbrowse={onNotifBrowse}
      onnotifupload={onNotifUpload}
      {notifUploadMsg}
      {notifUploading}
      onsectionchange={(section) => {
        if (selectedIndex === null) return;
        const name =
          profiles[selectedIndex]?.hostname || `Profile #${selectedIndex}`;
        updateConfigUrl(name, section);
      }}
    />
  </div>
{:else}
  <!-- List View (inline) -->
  <div class="list-view">
    <div class="list-header">
      <h2>{$t("config.hardwareProfiles")}</h2>
      {#if saveNotice}
        {@render reloadNoticeSpan(saveNotice)}
      {/if}
      <button
        class="btn btn-primary"
        onclick={addNewProfile}
        disabled={$playbackStore.locked}
        title={$playbackStore.locked ? $t("common.locked") : null}
      >
        {$t("config.addProfile")}
      </button>
    </div>

    {#if profiles.length === 0}
      <div class="empty-state">
        <p>{$t("config.noProfilesInline")}</p>
        <p>{$t("config.addProfileHint")}</p>
      </div>
    {:else}
      <div class="profile-list">
        {#each profiles as profile, i (i)}
          <ProfileCard {profile} index={i} onclick={() => selectProfile(i)} />
        {/each}
      </div>
    {/if}

    <!-- Samples Section -->
    <div class="samples-top-section">
      <div class="list-header">
        <h2>{$t("config.samples")}</h2>
        <div class="toolbar-actions">
          {#if samplesFile}
            <span class="info-badge">
              {$t("config.samplesFromFile", {
                values: { file: samplesFile },
              })}
            </span>
          {:else}
            {#if samplesSaveOk}
              <span class="save-msg">{$t("common.saved")}</span>
            {:else if samplesNotice}
              {@render reloadNoticeSpan(samplesNotice)}
            {:else if samplesSaveMsg}
              <span class="save-msg save-error">{samplesSaveMsg}</span>
            {/if}
            <button
              class="btn btn-primary"
              onclick={saveSamples}
              disabled={samplesSaving || !samplesDirty}
            >
              {samplesSaving ? $t("common.saving") : $t("config.saveSamples")}
            </button>
          {/if}
        </div>
      </div>
      {#if samplesFile}
        <div class="info-banner">
          {$t("config.samplesExternalBanner", {
            values: { file: samplesFile },
          })}
        </div>
      {/if}
      <div class="max-voices-field">
        <label for="max-sample-voices-list">
          {$t("config.maxSampleVoices")}
          <Tooltip text={$t("tooltips.config.maxSampleVoices")} />
        </label>
        <input
          id="max-sample-voices-list"
          class="input"
          type="number"
          min="1"
          placeholder="32"
          value={maxSampleVoices ?? ""}
          onchange={(e) => {
            const v = (e.target as HTMLInputElement).value;
            maxSampleVoices = v ? parseInt(v) || undefined : undefined;
            onSamplesChange();
          }}
        />
      </div>
      <SamplesSection
        bind:this={samplesRef}
        bind:samples={samplesMap}
        onchange={onSamplesChange}
        onbrowse={onSampleBrowse}
      />
    </div>

    {@render metronomeDefaults()}
  </div>
{/if}

{#if sampleBrowseTarget}
  <div class="browser-overlay">
    <div class="browser-modal">
      <FileBrowser
        filter={["audio"]}
        onselect={onSampleBrowseSelect}
        oncancel={closeSampleBrowser}
      />
    </div>
  </div>
{/if}

{#if metronomeBrowseRole}
  <div class="browser-overlay">
    <div class="browser-modal">
      <FileBrowser
        filter={["audio"]}
        onselect={onMetronomeBrowseSelect}
        oncancel={() => (metronomeBrowseRole = null)}
      />
    </div>
  </div>
{/if}

{#if notifBrowseTarget}
  <div class="browser-overlay">
    <div class="browser-modal">
      <FileBrowser
        filter={["audio"]}
        onselect={onNotifBrowseSelect}
        oncancel={closeNotifBrowser}
      />
    </div>
  </div>
{/if}

<style>
  .error-actions {
    display: flex;
    gap: 8px;
    justify-content: center;
    margin-top: 8px;
  }
  .list-view {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .list-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .list-header h2 {
    font-family: var(--nc-font-display);
    font-weight: 700;
    font-size: 32px;
    line-height: 1.05;
    letter-spacing: -0.02em;
    color: var(--nc-fg-1);
    margin: 0;
  }
  .profile-list {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .empty-state {
    text-align: center;
    padding: 60px 20px;
    color: var(--text-dim);
  }
  .empty-state p {
    margin-bottom: 4px;
    font-size: 14px;
  }
  .detail-view {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .detail-toolbar {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 14px 20px;
    background: var(--card-bg);
    border: 1px solid var(--card-border);
    border-radius: var(--nc-radius-md);
    box-shadow: var(--nc-shadow-xs);
    position: sticky;
    top: 56px;
    z-index: 10;
  }
  .detail-title {
    font-family: var(--nc-font-display);
    font-weight: 700;
    font-size: 18px;
    color: var(--nc-fg-1);
    flex: 1;
  }
  .dirty-indicator {
    color: var(--nc-warn);
    margin-left: 4px;
  }
  .dirty-flag {
    font-family: var(--nc-font-mono);
    font-size: 12px;
    color: var(--nc-cyan-600);
  }
  :global(.nc--dark) .dirty-flag {
    color: var(--nc-cyan-300);
  }
  .toolbar-actions {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .pf-error {
    color: var(--text-danger);
    font-size: 0.85em;
  }
  .route-missing {
    color: var(--text-danger);
    margin: 0 0 12px;
  }
  .save-msg {
    font-size: 13px;
    color: var(--green);
  }
  .save-error {
    color: var(--red);
  }
  .save-notice {
    color: var(--yellow);
  }
  .samples-top-section {
    margin-top: 16px;
    padding-top: 24px;
    border-top: 1px solid var(--border);
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .max-voices-field {
    display: flex;
    flex-direction: column;
    gap: 4px;
    max-width: 200px;
  }
  .max-voices-field label {
    font-size: 12px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.5px;
    color: var(--text-muted);
  }
  .info-badge {
    font-size: 12px;
    padding: 2px 8px;
    border-radius: 4px;
    background: var(--bg-hover);
    color: var(--text-dim);
    border: 1px solid var(--border);
  }
  .info-banner {
    font-size: 14px;
    padding: 10px 14px;
    border-radius: var(--radius);
    background: var(--bg-hover);
    color: var(--text-dim);
    border: 1px solid var(--border);
  }
  .profile-file-row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 14px 18px;
    background: var(--card-bg);
    border: 1px solid var(--card-border);
    border-radius: var(--nc-radius-md);
    box-shadow: var(--nc-shadow-xs);
    cursor: pointer;
    text-align: left;
    width: 100%;
    color: var(--nc-fg-1);
    font-family: var(--nc-font-sans);
    transition:
      background var(--nc-dur-fast) var(--nc-ease),
      border-color var(--nc-dur-fast) var(--nc-ease),
      box-shadow var(--nc-dur-fast) var(--nc-ease);
  }
  .profile-file-row:hover {
    background: var(--nc-bg-2);
    border-color: var(--nc-fg-3);
  }
  .pf-name {
    font-family: var(--nc-font-display);
    font-size: 16px;
    font-weight: 700;
    flex-shrink: 0;
  }
  .pf-hostname {
    font-family: var(--nc-font-mono);
    font-size: 12px;
    color: var(--nc-fg-3);
    flex-shrink: 0;
  }
  .pf-badges {
    display: flex;
    gap: 4px;
    margin-left: auto;
    flex-wrap: wrap;
  }
  .pf-badge {
    font-family: var(--nc-font-sans);
    font-weight: 700;
    font-size: 10px;
    letter-spacing: 0.1em;
    text-transform: uppercase;
    padding: 5px 8px;
    border-radius: 5px;
    border: 1px solid var(--card-border);
  }
  .pf-audio {
    background: rgba(94, 202, 234, 0.15);
    color: var(--nc-cyan-600);
    border-color: rgba(94, 202, 234, 0.4);
  }
  :global(.nc--dark) .pf-audio {
    color: var(--nc-cyan-300);
  }
  .pf-midi {
    background: rgba(94, 202, 234, 0.15);
    color: var(--nc-cyan-600);
    border-color: rgba(94, 202, 234, 0.4);
  }
  :global(.nc--dark) .pf-midi {
    color: var(--nc-cyan-300);
  }
  .pf-dmx {
    background: rgba(77, 192, 138, 0.15);
    color: #2a8e5e;
    border-color: rgba(77, 192, 138, 0.4);
  }
  :global(.nc--dark) .pf-dmx {
    color: #6bd9a4;
  }
  .pf-trigger {
    background: rgba(232, 75, 75, 0.12);
    color: #b82f2f;
    border-color: rgba(232, 75, 75, 0.4);
  }
  :global(.nc--dark) .pf-trigger {
    color: #f08585;
  }
  .pf-ctrl {
    background: rgba(239, 96, 163, 0.15);
    color: var(--nc-pink-600);
    border-color: rgba(239, 96, 163, 0.4);
  }
  :global(.nc--dark) .pf-ctrl {
    color: var(--nc-pink-300);
  }
  .browser-overlay {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    bottom: 0;
    background: rgba(0, 0, 0, 0.6);
    display: flex;
    align-items: center;
    justify-content: center;
    z-index: var(--z-modal);
    padding: 24px;
  }
  .browser-modal {
    width: 100%;
    max-width: 700px;
    max-height: 90vh;
    overflow: hidden;
  }
  @media (max-width: 600px) {
    .detail-toolbar {
      flex-wrap: wrap;
    }
  }
</style>
