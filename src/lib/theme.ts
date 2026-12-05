// App themes, the interface density and the sidebar style are frontend-only preferences kept in
// the UI state. Attributes on <html> select token overrides without backend settings: data-theme
// picks the palette, data-layout and data-mode pick the look, data-density picks the spacing, and
// data-sidebar picks what the sidebar shows.
import { getUiState, setUiState } from "../state/uiState";

export type AppTheme = "default" | "minimal" | "flat" | "dark";

/** Theme options rendered by the appearance picker. */
export const APP_THEMES: AppTheme[] = ["default", "minimal", "flat", "dark"];

/** Interface density: comfortable keeps the theme's spacing, compact makes spacing smaller. */
export type Density = "comfortable" | "compact";

/** Density options rendered by the appearance settings, the default first. */
export const DENSITIES: Density[] = ["comfortable", "compact"];

/** What the sidebar shows for each item: icon and text, the icon only, or the text only. */
export type SidebarStyle = "default" | "icons" | "text";

/** Sidebar styles rendered by the appearance settings, the default first. */
export const SIDEBAR_STYLES: SidebarStyle[] = ["default", "icons", "text"];

/** 页面布局：卡片还是扁平。取值和后端主题文件的 `layout` 一样。 */
export type PageLayout = "card" | "flat";

/** 配色的明暗。取值和后端主题文件的 `mode` 一样。 */
export type ColorMode = "light" | "dark";

/** 选中的主题：内置主题名，或 `custom:<主题 id>`。 */
export type ThemeChoice = AppTheme | `custom:${string}`;

/** 正在用的自定义主题里，套用时要用的部分。 */
export interface CustomTheme {
  id: string;
  layout: PageLayout;
  mode: ColorMode;
  /** 公开变量：变量名 → 值 */
  tokens: Record<string, string>;
  /** theme.css 的内容；没有时是 null */
  css: string | null;
}

/** 每个内置主题用的布局和明暗。 */
const BUILT_IN_LOOKS: Record<AppTheme, { layout: PageLayout; mode: ColorMode }> = {
  default: { layout: "card", mode: "light" },
  minimal: { layout: "card", mode: "light" },
  flat: { layout: "flat", mode: "light" },
  dark: { layout: "card", mode: "dark" },
};

const STORAGE_KEY = "hindsight.theme";

/** 正在用的自定义主题的副本。启动时直接用它，不等后端读主题文件。 */
const CUSTOM_KEY = "hindsight.theme.custom";

const CUSTOM_PREFIX = "custom:";

const DENSITY_KEY = "hindsight.density";

const SIDEBAR_STYLE_KEY = "hindsight.sidebarStyle";

/** 自定义主题 `id` 的选择。 */
export function customChoice(id: string): ThemeChoice {
  return `${CUSTOM_PREFIX}${id}`;
}

/** 选的自定义主题的 id；选的是内置主题时返回 null。 */
export function customIdOf(choice: ThemeChoice): string | null {
  return choice.startsWith(CUSTOM_PREFIX) ? choice.slice(CUSTOM_PREFIX.length) : null;
}

/** Read the saved theme; missing or invalid values use the default minimal theme. */
export function getStoredTheme(): ThemeChoice {
  const v = getUiState(STORAGE_KEY);
  if (v === "default" || v === "flat" || v === "dark") return v;
  if (v !== null && v.length > CUSTOM_PREFIX.length && v.startsWith(CUSTOM_PREFIX)) {
    return v as ThemeChoice;
  }
  return "minimal";
}

/** 读自定义主题的副本；没有或格式不对时返回 null。 */
export function getStoredCustomTheme(): CustomTheme | null {
  const raw = getUiState(CUSTOM_KEY);
  if (raw === null) return null;
  try {
    const v: unknown = JSON.parse(raw);
    return isCustomTheme(v) ? v : null;
  } catch {
    return null;
  }
}

/** 读出来的值是不是 CustomTheme：保存的副本、官网主题预览读到的文件都用它检查。 */
export function isCustomTheme(v: unknown): v is CustomTheme {
  if (typeof v !== "object" || v === null) return false;
  const t = v as Record<string, unknown>;
  return (
    typeof t.id === "string" &&
    (t.layout === "card" || t.layout === "flat") &&
    (t.mode === "light" || t.mode === "dark") &&
    typeof t.tokens === "object" &&
    t.tokens !== null &&
    Object.values(t.tokens).every((value) => typeof value === "string") &&
    (t.css === null || typeof t.css === "string")
  );
}

// 正在用的自定义主题写到页面上的东西，换主题时要撤掉
let appliedTokens: string[] = [];
let appliedSheet: CSSStyleSheet | null = null;

function clearCustomStyles(): void {
  const { style } = document.documentElement;
  appliedTokens.forEach((name) => style.removeProperty(name));
  appliedTokens = [];
  if (appliedSheet) {
    const sheet = appliedSheet;
    document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
    appliedSheet = null;
  }
}

/** 把主题写到 <html> 的 data-theme、data-layout、data-mode 上，tokens.css 和组件样式按它们生效。 */
export function applyTheme(theme: AppTheme): void {
  clearCustomStyles();
  const { dataset } = document.documentElement;
  const { layout, mode } = BUILT_IN_LOOKS[theme];
  dataset.theme = theme;
  dataset.layout = layout;
  dataset.mode = mode;
}

