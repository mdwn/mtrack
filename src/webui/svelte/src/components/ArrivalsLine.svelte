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
  import { arrivalLine, deliveryStore, dismissedStore } from "../lib/delivery";

  let { currentHash }: { currentHash: string } = $props();
  let line = $derived(arrivalLine($deliveryStore, $dismissedStore));
  let onDashboard = $derived(currentHash === "#/" || currentHash === "");
</script>

{#if line}
  <div class="arrivals-line" role="status">
    {#if onDashboard}
      <span>{line}</span>
    {:else}
      <a href="#/">{line}</a>
    {/if}
  </div>
{/if}

<style>
  .arrivals-line {
    max-width: 1280px;
    margin: 12px auto 0;
    padding: 8px 24px;
    font-size: 14px;
    color: var(--nc-fg-2);
  }
  .arrivals-line a {
    color: inherit;
  }
</style>
