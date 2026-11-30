// 用真的中文文案渲染，断言写成用户看到的样子
import i18next from "i18next";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeAll, describe, expect, it, vi } from "vitest";
import zhCN from "../../i18n/locales/zh-CN.json";
import { HourlyChart } from "./HourlyChart";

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

// 9 点：编程 45 分钟，社交 10 分钟
function render(highlightedId: string | null): string {
  const hours = [
    {
      hour: 9,
      segments: [
        { categoryId: "code", secs: 2700 },
        { categoryId: "talk", secs: 600 },
      ],
    },
  ];
  return renderToStaticMarkup(
    <I18nextProvider i18n={i18n}>
      <HourlyChart hours={hours} workHours={null} highlightedId={highlightedId} />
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

describe("HourlyChart", () => {
  it("鼠标停在一段上，提示这段的分类和时长", () => {
    expect(parts(render(null)).map((p) => p.title)).toEqual(["编程 · 45 分", "社交 · 10 分"]);
  });

  it("图例高亮一个分类：这个分类的段不变，其他段变淡", () => {
    expect(parts(render("code"))).toEqual([
      { title: "编程 · 45 分", faded: false },
      { title: "社交 · 10 分", faded: true },
    ]);
  });

  it("没有高亮时，所有段都不变淡", () => {
    expect(parts(render(null)).some((p) => p.faded)).toBe(false);
  });
});
