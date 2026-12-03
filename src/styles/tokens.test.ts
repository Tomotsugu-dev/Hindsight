// 文字颜色的对比度：每个内置主题下，每个文字颜色在它会落到的每种底色上都至少 4.5:1
// （WCAG 2 对正文的要求）。颜色直接从 tokens.css 算，改了 tokens.css 这里自动跟着查。
import { describe, expect, it } from "vitest";
import { contrastRatio, relativeLuminance } from "../lib/iconContrast";
import type { AppTheme } from "../lib/theme";
import tokensCss from "./tokens.css?raw";

/** r、g、b 是 0 到 255，a 是 0 到 1。 */
type Rgba = [number, number, number, number];

const CSS = tokensCss.replace(/\/\*[\s\S]*?\*\//g, "");

/** 一个规则块里的变量：名 → 值。块到下一个顶格的 } 为止，跟 tokens.css 的写法一致。 */
function declarations(selector: string): Record<string, string> {
  const start = CSS.indexOf(`${selector} {`);
  if (start < 0) throw new Error(`tokens.css 里没有 ${selector}`);
  const body = CSS.slice(start + selector.length + 2).split("\n}")[0];
  const result: Record<string, string> = {};
  for (const declaration of body.split(";")) {
    const colon = declaration.indexOf(":");
    const name = declaration.slice(0, colon).trim();
    if (colon < 0 || !name.startsWith("--")) continue;
    result[name] = declaration
      .slice(colon + 1)
      .trim()
      .replace(/\s+/g, " ");
  }
  return result;
}

/** 把 var(--x) 换成具体的值。 */
function resolve(value: string, vars: Record<string, string>, depth = 0): string {
  if (depth > 8) throw new Error(`var() 嵌套太深：${value}`);
  return value.replace(/var\(\s*(--[\w-]+)\s*\)/g, (_, name: string) => {
    if (vars[name] === undefined) throw new Error(`没有定义 ${name}`);
    return resolve(vars[name], vars, depth + 1);
  });
}

const linear = (c: number) => {
  const v = c / 255;
  return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
};
const gamma = (v: number) => {
  const c = v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055;
  return Math.min(255, Math.max(0, c * 255));
};

function toOklab([r, g, b]: Rgba): number[] {
  const [lr, lg, lb] = [r, g, b].map(linear);
  const l = Math.cbrt(0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb);
  const m = Math.cbrt(0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb);
  const s = Math.cbrt(0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb);
  return [
    0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
    1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
    0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
  ];
}

function fromOklab([L, a, b]: number[]): Rgba {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  return [
    gamma(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
    gamma(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
    gamma(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s),
    1,
  ];
}

/** 按最外层的逗号切开。 */
function splitArgs(args: string): string[] {
  const parts: string[] = [];
  let depth = 0;
  let start = 0;
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "(") depth++;
    if (args[i] === ")") depth--;
    if (args[i] === "," && depth === 0) {
      parts.push(args.slice(start, i).trim());
      start = i + 1;
    }
  }
  parts.push(args.slice(start).trim());
  return parts;
}

/** 解析颜色值：#rrggbb、rgb()、rgba()、white、black，和 color-mix(in oklab, …)。 */
function parseColor(value: string): Rgba {
  const v = value.trim();
  if (v === "white") return [255, 255, 255, 1];
  if (v === "black") return [0, 0, 0, 1];
  const hex = /^#([0-9a-f]{6})$/i.exec(v);
  if (hex) {
    const n = parseInt(hex[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255, 1];
  }
  const rgb = /^rgba?\((.*)\)$/.exec(v);
  if (rgb) {
    const [r, g, b, a = "1"] = splitArgs(rgb[1]);
    return [Number(r), Number(g), Number(b), Number(a)];
  }
  const mix = /^color-mix\(in oklab,(.*)\)$/.exec(v);
  if (mix) {
    const [first, second] = splitArgs(mix[1]).map((part) => {
      const m = /^(.*?)(?:\s+([\d.]+)%)?$/.exec(part)!;
      return { color: parseColor(m[1]), percent: m[2] === undefined ? undefined : Number(m[2]) };
    });
    const p = (first.percent ?? 100 - (second.percent ?? 50)) / 100;
    const [x, y] = [toOklab(first.color), toOklab(second.color)];
    return fromOklab(x.map((c, i) => c * p + y[i] * (1 - p)));
  }
  throw new Error(`看不懂的颜色：${value}`);
}

/** 半透明的 `top` 叠在不透明的 `bottom` 上，跟浏览器一样在 sRGB 里混。 */
function over(top: Rgba, bottom: Rgba): Rgba {
  const a = top[3];
  return [0, 1, 2].map((i) => top[i] * a + bottom[i] * (1 - a)).concat(1) as Rgba;
}

const luminance = ([r, g, b]: Rgba) => relativeLuminance(r, g, b);

// 每个内置主题用到的规则块。明暗由主题决定（lib/theme.ts），深色只有 dark 一个主题。
// 自定义主题从默认配色开始，浅色的和 default 一样，深色的和 dark 一样
const THEMES: Record<AppTheme, string[]> = {
  default: [":root"],
  minimal: [":root", '[data-theme="minimal"]'],
  flat: [":root", '[data-theme="flat"]'],
  dark: [":root", '[data-mode="dark"]'],
};

// 不要求 4.5:1 的文字颜色。--text-disabled 给禁用的控件，WCAG 不要求它的对比度；
// --text-on-color 画在分类颜色上，分类颜色对白色只保证 3:1，只给图标用
const EXEMPT = new Set(["--text-disabled", "--text-on-color"]);

/** 一个主题下，所有低于 4.5:1 的组合，写成「文字 在 底色 上：对比度」。 */
function failures(theme: AppTheme): string[] {
  const vars: Record<string, string> = {};
  for (const selector of THEMES[theme]) Object.assign(vars, declarations(selector));
  const color = (name: string) => parseColor(resolve(vars[name], vars));
  const card = color("--surface-card");

  // 侧栏的底色：渐变就取每个色标
  const sidebar = (resolve(vars["--sidebar-gradient"], vars).match(/#[0-9a-f]{6}/gi) ?? []).map(
    (stop) => ({ name: `侧栏 ${stop}`, rgba: parseColor(stop) }),
  );
  // 普通文字会落到的底色：页面、卡片、侧栏，和叠在卡片、侧栏上的半透明底
  const pages = [
    ...["--surface-app", "--surface-card", "--surface-card-elevated"].map((name) => ({
      name,
      rgba: color(name),
    })),
    ...sidebar,
    ...[
      "--surface-2",
      "--fill-subtle",
      "--fill-default",
      "--fill-strong",
      "--hover-bg",
      "--control-bg",
      "--control-bg-hover",
    ].map((name) => ({ name: `${name} 叠在卡片上`, rgba: over(color(name), card) })),
    ...sidebar.map((s) => ({
      name: `--hover-bg 叠在${s.name}`,
      rgba: over(color("--hover-bg"), s.rgba),
    })),
  ];
  // 只画在自己那种底色上的文字
  const ON: Record<string, { name: string; rgba: Rgba }[]> = {
    "--text-on-pill": sidebar.map((s) => ({
      name: `--pill-bg 叠在${s.name}`,
      rgba: over(color("--pill-bg"), s.rgba),
    })),
    "--text-on-accent": [
      ...["--accent-fill", "--accent-fill-hover"].map((name) => ({ name, rgba: color(name) })),
      // 橙色实心按钮：悬停时混 12% 的黑，跟 Button.module.css 一样
      { name: "--status-pending-fill", rgba: color("--status-pending-fill") },
      {
        name: "--status-pending-fill 混 12% 黑（悬停）",
        rgba: parseColor(
          resolve("color-mix(in oklab, var(--status-pending-fill) 88%, black)", vars),
        ),
      },
    ],
    "--text-on-tooltip": [
      { name: "--surface-tooltip 叠在卡片上", rgba: over(color("--surface-tooltip"), card) },
    ],
  };

  const pairs: { text: string; bg: { name: string; rgba: Rgba }[] }[] = [];
  for (const name of Object.keys(vars)) {
    if (EXEMPT.has(name)) continue;
    if (name.startsWith("--text-on-")) {
      if (!ON[name]) throw new Error(`${name} 没写画在什么底色上`);
      pairs.push({ text: name, bg: ON[name] });
    } else if (name.startsWith("--text-") || /^--status-[\w-]+-strong$/.test(name)) {
      pairs.push({ text: name, bg: pages });
    }
  }
  // 状态文字也画在同一种状态的浅色底上
  for (const kind of ["ok", "error", "pending", "info"]) {
    pairs.push({
      text: `--status-${kind}-strong`,
      bg: [
        {
          name: `--status-${kind}-soft 叠在卡片上`,
          rgba: over(color(`--status-${kind}-soft`), card),
        },
      ],
    });
  }

  const result: string[] = [];
  for (const { text, bg } of pairs) {
    const fg = color(text);
    for (const b of bg) {
      const ratio = contrastRatio(luminance(fg), luminance(b.rgba));
      if (ratio < 4.5) result.push(`${text} 在 ${b.name} 上：${ratio.toFixed(2)}`);
    }
  }
  return result;
}

describe("tokens.css 的文字颜色", () => {
  for (const theme of Object.keys(THEMES) as AppTheme[]) {
    it(`${theme} 主题：每个文字颜色在会落到的每种底色上都至少 4.5:1`, () => {
      expect(failures(theme).join("\n")).toBe("");
    });
  }
});
