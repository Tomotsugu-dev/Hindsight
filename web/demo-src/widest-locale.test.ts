import { describe, expect, it } from "vitest";
import { textWidth, widestLocale } from "./widest-locale";

describe("textWidth", () => {
  it("中日文和全角符号按两个字母算", () => {
    expect(textWidth("Cancel")).toBe(6);
    expect(textWidth("取消")).toBe(4);
    expect(textWidth("キャンセル")).toBe(10);
    expect(textWidth("（）")).toBe(4);
  });
});

describe("widestLocale", () => {
  it("每条文字取最宽的那个语言", () => {
    const merged = widestLocale([
      { a: { cancel: "取消", fill: "补全日报并生成" } },
      { a: { cancel: "Cancel", fill: "Fill in daily reports and generate" } },
      { a: { cancel: "キャンセル", fill: "日報を補完して生成" } },
    ]);
    expect(merged).toEqual({
      a: { cancel: "キャンセル", fill: "Fill in daily reports and generate" },
    });
  });

  it("只有部分语言有的键也留下，比如英文的单数形式", () => {
    const merged = widestLocale([
      { days_other: "{{count}} 天" },
      { days_one: "{{count}} day", days_other: "{{count}} days" },
    ]);
    expect(merged).toEqual({ days_one: "{{count}} day", days_other: "{{count}} days" });
  });
});
