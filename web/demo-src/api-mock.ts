// API mock —— 替换 src/api/hindsight.ts 给 demo 用。
//
// 设计要点：
// - 类型 100% 复用主仓库（type-only import），保证 demo 编译跟主应用同步
// - 方法名和主仓库的 api 一一对应，api-mock.test.ts 检查
// - 只读方法：从 fixtures 返数据（一些写操作改内存 + localStorage）
// - 长任务（AI 总结、模型下载）：用 setTimeout 模拟阶段性 emit 进度事件
// - 错误处理：尽量"成功"——demo 不应该让用户看到错误状态破坏体验

import type {
  AppDetail,
  AppGroup,
  AppGroupMember,
  AppTitles,
  AppUsage,
  AuthState,
  Category,
  CategoryInput,
  CategoryPatch,
  CaptureStatus,
  DataCount,
  PurgeReport,
  ChatAskResult,
  ChatConversationMeta,
  ChatStoredMessage,
  DaySummary,
  DaySummaryDto,
  DetailBucket,
  DetailScope,
  DeviceRow,
  DigestReport,
  EngineStatus,
  GnomeExtensionStatus,
  HourSlot,
  IgnoreRule,
  IgnoreRulesResult,
  MemoryPendingStats,
  MemoryStatus,
  MemorySearchResp,
  ModelEntry,
  ModelPick,
  PartialDownload,
  RecommendedModel,
  SegmentSummaryRow,
  Settings,
  SettingsPatch,
  SiteRow,
  SiteIconPaths,
  SiteIconDownloadRound,
  StorageInfo,
  SuperCategory,
  SuperCategoryInput,
  SuperCategoryPatch,
  SyncStatus,
  TaskConnectionTest,
  TestAiEndpointResp,
  UnclassifiedApp,
  WeekPrecheckResp,
} from "@app/api/hindsight";
import { barMinutes } from "@app/lib/segments";
import { isDefaultSegments, retranslateDefaultSegments } from "@app/utils/defaultSegments";
import youtubeIcon from "@app/assets/site-icons/youtube.svg";

// 重新导出原 api 模块里的 helper 函数（DTO → 内部类型转换）
// 主仓库代码会直接 import { dtoToDaySummary } from "@app/api/hindsight"
export function dtoToDaySummary(dto: DaySummaryDto): DaySummary {
  const [y, m, d] = dto.date.split("-").map((s) => parseInt(s, 10));
  return {
    date: new Date(y, m - 1, d),
    segments: dto.segments,
  };
}

// 重新导出原 api 里的事件常量
export const MODEL_DOWNLOAD_EVENT = "ai://model-download-progress";
export const ENGINE_DOWNLOAD_EVENT = "ai://engine-download-progress";
export const SUMMARY_PROGRESS_EVENT = "ai://summary-progress";
/** OAuth 授权 URL 就绪事件——demo 里永不触发，仅满足消费方 import。 */
export const OAUTH_URL_EVENT = "sync://oauth-url";
/** Sent when an answer is stored or stopped. */
export const CHAT_ANSWER_READY_EVENT = "chat:answer-ready";

// ────────────────────────────────────────────
// 应用图标 —— 用 Simple Icons CDN 拿品牌 SVG
// CDN 格式: https://cdn.simpleicons.org/<slug>/<hex-color>
// (key 全小写匹配，main mock 把 processName.toLowerCase() 后查表)
// ────────────────────────────────────────────

// 本地 PNG 图标（用户提供原图）—— 真实品牌 logo，相对 demo base path
// 部署后 URL: https://hindsight.kyosweb.com/demo/icons/<name>.png
const LOCAL_ICON = (name: string) => `/demo/icons/${name}.png`;

const APP_ICON_URLS: Record<string, string> = {
  // 编程（VS Code + Cursor 用本地 PNG —— Simple Icons CDN 没收录 VS Code）
  "code.exe": LOCAL_ICON("vscode"),
  code: LOCAL_ICON("vscode"),
  "cursor.exe": LOCAL_ICON("cursor"),
  "windowsterminal.exe": LOCAL_ICON("terminal"),
  "rustrover.exe": "https://cdn.simpleicons.org/rust/000000",
  // 浏览（Chrome 用本地 PNG，多彩 logo CDN 单色版没法还原）
  "chrome.exe": LOCAL_ICON("chrome"),
  "google chrome": LOCAL_ICON("chrome"),
  "firefox.exe": "https://cdn.simpleicons.org/firefox/FF7139",
  "msedge.exe": LOCAL_ICON("edge"),
  // 沟通（Teams 用本地 PNG，多层紫色 logo 比 CDN 单色更准）
  "telegram.exe": "https://cdn.simpleicons.org/telegram/26A5E4",
  "teams.exe": LOCAL_ICON("teams"),
  "wechat.exe": "https://cdn.simpleicons.org/wechat/07C160",
  // 学习
  "obsidian.exe": "https://cdn.simpleicons.org/obsidian/7C3AED",
  "notion.exe": "https://cdn.simpleicons.org/notion/000000",
  notion: "https://cdn.simpleicons.org/notion/000000",
  // 娱乐
  "spotify.exe": "https://cdn.simpleicons.org/spotify/1DB954",
  spotify: "https://cdn.simpleicons.org/spotify/1DB954",
  "discord.exe": "https://cdn.simpleicons.org/discord/5865F2",
  "steam.exe": "https://cdn.simpleicons.org/steam/000000",
  // 系统（其他分类）
  "explorer.exe": LOCAL_ICON("explorer"),
  "systemsettings.exe": LOCAL_ICON("systemsettings"),
  // 杂项（unclassified 用）
  "githubdesktop.exe": "https://cdn.simpleicons.org/github/000000",
};

import { emit } from "./tauri/event";
import i18n from "@app/i18n";
import {
  mockCategories,
  mockSettings,
  mockDevices,
  mockAuthState,
  mockSyncStatus,
  mockEngineStatus,
  mockLocalModels,
  mockRecommendedModels,
  mockDailySegments,
  mockAppGroups,
  mockSuperCategories,
  mockUnclassifiedApps,
  mockDayFor,
  dailySegmentsForLocale,
  weeklyContentForLocale,
  weekdaysForLocale,
  DEMO_SUMMARY_MODEL,
  selfDeviceNameForLocale,
  userBriefForLocale,
  isDemoUserBrief,
  DEMO_PROFILE_ID,
  demoProfileNameForLocale,
  isDemoProfileName,
} from "./fixtures";
import { persistence, shapeOf } from "./persistence";
import { sayDesktopOnly } from "./desktop-only";
import { readDemoUiState, saveDemoUiState } from "./ui-state-demo";

// 演示数据里还是中文原名的默认分类、默认大类，按当前页面语言显示。真实应用第一次启动时
// 由后端换一次名（ADR-0015）；demo 要在 /en/、/ja/ 这些页面之间切换，所以读的时候换。
function withPageLanguageNames<T extends { id: string; name: string }>(
  items: T[],
  originals: readonly { id: string; name: string }[],
  key: string,
): T[] {
  return items.map((item) => {
    const original = originals.find((o) => o.id === item.id);
    return original?.name === item.name ? { ...item, name: i18n.t(`${key}.${item.id}`) } : item;
  });
}

// ────────────────────────────────────────────
// 内部状态 —— 从 fixtures 初始化 + localStorage 覆盖
// ────────────────────────────────────────────

interface MutableState {
  categories: Category[];
  settings: Settings;
  devices: DeviceRow[];
  authState: AuthState;
  syncStatus: SyncStatus;
  appGroups: AppGroup[];
  superCategories: SuperCategory[];
  // 段总结按 source → date → segments
  daySummaries: Map<string, SegmentSummaryRow[]>;
}

/** The shape of the demo's starting data. A save made for another shape is not used. */
const SAVE_SHAPE = shapeOf({
  categories: mockCategories,
  settings: mockSettings,
  selfDevice: mockDevices.find((d) => d.isSelf),
  appGroups: mockAppGroups,
});

function loadState(): MutableState {
  const saved = persistence.load(SAVE_SHAPE);
  return {
    categories: (saved?.categories as Category[]) ?? structuredClone(mockCategories),
    settings: (saved?.settings as Settings) ?? structuredClone(mockSettings),
    devices: (saved?.selfDevice
      ? mockDevices.map((d) =>
          d.isSelf ? { ...d, ...(saved.selfDevice as Partial<DeviceRow>) } : d,
        )
      : structuredClone(mockDevices)) as DeviceRow[],
    authState: structuredClone(mockAuthState),
    syncStatus: structuredClone(mockSyncStatus),
    appGroups: (saved?.appGroups as AppGroup[]) ?? structuredClone(mockAppGroups),
    superCategories: structuredClone(mockSuperCategories),
    daySummaries: new Map([[`daily:${todayStr()}`, structuredClone(mockDailySegments)]]),
  };
}

const state = loadState();

/** mockDevices 里本机的默认名字；没改过名才跟着界面语言换。 */
const DEFAULT_SELF_DEVICE_NAME = mockDevices.find((d) => d.isSelf)?.displayName;

