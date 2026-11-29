import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MemoryStatus } from "../api/hindsight";

const memoryStatus = vi.fn<() => Promise<MemoryStatus>>();
vi.mock("../api/hindsight", () => ({ api: { memoryStatus: () => memoryStatus() } }));

// Each test gets a fresh store, as at a new start
async function freshStore() {
  vi.resetModules();
  return import("./memoryStatus");
}

beforeEach(() => {
  vi.useFakeTimers();
  memoryStatus.mockReset();
});

afterEach(() => {
  vi.useRealTimers();
});

// 升级中每秒问一次，好了就不再问：状态在这次启动里不会再变
it("asks again every second while upgrading, and stops when it is ready", async () => {
  memoryStatus
    .mockResolvedValueOnce({ state: "upgrading" })
    .mockResolvedValueOnce({ state: "upgrading" })
    .mockResolvedValue({ state: "ready" });
  const store = await freshStore();

  store.watchMemoryStatus(() => {});
  await vi.advanceTimersByTimeAsync(0);
  expect(store.currentMemoryStatus()).toEqual({ state: "upgrading" });

  await vi.advanceTimersByTimeAsync(2000);
  expect(store.currentMemoryStatus()).toEqual({ state: "ready" });
  expect(memoryStatus).toHaveBeenCalledTimes(3);

  await vi.advanceTimersByTimeAsync(10_000);
  expect(memoryStatus).toHaveBeenCalledTimes(3);
});

// 几处界面同时订阅，也只问一次
it("asks once for all the places that watch it", async () => {
  memoryStatus.mockResolvedValue({ state: "ready" });
  const store = await freshStore();

  store.watchMemoryStatus(() => {});
  store.watchMemoryStatus(() => {});
  await vi.advanceTimersByTimeAsync(5000);
  expect(memoryStatus).toHaveBeenCalledTimes(1);
});

// 停用不会自己恢复，问到一次就不再问
it("does not ask again once it is off", async () => {
  memoryStatus.mockResolvedValue({
    state: "off",
    failure: { step: "open", kind: "busy", detail: "database is locked", appVersion: null },
  });
  const store = await freshStore();
  const seen = vi.fn();

  store.watchMemoryStatus(seen);
  await vi.advanceTimersByTimeAsync(5000);
  expect(store.currentMemoryStatus()?.state).toBe("off");
  expect(seen).toHaveBeenCalled();
  expect(memoryStatus).toHaveBeenCalledTimes(1);
});