/**
 * 套用自定义主题：配色从默认主题开始（`data-theme="custom"` 没有自己的配色），变量写在
 * <html> 的 style 上，theme.css 加在所有样式表之后。所以变量压过 theme.css，theme.css 压过内置样式。
 */
export function applyCustomTheme(theme: CustomTheme): void {
  clearCustomStyles();
  const root = document.documentElement;
  root.dataset.theme = "custom";
  root.dataset.layout = theme.layout;
  root.dataset.mode = theme.mode;
  for (const [name, value] of Object.entries(theme.tokens)) {
    root.style.setProperty(name, value);
  }
  appliedTokens = Object.keys(theme.tokens);
  if (theme.css !== null) {
    // adoptedStyleSheets 排在页面所有 <style>、<link> 之后，后加载的页面样式也排在它前面
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(theme.css);
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
    appliedSheet = sheet;
  }
}

/** 保存并立即应用。 */
export function setStoredTheme(theme: AppTheme): void {
  setUiState(STORAGE_KEY, theme);
  setUiState(CUSTOM_KEY, null);
  applyTheme(theme);
  notify();
}

/** 选中自定义主题：保存选择和副本，立即应用。 */
export function setCustomTheme(theme: CustomTheme): void {
  setUiState(STORAGE_KEY, customChoice(theme.id));
  setUiState(CUSTOM_KEY, JSON.stringify(theme));
  applyCustomTheme(theme);
  notify();
}

/** 返回访客选过主题没有。没选过时 getStoredTheme 给的简约只是默认值。 */
export function hasStoredTheme(): boolean {
  return getUiState(STORAGE_KEY) !== null;
}

/** 套用内置主题但不保存，并让图表重新取色。 */
export function showTheme(theme: AppTheme): void {
  applyTheme(theme);
  notify();
}

/**
 * 选中的自定义主题用不了：保留选择，删掉副本，先显示简约。
 *
 * 主题修好或放回来后，下一次读主题库就会换回去。
 */
export function showFallbackTheme(): void {
  setUiState(CUSTOM_KEY, null);
  // 已经是简约时不再通知，免得每次获得焦点图表都重画一遍
  if (document.documentElement.dataset.theme !== "custom") return;
  applyTheme("minimal");
  notify();
}

/** Reads the saved density; missing or unknown values mean comfortable. */
export function getStoredDensity(): Density {
  return getUiState(DENSITY_KEY) === "compact" ? "compact" : "comfortable";
}

/**
 * Writes the density to `<html data-density>`, which tokens.css reads.
 *
 * Comfortable removes the attribute, so the page is spaced as if the setting did not exist.
 */
function applyDensity(density: Density): void {
  const { dataset } = document.documentElement;
  if (density === "compact") {
    dataset.density = "compact";
  } else {
    delete dataset.density;
  }
}

/** Saves the density and applies it at once. */
export function setStoredDensity(density: Density): void {
  setUiState(DENSITY_KEY, density);
  applyDensity(density);
  notify();
}

/** Reads the saved sidebar style; missing or unknown values mean the default. */
export function getStoredSidebarStyle(): SidebarStyle {
  const saved = getUiState(SIDEBAR_STYLE_KEY);
  return saved === "icons" || saved === "text" ? saved : "default";
}

/**
 * Writes the sidebar style to `<html data-sidebar>`, which the sidebar's style sheets read.
 *
 * The default removes the attribute, so the sidebar looks as if the setting did not exist.
 */
function applySidebarStyle(style: SidebarStyle): void {
  const { dataset } = document.documentElement;
  if (style === "default") {
    delete dataset.sidebar;
  } else {
    dataset.sidebar = style;
  }
}

/** Saves the sidebar style and applies it at once. */
export function setStoredSidebarStyle(style: SidebarStyle): void {
  setUiState(SIDEBAR_STYLE_KEY, style);
  applySidebarStyle(style);
  notify();
}

/**
 * Applies the saved density, sidebar style and theme at startup.
 *
 * When the chosen custom theme is not the saved copy, shows Minimal until the theme library is read.
 */
export function restoreTheme(): void {
  applyDensity(getStoredDensity());
  applySidebarStyle(getStoredSidebarStyle());
  const choice = getStoredTheme();
  const id = customIdOf(choice);
  if (id === null) {
    applyTheme(choice as AppTheme);
    return;
  }
  const saved = getStoredCustomTheme();
  if (saved?.id === id) {
    applyCustomTheme(saved);
  } else {
    setUiState(CUSTOM_KEY, null);
    applyTheme("minimal");
  }
}

// —— 主题变更订阅 ——
// TODO: getCurrentTheme and getCurrentMode have no callers since the category colors stopped
// changing with the theme. Delete them and their tests, or keep them for later use.
const listeners = new Set<() => void>();

function notify(): void {
  listeners.forEach((l) => l());
}

/** Subscribes to changes of the theme, the density and the sidebar style. Returns the unsubscribe. */
export function subscribeTheme(cb: () => void): () => void {
  listeners.add(cb);
  return () => {
    listeners.delete(cb);
  };
}

/** Read the active theme from `<html data-theme>`, falling back to minimal. */
export function getCurrentTheme(): AppTheme {
  const t = document.documentElement.dataset.theme;
  return t === "default" || t === "flat" || t === "dark" ? t : "minimal";
}

/** 从 `<html data-mode>` 读当前的明暗；不看主题名，没设时当亮色。 */
export function getCurrentMode(): ColorMode {
  return document.documentElement.dataset.mode === "dark" ? "dark" : "light";
}
