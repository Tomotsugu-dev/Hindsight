// 页面标题旁的锚点按路径找侧栏项，规则和侧栏高亮一样
import { describe, expect, it } from "vitest";
import { NAV_ITEMS, ROUTES, navItemForPath } from "./nav";

/** 侧栏里路径是 path 的那一项 */
function item(path: string) {
  return NAV_ITEMS.find((nav) => nav.path === path);
}

describe("navItemForPath", () => {
  it("每个侧栏项的路径都找到它自己", () => {
    for (const nav of NAV_ITEMS) {
      expect(navItemForPath(nav.path), nav.path).toBe(nav);
    }
  });

  it("子页面算到侧栏里对应的那一项", () => {
    expect(navItemForPath(ROUTES.aiSettings)).toBe(item(ROUTES.aiSummary));
    expect(navItemForPath(ROUTES.settingsPlugins)).toBe(item(ROUTES.settings));
    expect(navItemForPath(ROUTES.settingsAiModels)).toBe(item(ROUTES.settings));
  });

  it("只按整段前缀匹配", () => {
    expect(navItemForPath("/weekly")).toBeUndefined();
    expect(navItemForPath("/aix")).toBeUndefined();
  });

  it("插件页不属于任何侧栏项，首页不会把它吞掉", () => {
    expect(navItemForPath(`${ROUTES.plugin}/demo`)).toBeUndefined();
  });
});
