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
  import { t } from "svelte-i18n";
  import type { Cue, SubLaneType } from "../../../lib/lighting/types";
  import { layerNames } from "../../../lib/lighting/layers";
  import type {
    CueLayout,
    GridLine,
    TempoSource,
  } from "../../../gen/rules/mtrack_rules";
  import ShowLane from "./ShowLane.svelte";

  interface Props {
    name: string;
    cues: Cue[];
    /** Where the player fires each of `cues`, from its layout; empty
     *  while the file does not lay out. */
    laidCues?: CueLayout[];
    /** The bar and beat lines the lanes are drawn under. */
    grid?: GridLine[];
    /** The tempo map the lanes snap and place against. */
    tempoSource: TempoSource | null;
    pixelsPerMs: number;
    scrollLeft: number;
    viewportWidth: number;
    selectedCueIndex: number | null;
    selectedSubLane: SubLaneType | null;
    snapEnabled: boolean;
    snapResolution: import("../../../lib/lighting/timeline-state").SnapResolution;
    laneType?: "show" | "sequence";
    playheadMs?: number | null;
    onselect: (index: number, subLane: SubLaneType) => void;
    oncuechange: (index: number, cue: Cue) => void;
    oncuedelete: (index: number) => void;
    oncueadd: (cue: Cue) => void;
    ondelete: () => void;
    oneffectresize?: (cueIndex: number, newDurationStr: string) => void;
    onloopchange?: (cueIndex: number, newLoopCount: number) => void;
    onsequenceedit?: (sequenceName: string) => void;
  }

  let {
    name,
    cues,
    laidCues = [],
    grid = [],
    tempoSource,
    pixelsPerMs,
    scrollLeft,
    viewportWidth,
    selectedCueIndex,
    selectedSubLane,
    snapEnabled,
    snapResolution,
    laneType = "show",
    playheadMs = null,
    onselect,
    oncuechange,
    oncuedelete,
    oncueadd,
    ondelete,
    oneffectresize,
    onloopchange,
    onsequenceedit,
  }: Props = $props();

  let subLanes = $derived([
    // An effect lane per layer of the player's, the top layer on top,
    // labelled by name (cut short with an ellipsis when it does not fit).
    ...[...$layerNames].reverse().map((layer) => ({
      type: `effects:${layer}` as SubLaneType,
      label: layer,
      height: 40,
    })),
    {
      type: "commands" as SubLaneType,
      label: $t("timeline.showGroup.cmds"),
      height: 32,
    },
    {
      type: "sequences" as SubLaneType,
      label: $t("timeline.showGroup.seqs"),
      height: 40,
    },
  ]);
</script>

<div class="show-group">
  <div class="group-label">
    <div class="group-header">
      <span class="group-name" title={name}>{name}</span>
      <button
        class="btn-icon group-delete"
        title={$t("timeline.showGroup.deleteShow")}
        onclick={ondelete}
      >
        &#10005;
      </button>
    </div>
    <div class="sublane-labels">
      {#each subLanes as sl (sl.type)}
        <div class="sublane-row" style:height="{sl.height}px">
          <span class="sublane-type-label" title={sl.label}>{sl.label}</span>
        </div>
      {/each}
    </div>
  </div>
  <div class="group-lanes">
    <div class="lane-header-spacer"></div>
    {#each subLanes as sl (sl.type)}
      <ShowLane
        {name}
        {cues}
        {laidCues}
        {grid}
        {tempoSource}
        {laneType}
        {pixelsPerMs}
        {scrollLeft}
        {viewportWidth}
        selectedCueIndex={selectedSubLane === sl.type ? selectedCueIndex : null}
        {snapEnabled}
        {snapResolution}
        subLaneType={sl.type}
        laneHeight={sl.height}
        hideLabel={true}
        {playheadMs}
        onselect={(ci) => onselect(ci, sl.type)}
        {oncuechange}
        {oncuedelete}
        {oncueadd}
        ondelete={() => {}}
        oneffectresize={sl.type.startsWith("effects")
          ? oneffectresize
          : undefined}
        onloopchange={sl.type === "sequences" ? onloopchange : undefined}
        onsequenceedit={sl.type === "sequences" ? onsequenceedit : undefined}
      />
    {/each}
  </div>
</div>

<style>
  .show-group {
    display: flex;
    border-bottom: 1px solid var(--card-border);
  }
  .group-label {
    width: var(--lane-label-width);
    flex-shrink: 0;
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--card-border);
    background: var(--card-bg);
  }
  .group-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 2px 10px;
    border-bottom: 1px solid var(--card-border);
    min-height: 22px;
  }
  .group-name {
    font-family: var(--nc-font-display);
    font-weight: 700;
    font-size: 13px;
    color: var(--nc-fg-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    min-width: 0;
  }
  .sublane-labels {
    display: flex;
    flex-direction: column;
    width: 100%;
  }
  .sublane-row {
    display: flex;
    align-items: center;
    min-width: 0;
    padding: 0 10px;
    border-bottom: 1px solid var(--card-border);
    box-sizing: content-box;
  }
  .sublane-type-label {
    min-width: 0;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
    font-family: var(--nc-font-sans);
    font-weight: 700;
    font-size: 10px;
    letter-spacing: 0.14em;
    text-transform: uppercase;
    color: var(--nc-fg-3);
  }
  .group-delete {
    background: none;
    border: none;
    color: var(--nc-fg-3);
    cursor: pointer;
    font-size: 11px;
    padding: 1px 4px;
    border-radius: 3px;
    opacity: 0;
    transition: opacity 0.15s;
    flex-shrink: 0;
  }
  .show-group:hover .group-delete {
    opacity: 1;
  }
  .group-delete:hover {
    background: rgba(232, 75, 75, 0.15);
    color: var(--nc-error);
  }
  .lane-header-spacer {
    height: 22px;
    min-height: 22px;
    border-bottom: 1px solid var(--border);
  }
  .group-lanes {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
</style>
