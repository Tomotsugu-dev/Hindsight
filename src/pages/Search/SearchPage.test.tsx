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
vi.mock("../../api/hindsight", () => ({ api: {} }));
vi.mock("@tauri-apps/api/core", () => ({ convertFileSrc: (p: string) => p }));

import SearchPage from "./SearchPage";

const i18n = i18next.createInstance();
beforeAll(async () => {
  await i18n.use(initReactI18next).init({
    lng: "zh-CN",
    resources: { "zh-CN": { translation: zhCN } },
  });
});

beforeEach(() => {
  status = { state: "ready" };
  collapsed = false;
});

function render() {
  return renderToStaticMarkup(
    <I18nextProvider i18n={i18n}>
      <SearchPage />
    </I18nextProvider>,
  );
}

const OFF: MemoryStatus = {
  state: "off",
  failure: { step: "open", kind: "busy", detail: "database is locked", appVersion: null },
};

// 能用时照常：搜索框能输入，显示开始搜索的提示
it("lets the user search when screen memory is ready", () => {
  const html = render();
  expect(html).toContain("输入关键词，搜索你屏幕上出现过的内容");
  expect(html).not.toContain("disabled");
});

// 升级中：搜索框停用并说明原因，下面是升级卡片
it("shows the upgrade in place of the results while upgrading", () => {
  status = { state: "upgrading" };
  const html = render();
  expect(html).toContain('placeholder="升级完成后就能搜索"');
  expect(html).toContain("disabled");
  expect(html).toContain("正在升级屏幕记忆");
  expect(html).not.toContain("输入关键词，搜索你屏幕上出现过的内容");
});

// 停用：不发搜索、不露后端报错，指向页面顶上的提示
it("points to the notice when screen memory is off", () => {
  status = OFF;
  const html = render();
  expect(html).toContain("disabled");
  expect(html).toContain("屏幕文字搜索暂时不能用");
  expect(html).toContain("原因和解决办法见页面上方的提示。");
  expect(html).not.toContain("搜索不可用");
});

// 提示收到侧栏后，空状态给按钮把它叫回来
it("offers to bring the notice back after it is moved into the sidebar", () => {
  status = OFF;
  collapsed = true;
  expect(render()).toContain("查看原因和解决办法");
});
