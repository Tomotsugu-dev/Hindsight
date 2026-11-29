// 用真的文案渲染，断言写成用户看到的样子
import i18next from "i18next";
import { beforeAll, expect, it } from "vitest";
import type { MemoryFailure, MemoryFailureKind } from "../../api/hindsight";
import en from "../../i18n/locales/en.json";
import es from "../../i18n/locales/es.json";
import ja from "../../i18n/locales/ja.json";
import ptBR from "../../i18n/locales/pt-BR.json";
import zhCN from "../../i18n/locales/zh-CN.json";
import zhTW from "../../i18n/locales/zh-TW.json";
import { noticeKeys } from "./noticeText";

const LOCALES = { "zh-CN": zhCN, "zh-TW": zhTW, en, ja, es, "pt-BR": ptBR };
const i18n = i18next.createInstance();
beforeAll(async () => {
  await i18n.init({
    lng: "zh-CN",
    resources: Object.fromEntries(
      Object.entries(LOCALES).map(([lng, translation]) => [lng, { translation }]),
    ),
  });
});

function failure(kind: MemoryFailureKind, step: MemoryFailure["step"] = "migrate"): MemoryFailure {
  return { step, kind, detail: "", appVersion: null };
}

function show(f: MemoryFailure) {
  const keys = noticeKeys(f);
  return { title: i18n.t(keys.title), body: i18n.t(keys.body, keys.params) };
}

// 版本更新：标题换成「需要更新」，正文写出要装的版本
it("names the version to install when a newer version upgraded the database", () => {
  const { title, body } = show({ ...failure("newer", "open"), appVersion: "0.14.0" });
  expect(title).toBe("屏幕记忆需要更新的 Hindsight");
  expect(body).toContain("更新到 0.14.0 或更高版本");
});

// 库里没记版本号时，不写「更新到 ? 」
it("does not show a version when the database has none", () => {
  const { body } = show(failure("newer", "open"));
  expect(body).not.toContain("?");
  expect(body).not.toContain("{{");
});

// 磁盘满：打开时和升级时说法不同
it("says which step failed when the disk is full", () => {
  expect(show(failure("diskFull", "open")).body).toContain("没能打开");
  expect(show(failure("diskFull", "migrate")).body).toContain("没能完成升级");
});

// 其它原因和读写出错用同一句
it("uses the read and write text for other errors", () => {
  expect(show(failure("other")).body).toBe(show(failure("ioError")).body);
  expect(show(failure("other")).title).toBe("屏幕记忆暂时停用");
});

// 六种语言都有每种原因的文案，少一个界面上就会露出键名
it("has the text for every failure in every language", () => {
  const kinds: MemoryFailureKind[] = ["diskFull", "busy", "ioError", "corrupt", "newer", "other"];
  for (const lng of Object.keys(LOCALES)) {
    for (const kind of kinds) {
      for (const step of ["open", "migrate"] as const) {
        for (const appVersion of [null, "0.14.0"]) {
          const keys = noticeKeys({ step, kind, detail: "", appVersion });
          for (const key of [keys.title, keys.body, keys.step, keys.reason]) {
            expect(i18n.exists(key, { lng }), `${lng} ${key}`).toBe(true);
          }
        }
      }
    }
  }
});

// 搜索页和对话页在升级中、停用时的文案，六种语言都要有
it("has the page text for upgrading and off in every language", () => {
  const keys = [
    "components.memoryStatus.upgradingTitle",
    "components.memoryStatus.upgradingSearch",
    "components.memoryStatus.upgradingChat",
    "components.memoryStatus.upgradingNote",
    "components.memoryStatus.offHint",
    "components.memoryStatus.showNotice",
    "search.upgradingPlaceholder",
    "search.offPlaceholder",
    "search.offTitle",
    "chat.offTitle",
  ];
  for (const lng of Object.keys(LOCALES)) {
    for (const key of keys) {
      expect(i18n.exists(key, { lng }), `${lng} ${key}`).toBe(true);
    }
  }
});
