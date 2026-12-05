import assert from "node:assert/strict";
import { test } from "node:test";
import { demoOptions, withDemoPage, withDemoSession } from "../shots/web-demo.mjs";

const LANGS = ["en", "zh-CN", "zh-TW", "ja", "pt-BR", "es"];
const THEMES = ["default", "minimal", "flat", "dark"];

/**
 * Returns the texts in an open menu that are cut off. Runs in the page.
 *
 * SimplePicker draws the check icon only on the chosen option, so every other option must also
 * fit with the room of that icon: any of them can be the chosen one.
 */
function cutTexts(menu) {
  const trailingIcon = (item) => {
    const last = item.lastElementChild;
    return last instanceof SVGElement ? last : null;
  };
  const chosen = [...menu.querySelectorAll("button")].find(trailingIcon);
  const room = chosen
    ? trailingIcon(chosen).getBoundingClientRect().width +
      parseFloat(getComputedStyle(chosen).columnGap || "0")
    : 0;
  // The width the text takes when nothing limits it: a hidden copy laid out at its natural width
  const natural = (el) => {
    const copy = el.cloneNode(true);
    Object.assign(copy.style, {
      position: "absolute",
      visibility: "hidden",
      width: "max-content",
      minWidth: "0",
      maxWidth: "none",
    });
    el.parentElement.append(copy);
    const width = copy.getBoundingClientRect().width;
    copy.remove();
    return width;
  };
  const hasText = (el) =>
    [...el.childNodes].some((node) => node.nodeType === Node.TEXT_NODE && node.textContent.trim());

  const cut = [...menu.querySelectorAll("*")]
    .filter((el) => hasText(el) && getComputedStyle(el).overflowX !== "visible")
    .filter((el) => {
      const item = el.parentElement;
      const extra = item?.tagName === "BUTTON" && !trailingIcon(item) ? room : 0;
      return natural(el) + extra > el.getBoundingClientRect().width + 0.5;
    })
    .map((el) => el.textContent.trim());
  // scrollWidth and clientWidth are whole pixels
  if (menu.scrollWidth > menu.clientWidth + 1) cut.push("(the menu scrolls sideways)");
  return cut;
}

/** Waits until <main> has not changed for 300 ms, at most 5 s. Pages load their data after they open. */
async function settle(page) {
  await page.locator("main").evaluate(
    (main) =>
      new Promise((resolve) => {
        const done = () => {
          observer.disconnect();
          clearTimeout(limit);
          resolve();
        };
        let quiet = setTimeout(done, 300);
        const limit = setTimeout(done, 5000);
        const observer = new MutationObserver(() => {
          clearTimeout(quiet);
          quiet = setTimeout(done, 300);
        });
        observer.observe(main, {
          subtree: true,
          childList: true,
          attributes: true,
          characterData: true,
        });
      }),
  );
}

/** Opens each dropdown in <main> in turn and returns the cut-off texts in its menu. */
async function cutOptions(page) {
  const found = [];
  await settle(page);
  const selects = page.locator('main [data-part="select"]');
  const count = await selects.count();
  for (let i = 0; i < count; i++) {
    const select = selects.nth(i);
    if (!(await select.isVisible()) || (await select.isDisabled())) continue;
    await select.scrollIntoViewIfNeeded();
    await select.click();
    const menu = page.locator('[data-part="menu"]');
    await menu.waitFor();
    await menu.evaluate((el) => Promise.all(el.getAnimations().map((a) => a.finished)));
    found.push(...(await menu.evaluate(cutTexts)));
    await page.keyboard.press("Escape");
    await menu.waitFor({ state: "detached" });
  }
  return found;
}

test("dropdown menus show every option in full", async () => {
  const found = [];
  await withDemoSession(async (session) => {
    for (const theme of THEMES) {
      for (const lang of LANGS) {
        const options = await demoOptions({ lang, theme });
        await withDemoPage(session, options, async ({ page, labels }) => {
          const sidebar = page.locator('[data-part="sidebar"]');
          // The page header adds a floating copy of its tabs when the page scrolls
          const tabs = page.locator('main nav[data-part="tabs"]').first();
          const go = async (scope, name) => {
            await scope.getByRole("link", { name, exact: true }).click();
            await page.waitForLoadState("networkidle");
          };
          const scan = async (where) => {
            for (const text of await cutOptions(page)) {
              found.push(`${theme}, ${lang}, ${where}: ${text}`);
            }
          };

          await go(sidebar, labels.nav.items.chat);
          await scan("Chat");
          await go(sidebar, labels.nav.items.aiSummary);
          await scan("AI Summary");
          // AI settings is not in the sidebar. It opens from the button next to the AI Summary title
          await page.getByRole("button", { name: labels.aiSettings.title, exact: true }).click();
          for (const [key, name] of Object.entries(labels.aiSettings.tabs)) {
            await go(tabs, name);
            await scan(`AI settings, ${key}`);
          }
          await go(sidebar, labels.nav.items.settings);
          for (const [key, name] of Object.entries(labels.settings.tabs)) {
            await go(tabs, name);
            await scan(`Settings, ${key}`);
          }
        });
      }
    }
  });
  assert.equal(found.length, 0, `Cut-off options:\n${found.join("\n")}`);
});
