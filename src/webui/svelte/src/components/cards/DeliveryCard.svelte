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
  import {
    deliveryStore,
    dismissedStore,
    runAction,
    visibleLines,
  } from "../../lib/delivery";
  import type { DeliveryAction } from "../../gen/player/v1/player_pb";

  let lines = $derived(visibleLines($deliveryStore, $dismissedStore));
  let said = $state("");
  let busy = $state(false);

  async function press(action: DeliveryAction) {
    busy = true;
    said = await runAction(action);
    busy = false;
  }
</script>

{#if lines.length > 0 || said}
  <section class="card delivery-card" aria-label={$t("delivery.title")}>
    <div class="overline">{$t("delivery.title")}</div>
    {#each lines as line, i (i)}
      <p class="delivery-card__line">{line.text}</p>
      {#if line.actions.length > 0}
        <div class="delivery-card__actions">
          {#each line.actions as action, j (j)}
            <button
              class="btn"
              class:btn-primary={action.kind === "take" ||
                action.kind === "cancel"}
              disabled={busy}
              onclick={() => press(action)}
            >
              {action.label}
            </button>
          {/each}
        </div>
      {/if}
    {/each}
    {#if said}
      <p class="delivery-card__said" role="status">{said}</p>
    {/if}
  </section>
{/if}

<style>
  .delivery-card {
    margin-top: 24px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .delivery-card__line {
    margin: 0;
    color: var(--nc-fg-1);
  }
  .delivery-card__actions {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .delivery-card__said {
    margin: 0;
    color: var(--nc-fg-3);
  }
</style>
