import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { LegendEntry, PeriodLegend } from "./PeriodLegend";
import styles from "./PeriodLegend.module.css";
import CSS from "./PeriodLegend.module.css?raw";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
vi.mock("../../state/categories", () => ({
  useCategories: () => ({
    categories: [
      { id: "browse", name: "浏览", color: "#3b82f6" },
      { id: "privacy", name: "隐私", color: "#64748b" },
    ],
  }),
}));
vi.mock("../../state/superCategories", () => ({ useSuperCategories: () => ({ supers: [] }) }));

const CODE = { id: "code", name: "编程", color: "#8b46d2" };

/** 一个选择器第一次出现时，那段声明里某个属性的值；没有就是 undefined。 */
function value(css: string, selector: string, property: string): string | undefined {
  // 补一个换行：文件开头的第一条规则前面没有换行
  const text = "\n" + css.replace(/\/\*[\s\S]*?\*\//g, "");
  const start = text.indexOf(`\n${selector} {`);
  expect(start, selector).toBeGreaterThanOrEqual(0);
  const rule = text.slice(start, text.indexOf("}", start));
  return rule.match(new RegExp(`\\s${property}:\\s*([^;]+);`))?.[1].trim();
}

// 图例项一行放不下时，换下来的项要和第一项（「浏览」）左对齐，不能跑到「大类/小类」切换按钮下面。
// 测试环境没有布局，分两步查：图例项包在切换按钮旁边单独的一层里，换行只发生在这一层
describe("PeriodLegend 换行", () => {
  it("图例项包在切换按钮旁边单独的一层里", () => {
    const html = renderToStaticMarkup(<PeriodLegend level="cats" onLevelChange={() => {}} />);
    const toggleEnd = html.indexOf("</div>", html.indexOf('role="group"'));
    const entries = html.indexOf(`<div class="${styles.entries}">`);
    expect(entries).toBeGreaterThan(toggleEnd);
    for (const name of ["浏览", "隐私"]) {
      expect(html.indexOf(name)).toBeGreaterThan(entries);
    }
  });

  it("只有图例项那一层换行，整个图例不换行", () => {
    expect(value(CSS, ".legend", "flex-wrap")).not.toBe("wrap");
    expect(value(CSS, ".entries", "flex-wrap")).toBe("wrap");
  });
});

type Entry = ReactElement<{ onMouseEnter?: () => void; onMouseLeave?: () => void }>;

// 测试环境没有 DOM，直接调用图例项上的鼠标事件
describe("LegendEntry", () => {
  it("鼠标移到图例项上，通知它的 id；移开时通知 null", () => {
    const onHighlight = vi.fn();
    const entry = LegendEntry({ item: CODE, onHighlight }) as Entry;
    entry.props.onMouseEnter?.();
    expect(onHighlight).toHaveBeenLastCalledWith("code");
    entry.props.onMouseLeave?.();
    expect(onHighlight).toHaveBeenLastCalledWith(null);
  });

  it("没有传 onHighlight 时，鼠标移上去什么都不做", () => {
    const entry = LegendEntry({ item: CODE }) as Entry;
    expect(entry.props.onMouseEnter).toBeUndefined();
  });
});
