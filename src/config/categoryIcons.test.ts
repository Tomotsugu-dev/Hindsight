import { describe, expect, it } from "vitest";
import { contrastRatio, relativeLuminance } from "../lib/iconContrast";
import { CATEGORY_COLORS, CATEGORY_PALETTE } from "./categoryIcons";

const luminance = (hex: string) =>
  relativeLuminance(
    parseInt(hex.slice(1, 3), 16),
    parseInt(hex.slice(3, 5), 16),
    parseInt(hex.slice(5, 7), 16),
  );

// 内置分类和大类的默认颜色（迁移 v50），加上「hidden」分类的 #64748b
const DEFAULT_COLORS = [
  "#9347c1", // 工作
  "#d45abb", // 娱乐
  "#2fa534", // 社交（大类和分类）
  "#4d7dfa", // 浏览（大类和分类）
  "#8b46d2", // 编程
  "#8e68d2", // 办公
  "#ba77c7", // 工作沟通
  "#b135a7", // 游戏
  "#b3609f", // 影音
  "#ba4c02", // 设计
  "#918f88", // 其他
  "#5f6c74", // 隐私
  "#64748b", // hidden
];
const GRAYS = ["#918f88", "#5f6c74", "#64748b"];

describe("CATEGORY_PALETTE", () => {
  it("没有重复的颜色", () => {
    expect(new Set(CATEGORY_PALETTE).size).toBe(CATEGORY_PALETTE.length);
  });

  // 白色图标画在分类颜色上。#fbfbfd、#1d1d23 是浅色、深色主题下图表卡片的底色
  it("每个颜色对四种卡片底色 #ffffff、#fbfbfd、#16161a、#1d1d23 都至少 3:1", () => {
    for (const color of CATEGORY_PALETTE) {
      for (const card of ["#ffffff", "#fbfbfd", "#16161a", "#1d1d23"]) {
        const ratio = contrastRatio(luminance(color), luminance(card));
        expect(ratio, `${color} on ${card}`).toBeGreaterThanOrEqual(3);
      }
    }
  });

  // 用户换过颜色以后，还能在面板里选回默认色
  it("包含内置分类和大类的全部默认颜色", () => {
    for (const color of DEFAULT_COLORS) expect(CATEGORY_PALETTE).toContain(color);
  });

  it("灰色排在最后", () => {
    expect(CATEGORY_PALETTE.slice(-GRAYS.length).sort()).toEqual([...GRAYS].sort());
  });
});

describe("CATEGORY_COLORS", () => {
  // 新建分类、大类从这里随机挑初始色；灰色留给内置的「其他」「隐私」和 hidden
  it("就是色板去掉最后的灰色", () => {
    expect(CATEGORY_COLORS).toEqual(CATEGORY_PALETTE.slice(0, -GRAYS.length));
    for (const gray of GRAYS) expect(CATEGORY_COLORS).not.toContain(gray);
  });
});
