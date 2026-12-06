import type { ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it, vi } from "vitest";
import { ConfirmDialog } from "./ConfirmDialog";

vi.mock("react-i18next", () => ({ useTranslation: () => ({ t: (key: string) => key }) }));
// 测试跑在 node 里，没有 document.body：弹窗就地渲染
vi.mock("react-dom", async (importOriginal) => ({
  ...(await importOriginal<typeof import("react-dom")>()),
  createPortal: (node: ReactNode) => node,
}));
vi.stubGlobal("document", { body: null });

/** 确认按钮的开始标签：只有它是 solid。 */
function confirmButton(html: string): string {
  return /<button[^>]*data-variant="solid"[^>]*>/.exec(html)?.[0] ?? "";
}

describe("ConfirmDialog", () => {
  it("确认按钮禁用时，悬停能看到原因", () => {
    const html = renderToStaticMarkup(
      <ConfirmDialog
        open
        title="本周还没有任何日报"
        confirmLabel="补全日报并生成"
        confirmDisabled
        confirmTitle="没有选择日报的模型"
        onConfirm={() => {}}
        onCancel={() => {}}
      />,
    );
    const button = confirmButton(html);
    expect(button).toContain('title="没有选择日报的模型"');
    expect(button).toContain('aria-disabled="true"');
    // 原生 disabled 的按钮在应用里悬停不出提示
    expect(button).not.toMatch(/\sdisabled=""/);
  });

  it("确认按钮能点时，不带 aria-disabled", () => {
    const html = renderToStaticMarkup(
      <ConfirmDialog open title="删除？" onConfirm={() => {}} onCancel={() => {}} />,
    );
    const button = confirmButton(html);
    expect(button).not.toBe("");
    expect(button).not.toContain("aria-disabled");
  });
});
