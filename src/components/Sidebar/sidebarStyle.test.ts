// 侧边栏样式由 <html data-sidebar> 选择，各组件的样式表里各自写自己那部分
import { expect, it } from "vitest";
import NAV_CSS from "./NavItem.module.css?raw";

/** 取出一个选择器第一次出现时的那段声明。 */
function block(css: string, selector: string): string {
  const start = css.indexOf(`${selector} {`);
  expect(start, selector).toBeGreaterThanOrEqual(0);
  return css.slice(start, css.indexOf("}", start));
}

// 名字是链接的名字，读屏软件要读，所以只能看不见，不能 display: none
it("只显示图标时，导航项的名字留给读屏软件", () => {
  const rule = block(NAV_CSS, ':global([data-sidebar="icons"]) .label');
  expect(rule).not.toMatch(/display:\s*none/);
  expect(rule).toMatch(/clip-path:\s*inset\(50%\)/);
});

it("只显示文字时不显示导航项的图标", () => {
  expect(block(NAV_CSS, ':global([data-sidebar="text"]) .iconWrap')).toMatch(/display:\s*none/);
});
