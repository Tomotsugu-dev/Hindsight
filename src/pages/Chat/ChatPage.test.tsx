// 用真的中文文案渲染，断言写成用户看到的样子
import i18next from "i18next";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { MemoryRouter } from "react-router-dom";
import { beforeAll, beforeEach, expect, it, vi } from "vitest";
import type { MemoryStatus } from "../../api/hindsight";
import { ROUTES } from "../../config/nav";
import zhCN from "../../i18n/locales/zh-CN.json";

let status: MemoryStatus | null = null;
vi.mock("../../state/memoryStatus", () => ({
  useMemoryStatus: () => status,
  useMemoryNoticeCollapsed: () => false,
  setMemoryNoticeCollapsed: () => {},
}));
vi.mock("../../api/hindsight", () => ({ api: {}, CHAT_ANSWER_READY_EVENT: "chat" }));
vi.mock("@tauri-apps/api/event", () => ({ listen: () => Promise.resolve(() => {}) }));
vi.mock("../../state/settings", () => ({
  useSettings: () => ({ settings: { ai: {}, chatPrivacyAcknowledged: true }, update: () => {} }),
}));
vi.mock("../../state/aiProfiles", () => ({ useAiProfiles: () => [] }));
vi.mock("../../state/uiState", () => ({ getUiState: () => null, setUiState: () => {} }));
// 两栏本身不在这里测，只看它们在不在
vi.mock("./ChatView", () => ({ default: () => "[chat view]" }));
vi.mock("./ConversationList", () => ({ default: () => "[conversations]" }));
vi.mock("./ChatPrivacyDialog", () => ({ ChatPrivacyDialog: () => null }));
vi.mock("../../components/BackfillBanner/BackfillBanner", () => ({ default: () => null }));

import ChatPage from "./ChatPage";

const i18n = i18next.createInstance();
beforeAll(async () => {
  await i18n.use(initReactI18next).init({
    lng: "zh-CN",
    resources: { "zh-CN": { translation: zhCN } },
  });
});

beforeEach(() => {
  status = { state: "ready" };
});

// 页面在应用里总在路由里面，标题旁的图标块按路径找侧栏项
function render() {
  return renderToStaticMarkup(
    <MemoryRouter initialEntries={[ROUTES.chat]}>
      <I18nextProvider i18n={i18n}>
        <ChatPage />
      </I18nextProvider>
    </MemoryRouter>,
  );
}

// 能用时照常显示会话列表和对话
it("shows the conversations and the chat when screen memory is ready", () => {
  const html = render();
  expect(html).toContain("[conversations]");
  expect(html).toContain("[chat view]");
});

// 升级中：会话存在记忆库里，两栏换成升级卡片
it("shows the upgrade in place of the chat while upgrading", () => {
  status = { state: "upgrading" };
  const html = render();
  expect(html).toContain("正在升级屏幕记忆");
  expect(html).toContain("完成后即可使用对话");
  expect(html).not.toContain("[chat view]");
});

// 停用：两栏换成空状态，指向页面顶上的提示
it("points to the notice when screen memory is off", () => {
  status = {
    state: "off",
    failure: {
      step: "migrate",
      kind: "diskFull",
      detail: "database or disk is full",
      appVersion: null,
    },
  };
  const html = render();
  expect(html).toContain("对话暂不可用");
  expect(html).toContain("详情请查看顶部提示");
  expect(html).not.toContain("[conversations]");
});
