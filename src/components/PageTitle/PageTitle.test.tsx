// 页面标题旁的图标块：图标和颜色跟着侧栏里当前那一项
import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it } from "vitest";
import { ROUTES } from "../../config/nav";
import { PageTitle } from "./PageTitle";

function render(path: string): string {
  return renderToStaticMarkup(
    <MemoryRouter initialEntries={[path]}>
      <PageTitle className="title">标题</PageTitle>
    </MemoryRouter>,
  );
}

/** 图标块那一段 HTML；没有图标块时是 undefined */
function iconTile(html: string): string | undefined {
  return html.match(/<span[^>]*data-part="page-icon"[^>]*>.*?<\/span>/)?.[0];
}

describe("PageTitle", () => {
  it("标题左边画出这一页的图标块，用这一页的颜色", () => {
    const html = render(ROUTES.week);
    const tile = iconTile(html);
    expect(tile).toContain("--page-color:#3b82f6");
    expect(tile).toContain("<svg");
    expect(tile).toContain('aria-hidden="true"');
    expect(html).toContain('<h1 class="title">标题</h1>');
    expect(html.indexOf('data-part="page-icon"')).toBeLessThan(html.indexOf("<h1"));
  });

  it("子页面用侧栏里对应项的颜色", () => {
    expect(iconTile(render(ROUTES.aiSettings))).toContain("--page-color:#d946ef");
    expect(iconTile(render(ROUTES.settingsPlugins))).toContain("--page-color:#64748b");
  });

  it("不在侧栏里的页面只有标题，没有图标块", () => {
    const html = render(`${ROUTES.plugin}/demo`);
    expect(iconTile(html)).toBeUndefined();
    expect(html).toContain('<h1 class="title">标题</h1>');
  });
});

// 侧栏图标没颜色的主题里，图标块也没颜色：两边按同一个选择器上色
const styles = import.meta.glob<string>(
  ["./PageTitle.module.css", "../Sidebar/NavItem.module.css"],
  { query: "?raw", import: "default", eager: true },
);

/** 样式表里规则体用到 colorVar 作文字色的那些规则的选择器 */
function selectorsColoredBy(css: string, colorVar: string): string[] {
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .filter(([, , body]) => new RegExp(`(^|[;\\s])color:\\s*var\\(${colorVar}\\)`).test(body))
    .map(([, selector]) => selector.trim());
}

describe("图标块什么时候有颜色", () => {
  it("和侧栏图标一样，只在给侧栏图标上色的主题里", () => {
    const sidebar = selectorsColoredBy(styles["../Sidebar/NavItem.module.css"], "--icon-color");
    const page = selectorsColoredBy(styles["./PageTitle.module.css"], "--page-color");
    expect(sidebar).toEqual([':global([data-theme="default"]) .icon']);
    expect(page).toEqual(sidebar);
  });
});
