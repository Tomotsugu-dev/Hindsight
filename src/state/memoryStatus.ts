import { useSyncExternalStore } from "react";
import { api, type MemoryStatus } from "../api/hindsight";
import { logError } from "../lib/logger";

// The state of the screen memory database at this start. The notice at the top of the window, the
// sidebar, the search page and the chat page all show it, so they share this one copy.
//
// The state only moves from upgrading to ready or off, and stays there until the next start. So
// it is fetched once, and again every second only while it is upgrading.

const UPGRADING_POLL_MS = 1000;

/** null until the first answer comes */
let status: MemoryStatus | null = null;
/** The user moved the off notice into the sidebar. Kept for this start only */
let collapsed = false;
let started = false;
const listeners = new Set<() => void>();

function emit() {
  for (const listener of listeners) listener();
}

async function load() {
  try {
    const next = await api.memoryStatus();
    // Keep the same object while it is still upgrading, so the pages do not draw again each second
    if (status?.state !== "upgrading" || next.state !== "upgrading") {
      status = next;
      emit();
    }
    if (next.state === "upgrading") setTimeout(() => void load(), UPGRADING_POLL_MS);
  } catch (e) {
    logError("memoryStatus.load", e);
  }
}

/** Calls `listener` when the state or the collapse changes. The first call starts the fetch. */
export function watchMemoryStatus(listener: () => void): () => void {
  listeners.add(listener);
  if (!started) {
    started = true;
    void load();
  }
  return () => listeners.delete(listener);
}

export function currentMemoryStatus(): MemoryStatus | null {
  return status;
}

export function useMemoryStatus(): MemoryStatus | null {
  return useSyncExternalStore(watchMemoryStatus, currentMemoryStatus);
}

/** Whether the off notice is moved into the sidebar. */
export function useMemoryNoticeCollapsed(): boolean {
  return useSyncExternalStore(watchMemoryStatus, () => collapsed);
}

export function setMemoryNoticeCollapsed(next: boolean) {
  if (collapsed === next) return;
  collapsed = next;
  emit();
}
