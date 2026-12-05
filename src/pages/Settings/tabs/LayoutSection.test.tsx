// 用真的中文文案渲染，断言写成用户看到的样子
import i18next from "i18next";
import { renderToStaticMarkup } from "react-dom/server";
import { I18nextProvider, initReactI18next } from "react-i18next";
import { beforeAll, beforeEach, expect, it } from "vitest";
import en from "../../../i18n/locales/en.json";
import es from "../../../i18n/locales/es.json";
import ja from "../../../i18n/locales/ja.json";
import ptBR from "../../../i18n/locales/pt-BR.json";
import zhCN from "../../../i18n/locales/zh-CN.json";
import zhTW from "../../../i18n/locales/zh-TW.json";
import { initUiState, setUiState } from "../../../state/uiState";
import { LayoutSection } from "./LayoutSection";

const i18n = i18next.createInstance();
beforeAll(async () => {
  await i18n.use(initReactI18next).init({
    lng: "zh-CN",
    resources: { "zh-CN": { translation: zhCN } },
  });
});

beforeEach(() => {
  initUiState({}, () => {});
});

/** 渲染出用户看得见的部分：下拉按钮为了定宽，把每个选项都藏在 aria-hidden 里，先去掉 */
function render(): string {
  return renderToStaticMarkup(
    <I18nextProvider i18n={i18n}>
      <LayoutSection />
    </I18nextProvider>,
  ).replace(/<span[^>]*aria-hidden="true">[^<]*<\/span>/g, "");
}

it("密度和侧边栏放在同一个「布局」区块里", () => {
  const html = render();
  expect(html).toContain(">布局<");
  expect(html).toContain("界面密度");
  expect(html).toContain("侧边栏");
});

it("没选过时显示舒适和默认", () => {
  const html = render();
  expect(html).toContain(">舒适<");
  expect(html).not.toContain(">紧凑<");
  expect(html).toContain(">默认<");
  expect(html).not.toContain(">只显示图标<");
});

it("选过紧凑，再打开设置时显示紧凑", () => {
  setUiState("hindsight.density", "compact");
  const html = render();
  expect(html).toContain(">紧凑<");
  expect(html).not.toContain(">舒适<");
});

it("选过只显示图标，再打开设置时显示只显示图标", () => {
  setUiState("hindsight.sidebarStyle", "icons");
  const html = render();
  expect(html).toContain(">只显示图标<");
  expect(html).not.toContain(">默认<");
});

it("两个下拉按钮按同一组文字定宽，所以一样宽", () => {
  const html = renderToStaticMarkup(
    <I18nextProvider i18n={i18n}>
      <LayoutSection />
    </I18nextProvider>,
  );
  // 每个按钮里藏着的定宽文字，排好序比较
  const widthTexts = html
    .split('data-part="select"')
    .slice(1)
    .map((button) =>
      [...button.split("</button>")[0].matchAll(/aria-hidden="true">([^<]*)<\/span>/g)]
        .map((m) => m[1])
        .sort(),
    );
  expect(widthTexts).toHaveLength(2);
  expect(widthTexts[0]).toContain("只显示图标");
  expect(widthTexts[0]).toEqual(widthTexts[1]);
});

/** 语言文件里 settings.appearance 下某一组文案；没有时是 undefined */
function group(locale: unknown, name: string): Record<string, unknown> | undefined {
  let node: unknown = locale;
  for (const key of ["settings", "appearance", name]) {
    if (typeof node !== "object" || node === null) return undefined;
    node = (node as Record<string, unknown>)[key];
  }
  return typeof node === "object" && node !== null ? (node as Record<string, unknown>) : undefined;
}

const TEXTS: Record<string, string[]> = {
  layout: ["title"],
  density: ["label", "comfortable", "compact"],
  sidebar: ["label", "default", "icons", "text"],
};

it.each([
  ["en", en],
  ["es", es],
  ["ja", ja],
  ["pt-BR", ptBR],
  ["zh-CN", zhCN],
  ["zh-TW", zhTW],
])("%s 有布局区块的全部文案", (_, locale) => {
  for (const [name, keys] of Object.entries(TEXTS)) {
    const text = group(locale, name);
    for (const key of keys) {
      expect(typeof text?.[key] === "string" && text[key] !== "", `${name}.${key}`).toBe(true);
    }
  }
});
