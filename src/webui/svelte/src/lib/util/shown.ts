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

/**
 * Runs `start` with a signal that ends when the page is hidden (`pagehide`),
 * telling `hidden`, and runs it again with a new one when the page is shown
 * again from the back/forward cache (`pageshow` with `persisted`): a stream
 * a page opened is open whenever the page is. Returns what ends it for good.
 *
 * Ended once at `pagehide`, a stream stayed ended on a page restored with
 * Back, while what it fed went on showing its last state as live (#845).
 */
export function whileShown(
  start: (signal: AbortSignal) => void,
  hidden: () => void = () => {},
  win: Window = window,
): () => void {
  let abort = new AbortController();
  const onHide = () => {
    if (abort.signal.aborted) return;
    abort.abort();
    hidden();
  };
  const onShow = (e: PageTransitionEvent) => {
    if (!e.persisted || !abort.signal.aborted) return;
    abort = new AbortController();
    start(abort.signal);
  };
  win.addEventListener("pagehide", onHide);
  win.addEventListener("pageshow", onShow as EventListener);
  start(abort.signal);
  return () => {
    win.removeEventListener("pagehide", onHide);
    win.removeEventListener("pageshow", onShow as EventListener);
    abort.abort();
  };
}
