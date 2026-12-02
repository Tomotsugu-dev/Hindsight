// 样式文件里的文字颜色要用 tokens.css 的变量，tokens.test.ts 的对比度测试才查得到它们。
// 这里查所有样式文件，找出写死的文字颜色。
import { describe, expect, it } from "vitest";

// 除了 tokens.css 以外的所有样式文件，按 src 下的路径存
const SHEETS = Object.fromEntries(
  Object.entries(
    import.meta.glob<string>(["../**/*.css", "!./tokens.css"], {
      query: "?raw",
      import: "default",
      eager: true,
    }),
  ).map(([path, css]) => [path.replace(/^\.\.\//, "").replace(/^\.\//, "styles/"), css]),
);

// 底色固定、不跟主题变的地方，文字颜色可以写死。写法是「文件」或「文件 选择器」
const FIXED_BACKGROUND = new Set([
  // 灵动岛总是黑底，不用主题的颜色
  "island/Island.module.css",
  // 截图查看器底部：缩放按钮和截图信息都在半透明的黑底上
  "pages/Search/SearchPage.module.css .viewerZoomBtn",
  "pages/Search/SearchPage.module.css .viewerMeta",
  // 照着 Google Cloud 控制台画的蓝色按钮，白字在 #1a73e8 上是 4.6:1
  "pages/Devices/DevicesPage.module.css .cueBtn",
]);

const KEYWORDS = new Set(["inherit", "currentcolor", "transparent", "initial", "unset", "revert"]);

/** 写死的文字颜色，写成「文件 选择器：值」。 */
function hardCodedColors(): string[] {
  const result: string[] = [];
  for (const [path, raw] of Object.entries(SHEETS)) {
    if (FIXED_BACKGROUND.has(path)) continue;
    const css = raw.replace(/\/\*[\s\S]*?\*\//g, "");
    for (const m of css.matchAll(/(?<![-\w])color\s*:\s*([^;{}]+)/g)) {
      const value = m[1].trim();
      // color-mix 里拿 white、black 把变量调深调浅可以；值里不能有 #、rgb()、hsl()，
      // 不用变量时只能是 inherit 这类关键字
      const literal =
        /#[0-9a-f]{3,8}\b|\b(?:rgb|hsl)a?\(/i.test(value) ||
        (!value.includes("var(") && !KEYWORDS.has(value.toLowerCase()));
      if (!literal) continue;
      const open = css.lastIndexOf("{", m.index);
      const start = Math.max(css.lastIndexOf("}", open), css.lastIndexOf("{", open - 1)) + 1;
      const selector = css.slice(start, open).trim().replace(/\s+/g, " ");
      if (FIXED_BACKGROUND.has(`${path} ${selector}`)) continue;
      result.push(`${path} ${selector}：${value}`);
    }
  }
  return result;
}

describe("样式文件里的文字颜色", () => {
  // vitest 默认把样式读成空的，读不到内容时下面的测试什么都查不到也会过
  it("每个样式文件都读到了内容", () => {
    expect(Object.keys(SHEETS).length).toBeGreaterThan(50);
    const empty = Object.entries(SHEETS).filter(([, css]) => typeof css !== "string" || !css);
    expect(empty.map(([path]) => path)).toEqual([]);
  });

  it("除了底色固定的地方，文字颜色不写死", () => {
    expect(hardCodedColors().join("\n")).toBe("");
  });
});
