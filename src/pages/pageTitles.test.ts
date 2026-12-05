// 页面和 PageHeader 的源码：标题都要经过 PageTitle，每一页才都有图标块
import { describe, expect, it } from "vitest";

const pages = import.meta.glob<string>("./**/*.tsx", {
  query: "?raw",
  import: "default",
  eager: true,
});
const pageHeader = import.meta.glob<string>("../components/PageHeader/PageHeader.tsx", {
  query: "?raw",
  import: "default",
  eager: true,
});

describe("页面标题都经过 PageTitle", () => {
  it("页面里不再直接写 <h1>（组件展示页除外）", () => {
    const direct = Object.entries(pages)
      .filter(([file]) => !file.endsWith(".test.tsx") && !file.includes("/DevGallery/"))
      .filter(([, source]) => /<h1[\s>]/.test(source))
      .map(([file]) => file);
    expect(Object.keys(pages).length).toBeGreaterThan(20);
    expect(direct).toEqual([]);
  });

  it("PageHeader 的标题也用 PageTitle", () => {
    const source = Object.values(pageHeader)[0];
    expect(source).toContain("<PageTitle");
    expect(source).not.toMatch(/<h1[\s>]/);
  });
});
