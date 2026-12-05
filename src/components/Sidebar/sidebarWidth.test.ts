import { describe, expect, it } from "vitest";
import { sidebarWidth } from "./sidebarWidth";

describe("sidebarWidth", () => {
  // 盖过 macOS 左上角的红绿灯，内容不会被它压住
  it("只显示图标时固定 72px，不看文字多长", () => {
    expect(sidebarWidth("icons", 40)).toBe(72);
    expect(sidebarWidth("icons", 200)).toBe(72);
  });

  it("默认时按最长的文字加上图标和内边距", () => {
    // 100 + 图标和间距 34 + 内边距 48 + 余量 4
    expect(sidebarWidth("default", 100)).toBe(186);
  });

  it("只显示文字时不算图标那 34px", () => {
    expect(sidebarWidth("text", 120)).toBe(172);
  });

  it("文字的宽度有小数时往上取整，文字不会被截掉", () => {
    expect(sidebarWidth("default", 100.2)).toBe(187);
  });

  // 下限给品牌名留位置，上限防止插件起很长的名字把侧边栏撑得很宽
  it.each([
    ["default", 20, 160],
    ["text", 20, 160],
    ["default", 400, 220],
    ["text", 400, 220],
  ] as const)("%s：文字 %ipx 时宽 %ipx", (style, label, width) => {
    expect(sidebarWidth(style, label)).toBe(width);
  });
});
