// 紧凑模式只缩间距，不缩尺寸：写死的高度、宽度这类尺寸要乘 --size-density。
// 只乘 --density 的话，紧凑时这个尺寸会跟着间距一起变小，按钮、标签就被压扁了。
import { expect, it } from "vitest";

const sheets = import.meta.glob<string>("../**/*.css", {
  query: "?raw",
  import: "default",
  eager: true,
});

/** 算尺寸的属性。padding、margin、gap 和位置是间距，紧凑时要缩，不在这里 */
const SIZE_PROPERTY =
  /^(min-|max-)?(width|height)$|^line-height$|^flex(-basis)?$|^grid-(auto|template)-(columns|rows)$/;

/** 尺寸该乘的系数：紧凑时是主题原本的密度，平时就是 --density */
const SIZE_FACTOR = "var(--size-density, var(--density))";

/** 一条声明：属性名、值，和它在文件里的行号 */
interface Declaration {
  property: string;
  value: string;
  line: number;
}

function declarations(css: string): Declaration[] {
  // 注释换成空格，保留换行，行号才对得上
  const text = css.replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, " "));
  const found: Declaration[] = [];
  for (const match of text.matchAll(/[{};]([^{};]*)/g)) {
    const body = match[1];
    const colon = body.indexOf(":");
    if (colon < 0) continue;
    const property = body.slice(0, colon).trim();
    if (!/^[a-z-]+$/.test(property)) continue;
    const start = (match.index ?? 0) + 1 + body.search(/\S/);
    found.push({
      property,
      value: body.slice(colon + 1),
      line: text.slice(0, start).split("\n").length,
    });
  }
  return found;
}

it("能找到样式文件", () => {
  expect(Object.keys(sheets).length).toBeGreaterThan(50);
});

it("尺寸不直接乘 --density", () => {
  const wrong: string[] = [];
  for (const [file, css] of Object.entries(sheets)) {
    for (const { property, value, line } of declarations(css)) {
      if (!SIZE_PROPERTY.test(property)) continue;
      if (value.split(SIZE_FACTOR).join("").includes("var(--density)")) {
        wrong.push(`${file}:${line} ${property}`);
      }
    }
  }
  expect(wrong).toEqual([]);
});
