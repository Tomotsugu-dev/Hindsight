// 菜单跟按钮一样宽，按钮的宽度由隐藏的测量文字撑开。
// 测量文字要按菜单项的字号算，后面再留出菜单项比按钮多占的那段（勾、更宽的内边距），
// 不然按钮里放得下的选项，到菜单里就被截成「…」（英文的 Comfortable、葡萄牙语的 Português）。
import { describe, expect, it } from "vitest";
import CSS from "./SimplePicker.module.css?raw";

/** 取出一个选择器第一次出现时的那段声明，去掉注释。 */
function block(selector: string): string {
  const text = CSS.replace(/\/\*[\s\S]*?\*\//g, "");
  const start = text.indexOf(`\n${selector} {`);
  expect(start, selector).toBeGreaterThanOrEqual(0);
  return text.slice(start, text.indexOf("}", start));
}

/** 一段声明里某个属性的值；没有这个属性就是 undefined。 */
function value(selector: string, property: string): string | undefined {
  const match = block(selector).match(new RegExp(`\\s${property}:\\s*([^;]+);`));
  return match?.[1].trim();
}

interface Scale {
  density: number;
  fontScale: number;
}

/** 把一个值按给定的密度和字号缩放算成 px。简写（如 `0 calc(7px * ...)`）每一段返回一个数。 */
function lengths(raw: string | undefined, scale: Scale): number[] {
  if (raw === undefined) return [0];
  const text = raw
    .replace(/var\(--density\)/g, String(scale.density))
    .replace(/var\(--font-scale\)/g, String(scale.fontScale))
    .replace(/px/g, "");
  // 简写里每一段是一个数，或一个 calc(...)
  return (text.match(/calc\([^()]*\)|\S+/g) ?? []).map((part) => {
    const sum = part.replace(/^calc\((.*)\)$/, "$1");
    expect(sum, raw).toMatch(/^[\d.\s+*]+$/);
    // 只有加和乘：按 + 拆成几项，每项按 * 乘起来
    return sum
      .split("+")
      .reduce((total, term) => total + term.split("*").reduce((p, n) => p * Number(n), 1), 0);
  });
}

/** `padding` 简写的左、右两段。 */
function paddingX(selector: string, scale: Scale): [number, number] {
  const [top, right = top, , left = right] = lengths(value(selector, "padding"), scale);
  return [left, right];
}

const SCALES: Scale[] = [
  { density: 1, fontScale: 1 },
  { density: 0.75, fontScale: 1 },
  { density: 1.2, fontScale: 1.25 },
];

describe("SimplePicker 按钮的宽度够菜单里的字用", () => {
  it("测量文字跟菜单项同字号、同字重、同字距", () => {
    for (const property of ["font-size", "font-weight", "letter-spacing"]) {
      expect(value(".labelMeasure", property), property).toBe(value(".item", property));
    }
  });

  it("测量文字后面留出菜单项比按钮多占的宽度", () => {
    // 按钮和菜单的边框都是 1px，相互抵消
    expect(value(".trigger", "border")).toMatch(/^1px solid/);
    expect(value(".menu", "border")).toMatch(/^1px solid/);

    for (const scale of SCALES) {
      // 按钮里文字以外的宽度：左右内边距、文字和箭头的间距、箭头
      const [triggerLeft, triggerRight] = paddingX(".trigger", scale);
      const trigger =
        triggerLeft +
        triggerRight +
        lengths(value(".trigger", "gap"), scale)[0] +
        lengths(value(".chev", "width"), scale)[0];

      // 选中的菜单项里文字以外的宽度：菜单内边距、菜单项内边距、文字和勾的间距、勾
      const [menuLeft, menuRight] = paddingX(".menu", scale);
      const [itemLeft, itemRight] = paddingX(".item", scale);
      const menu =
        menuLeft +
        menuRight +
        itemLeft +
        itemRight +
        lengths(value(".item", "gap"), scale)[0] +
        lengths(value(".itemCheck", "width"), scale)[0];

      const [extra] = lengths(value(".labelMeasure", "padding-right"), scale);
      expect(extra + 1e-9, JSON.stringify(scale)).toBeGreaterThanOrEqual(menu - trigger);
    }
  });
});
