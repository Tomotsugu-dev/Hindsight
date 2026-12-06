// 界面边界检查：每个页面、登记过的对话框里，东西都待在框里，文字没被截掉，页面不横向滚动。
// 用「最宽语言」（每条文字取六种语言里最宽的）跑一遍，窗口是应用允许的最小尺寸，两种密度各一遍。
// 页面顺着链接自动找；没有链接的入口和对话框要登记在下面，新加对话框时加一行。
import assert from "node:assert/strict";
import { test } from "node:test";
import { demoOptions, settle, WIDEST, withDemoPage, withDemoSession } from "../shots/web-demo.mjs";

// 应用允许的最小窗口（src-tauri/tauri.conf.json 的 minWidth、minHeight）
const WINDOW = { width: 960, height: 640 };
// 星期日：演示里周六没有日报，周报页点生成会弹出补日报的对话框
const DATE = "2026-12-06";
const DENSITIES = ["comfortable", "compact"];

/** 没有链接的页面：在哪个页面点什么进去。 */
const ENTRIES = [
  // 页眉右边的图标按钮
  { name: "AI 设置", from: "/ai", click: 'main [data-part="page-header"] button[aria-label]' },
];

/** 对话框：在哪个页面点什么打开。新加对话框时在这里加一行。 */
const DIALOGS = [
  {
    name: "周报：有几天没有日报",
    from: "/ai/week",
    click: 'main [data-part="button"][data-variant="solid"]',
  },
];

/** 本来就该超出边框的东西，和原因。 */
const EXCEPTIONS = [];

/**
 * 在页面里跑：返回越界、被截掉、横向滚动的地方。
 *
 * 边框是画得出边的组件（带这些 data-part），里面的元素不能跑到边外。中间隔着能滚动或会裁切的
 * 一层时，那个方向不查：轮播的滑轨、数字滚动的那一列本来就比外框长，靠外框裁掉。
 * 文字设了「超出就隐藏」又没用「…」时，内容不能比自己宽或高。
 * 透明的元素（比如还没弹出的提示）不算越界，但它把页面撑宽了也要报。
 */
function findProblems({ exceptions }) {
  const BOUNDS = [
    "app",
    "sidebar",
    "card",
    "dialog",
    "drawer",
    "menu",
    "select",
    "input",
    "button",
    "tabs",
    "nav-item",
    "toggle",
    "checkbox",
    "slider",
    "row",
  ]
    .map((p) => `[data-part="${p}"]`)
    .join(",");
  const SCROLLS = /^(auto|scroll)$/;
  const CLIPS = /^(hidden|clip)$/;
  // 滚动或裁切：里面的东西超出这一层是有意的
  const CONTAINS = /^(auto|scroll|hidden|clip)$/;
  const problems = [];

  const shown = (el) => {
    const r = el.getBoundingClientRect();
    if (r.width < 2 && r.height < 2) return false;
    // 自己或祖先 display: none、visibility: hidden、opacity: 0 的都算看不见
    return el.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
  };
  const text = (el) =>
    (el.innerText || el.getAttribute("aria-label") || "").trim().replace(/\s+/g, " ").slice(0, 40);
  const name = (el) => {
    const part = el.dataset?.part ? `[${el.dataset.part}]` : "";
    return `${el.tagName.toLowerCase()}${part} "${text(el)}"`;
  };
  const excepted = (el) => exceptions.some((sel) => el.closest(sel));
  const ownText = (el) =>
    [...el.childNodes].some((n) => n.nodeType === Node.TEXT_NODE && n.textContent.trim());

  // ① 不越界
  const reported = new Set();
  for (const el of document.body.querySelectorAll("*")) {
    if (el instanceof SVGElement && !(el instanceof SVGSVGElement)) continue;
    const bound = el.parentElement?.closest(BOUNDS);
    if (!bound || excepted(el) || !shown(el)) continue;
    let checkX = true;
    let checkY = true;
    let floating = getComputedStyle(el).position === "fixed";
    let parentReported = false;
    for (let a = el.parentElement; a && !floating; a = a.parentElement) {
      if (reported.has(a)) parentReported = true;
      const s = getComputedStyle(a);
      // 边框自己能滚动时，超出也看得到；边框自己裁切就是把东西切掉了，要报
      const skips = a === bound ? SCROLLS : CONTAINS;
      if (skips.test(s.overflowX)) checkX = false;
      if (skips.test(s.overflowY)) checkY = false;
      if (a === bound) break;
      if (s.position === "fixed") floating = true;
    }
    if (floating || parentReported) continue;
    const r = el.getBoundingClientRect();
    const b = bound.getBoundingClientRect();
    const out = [];
    if (checkX && r.left < b.left - 1) out.push(`左 ${Math.round(b.left - r.left)}px`);
    if (checkX && r.right > b.right + 1) out.push(`右 ${Math.round(r.right - b.right)}px`);
    if (checkY && r.top < b.top - 1) out.push(`上 ${Math.round(b.top - r.top)}px`);
    if (checkY && r.bottom > b.bottom + 1) out.push(`下 ${Math.round(r.bottom - b.bottom)}px`);
    if (out.length) {
      reported.add(el);
      problems.push(`越界：${name(el)} 超出 ${name(bound)}，${out.join("、")}`);
    }
  }

  // ② 文字被截掉
  for (const el of document.body.querySelectorAll("*")) {
    if (!ownText(el) || excepted(el) || !shown(el)) continue;
    const s = getComputedStyle(el);
    if (s.textOverflow === "ellipsis" || s.webkitLineClamp !== "none") continue;
    // scrollWidth、clientWidth 是整数像素
    const cutX = CLIPS.test(s.overflowX) && el.scrollWidth > el.clientWidth + 1;
    const cutY = CLIPS.test(s.overflowY) && el.scrollHeight > el.clientHeight + 1;
    if (cutX || cutY) problems.push(`截断：${name(el)}`);
  }

  // ③ 页面横向滚动：报出把页面撑宽的元素，透明的也算
  const main = document.querySelector("main");
  for (const box of [document.documentElement, main]) {
    if (!box || box.scrollWidth <= box.clientWidth + 1) continue;
    const edge = box === main ? main.getBoundingClientRect().right : innerWidth;
    const wide = [...box.querySelectorAll("*")].filter(
      (el) => !excepted(el) && el.getBoundingClientRect().right > edge + 1,
    );
    // 只报最外层的那个，里面的跟着它出去
    const outermost = wide.filter((el) => !wide.includes(el.parentElement));
    const where = box === main ? "<main>" : "整个页面";
    for (const el of outermost) {
      const by = Math.round(el.getBoundingClientRect().right - edge);
      problems.push(`横向滚动：${name(el)} 把 ${where} 撑宽 ${by}px`);
    }
  }
  return problems;
}

