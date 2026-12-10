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
// Where the rig stands with its deliveries, as the player says it
// (`GetDelivery`): read every few seconds while the page is open, and the
// buttons' calls. The sentences and the buttons' labels are the player's
// own, so the page says what the rig's other surfaces say.
import { writable, type Readable } from "svelte/store";
import { ConnectError } from "@connectrpc/connect";
import { playerClient } from "./grpc/client";
import type { Delivery, DeliveryAction } from "../gen/player/v1/player_pb";

export { arrivalLine, visibleLines } from "./deliveryLines";

/** How often the page reads the delivery. */
const EVERY_MS = 3000;

/** Where the rig stands, or null before the first read and on a player
 *  that has none to say (no project directory, or too old to say). */
const delivery = writable<Delivery | null>(null);
export const deliveryStore: Readable<Delivery | null> = delivery;

/** The version Not now was pressed for, in this tab: its arrival's lines
 *  are put away until another arrives. */
const dismissed = writable<bigint | null>(null);
export const dismissedStore: Readable<bigint | null> = dismissed;

let timer: ReturnType<typeof setInterval> | null = null;

/** Reads the delivery once, now. */
export async function refreshDelivery(): Promise<void> {
  try {
    delivery.set(await playerClient.getDelivery({}));
  } catch {
    // An older player has no GetDelivery; one with no project says so.
    // Either way there is nothing to show.
    delivery.set(null);
  }
}

/** Starts reading the delivery every few seconds; the returned function
 *  stops it. */
export function watchDelivery(): () => void {
  if (timer === null) {
    void refreshDelivery();
    timer = setInterval(() => void refreshDelivery(), EVERY_MS);
  }
  return () => {
    if (timer !== null) clearInterval(timer);
    timer = null;
  };
}

/** Does what a button does, and answers what the player said of it: its
 *  message, or why it did nothing. */
export async function runAction(action: DeliveryAction): Promise<string> {
  try {
    switch (action.kind) {
      case "not_now": {
        let version: bigint | null = null;
        delivery.subscribe((d) => (version = d?.arrived?.version ?? null))();
        dismissed.set(version);
        // Said to the player too, which tells a hub the rig is paired with
        // that the rig stays where it is. The card is put away whatever it
        // answers: a player from before NotNow has nothing to tell.
        if (version !== null) {
          await playerClient.notNow({ version }).catch(() => undefined);
        }
        return "";
      }
      case "take": {
        const reply = await playerClient.take({});
        if (reply.delivery) delivery.set(reply.delivery);
        return reply.message;
      }
      case "cancel": {
        const reply = await playerClient.cancelTake({});
        if (reply.delivery) delivery.set(reply.delivery);
        return reply.message;
      }
      case "undo": {
        const reply = await playerClient.undo({});
        if (reply.delivery) delivery.set(reply.delivery);
        return reply.message;
      }
      case "use_set_aside":
      case "use_rigs": {
        const reply = await playerClient.useSetAside({
          unit: action.unit ?? "",
          rigs: action.kind === "use_rigs",
        });
        if (reply.delivery) delivery.set(reply.delivery);
        return reply.message;
      }
      default:
        return "";
    }
  } catch (e) {
    return e instanceof ConnectError ? e.rawMessage : String(e);
  } finally {
    if (action.kind !== "not_now") void refreshDelivery();
  }
}
