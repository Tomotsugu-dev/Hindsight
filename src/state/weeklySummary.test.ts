// 周报 store：补日报的进度和补全开关
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { SummaryProgress } from "../api/hindsight";

const mocks = vi.hoisted(() => ({
  handler: null as ((ev: { payload: SummaryProgress }) => void) | null,
  generateWeekSummary: vi.fn(() => Promise.resolve()),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: (_: string, cb: (ev: { payload: SummaryProgress }) => void) => {
    mocks.handler = cb;
    return Promise.resolve(() => {});
  },
}));
vi.mock("../api/hindsight", () => ({
  SUMMARY_PROGRESS_EVENT: "ai://summary-progress",
  api: { generateWeekSummary: mocks.generateWeekSummary },
}));
vi.mock("../lib/logger", () => ({ logWarn: () => {} }));

/** 后端发来的一条周报事件。 */
function weekly(phase: SummaryProgress["phase"], extra: Partial<SummaryProgress> = {}) {
  const payload: SummaryProgress = {
    source: "weekly",
    date: "2026-11-02",
    phase,
    segmentIdx: null,
    totalSegments: 1,
    imagesTotal: null,
    imageIndex: null,
    content: null,
    status: null,
    message: null,
    fillDate: null,
    fillIndex: null,
    fillTotal: null,
    ...extra,
  };
  mocks.handler?.({ payload });
}

// store 是模块级单例，每条测试重新加载一份
async function loadStore() {
  vi.resetModules();
  const store = await import("./weeklySummary");
  store.subscribeWeeklySummary(() => {});
  return store;
}

beforeEach(() => {
  mocks.handler = null;
  mocks.generateWeekSummary.mockClear();
});

describe("weeklySummary", () => {
  it("补日报时，状态里有正在补哪一天、第几天、一共几天", async () => {
    const store = await loadStore();

    weekly("filling_daily", { fillDate: "2026-11-03", fillIndex: 1, fillTotal: 3 });

    const snap = store.getWeeklyRunningSnapshot();
    expect(snap.generating).toBe(true);
    expect(snap.runningWeek).toBe("2026-11-02");
    expect(snap.stage).toBe("filling");
    expect(snap.fill).toEqual({ date: "2026-11-03", index: 1, total: 3 });
  });

  it("补完开始生成周报，补日报的进度就清掉", async () => {
    const store = await loadStore();

    weekly("filling_daily", { fillDate: "2026-11-03", fillIndex: 0, fillTotal: 1 });
    weekly("summarizing", { segmentIdx: 0 });

    const snap = store.getWeeklyRunningSnapshot();
    expect(snap.stage).toBe("summarizing");
    expect(snap.fill).toBeNull();
  });

  it("补到一半停止，状态回到空闲", async () => {
    const store = await loadStore();

    weekly("filling_daily", { fillDate: "2026-11-03", fillIndex: 0, fillTotal: 2 });
    weekly("cancelled");

    const snap = store.getWeeklyRunningSnapshot();
    expect(snap.generating).toBe(false);
    expect(snap.fill).toBeNull();
  });

  it("选了补全日报，生成时把开关传给后端", async () => {
    const store = await loadStore();

    await store.startWeeklyGenerate("2026-11-02", false, true, null, true);

    expect(mocks.generateWeekSummary).toHaveBeenCalledWith("2026-11-02", false, true, null, true);
  });
});
