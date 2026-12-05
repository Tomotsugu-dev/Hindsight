// 用真的中文文案渲染，断言写成用户看到的样子
import i18next from "i18next";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeAll, beforeEach, expect, it, vi } from "vitest";
import type { MemoryStatus } from "../../api/hindsight";
import zhCN from "../../i18n/locales/zh-CN.json";

let status: MemoryStatus | null = null;
let collapsed = false;
vi.mock("../../state/memoryStatus", () => ({
  useMemoryStatus: () => status,
  useMemoryNoticeCollapsed: () => collapsed,
  setMemoryNoticeCollapsed: () => {},
}));
vi.mock("../../state/updater", () => ({
  useUpdater: () => ({ phase: "idle", checkNow: async () => {} }),
}));
vi.mock("@tauri-apps/plugin-process", () => ({ relaunch: async () => {} }));

import { MemoryStatusNotice } from "./MemoryStatusNotice";

const i18n = i18next.createInstance();
beforeAll(async () => {
  await i18n.use(initReactI18next).init({
    lng: "zh-CN",
    resources: { "zh-CN": { translation: zhCN } },
  });
});

beforeEach(() => {
  status = null;
  collapsed = false;
});

function render() {
  return renderToStaticMarkup(
    <I18nextProvider i18n={i18n}>
      <MemoryStatusNotice />
    </I18nextProvider>,
  );
}

function off(kind: "busy" | "newer"): MemoryStatus {
  return {
    state: "off",
    failure: { step: "open", kind, detail: "x", appVersion: kind === "newer" ? "0.14.0" : null },
  };
}

// 能用或升级中时，全局不显示任何提示
it("shows nothing while ready or upgrading", () => {
  status = { state: "ready" };
  expect(render()).toBe("");
  status = { state: "upgrading" };
  expect(render()).toBe("");
});

// 版本更新给「检查更新」，不给重启：重启也读不了新库
it("offers an update check, not a restart, when a newer version upgraded the database", () => {
  status = off("newer");
  const html = render();
  expect(html).toContain("检查更新");
  expect(html).not.toContain("重启 Backglance</");
});

// 其它原因给「重启 Backglance」
it("offers a restart for the other reasons", () => {
  status = off("busy");
  const html = render();
  expect(html).toContain("重启 Backglance");
  expect(html).not.toContain("检查更新");
});

// 收到侧栏后，页面顶上不再显示
it("shows nothing after the user moves it into the sidebar", () => {
  status = off("busy");
  collapsed = true;
  expect(render()).toBe("");
});