/** Demo website time as [last 30 days, all time] in minutes. Rules stay in memory only. */
const demoSiteMinutes: Record<string, [number, number]> = {
  "github.com": [1260, 5400],
  "gist.github.com": [60, 240],
  "docs.github.com": [45, 300],
  "bilibili.com": [520, 3100],
  "live.bilibili.com": [140, 600],
  "search.bilibili.com": [40, 180],
  "space.bilibili.com": [30, 150],
  "youtube.com": [410, 2600],
  "chatgpt.com": [380, 1500],
  "stackoverflow.com": [340, 1900],
  "claude.ai": [300, 1100],
  "google.com": [70, 420],
  "docs.google.com": [120, 500],
  "mail.google.com": [95, 720],
  "gemini.google.com": [60, 200],
  "notion.so": [210, 900],
  "docs.rs": [210, 880],
  "zhihu.com": [150, 640],
  "developer.mozilla.org": [90, 400],
  "outlook.live.com": [80, 500],
};
const demoSiteRules = new Map<string, string>([
  ["github.com", "code"],
  ["stackoverflow.com", "code"],
  ["docs.rs", "code"],
  ["developer.mozilla.org", "code"],
  ["bilibili.com", "video"],
  ["youtube.com", "video"],
  ["docs.google.com", "office"],
  ["mail.google.com", "office"],
  ["notion.so", "office"],
  ["outlook.live.com", "office"],
]);
const DEMO_SITE_ICON_URLS: SiteIconPaths = {
  "github.com": LOCAL_ICON("sites/github"),
  "gist.github.com": LOCAL_ICON("sites/github"),
  "docs.github.com": LOCAL_ICON("sites/github"),
  "bilibili.com": LOCAL_ICON("sites/bilibili"),
  "live.bilibili.com": LOCAL_ICON("sites/bilibili"),
  "search.bilibili.com": LOCAL_ICON("sites/bilibili"),
  "space.bilibili.com": LOCAL_ICON("sites/bilibili"),
  "youtube.com": youtubeIcon,
  "chatgpt.com": LOCAL_ICON("sites/chatgpt"),
  "stackoverflow.com": LOCAL_ICON("sites/stackoverflow"),
  "claude.ai": LOCAL_ICON("sites/claude"),
  "google.com": LOCAL_ICON("sites/google"),
  "docs.google.com": LOCAL_ICON("sites/google"),
  "mail.google.com": LOCAL_ICON("sites/gmail"),
  "gemini.google.com": LOCAL_ICON("sites/google"),
  "notion.so": LOCAL_ICON("sites/notion"),
  "docs.rs": LOCAL_ICON("sites/docsrs"),
  "zhihu.com": LOCAL_ICON("sites/zhihu"),
  "developer.mozilla.org": LOCAL_ICON("sites/mdn"),
  "outlook.live.com": LOCAL_ICON("sites/outlook"),
};
const demoSiteIcons: SiteIconPaths = {};

/**
 * Returns a copy of the settings with the sample values in the page language.
 *
 * The stored sample values are Chinese, and a save stores the values of the page that made it.
 * So a sample value is changed to the page language whatever language it is in, and a value the
 * visitor wrote is kept. The prompt language always follows the page.
 */
function settingsInPageLanguage(): Settings {
  const s = structuredClone(state.settings);
  const lng = (i18n.language || "zh-CN").toLowerCase();
  s.ai.promptLanguage = lng.startsWith("ja") ? "ja" : lng.startsWith("zh") ? "zh" : "en";
  if (isDemoUserBrief(s.ai.userBrief)) s.ai.userBrief = userBriefForLocale(lng);
  const demoProfile = s.ai.visibility.profiles[DEMO_PROFILE_ID];
  if (demoProfile && isDemoProfileName(demoProfile.name)) {
    demoProfile.name = demoProfileNameForLocale(lng);
  }
  // The app does the same for the segments in App.tsx when the language changes
  if (isDefaultSegments(s.ai.segments)) {
    s.ai.segments = retranslateDefaultSegments(s.ai.segments, lng);
  }
  return s;
}

function persist() {
  const selfDevice = state.devices.find((d) => d.isSelf);
  persistence.save(
    {
      categories: state.categories,
      settings: state.settings,
      selfDevice,
      appGroups: state.appGroups,
    },
    SAVE_SHAPE,
  );
}

/** Takes an app out of the group it is in. Returns it, or undefined if no group has it */
function takeMember(processName: string): AppGroupMember | undefined {
  for (const g of state.appGroups) {
    const i = g.members.findIndex((m) => m.processName === processName);
    if (i >= 0) return g.members.splice(i, 1)[0];
  }
  return undefined;
}

function todayStr(): string {
  return ymd(new Date());
}

