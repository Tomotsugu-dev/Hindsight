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
import { DensitySection } from "./DensitySection";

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
      <DensitySection />
    </I18nextProvider>,
  ).replace(/<span[^>]*aria-hidden="true">[^<]*<\/span>/g, "");
}

it("没选过时显示舒适", () => {
  const html = render();
  expect(html).toContain("界面密度");
  expect(html).toContain(">舒适<");
  expect(html).not.toContain(">紧凑<");
});

it("选过紧凑，再打开设置时显示紧凑", () => {
  setUiState("hindsight.density", "compact");
  const html = render();
  expect(html).toContain(">紧凑<");
  expect(html).not.toContain(">舒适<");
});

/** 语言文件里密度设置那一组文案；没有时是 undefined */
function densityText(locale: unknown): Record<string, unknown> | undefined {
  let node: unknown = locale;
  for (const key of ["settings", "appearance", "density"]) {
    if (typeof node !== "object" || node === null) return undefined;
    node = (node as Record<string, unknown>)[key];
  }
  return typeof node === "object" && node !== null ? (node as Record<string, unknown>) : undefined;
}

it.each([
  ["en", en],
  ["es", es],
  ["ja", ja],
  ["pt-BR", ptBR],
  ["zh-CN", zhCN],
  ["zh-TW", zhTW],
])("%s 有密度设置的全部文案", (_, locale) => {
  const text = densityText(locale);
  for (const key of ["title", "label", "comfortable", "compact"]) {
    expect(typeof text?.[key] === "string" && text[key] !== "", key).toBe(true);
  }
});
