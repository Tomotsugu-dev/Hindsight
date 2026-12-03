import { describe, it, expect } from "vitest";
import { contrastRatio, relativeLuminance } from "../lib/iconContrast";
import {
  SEGMENT_DARK_TEXT,
  isLightColor,
  resolveSegmentChip,
  resolveSegmentDotColor,
  segmentRgb,
} from "./segmentColor";

describe("isLightColor", () => {
  it("纯白判为浅色", () => {
    expect(isLightColor("#ffffff")).toBe(true);
  });

  it("纯黑判为深色", () => {
    expect(isLightColor("#000000")).toBe(false);
  });

  it("大小写不敏感", () => {
    expect(isLightColor("#FFFFFF")).toBe(true);
  });

  it("非法 hex（短格式 / 非颜色）回退为浅色 true", () => {
    expect(isLightColor("#fff")).toBe(true);
    expect(isLightColor("not-a-color")).toBe(true);
    expect(isLightColor("")).toBe(true);
  });

  it("亮黄=浅，深蓝=深", () => {
    expect(isLightColor("#ffe066")).toBe(true);
    expect(isLightColor("#1d1c25")).toBe(false);
  });

  it("按对比度选：红色上深字（5.1:1）比白字（3.8:1）清楚，判为浅色", () => {
    expect(isLightColor("#ef4444")).toBe(true);
  });
});

describe("segmentRgb", () => {
  it("认得 #rrggbb 和 hslStr 写出的 hsl()", () => {
    expect(segmentRgb("#ff8800")).toEqual([255, 136, 0]);
    expect(segmentRgb("hsl(0, 100%, 50%)")).toEqual([255, 0, 0]);
    expect(segmentRgb("hsl(240, 100%, 50%)")).toEqual([0, 0, 255]);
    expect(segmentRgb("hsl(0, 0%, 100%)")).toEqual([255, 255, 255]);
  });

  it("其他写法返回 null", () => {
    expect(segmentRgb("rgb(1, 2, 3)")).toBeNull();
    expect(segmentRgb("#fff")).toBeNull();
  });
});

describe("resolveSegmentChip", () => {
  it("配了自定义颜色时原样返回 background，并按 hex 判明暗", () => {
    const chip = resolveSegmentChip({ startHour: 9, endHour: 10, color: "#000000" });
    expect(chip.background).toBe("#000000");
    expect(chip.isLight).toBe(false);
  });

  it("自定义浅色 → isLight=true", () => {
    const chip = resolveSegmentChip({ startHour: 9, endHour: 10, color: "#ffffff" });
    expect(chip.background).toBe("#ffffff");
    expect(chip.isLight).toBe(true);
  });

  it("未配颜色（空串）→ 按段中点自动 HSL 渐变，返回 hsl(...) 字符串", () => {
    const chip = resolveSegmentChip({ startHour: 9, endHour: 11, color: "" });
    expect(chip.background).toMatch(/^hsl\(\d+, \d+%, \d+%\)$/);
  });

  it("未配颜色（纯空白）也走自动渐变，而非当成自定义色", () => {
    const chip = resolveSegmentChip({ startHour: 0, endHour: 1, color: "   " });
    expect(chip.background).toMatch(/^hsl\(/);
  });

  it("自动渐变在浅色段返回 isLight=true（L>60）", () => {
    // 中午前后是高亮度暖色（L≈82），应判为浅色
    const chip = resolveSegmentChip({ startHour: 10, endHour: 11, color: "" });
    expect(chip.isLight).toBe(true);
  });

  it("同一输入稳定（确定性，无随机）", () => {
    const a = resolveSegmentChip({ startHour: 14, endHour: 15, color: "" });
    const b = resolveSegmentChip({ startHour: 14, endHour: 15, color: "" });
    expect(a).toEqual(b);
  });

  it("自动配色下，每个时段段上的字都至少 4.5:1", () => {
    const luminance = (color: string) => relativeLuminance(...segmentRgb(color)!);
    const low: string[] = [];
    for (let start = 0; start < 24; start += 0.5) {
      const chip = resolveSegmentChip({ startHour: start, endHour: start + 0.5, color: "" });
      const text = luminance(chip.isLight ? SEGMENT_DARK_TEXT : "#ffffff");
      const ratio = contrastRatio(text, luminance(chip.background));
      if (ratio < 4.5) low.push(`${start} 点 ${chip.background}：${ratio.toFixed(2)}`);
    }
    expect(low).toEqual([]);
  });
});

describe("resolveSegmentDotColor", () => {
  it("用户配了 hex 原样返回", () => {
    expect(resolveSegmentDotColor({ startHour: 9, endHour: 12, color: "#ff8800" })).toBe("#ff8800");
  });

  it("自动色压暗到 l=58%（粉彩底色调直接当 8px 色点会看不清）", () => {
    const c = resolveSegmentDotColor({ startHour: 10, endHour: 11, color: "" });
    expect(c).toMatch(/^hsl\(\d+, \d+%, 58%\)$/);
  });

  it("同一输入稳定（确定性，无随机）", () => {
    const a = resolveSegmentDotColor({ startHour: 14, endHour: 15, color: "" });
    const b = resolveSegmentDotColor({ startHour: 14, endHour: 15, color: "" });
    expect(a).toBe(b);
  });
});