function ymd(d: Date): string {
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

/** 本地时间带时区的 RFC 3339，跟后端写进对话记录的时间同一格式；会话列表直接截出「月-日 时:分」显示 */
function localTs(): string {
  const d = new Date();
  const pad = (n: number) => String(Math.abs(n)).padStart(2, "0");
  const offset = -d.getTimezoneOffset();
  const sign = offset >= 0 ? "+" : "-";
  return `${ymd(d)}T${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}${sign}${pad(Math.trunc(offset / 60))}:${pad(offset % 60)}`;
}

function isoDateOffset(dayOffset: number): string {
  const d = new Date();
  d.setDate(d.getDate() + dayOffset);
  return ymd(d);
}

/** "YYYY-MM-DD" 的 from..to → 每一天相对今天的 dayOffset（含两端） */
function rangeOffsets(from: string, to: string): number[] {
  const offsetOf = (key: string) => {
    const [y, m, d] = key.split("-").map((s) => parseInt(s, 10));
    const today = new Date();
    today.setHours(0, 0, 0, 0);
    return Math.round((new Date(y, m - 1, d).getTime() - today.getTime()) / 86400000);
  };
  const out: number[] = [];
  for (let o = offsetOf(from); o <= offsetOf(to); o++) out.push(o);
  return out;
}

// ────────────────────────────────────────────
// api 对象 —— 跟原 hindsight.ts 同样接口
// ────────────────────────────────────────────

// Type-checked against the real API at the end, so each call returns what the pages expect.
export const api = {
  // ─── 时段数据 ──────────────────────────────
  getDayHours: async (dayOffset: number, deviceId?: string): Promise<HourSlot[]> => {
    return mockDayFor(dayOffset, deviceId).hours;
  },
  getDayApps: async (dayOffset: number, limit?: number, deviceId?: string): Promise<AppUsage[]> => {
    const apps = mockDayFor(dayOffset, deviceId).apps;
    return limit ? apps.slice(0, limit) : apps;
  },
  getHourApps: async (
    dayOffset: number,
    hour: number,
    limit?: number,
    deviceId?: string,
  ): Promise<AppUsage[]> => {
    // 该小时的 apps —— 用全日 apps 按比例缩放代替（精确度对 demo 够用）
    const day = mockDayFor(dayOffset, deviceId);
    const slot = day.hours.find((h) => h.hour === hour);
    if (!slot || slot.segments.length === 0) return [];
    const hourCategoryIds = new Set(slot.segments.map((s) => s.categoryId));
    const hourApps = day.apps.filter((a) => hourCategoryIds.has(a.categoryId));
    // 估算 minute 比例（粗略，仅 demo 视觉用）
    const hourTotal = barMinutes(slot.segments);
    const dayTotal = day.apps.reduce((s, a) => s + a.minutes, 0);
    const scale = dayTotal > 0 ? hourTotal / dayTotal : 0;
    const scaled = hourApps.map((a) => {
      const minutes = Math.max(1, Math.round(a.minutes * scale * 2));
      return { ...a, minutes, byCategory: [{ categoryId: a.categoryId, secs: minutes * 60 }] };
    });
    scaled.sort((a, b) => b.minutes - a.minutes);
    return limit ? scaled.slice(0, limit) : scaled;
  },

  getWeekDays: async (weekOffset: number, deviceId?: string): Promise<DaySummaryDto[]> => {
    // weekOffset=0 → 本周一到周日
    const today = new Date();
    const dow = today.getDay() || 7; // 周一=1 周日=7
    const monday = new Date(today);
    monday.setDate(today.getDate() - (dow - 1) + weekOffset * 7);
    const result: DaySummaryDto[] = [];
    for (let i = 0; i < 7; i++) {
      const d = new Date(monday);
      d.setDate(monday.getDate() + i);
      const offsetFromToday = Math.round((d.getTime() - today.getTime()) / (24 * 3600 * 1000));
      // 未来日期返空
      if (offsetFromToday > 0) {
        result.push({
          date: `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`,
          segments: [],
        });
        continue;
      }
      const day = mockDayFor(offsetFromToday, deviceId);
      // 全日聚合
      const segMap = new Map<string, number>();
      for (const slot of day.hours) {
        for (const seg of slot.segments) {
          segMap.set(seg.categoryId, (segMap.get(seg.categoryId) ?? 0) + seg.secs);
        }
      }
      result.push({
        date: `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`,
        segments: Array.from(segMap.entries()).map(([categoryId, secs]) => ({
          categoryId,
          secs,
        })),
      });
    }
    return result;
  },
  getWeekApps: async (
    weekOffset: number,
    limit?: number,
    deviceId?: string,
  ): Promise<AppUsage[]> => {
    // 聚合 7 天 apps
    const today = new Date();
    const dow = today.getDay() || 7;
    const monday = new Date(today);
    monday.setDate(today.getDate() - (dow - 1) + weekOffset * 7);
    const map = new Map<string, AppUsage>();
    for (let i = 0; i < 7; i++) {
      const d = new Date(monday);
      d.setDate(monday.getDate() + i);
      const offset = Math.round((d.getTime() - today.getTime()) / (24 * 3600 * 1000));
      if (offset > 0) continue;
      const day = mockDayFor(offset, deviceId);
      for (const a of day.apps) {
        const cur = map.get(a.groupId);
        if (cur) {
          cur.minutes += a.minutes;
          cur.byCategory = [{ categoryId: cur.categoryId, secs: cur.minutes * 60 }];
        } else map.set(a.groupId, { ...a });
      }
    }
    const sorted = Array.from(map.values()).sort((a, b) => b.minutes - a.minutes);
    return limit ? sorted.slice(0, limit) : sorted;
  },

  getMonthDays: async (monthOffset: number, deviceId?: string): Promise<DaySummaryDto[]> => {
    // monthOffset=0 → 本月 1 日到月末
    const today = new Date();
    const target = new Date(today.getFullYear(), today.getMonth() + monthOffset, 1);
    const daysInMonth = new Date(target.getFullYear(), target.getMonth() + 1, 0).getDate();
    const result: DaySummaryDto[] = [];
    for (let i = 0; i < daysInMonth; i++) {
      const d = new Date(target);
      d.setDate(1 + i);
      const offsetFromToday = Math.round((d.getTime() - today.getTime()) / (24 * 3600 * 1000));
      // 未来日期返空
      if (offsetFromToday > 0) {
        result.push({
          date: `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`,
          segments: [],
        });
        continue;
      }
      const day = mockDayFor(offsetFromToday, deviceId);
      const segMap = new Map<string, number>();
      for (const slot of day.hours) {
        for (const seg of slot.segments) {
          segMap.set(seg.categoryId, (segMap.get(seg.categoryId) ?? 0) + seg.secs);
        }
      }
      result.push({
        date: `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`,
        segments: Array.from(segMap.entries()).map(([categoryId, secs]) => ({
          categoryId,
          secs,
        })),
      });
    }
    return result;
  },
  getMonthApps: async (
    monthOffset: number,
    limit?: number,
    deviceId?: string,
  ): Promise<AppUsage[]> => {
    const today = new Date();
    const target = new Date(today.getFullYear(), today.getMonth() + monthOffset, 1);
    const daysInMonth = new Date(target.getFullYear(), target.getMonth() + 1, 0).getDate();
    const map = new Map<string, AppUsage>();
    for (let i = 0; i < daysInMonth; i++) {
      const d = new Date(target);
      d.setDate(1 + i);
      const offset = Math.round((d.getTime() - today.getTime()) / (24 * 3600 * 1000));
      if (offset > 0) continue;
      const day = mockDayFor(offset, deviceId);
      for (const a of day.apps) {
        const cur = map.get(a.groupId);
        if (cur) {
          cur.minutes += a.minutes;
          cur.byCategory = [{ categoryId: cur.categoryId, secs: cur.minutes * 60 }];
        } else map.set(a.groupId, { ...a });
      }
    }
    const sorted = Array.from(map.values()).sort((a, b) => b.minutes - a.minutes);
    return limit ? sorted.slice(0, limit) : sorted;
  },

  // ─── 全部历史（from..to 是 "YYYY-MM-DD"，演示数据按天拼出来） ───
  getRangeCategoryTime: async (
    from: string,
    to: string,
    deviceId?: string,
  ): Promise<DaySummaryDto[]> =>
    rangeOffsets(from, to).map((offset) => {
      const segMap = new Map<string, number>();
      for (const slot of mockDayFor(offset, deviceId).hours) {
        for (const seg of slot.segments) {
          segMap.set(seg.categoryId, (segMap.get(seg.categoryId) ?? 0) + seg.secs);
        }
      }
      return {
        date: isoDateOffset(offset),
        segments: Array.from(segMap, ([categoryId, secs]) => ({ categoryId, secs })),
      };
    }),
  getRangeApps: async (from: string, to: string, deviceId?: string): Promise<AppUsage[]> => {
    const map = new Map<string, AppUsage>();
    for (const offset of rangeOffsets(from, to)) {
      for (const a of mockDayFor(offset, deviceId).apps) {
        const cur = map.get(a.groupId);
        if (cur) {
          cur.minutes += a.minutes;
          cur.byCategory = [{ categoryId: cur.categoryId, secs: cur.minutes * 60 }];
        } else map.set(a.groupId, { ...a });
      }
    }
    return Array.from(map.values()).sort((a, b) => b.minutes - a.minutes);
  },

  // ─── 分类 ──────────────────────────────────
  listCategories: async (): Promise<Category[]> =>
    withPageLanguageNames(structuredClone(state.categories), mockCategories, "categories.defaults"),
  createCategory: async (input: CategoryInput): Promise<Category> => {
    const c: Category = {
      id: `c-${Date.now()}`,
      name: input.name,
      color: input.color,
      icon: input.icon,
      builtin: false,
      apps: [],
      superCategoryId: null,
    };
    state.categories.push(c);
    persist();
    return c;
  },
  updateCategory: async (id: string, patch: CategoryPatch): Promise<void> => {
    const c = state.categories.find((x) => x.id === id);
    if (c) {
      if (patch.name !== undefined) c.name = patch.name;
      if (patch.color !== undefined) c.color = patch.color;
      if (patch.icon !== undefined) c.icon = patch.icon;
      persist();
    }
  },
  deleteCategory: async (id: string): Promise<void> => {
    state.categories = state.categories.filter((x) => x.id !== id);
    persist();
  },
  reorderCategories: async (orderedIds: string[]): Promise<void> => {
    state.categories.sort((a, b) => orderedIds.indexOf(a.id) - orderedIds.indexOf(b.id));
    persist();
  },

  // ─── 大类（super-category）—— v28+ ────────
  // 主仓库的 useSuperCategoriesProvider 启动时无条件调 listSuperCategories；
  // demo 必须实现这一组，否则 useSuperCategories 抛错 → 整树 unmount
  listSuperCategories: async (): Promise<SuperCategory[]> =>
    withPageLanguageNames(
      structuredClone(state.superCategories),
      mockSuperCategories,
      "categories.super.defaults",
    ),
  createSuperCategory: async (input: SuperCategoryInput): Promise<SuperCategory> => {
    const s: SuperCategory = {
      id: `sup-${Date.now()}`,
      name: input.name,
      color: input.color,
      icon: input.icon,
      sortOrder: state.superCategories.length,
    };
    state.superCategories.push(s);
    return s;
  },
  updateSuperCategory: async (id: string, patch: SuperCategoryPatch): Promise<void> => {
    const s = state.superCategories.find((x) => x.id === id);
    if (s) {
      if (patch.name !== undefined) s.name = patch.name;
      if (patch.color !== undefined) s.color = patch.color;
      if (patch.icon !== undefined) s.icon = patch.icon;
    }
  },
  reorderSuperCategories: async (orderedIds: string[]): Promise<void> => {
    state.superCategories.sort((a, b) => orderedIds.indexOf(a.id) - orderedIds.indexOf(b.id));
  },
  deleteSuperCategory: async (id: string): Promise<void> => {
    state.superCategories = state.superCategories.filter((x) => x.id !== id);
    // 子分类 super_category_id 置 null（跟 Rust 端语义一致）
    for (const c of state.categories) {
      if (c.superCategoryId === id) c.superCategoryId = null;
    }
    persist();
  },
  assignCategoryToSuper: async (categoryId: string, superId: string | null): Promise<void> => {
    const c = state.categories.find((x) => x.id === categoryId);
    if (c) {
      c.superCategoryId = superId;
      persist();
    }
  },

  // ─── 应用分配 ──────────────────────────────
  assignApp: async (processName: string, categoryId: string): Promise<void> => {
    // 从其他分类移除
    for (const c of state.categories) c.apps = c.apps.filter((a) => a !== processName);
    const target = state.categories.find((c) => c.id === categoryId);
    if (target && !target.apps.includes(processName)) target.apps.push(processName);
    persist();
  },
  unassignApp: async (processName: string): Promise<void> => {
    for (const c of state.categories) c.apps = c.apps.filter((a) => a !== processName);
    persist();
  },
  listUnclassifiedApps: async (_daysBack?: number): Promise<UnclassifiedApp[]> =>
    structuredClone(mockUnclassifiedApps),
  translateDefaultCategoryNames: async (
    _categories: Record<string, string>,
    _superCategories: Record<string, string>,
  ): Promise<void> => {},

  // ─── App groups ───────────────────────────
  listAppGroups: async (): Promise<AppGroup[]> => structuredClone(state.appGroups),
  mergeAppGroup: async (processName: string, targetGroupId: string): Promise<void> => {
    const g = state.appGroups.find((x) => x.id === targetGroupId);
    if (!g || g.members.some((m) => m.processName === processName)) return;
    // Like the app, the old group stays, even when it is left empty
    const member = takeMember(processName) ?? {
      processName,
      recentSecs: 0,
      lastDeviceId: "demo-self",
    };
    g.members.push(member);
    persist();
  },
  unmergeAppGroup: async (processName: string): Promise<void> => {
    // Like the app: back to the group named after the process, made again if it is gone,
    // with the category of the group it leaves
    const from = state.appGroups.find((g) => g.members.some((m) => m.processName === processName));
    if (!from || from.id === processName) return;
    const member = takeMember(processName);
    if (!member) return;
    let own = state.appGroups.find((g) => g.id === processName);
    if (!own) {
      own = { id: processName, displayName: processName, categoryId: null, members: [] };
      state.appGroups.push(own);
    }
    own.categoryId = from.categoryId;
    own.members.push(member);
    persist();
  },
  renameAppGroup: async (groupId: string, displayName: string): Promise<void> => {
    const g = state.appGroups.find((x) => x.id === groupId);
    if (g) {
      g.displayName = displayName;
      persist();
    }
  },
  assignAppGroupCategory: async (groupId: string, categoryId: string | null): Promise<void> => {
    const g = state.appGroups.find((x) => x.id === groupId);
    if (g) {
      g.categoryId = categoryId;
      persist();
    }
  },

  // ─── Website rules ────────────────────────
  listSites: async (): Promise<SiteRow[]> => {
    const hosts = new Set([...Object.keys(demoSiteMinutes), ...demoSiteRules.keys()]);
    const rows = [...hosts].map((host): SiteRow => {
      const [minutes30d, minutesTotal] = demoSiteMinutes[host] ?? [0, 0];
      // Longest matching domain: the host itself first, then each parent domain.
      const labels = host.split(".");
      let ruleHost: string | null = null;
      for (let i = 0; i < labels.length - 1 && ruleHost === null; i++) {
        const candidate = labels.slice(i).join(".");
        if (demoSiteRules.has(candidate)) ruleHost = candidate;
      }
      return {
        host,
        minutes30d,
        minutesTotal,
        categoryId: ruleHost ? (demoSiteRules.get(ruleHost) ?? null) : null,
        follows: ruleHost && ruleHost !== host ? ruleHost : null,
      };
    });
    return rows.sort(
      (a, b) =>
        b.minutes30d - a.minutes30d ||
        b.minutesTotal - a.minutesTotal ||
        a.host.localeCompare(b.host),
    );
  },
  setSiteRule: async (host: string, categoryId: string): Promise<void> => {
    demoSiteRules.set(host, categoryId);
  },
  removeSiteRule: async (host: string): Promise<void> => {
    demoSiteRules.delete(host);
  },
  // Deletes the time of the website and of its subdomains without their own rule.
  purgeSiteData: async (host: string): Promise<void> => {
    for (const h of Object.keys(demoSiteMinutes)) {
      const sub = h.endsWith(`.${host}`) && !demoSiteRules.has(h);
      if (h === host || sub) delete demoSiteMinutes[h];
    }
  },
  getSiteIcons: async (): Promise<SiteIconPaths> => {
    const listed = new Set([...Object.keys(demoSiteMinutes), ...demoSiteRules.keys()]);
    for (const host of Object.keys(demoSiteIcons)) {
      if (!listed.has(host)) delete demoSiteIcons[host];
    }
    return { ...demoSiteIcons };
  },
  downloadSiteIcons: async (hosts: string[]): Promise<SiteIconDownloadRound> => {
    if (!state.settings.downloadSiteIcons) return { icons: {}, remaining: 0 };
    const due = [...new Set(hosts)].filter(
      (host) => !demoSiteIcons[host] && DEMO_SITE_ICON_URLS[host] !== undefined,
    );
    const icons: SiteIconPaths = {};
    // Bundled website icons keep this demo offline. Missing icons keep the globe placeholder.
    for (const host of due.slice(0, 12)) {
      icons[host] = DEMO_SITE_ICON_URLS[host];
      demoSiteIcons[host] = icons[host];
    }
    return { icons, remaining: Math.max(0, due.length - 12) };
  },

  // ─── Capture ───────────────────────────────
  startCapture: async (): Promise<void> => {
    state.settings.captureEnabled = true;
    persist();
  },
  stopCapture: async (): Promise<void> => {
    state.settings.captureEnabled = false;
    persist();
  },
  getCaptureStatus: async (): Promise<CaptureStatus> => ({
    running: state.settings.captureEnabled,
    todayCount: 18432,
    lastCaptureAt: new Date().toISOString(),
    lastError: null,
  }),
  getAppIcon: async (processName: string): Promise<string | null> => {
    return APP_ICON_URLS[processName.toLowerCase()] ?? null;
  },
  // 导出报告时没有图标，退回分类色
  getAppIconDataUrl: async (_processName: string): Promise<string | null> => null,
  setPluginsBadge: async (_show: boolean): Promise<void> => {},
  // "ready" 时页面不显示 GNOME 扩展的提示
  getGnomeExtensionStatus: async (): Promise<GnomeExtensionStatus> => "ready",
  enableGnomeExtension: async (): Promise<GnomeExtensionStatus> => "ready",

  // ─── Settings ──────────────────────────────
  getSettings: async (): Promise<Settings> => settingsInPageLanguage(),
  // Returns what getSettings returns: the page shows this copy after each save
  updateSettings: async (patch: SettingsPatch): Promise<Settings> => {
    state.settings = { ...state.settings, ...patch };
    if (patch.ai) state.settings.ai = { ...state.settings.ai, ...patch.ai };
    persist();
    return settingsInPageLanguage();
  },
  // The demo keeps the UI state in localStorage and never imports, see ui-state-demo.ts
  getUiState: async (): Promise<Record<string, string>> => readDemoUiState(),
  setUiState: async (key: string, value: string | null): Promise<void> =>
    saveDemoUiState(key, value),
  importUiState: async (): Promise<Record<string, string>> => readDemoUiState(),
  addIgnoreRule: async (
    processName: string,
    titleKeyword: string | null,
  ): Promise<IgnoreRulesResult> => {
    const rules = state.settings.ignoreRules ?? [];
    const exists = rules.some(sameIgnoreRule(processName, titleKeyword));
    return saveIgnoreRules(exists ? rules : [...rules, { processName, titleKeyword }]);
  },
  removeIgnoreRule: async (
    processName: string,
    titleKeyword: string | null,
  ): Promise<IgnoreRulesResult> => {
    const same = sameIgnoreRule(processName, titleKeyword);
    return saveIgnoreRules((state.settings.ignoreRules ?? []).filter((r) => !same(r)));
  },
  getStorageInfo: async (): Promise<StorageInfo> => ({
    dbBytes: 42 * 1024 * 1024,
    memoryDbBytes: 18 * 1024 * 1024,
    screenshotsBytes: 1.2 * 1024 * 1024 * 1024,
    dbPath: "C:\\Users\\demo\\AppData\\Roaming\\Hindsight\\hindsight.db",
    screenshotsPath: "C:\\Users\\demo\\AppData\\Roaming\\Hindsight\\screenshots",
  }),
  purgeLocalData: async (): Promise<void> => {
    // eslint-disable-next-line no-console
    console.warn("[demo] purgeLocalData 在 demo 模式下不会真的清除数据");
  },
  purgeScreenshots: async (): Promise<void> => {
    // eslint-disable-next-line no-console
    console.warn("[demo] purgeScreenshots 在 demo 模式下不会真的清除数据");
  },
  openScreenshotsDir: async (): Promise<void> => sayDesktopOnly(),
  // No files in the demo, so changing the folder does not ask to move anything
  countScreenshots: async (_root: string): Promise<number> => 0,
  moveScreenshots: async (_from: string, _to: string): Promise<number> => 0,
  getDataRoot: async (): Promise<string> => "C:\\Users\\demo\\AppData\\Roaming\\Hindsight",
  setDataRoot: async (_path: string): Promise<void> => {},

  // ─── Devices ───────────────────────────────
  listDevices: async (): Promise<DeviceRow[]> =>
    structuredClone(state.devices).map((d) =>
      // 没改过名的本机，名字跟着界面语言走
      d.isSelf && d.displayName === DEFAULT_SELF_DEVICE_NAME
        ? { ...d, displayName: selfDeviceNameForLocale(i18n.language || "zh-CN") }
        : d,
    ),
  updateSelfDevice: async (name?: string, color?: string, icon?: string): Promise<DeviceRow> => {
    const self = state.devices.find((d) => d.isSelf);
    if (self) {
      if (name !== undefined) self.displayName = name;
      if (color !== undefined) self.color = color;
      if (icon !== undefined) self.icon = icon;
      persist();
    }
    return structuredClone(self!);
  },
  authStatus: async (): Promise<AuthState> => structuredClone(state.authState),
  signInWithGoogle: async (): Promise<AuthState> => {
    // 模拟登录成功
    state.authState = {
      ...structuredClone(mockAuthState),
      signedIn: true,
      uid: "demo-uid",
      email: "demo@hindsight.app",
      configured: true,
    };
    return structuredClone(state.authState);
  },
  signOut: async (): Promise<void> => {
    state.authState = structuredClone(mockAuthState);
  },
  connectWebdav: async (serverUrl: string, user: string): Promise<void> => {
    // 模拟连接成功
    state.authState = {
      ...structuredClone(mockAuthState),
      backend: "webdav",
      signedIn: true,
      webdavUrl: serverUrl,
      webdavUser: user,
    };
  },
  syncStatus: async (): Promise<SyncStatus> => structuredClone(state.syncStatus),
  syncNow: () => syncRound(),
  syncRetryFailed: async (): Promise<void> => {
    state.syncStatus.deadLetter = 0;
    await syncRound();
  },
  setSyncPaused: async (paused: boolean): Promise<void> => {
    state.syncStatus.paused = paused;
  },

  // ─── AI external endpoint ──────────────────
  testAiEndpoint: async (_endpoint: string, _apiKey?: string): Promise<TestAiEndpointResp> => ({
    ok: true,
    models: ["gpt-4o-mini", "gpt-4o", "deepseek-chat"],
    message: "Demo 模式 · 假返回",
  }),

  // ─── AI engine ─────────────────────────────
  getEngineStatus: async (): Promise<EngineStatus> => structuredClone(mockEngineStatus),
  downloadBinary: async (_force = false): Promise<void> => {
    await simulateEngineDownload();
  },
  deleteBinary: async (): Promise<void> => {},
  downloadOcrRuntime: async (_force = false): Promise<void> => {
    // demo 里 runtime 视作已装,直接返回
  },
  deleteOcrRuntime: async (): Promise<void> => {},
  openEngineDir: async (): Promise<void> => {},
  testAiConnections: async (): Promise<TaskConnectionTest[]> => [
    {
      task: "daily",
      kind: "local",
      model: "Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf",
      ok: true,
      message: "",
    },
    {
      task: "weekly",
      kind: "local",
      model: "Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf",
      ok: true,
      message: "",
    },
    {
      task: "chat",
      kind: "local",
      model: "Qwen2.5-VL-3B-Instruct-Q4_K_M.gguf",
      ok: true,
      message: "",
    },
  ],
  stopEngine: async (): Promise<void> => {},

  // ─── Models ────────────────────────────────
  listLocalModels: async (): Promise<ModelEntry[]> => structuredClone(localModels),
  deleteModel: async (filename: string): Promise<void> => {
    const i = localModels.findIndex((m) => m.filename === filename);
    if (i >= 0) localModels.splice(i, 1);
  },
  listRecommendedModels: async (): Promise<RecommendedModel[]> =>
    structuredClone(mockRecommendedModels),
  downloadModel: async (
    _repo: string,
    file: string,
    expectedBytes: number,
    saveAs?: string | null,
  ): Promise<string> => {
    const filename = saveAs ?? file;
    await simulateModelDownload(filename, expectedBytes);
    const path = `C:\\Users\\demo\\AppData\\Roaming\\Hindsight\\ai\\models\\${filename}`;
    if (!localModels.some((m) => m.filename === filename)) {
      const isMmproj = /mmproj/i.test(filename);
      localModels.push({
        filename,
        path,
        sizeBytes: expectedBytes,
        isMmproj,
        supportsTools: isMmproj ? null : true,
      });
    }
    return path;
  },
  cancelModelDownload: async (file: string): Promise<void> => {
    downloadPauses.add(file);
  },
  listPartialDownloads: async (): Promise<PartialDownload[]> =>
    Array.from(partialDownloads, ([filename, downloadedBytes]) => ({ filename, downloadedBytes })),
  setTaskModel: async (
    task: "daily" | "weekly" | "chat",
    model: ModelPick | null,
  ): Promise<void> => {
    if (task === "weekly") {
      state.settings.ai.picks.weekly = model ?? { kind: "inherit" };
    } else if (task === "daily") {
      state.settings.ai.picks.daily = model && model.kind !== "inherit" ? model : null;
    } else {
      state.settings.ai.picks.chat = model && model.kind !== "inherit" ? model : null;
    }
    persist();
  },

  // ─── AI summary ────────────────────────────
  generateDaySummary: async (
    date: string,
    _forceRefresh: boolean,
    _deviceId: string | null,
    _profile: string | null = null,
  ): Promise<void> => {
    await simulateSummaryProgress(date, "daily");
  },
  retrySummarySegment: async (
    date: string,
    segmentIdx: number,
    _deviceId: string | null,
    _profile: string | null = null,
  ): Promise<void> => {
    await simulateSegmentRetry(date, segmentIdx, "daily");
  },
  cancelDaySummary: async (): Promise<void> => {
    summaryStopped = true;
  },
  getDaySummary: async (date: string): Promise<SegmentSummaryRow[]> => {
    const stored = state.daySummaries.get(`daily:${date}`) ?? [];
    // The sample text follows the page language, so a language switch shows it at once
    const samples = dailySegmentsForLocale(i18n.language || "zh-CN");
    return stored.map((row) => withEdit({ ...samples[row.segmentIdx], localDate: date }));
  },
  // Like the app, an edit stays until the report or the segment runs again. A page reload drops it
  editSummarySegment: async (
    source: string,
    date: string,
    segmentIdx: number,
    content: string,
  ): Promise<SegmentSummaryRow> => {
    const rows =
      source === "weekly"
        ? [await api.getWeekSummary(date)].filter((r) => r !== null)
        : await api.getDaySummary(date);
    const row = rows.find((r) => r.segmentIdx === segmentIdx);
    if (!row) throw "invalid input: summary segment not found";
    segmentEdits.set(`${source}:${date}:${segmentIdx}`, {
      content,
      generatedAt: new Date().toISOString(),
    });
    return withEdit(row);
  },

  // ─── Weekly summary ────────────────────────
  generateWeekSummary: async (
    weekStart: string,
    _forceRefresh: boolean,
    _allowMissingDays: boolean = false,
    _profile: string | null = null,
    fillMissingDays: boolean = false,
  ): Promise<void> => {
    if (fillMissingDays && !(await simulateFill(weekStart))) return;
    await simulateWeeklyProgress(weekStart);
  },
  precheckWeekSummary: async (weekStart: string): Promise<WeekPrecheckResp> => {
    const weekdays = weekdaysForLocale(i18n.language || "zh-CN");
    // Local midnight. `new Date("YYYY-MM-DD")` is UTC midnight, the day before west of UTC.
    const [y, m, d] = weekStart.split("-").map((s) => parseInt(s, 10));
    const days = Array.from({ length: 7 }, (_, i) => {
      const date = ymd(new Date(y, m - 1, d + i));
      return {
        date,
        weekday: weekdays[i],
        // 前 5 天有日报，其余的天补过或生成过也算
        hasDaily: i < 5 || (state.daySummaries.get(`daily:${date}`)?.length ?? 0) > 0,
        hasActivity: true,
      };
    });
    const daysWithDaily = days.filter((day) => day.hasDaily).length;
    return { days, daysWithDaily, daysActivityOnly: 7 - daysWithDaily };
  },
  getWeekSummary: async (weekStart: string): Promise<SegmentSummaryRow | null> => {
    const row = state.daySummaries.get(`weekly:${weekStart}`)?.[0];
    return row ? withEdit(structuredClone(row)) : null;
  },
  clearWeekSummary: async (weekStart: string): Promise<void> => {
    state.daySummaries.delete(`weekly:${weekStart}`);
    dropEdits("weekly", weekStart);
  },

  clearDaySummary: async (date: string): Promise<void> => {
    state.daySummaries.delete(`daily:${date}`);
    dropEdits("daily", date);
  },
  // ─── 应用详情钻取（日 24 小时柱 / 周 7 天柱 / 月 30 天柱） ───
  getAppBuckets: async (
    scope: DetailScope,
    _offset: number,
    groupId: string,
    _deviceId?: string,
  ): Promise<DetailBucket[]> => mockScopeDetail(scope, groupId).buckets,
  getAppTitles: async (
    scope: DetailScope,
    _offset: number,
    groupId: string,
    _deviceId?: string,
  ): Promise<AppTitles> => {
    const { titles, isBrowser } = mockScopeDetail(scope, groupId);
    return { titles, isBrowser };
  },
  getAppRangeDetail: async (
    from: string,
    to: string,
    groupId: string,
    _deviceId?: string,
  ): Promise<AppDetail> => mockAppDetail("days", rangeOffsets(from, to).length, groupId),

  // ─── Chat（演示回答） ────────────────────
  chatAsk: async (
    question: string,
    conversationId: number | null,
    _locale?: string,
    askId?: string,
    parentGuid?: string,
  ): Promise<ChatAskResult> => {
    const now = localTs();
    let conv = chatConvs.find((c) => c.meta.id === conversationId);
    if (!conv) {
      conv = {
        meta: {
          id: chatNextConvId++,
          title: question.length > 24 ? `${question.slice(0, 24)}…` : question,
          createdTs: now,
          updatedTs: now,
        },
        messages: [],
      };
      chatConvs.unshift(conv);
    }
    conv.meta.updatedTs = now;
    // 消息树:与真实端同一约定("" = 挂根,guid = 挂点,缺省 = 链尾),
    // demo 里编辑分支因此可完整演示
    const tip = conv.messages[conv.messages.length - 1];
    const parent = parentGuid === "" ? null : (parentGuid ?? tip?.guid ?? null);
    const userGuid = `demo-${chatNextMsgId}`;
    conv.messages.push({
      id: chatNextMsgId++,
      role: "user",
      content: question,
      citations: [],
      degraded: false,
      createdTs: now,
      promptTokens: null,
      completionTokens: null,
      reasoningTokens: null,
      elapsedMs: null,
      guid: userGuid,
      parentGuid: parent,
    });
    // Like the app, the question stays in the chat when the answer is stopped
    if (await waitForAnswer(askId)) return stopAnswer(conv.meta.id, askId);
    const answer = chatDemoAnswer(question);
    conv.messages.push({
      id: chatNextMsgId,
      role: "assistant",
      content: answer.text,
      citations: answer.citations,
      degraded: false,
      createdTs: now,
      promptTokens: 1284,
      completionTokens: 236,
      reasoningTokens: 178,
      elapsedMs: 3800,
      guid: `demo-${chatNextMsgId++}`,
      parentGuid: userGuid,
    });
    await answerReady(conv.meta.id, askId, true);
    return {
      conversationId: conv.meta.id,
      cancelled: false,
      text: answer.text,
      citations: answer.citations,
      steps: 2,
      degraded: false,
      promptTokens: 1284,
      completionTokens: 236,
      reasoningTokens: 178,
      elapsedMs: 3800,
    };
  },
  chatInflight: async (_conversationId: number): Promise<string | null> => null,
  chatCancel: async (askId: string): Promise<boolean> => {
    if (!chatStops.has(askId)) return false;
    chatStops.set(askId, true);
    return true;
  },
  chatRegenerate: async (
    conversationId: number,
    _locale?: string,
    askId?: string,
    leafGuid?: string,
  ): Promise<ChatAskResult> => {
    if (await waitForAnswer(askId)) return stopAnswer(conversationId, askId);
    const conv = chatConvs.find((c) => c.meta.id === conversationId);
    if (!conv) throw new Error("no question to answer again");
    // 与真实端同语义:沿指定叶子(缺省链尾)回溯 parent 找最近提问
    const byGuid = new Map(conv.messages.map((msg) => [msg.guid, msg]));
    let cur = leafGuid ? byGuid.get(leafGuid) : conv.messages[conv.messages.length - 1];
    const leaf = cur;
    while (cur && cur.role !== "user") {
      cur = cur.parentGuid ? byGuid.get(cur.parentGuid) : undefined;
    }
    if (!cur || !leaf) throw new Error("no question to answer again");
    const now = localTs();
    conv.meta.updatedTs = now;
    const answer = chatDemoAnswer(cur.content);
    conv.messages.push({
      id: chatNextMsgId,
      role: "assistant",
      content: answer.text,
      citations: answer.citations,
      degraded: false,
      createdTs: now,
      promptTokens: 1284,
      completionTokens: 236,
      reasoningTokens: 178,
      elapsedMs: 3800,
      guid: `demo-${chatNextMsgId++}`,
      parentGuid: leaf.guid,
    });
    await answerReady(conv.meta.id, askId, true);
    return {
      conversationId: conv.meta.id,
      cancelled: false,
      text: answer.text,
      citations: answer.citations,
      steps: 2,
      degraded: false,
      promptTokens: 1284,
      completionTokens: 236,
      reasoningTokens: 178,
      elapsedMs: 3800,
    };
  },
  chatListConversations: async (): Promise<ChatConversationMeta[]> =>
    chatConvs.map((c) => structuredClone(c.meta)),
  chatGetMessages: async (conversationId: number): Promise<ChatStoredMessage[]> =>
    structuredClone(chatConvs.find((c) => c.meta.id === conversationId)?.messages ?? []),
  chatRenameConversation: async (conversationId: number, title: string): Promise<void> => {
    const conv = chatConvs.find((c) => c.meta.id === conversationId);
    if (conv) {
      conv.meta.title = title;
      conv.meta.updatedTs = localTs();
    }
  },
  chatDeleteConversation: async (conversationId: number): Promise<void> => {
    const i = chatConvs.findIndex((c) => c.meta.id === conversationId);
    if (i >= 0) chatConvs.splice(i, 1);
  },

  // ─── 屏幕记忆（demo 无积压） ──────────────
  memoryPendingStats: async (): Promise<MemoryPendingStats> => ({
    unregistered: 0,
    pendingOcr: 0,
    total: 0,
    digestRunning: false,
  }),
  memoryStatus: async (): Promise<MemoryStatus> => ({ state: "ready" }),
  memoryBackfill: async (): Promise<number> => 0,
  memoryDigestNow: async (): Promise<DigestReport> => ({
    processed: 0,
    failed: 0,
    skippedMissingFile: 0,
  }),
  memoryDigestStop: async (): Promise<void> => {},
  memorySearch: async (
    query: string,
    limit?: number,
    offset?: number,
  ): Promise<MemorySearchResp> => {
    await sleep(300); // 模拟索引查询耗时
    const hits = demoSearchHits(query);
    const start = offset ?? 0;
    const size = limit ?? hits.length;
    return { total: hits.length, hits: hits.slice(start, start + size) };
  },
  memoryLocate: async (
    path: string,
    words: string[],
  ): Promise<[number, number, number, number][]> => {
    const screen = DEMO_SCREENS.find((s) => s.frame === path);
    const terms = words.map((word) => word.trim().toLowerCase()).filter(Boolean);
    // 与正式端一致：返回包含检索词的文字行位置，由搜索页绘制高亮框。
    return (screen?.lines ?? [])
      .filter((line) => terms.some((word) => line.text.toLowerCase().includes(word)))
      .map((line) => line.box);
  },
  memorySessionText: async (sessionId: number): Promise<string> =>
    DEMO_SCREENS.find((s) => s.sessionId === sessionId)?.text ?? "",

  // ─── 杂项 no-op ──────────────────────────
  writeTextFile: async (_path: string, _content: string): Promise<void> => {},
  exportUsageXlsx: async (_path: string, _spec: unknown): Promise<void> => {},
  // Demo pretends the user has a full year of history, so the All-time
  // heatmap renders every month with color.
  earliestActivityDate: async (): Promise<string | null> => isoDateOffset(-364),
  setTrayLabels: async (_show: string, _quit: string): Promise<void> => {},
  testAiChat: async (
    _endpoint: string,
    _apiKey: string | undefined,
    _model: string,
    _withImage: boolean,
  ): Promise<TestAiEndpointResp> => ({
    ok: true,
    models: [],
    message: "Demo 模式 · 假返回",
  }),
  importModel: async (srcPath: string): Promise<string> => srcPath,
  // demo 不真删数据,只让弹窗跑通(真实端会清活动/截图/OCR 索引)
  purgeAppGroupData: async (_groupId: string): Promise<void> => {},
  countTargetData: async (): Promise<DataCount> => ({
    activities: 0,
    screenshots: 0,
    screenshotBytes: 0,
  }),
  purgePrivateData: async (): Promise<PurgeReport> => ({
    activities: 0,
    screenshots: 0,
    memorySessions: 0,
  }),
  purgeCloudData: async (_keepLocal: boolean): Promise<number> => DEMO_CLOUD_FILES,
  forgetRemoteDevice: async (deviceId: string): Promise<number> => {
    const i = state.devices.findIndex((d) => d.deviceId === deviceId && !d.isSelf);
    if (i >= 0) state.devices.splice(i, 1);
    return DEMO_CLOUD_FILES;
  },
} satisfies typeof import("@app/api/hindsight").api;

/** How many cloud files the demo says it removed. The done message shows it. */
const DEMO_CLOUD_FILES = 36;

// ────────────────────────────────────────────
// Chat 演示状态 + 固定示例回答（按界面语言）
// ────────────────────────────────────────────

interface DemoConv {
  meta: ChatConversationMeta;
  messages: ChatStoredMessage[];
}
const chatConvs: DemoConv[] = [];
let chatNextConvId = 1;
let chatNextMsgId = 1;
/** Ask ids of the answers being written. The value is true once the user stops one. */
const chatStops = new Map<string, boolean>();

/** Waits as long as a demo answer takes. Returns true if the user stopped it. */
async function waitForAnswer(askId: string | undefined): Promise<boolean> {
  if (!askId) {
    await sleep(900);
    return false;
  }
  chatStops.set(askId, false);
  try {
    return await sleepUntilStopped(900, () => chatStops.get(askId) === true);
  } finally {
    chatStops.delete(askId);
  }
}

/** Sends the event the app sends when an answer is stored or stopped. The chat pages reload on it. */
function answerReady(
  conversationId: number,
  askId: string | undefined,
  ok: boolean,
): Promise<void> {
  return emit(CHAT_ANSWER_READY_EVENT, { conversationId, askId: askId ?? "", ok });
}

/** Ends a stopped question like the app: sends the event, then returns an empty answer. */
async function stopAnswer(
  conversationId: number,
  askId: string | undefined,
): Promise<ChatAskResult> {
  await answerReady(conversationId, askId, false);
  return {
    conversationId,
    cancelled: true,
    text: "",
    citations: [],
    steps: 0,
    degraded: false,
    promptTokens: 0,
    completionTokens: 0,
    reasoningTokens: 0,
    elapsedMs: 0,
  };
}

// 给功能文档截图用的一问一答，每种界面语言一份：原样输入这个问题才会命中，
// 其他问题仍是下面的占位回答。scripts/shots/features.mjs 里 chat 那张图问的就是它们，
// 两处要一致。分项取自周统计里 Code、cursor、chrome 的本周时长，都不超过它们。
const DEMO_PROJECT_ANSWERS: { question: string; answer: string }[] = [
  {
    question: "这周我在 Hindsight 项目上花了多少时间？",
    answer: [
      "这周你在 Hindsight 项目上共花了约 **12 小时 36 分钟**：",
      "",
      "| 应用 | 时长 |",
      "| --- | --- |",
      "| Visual Studio Code | 7 小时 48 分 [1] |",
      "| Cursor | 3 小时 20 分 [2] |",
      "| Google Chrome | 1 小时 28 分 [3] |",
    ].join("\n"),
  },
  {
    question: "這週我在 Hindsight 專案上花了多少時間？",
    answer: [
      "這週你在 Hindsight 專案上共花了約 **12 小時 36 分鐘**：",
      "",
      "| 應用程式 | 時長 |",
      "| --- | --- |",
      "| Visual Studio Code | 7 小時 48 分 [1] |",
      "| Cursor | 3 小時 20 分 [2] |",
      "| Google Chrome | 1 小時 28 分 [3] |",
    ].join("\n"),
  },
  {
    question: "How much time did I spend on the Hindsight project this week?",
    answer: [
      "This week you spent about **12 h 36 min** on the Hindsight project:",
      "",
      "| App | Time |",
      "| --- | --- |",
      "| Visual Studio Code | 7 h 48 min [1] |",
      "| Cursor | 3 h 20 min [2] |",
      "| Google Chrome | 1 h 28 min [3] |",
    ].join("\n"),
  },
  {
    question: "今週、Hindsight プロジェクトにどのくらい時間を使いましたか？",
    answer: [
      "今週は Hindsight プロジェクトに約 **12 時間 36 分** を使いました：",
      "",
      "| アプリ | 時間 |",
      "| --- | --- |",
      "| Visual Studio Code | 7 時間 48 分 [1] |",
      "| Cursor | 3 時間 20 分 [2] |",
      "| Google Chrome | 1 時間 28 分 [3] |",
    ].join("\n"),
  },
  {
    question: "Quanto tempo passei no projeto Hindsight esta semana?",
    answer: [
      "Esta semana você passou cerca de **12 h 36 min** no projeto Hindsight:",
      "",
      "| App | Tempo |",
      "| --- | --- |",
      "| Visual Studio Code | 7 h 48 min [1] |",
      "| Cursor | 3 h 20 min [2] |",
      "| Google Chrome | 1 h 28 min [3] |",
    ].join("\n"),
  },
  {
    question: "¿Cuánto tiempo dediqué al proyecto Hindsight esta semana?",
    answer: [
      "Esta semana dedicaste unas **12 h 36 min** al proyecto Hindsight:",
      "",
      "| App | Tiempo |",
      "| --- | --- |",
      "| Visual Studio Code | 7 h 48 min [1] |",
      "| Cursor | 3 h 20 min [2] |",
      "| Google Chrome | 1 h 28 min [3] |",
    ].join("\n"),
  },
];

function chatDemoAnswer(question: string): {
  text: string;
  citations: ChatStoredMessage["citations"];
} {
  const lng = (i18n.language || "zh-CN").toLowerCase();
  const worked = DEMO_PROJECT_ANSWERS.find((entry) => entry.question === question);
  if (worked) {
    const day = todayStr();
    return {
      text: worked.answer,
      citations: [
        {
          index: 1,
          app: "Visual Studio Code",
          title: "hindsight — src/pages/Chat/ChatPage.tsx",
          startedTs: `${day}T10:12:00+08:00`,
          endedTs: `${day}T11:03:00+08:00`,
          framePath: null,
        },
        {
          index: 2,
          app: "Cursor",
          title: "hindsight — web/demo-src/fixtures.ts",
          startedTs: `${day}T14:20:00+08:00`,
          endedTs: `${day}T15:30:00+08:00`,
          framePath: null,
        },
        {
          index: 3,
          app: "Google Chrome",
          title: "Hindsight — README",
          startedTs: `${day}T16:20:00+08:00`,
          endedTs: `${day}T16:41:00+08:00`,
          framePath: "/demo/screenshots/github-readme.jpg",
        },
      ],
    };
  }
  const q = question.length > 40 ? `${question.slice(0, 40)}…` : question;
  const text =
    lng.startsWith("zh-tw") || lng.startsWith("zh-hk")
      ? `這是展示環境的範例回答。正式版會檢索你的**活動記錄**與**螢幕文字索引**來回答「${q}」:先用統計工具彙總相關應用程式的使用時長與次數,再用全文搜尋找出螢幕上出現過的相關內容,並附上可核對的證據卡 [1,2]。`
      : lng.startsWith("zh")
        ? `这是演示环境的示例回答。正式版会检索你的**活动记录**与**屏幕文字索引**来回答「${q}」:先用统计工具汇总相关应用的使用时长与次数,再用全文搜索找出屏幕上出现过的相关内容,并附上可核对的证据卡 [1,2]。`
        : lng.startsWith("ja")
          ? `これはデモ環境のサンプル回答です。製品版では**アクティビティ記録**と**画面テキスト索引**を検索して「${q}」に回答します:統計ツールで使用時間や回数を集計し、全文検索で画面に表示された内容を見つけ、検証可能な出典カード [1,2] を添付します。`
          : lng.startsWith("pt")
            ? `Esta é uma resposta de demonstração. Na versão real, eu pesquisaria seu **registro de atividades** e o **índice de texto da tela** para responder "${q}": agregando tempo de uso com ferramentas de estatística e buscando conteúdo que apareceu na tela, com cartões de evidência verificáveis [1,2].`
            : `This is a sample answer in the demo environment. The real app would search your **activity records** and **screen-text index** to answer "${q}": aggregating app usage with the stats tool, then full-text searching what appeared on screen, with verifiable evidence cards [1,2].`;
  const today = todayStr();
  return {
    text,
    citations: [
      {
        index: 1,
        app: "Visual Studio Code",
        title: "hindsight — src/pages/Chat/ChatPage.tsx",
        startedTs: `${today}T10:12:00+08:00`,
        endedTs: `${today}T11:03:00+08:00`,
        framePath: null,
      },
      {
        index: 2,
        app: "Google Chrome",
        title: "Hindsight — README",
        startedTs: `${today}T14:20:00+08:00`,
        endedTs: `${today}T14:41:00+08:00`,
        framePath: "/demo/screenshots/github-readme.jpg",
      },
    ],
  };
}

/**
 * Screen-text index for the demo search. Each entry is one captured page:
 * the JPEG is a real screenshot, and `text` is the wording on that page,
 * so a query only hits when those words were actually on screen.
 */
const DEMO_SCREENS: {
  sessionId: number;
  app: string;
  title: string;
  dayOffset: number;
  start: string;
  end: string;
  frame: string;
  text: string;
  lines?: { text: string; box: [number, number, number, number] }[];
}[] = [
  {
    sessionId: 1,
    app: "Google Chrome",
    title: "Tomotsugu-dev/Hindsight — GitHub",
    dayOffset: 0,
    start: "14:08",
    end: "14:16",
    frame: "/demo/screenshots/github-files.jpg",
    text: [
      "Tomotsugu-dev / Hindsight",
      "Local-first desktop activity tracker — see where your hours go, with on-device AI daily summaries and optional multi-device sync",
      "hindsight.kyosweb.com",
      "activity-tracker ai cross-platform daily-reports llm local-first privacy screen-time time-tracker",
      ".github/workflows .vscode docs scripts src-tauri src web CONTRIBUTING.md",
      "chore(vscode): point rust-analyzer at src-tauri/Cargo.toml",
      "feat(ui): add website icons, filters, and sorting to the Websites tab",
      "Hindsight v0.9.1",
    ].join("\n"),
  },
  {
    sessionId: 2,
    app: "Google Chrome",
    title: "Hindsight — README",
    dayOffset: 0,
    start: "14:20",
    end: "14:41",
    frame: "/demo/screenshots/github-readme.jpg",
    text: [
      "Local & privacy-first — Data stays on your machine by default",
      "Why Hindsight",
      'Have you ever closed the laptop at midnight feeling like you "worked all day" but couldn\'t say what you actually got done? A while back I went hunting for a tracker to fix exactly that. Tried a bunch — none of them stuck:',
      "ActivityWatch — open-source, privacy-first, technically ticks all the right boxes. Honest take: the UI just doesn't pull me in. I'd install it, look at it once, never open it again.",
      "WorkReview — couldn't find one with both (a) cross-device visibility and (b) an hourly timeline like iPhone's Screen Time. I really wanted that \"what was I doing at 3pm\" zoomable view for desktop, and nothing had it the way I wanted.",
      'Toggl / RescueTime / paid SaaS — these feel built for teams and HR-style "billable hours" tracking. The dashboards are dense, the flow is project-tagging-first, and the data lives on someone else\'s servers. Wrong tool for "personal awareness."',
      "To fix exactly these gaps, I built Hindsight.",
      "Quick Start. Download the installer for your platform from Releases and install it.",
      "Windows. Download hindsight_x.y.z_x64-setup.exe and double-click to install.",
      'First launch will trigger "Windows protected your PC" — the installer is not yet signed with an EV code-signing certificate, so SmartScreen will block it. Click "More info" → "Run anyway" to continue.',
      "macOS. Download hindsight_x.y.z_universal.dmg (Apple Silicon + Intel universal binary), double-click to mount, then drag Hindsight into the Applications folder. The app is signed with an Apple Developer certificate and notarized, so it opens normally without any Gatekeeper warning.",
      "All activity data and screenshots are stored locally by default. If you enable Google Drive sync, only activity metadata will be uploaded, screenshots will not be uploaded.",
    ].join("\n"),
  },
  {
    sessionId: 3,
    app: "Google Chrome",
    title: "Optical character recognition — Wikipedia",
    dayOffset: -1,
    start: "16:05",
    end: "16:22",
    frame: "/demo/screenshots/wikipedia-ocr.jpg",
    // 原始图片为 1440 × 900；坐标对应实际含 OCR 的三行文字，按图片尺寸归一化。
    lines: [
      {
        text: "Optical character recognition (OCR) or optical character reader is",
        box: [264 / 1440, 210 / 900, 566 / 1440, 25 / 900],
      },
      {
        text: "(OCR) with a portable scanner",
        box: [875 / 1440, 431 / 900, 215 / 1440, 24 / 900],
      },
      {
        text: "OCR is a field of research in pattern recognition, artificial intelligence and computer vision.",
        box: [264 / 1440, 538 / 900, 720 / 1440, 26 / 900],
      },
    ],
    text: [
      "Optical character recognition",
      "Optical character recognition (OCR) or optical character reader is the electronic or mechanical conversion of images of typed, handwritten or printed text into machine-encoded text, whether from a scanned document, a photo of a document, a scene photo (for example the text on signs and billboards in a landscape photo) or from subtitle text superimposed on an image (for example: from a television broadcast).",
      "Widely used as a form of data entry from printed paper data records – whether passport documents, invoices, bank statements, computerized receipts, business cards, mail, printed data, or any suitable documentation – it is a common method of digitizing printed texts so that they can be electronically edited, searched, stored more compactly, displayed online, and used in machine processes such as cognitive computing, machine translation, text-to-speech, key data and text mining. OCR is a field of research in pattern recognition, artificial intelligence and computer vision.",
      "History. Early optical character recognition may be traced to technologies involving telegraphy and creating reading devices for the blind. In 1915, Hyman Eli Goldberg was granted a patent for a device that read perforated or conductive-ink characters and converted them into standard telegraph code (US Patent 1165663). Concurrently, Edmund Fournier d'Albe developed the Optophone, a handheld scanner that when moved across a printed page, produced tones that corresponded to specific letters or characters.",
    ].join("\n"),
  },
  {
    sessionId: 4,
    app: "Google Chrome",
    title: "Getting Started — The Rust Programming Language",
    dayOffset: -1,
    start: "11:02",
    end: "11:40",
    frame: "/demo/screenshots/rust-book.jpg",
    text: [
      "The Rust Programming Language",
      "Getting Started",
      "Let's start your Rust journey! There's a lot to learn, but every journey starts somewhere. In this chapter, we'll discuss:",
      "Installing Rust on Linux, macOS, and Windows",
      "Writing a program that prints Hello, world!",
      "Using cargo, Rust's package manager and build system",
      "Foreword Introduction Installation Hello, World! Hello, Cargo!",
      "Programming a Guessing Game Common Programming Concepts Understanding Ownership",
    ].join("\n"),
  },
];

/** A short window of the screen text around the first query word. */
function snippetAround(text: string, word: string): string {
  const flat = text.replace(/\s+/g, " ").trim();
  const at = flat.toLowerCase().indexOf(word.toLowerCase());
  const start = at < 0 ? 0 : Math.max(0, at - 36);
  const end = Math.min(flat.length, (at < 0 ? 0 : at) + word.length + 88);
  const slice = flat.slice(start, end);
  return `${start > 0 ? "…" : ""}${slice}${end < flat.length ? "…" : ""}`;
}

/** Hits whose screen text contains every word of the query. */
function demoSearchHits(query: string): MemorySearchResp["hits"] {
  const words = query
    .trim()
    .toLowerCase()
    .split(/\s+/)
    .filter((w) => w.length > 0);
  if (words.length === 0) return [];
  const today = todayStr();
  return DEMO_SCREENS.filter((s) => words.every((w) => s.text.toLowerCase().includes(w))).map(
    (s) => {
      const day = s.dayOffset === 0 ? today : isoDateOffset(s.dayOffset);
      const startedTs = `${day}T${s.start}:00+08:00`;
      return {
        sessionId: s.sessionId,
        app: s.app,
        title: s.title,
        startedTs,
        endedTs: `${day}T${s.end}:00+08:00`,
        snippet: snippetAround(s.text, words[0]),
        framePath: s.frame,
        frameTs: startedTs,
      };
    },
  );
}

/** 应用详情的演示数据:确定性钟形分布(刷新不跳),标题列表用领域合理的假标题。 */
function mockAppDetail(kind: "hours" | "days", count: number, iconProcess: string): AppDetail {
  const buckets = Array.from({ length: count }, (_, i) => {
    const key = kind === "hours" ? String(i) : isoDateOffset(i - count + 1);
    // 小时粒度:工作时段高、深夜为 0;天粒度:伪随机但确定
    const w =
      kind === "hours"
        ? i >= 9 && i <= 18
          ? 0.6 + ((i * 3) % 5) / 10
          : i >= 20 && i <= 23
            ? 0.3
            : 0
        : 0.3 + (((i * 7) % 10) / 10) * 0.7;
    return { key, secs: Math.round(w * 3000) };
  });
  const name = iconProcess.replace(/\.exe$/i, "");
  return {
    buckets,
    titles: [
      { title: `hindsight — ${name}`, secs: 5400, host: null },
      { title: `docs / design notes — ${name}`, secs: 2700, host: null },
      { title: "GitHub — Pull Request #42", secs: 1500, host: null },
    ],
    isBrowser: false,
  };
}

function mockScopeDetail(scope: DetailScope, groupId: string): AppDetail {
  if (scope === "day") return mockAppDetail("hours", 24, groupId);
  return mockAppDetail("days", scope === "week" ? 7 : 30, groupId);
}

function sameIgnoreRule(processName: string, titleKeyword: string | null) {
  return (r: IgnoreRule) => r.processName === processName && r.titleKeyword === titleKeyword;
}

/** demo 的统计不随规则重算，所以 reappliedRows 总是 0 */
function saveIgnoreRules(rules: IgnoreRule[]): IgnoreRulesResult {
  state.settings.ignoreRules = rules;
  persist();
  return { rules: structuredClone(rules), reappliedRows: 0 };
}

// ────────────────────────────────────────────
// 长任务模拟器（事件驱动）
// ────────────────────────────────────────────

const SUMMARY_EVENT = "ai://summary-progress";
const MODEL_EVENT = "ai://model-download-progress";
const ENGINE_EVENT = "ai://engine-download-progress";

/** Like the app, daily and weekly reports share one stop switch. */
let summaryStopped = false;

/**
 * The visitor's edits of report segments, by `source:date:index`. They are kept apart from the
 * stored rows because the daily sample text is made again in the page language on each read.
 */
const segmentEdits = new Map<string, { content: string; generatedAt: string }>();

/** Returns `row` with the visitor's edit of it, if there is one. */
function withEdit(row: SegmentSummaryRow): SegmentSummaryRow {
  const edit = segmentEdits.get(`${row.source}:${row.localDate}:${row.segmentIdx}`);
  return edit ? { ...row, ...edit, status: "ok", error: null } : row;
}

/** Drops the edits of one report, or of one segment of it. Like the app, a new run replaces them. */
function dropEdits(source: string, date: string, segmentIdx?: number): void {
  const prefix = `${source}:${date}:`;
  for (const key of segmentEdits.keys()) {
    const hit =
      segmentIdx === undefined ? key.startsWith(prefix) : key === `${prefix}${segmentIdx}`;
    if (hit) segmentEdits.delete(key);
  }
}

/** Waits `ms` of a report run. Returns true, after sending `cancelled`, if the user stopped it. */
async function summaryWaitOrStop(ms: number, date: string, source: string): Promise<boolean> {
  if (!(await sleepUntilStopped(ms, () => summaryStopped))) return false;
  await emit(SUMMARY_EVENT, { phase: "cancelled", date, source });
  return true;
}

async function simulateSummaryProgress(date: string, source: string): Promise<void> {
  // 5 段，每段 ~800ms：emit started → emit done。按当前 i18n locale 取段内容。
  const segments = dailySegmentsForLocale(i18n.language || "zh-CN");
  for (const seg of segments) seg.localDate = date;
  summaryStopped = false;
  dropEdits(source, date);

  await emit(SUMMARY_EVENT, {
    phase: "engine_starting",
    message: "加载段总结模型中…",
    source,
  });
  if (await summaryWaitOrStop(400, date, source)) return;

  for (let i = 0; i < segments.length; i++) {
    await emit(SUMMARY_EVENT, {
      phase: "segment_started",
      date,
      segmentIdx: i,
      source,
    });
    await emit(SUMMARY_EVENT, {
      phase: "summarizing",
      date,
      segmentIdx: i,
      source,
    });
    if (await summaryWaitOrStop(700, date, source)) return;
    state.daySummaries.set(`${source}:${date}`, segments.slice(0, i + 1));
    await emit(SUMMARY_EVENT, {
      phase: "segment_done",
      date,
      segmentIdx: i,
      status: "ok",
      content: segments[i].content,
      source,
    });
  }

  await emit(SUMMARY_EVENT, { phase: "all_done", date, source });
}

/**
 * Like the app, generates the missing daily reports before today, one day at a time. Returns
 * false, after sending the weekly `cancelled`, if the user stopped it.
 */
async function simulateFill(monday: string): Promise<boolean> {
  const today = ymd(new Date());
  const days = (await api.precheckWeekSummary(monday)).days.filter(
    (day) => day.date < today && day.hasActivity && !day.hasDaily,
  );
  for (const [index, day] of days.entries()) {
    await emit(SUMMARY_EVENT, {
      phase: "filling_daily",
      date: monday,
      source: "weekly",
      fillDate: day.date,
      fillIndex: index,
      fillTotal: days.length,
    });
    await simulateSummaryProgress(day.date, "daily");
    if (summaryStopped) {
      await emit(SUMMARY_EVENT, { phase: "cancelled", date: monday, source: "weekly" });
      return false;
    }
  }
  return true;
}

/**
 * Writes the sample weekly report for the week that starts on `monday`, and sends the same
 * events as the app.
 *
 * Like the app, a week is one row: its date is the Monday, its label is the date range, and
 * the weekly tab reads the row again when `segment_done` comes.
 */
async function simulateWeeklyProgress(monday: string): Promise<void> {
  const source = "weekly";
  summaryStopped = false;
  dropEdits(source, monday);
  await emit(SUMMARY_EVENT, { phase: "engine_starting", date: monday, source });
  if (await summaryWaitOrStop(500, monday, source)) return;
  await emit(SUMMARY_EVENT, { phase: "summarizing", date: monday, source });
  if (await summaryWaitOrStop(1000, monday, source)) return;

  const [y, m, d] = monday.split("-").map((s) => parseInt(s, 10));
  const content = weeklyContentForLocale(i18n.language || "zh-CN");
  state.daySummaries.set(`${source}:${monday}`, [
    {
      source,
      localDate: monday,
      segmentIdx: 0,
      label: `${monday} ~ ${ymd(new Date(y, m - 1, d + 6))}`,
      startHour: 0,
      endHour: 0,
      content,
      model: DEMO_SUMMARY_MODEL,
      status: "ok",
      error: null,
      generatedAt: new Date().toISOString(),
    },
  ]);
  await emit(SUMMARY_EVENT, {
    phase: "segment_done",
    date: monday,
    segmentIdx: 0,
    status: "ok",
    content,
    source,
  });
  await emit(SUMMARY_EVENT, { phase: "all_done", date: monday, source });
}

async function simulateSegmentRetry(
  date: string,
  segmentIdx: number,
  source: string,
): Promise<void> {
  dropEdits(source, date, segmentIdx);
  await emit(SUMMARY_EVENT, {
    phase: "segment_started",
    date,
    segmentIdx,
    source,
  });
  await sleep(800);
  const segments = state.daySummaries.get(`${source}:${date}`) ?? [];
  if (segments[segmentIdx]) {
    await emit(SUMMARY_EVENT, {
      phase: "segment_done",
      date,
      segmentIdx,
      status: "ok",
      content: segments[segmentIdx].content,
      source,
    });
  }
}

/** The models in My models. A download adds one, and Delete takes it out. */
const localModels: ModelEntry[] = structuredClone(mockLocalModels);
/** Files the user paused. */
const downloadPauses = new Set<string>();
/** Bytes each paused download got. The models page shows Resume for these. */
const partialDownloads = new Map<string, number>();

/**
 * Sends download progress for `file`.
 *
 * Like the app, a paused download fails with a "download cancelled" error and keeps what it
 * got, and the next download of the file goes on from there.
 */
async function simulateModelDownload(file: string, totalBytes: number): Promise<void> {
  downloadPauses.delete(file);
  const steps = 20;
  const step = totalBytes / steps;
  const from = Math.floor((partialDownloads.get(file) ?? 0) / step);
  for (let i = from; i <= steps; i++) {
    const downloaded = Math.min(totalBytes, Math.round(step * i));
    if (downloadPauses.delete(file)) {
      partialDownloads.set(file, downloaded);
      throw `download cancelled: ${file}`;
    }
    await emit(MODEL_EVENT, { file, downloaded, total: totalBytes });
    await sleep(120);
  }
  partialDownloads.delete(file);
}

async function simulateEngineDownload(): Promise<void> {
  // engine 阶段
  const engineTotal = 220 * 1024 * 1024;
  for (let i = 0; i <= 15; i++) {
    await emit(ENGINE_EVENT, {
      phase: "downloading",
      downloaded: Math.round((engineTotal / 15) * i),
      total: engineTotal,
      stage: "engine",
    });
    await sleep(80);
  }
  await emit(ENGINE_EVENT, {
    phase: "extracting",
    downloaded: engineTotal,
    total: engineTotal,
    stage: "engine",
  });
  await sleep(300);

  // runtime 阶段
  const runtimeTotal = 28 * 1024 * 1024;
  for (let i = 0; i <= 10; i++) {
    await emit(ENGINE_EVENT, {
      phase: "downloading",
      downloaded: Math.round((runtimeTotal / 10) * i),
      total: runtimeTotal,
      stage: "runtime",
    });
    await sleep(60);
  }
  await emit(ENGINE_EVENT, {
    phase: "done",
    downloaded: runtimeTotal,
    total: runtimeTotal,
    stage: "runtime",
  });
}

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

/** Runs one pretend sync round. Like the app, it returns when the round is over. */
async function syncRound(): Promise<void> {
  state.syncStatus.syncInFlight = true;
  await sleep(1500);
  state.syncStatus.syncInFlight = false;
  state.syncStatus.lastPushedAt = new Date().toISOString();
}

/**
 * Waits `ms`, but returns early once `stopped()` is true. Returns whether it stopped.
 *
 * It adds up its own steps instead of reading the clock: the screenshot scripts fix the page's
 * clock, and the wait would never end.
 */
async function sleepUntilStopped(ms: number, stopped: () => boolean): Promise<boolean> {
  for (let left = ms; left > 0; left -= 50) {
    if (stopped()) return true;
    await sleep(Math.min(50, left));
  }
  return stopped();
}
