import { renderToStaticMarkup } from "react-dom/server";
import { MemoryRouter } from "react-router-dom";
import { Settings } from "lucide-react";
import { expect, it } from "vitest";
import { NavItem } from "./NavItem";

function render(title?: string): string {
  return renderToStaticMarkup(
    <MemoryRouter>
      <NavItem to="/settings" label="设置" Icon={Settings} color="#64748b" title={title} />
    </MemoryRouter>,
  );
}

// 只显示图标时名字藏起来了，鼠标停上去要能看到
it("给了 title 就显示成悬停提示", () => {
  expect(render("设置")).toContain('title="设置"');
});

it("默认没有悬停提示，名字已经写在旁边了", () => {
  expect(render()).not.toContain("title=");
});
