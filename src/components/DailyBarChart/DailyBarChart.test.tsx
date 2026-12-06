// 用真的中文文案渲染，断言写成用户看到的样子
import i18next from "i18next";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeAll, describe, expect, it, vi } from "vitest";
import zhCN from "../../i18n/locales/zh-CN.json";
import { DailyBarChart } from "./DailyBarChart";
import CSS from "./DailyBarChart.module.css?raw";

const { CATS } = vi.hoisted(() => {
  const cat = (id: string, name: string) => ({
    id,
    name,
    color: "#000000",
    icon: "Tag",
    builtin: true,
    apps: [],
    superCategoryId: null,
  });
  return { CATS: [cat("code", "编程"), cat("talk", "社交")] };
});
vi.mock("../../state/categories", () => ({
  useCategories: () => ({
    categories: CATS,
    getCategory: (id: string) => CATS.find((c) => c.id === id),
  }),
}));
vi.mock("../../state/superCategories", () => ({ useSuperCategories: () => ({ supers: [] }) }));

const i18n = i18next.createInstance();
beforeAll(async () => {
  await i18n.use(initReactI18next).init({
    lng: "zh-CN",
    resources: { "zh-CN": { translation: zhCN } },
  });
});

// 11 月 23 日：编程 2 小时，社交 10 分钟
function render(highlightedId: string | null): string {
  const days = [
    {
      date: new Date(2026, 10, 23),
      segments: [
        { categoryId: "code", secs: 7200 },
        { categoryId: "talk", secs: 600 },
      ],
    },
  ];
  return renderToStaticMarkup(
    <I18nextProvider i18n={i18n}>
      <DailyBarChart days={days} highlightedId={highlightedId} />
    </I18nextProvider>,
  );
}

/** 每一段的提示文字和它是否变淡。 */
function parts(html: string) {
  return [...html.matchAll(/<div[^>]*title="([^"]*)"[^>]*>/g)].map((m) => ({
    title: m[1],
    faded: m[0].includes('data-faded="true"'),
  }));
}

/** 每一段离柱底多远，按柱高的百分比，保留一位小数。 */
function bottoms(html: string) {
  return Object.fromEntries(
    [...html.matchAll(/<div[^>]*bottom:([\d.]+)%[^>]*title="([^"]*)"/g)].map((m) => [
      m[2],
      Math.round(Number(m[1]) * 10) / 10,
    ]),
  );
}

/** 没开「减少动态效果」时才生效的那段样式。 */
function motionBlock(css: string): string {
  const start = css.indexOf("@media (prefers-reduced-motion: no-preference)");
  expect(start).toBeGreaterThanOrEqual(0);
  return css.slice(start, css.indexOf("\n}", start));
}

describe("DailyBarChart", () => {
  it("鼠标停在一段上，提示这段的分类和时长", () => {
    expect(parts(render(null)).map((p) => p.title)).toEqual(["编程 · 2 小时", "社交 · 10 分"]);
  });

  it("图例高亮一个分类：这个分类的段不变，其他段变淡", () => {
    expect(parts(render("code"))).toEqual([
      { title: "编程 · 2 小时", faded: false },
      { title: "社交 · 10 分", faded: true },
    ]);
  });

  it("没有高亮时，所有段都不变淡", () => {
    expect(parts(render(null)).some((p) => p.faded)).toBe(false);
  });

  // 每天的这一类都从柱底开始，高低才能直接比
  it("图例高亮一个分类：这个分类的段从柱底开始，其他段接在上面", () => {
    expect(bottoms(render("talk"))).toEqual({ "社交 · 10 分": 0, "编程 · 2 小时": 7.7 });
  });

  it("段滑到新位置有过渡，开了「减少动态效果」就直接跳过去", () => {
    const motion = motionBlock(CSS);
    expect(motion).toMatch(/transition:[^;]*\bbottom\b/);
    expect(CSS.replace(motion, "")).not.toMatch(/transition:[^;]*\bbottom\b/);
  });
});