/** 页面上能点到的站内链接。 */
async function linksOn(page) {
  return page.$$eval('a[href^="/"]', (links) => [
    ...new Set(
      links.filter((a) => a.getBoundingClientRect().width > 0).map((a) => a.getAttribute("href")),
    ),
  ]);
}

/** 从首页起照着 steps 点过去。step 是链接地址，或者 {click} 一个按钮。 */
async function walk(page, steps) {
  await page.locator('[data-part="sidebar"] a[href="/"]').first().click();
  await settle(page);
  for (const step of steps) {
    const target =
      typeof step === "string"
        ? page.locator(`a[href="${step}"]:visible`)
        : page.locator(step.click);
    await target.first().click();
    await settle(page);
  }
}

test("pages and dialogs keep their content inside their boxes", async () => {
  // 问题 → 在哪些地方出现。侧栏这类每页都有的东西只报一条
  const found = new Map();
  const report = (where, problem) => found.set(problem, [...(found.get(problem) ?? []), where]);
  const started = Date.now();
  await withDemoSession(async (session) => {
    const opts = {
      ...(await demoOptions({ lang: WIDEST, theme: "default", date: DATE })),
      ...WINDOW,
    };
    for (const density of DENSITIES) {
      await withDemoPage(session, opts, async ({ page, errors }) => {
        if (density === "compact") {
          await page.evaluate(() => (document.documentElement.dataset.density = "compact"));
        }
        const check = async (where) => {
          const problems = await page.evaluate(findProblems, { exceptions: EXCEPTIONS });
          for (const p of problems) report(`${density} ${where}`, p);
        };

        // 页面：从首页起，顺着链接一层层找
        await settle(page);
        const routes = new Map([["/", []]]);
        const queue = ["/"];
        const addLinks = async (steps) => {
          for (const href of await linksOn(page)) {
            if (!routes.has(href)) {
              routes.set(href, [...steps, href]);
              queue.push(href);
            }
          }
        };
        while (queue.length) {
          const route = queue.shift();
          await walk(page, routes.get(route));
          await check(route);
          await addLinks(routes.get(route));
          for (const entry of ENTRIES.filter((e) => e.from === route)) {
            const steps = [...routes.get(route), { click: entry.click }];
            await walk(page, steps);
            await check(entry.name);
            await addLinks(steps);
          }
        }

        // 对话框
        for (const dialog of DIALOGS) {
          const steps = routes.get(dialog.from);
          assert.ok(steps, `找不到对话框「${dialog.name}」所在的页面 ${dialog.from}`);
          await walk(page, [...steps, { click: dialog.click }]);
          await page.locator('[data-part="dialog"]').waitFor();
          await check(dialog.name);
          await page.keyboard.press("Escape");
          await page.locator('[data-part="dialog"]').waitFor({ state: "detached" });
        }

        console.log(`${density}：查了 ${routes.size} 个页面、${DIALOGS.length} 个对话框`);
        for (const e of errors) report(density, `页面报错：${e}`);
      });
    }
  });
  console.log(`用时 ${Math.round((Date.now() - started) / 1000)} 秒`);
  const list = [...found].map(([problem, where]) => `${problem}\n    在：${where.join("、")}`);
  assert.equal(list.length, 0, `界面有 ${list.length} 处问题：\n${list.join("\n")}`);
});
