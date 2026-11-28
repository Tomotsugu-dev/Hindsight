import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import { chromium } from "playwright";
import { createServer } from "vite";

const repo = fileURLToPath(new URL("../..", import.meta.url));

test("main-window controls, lifecycle and fluid page widths", async (t) => {
  const server = await createServer({
    configFile: path.join(repo, "web/vite.config.ts"),
    root: path.join(repo, "scripts/tests/fixtures"),
    base: "/demo/",
    publicDir: path.join(repo, "web/demo-src/public"),
    logLevel: "warn",
    server: { host: "127.0.0.1", port: 0, open: false, fs: { allow: [repo] } },
  });
  let browser;
  try {
    await server.listen();
    try {
      browser = await chromium.launch({ channel: "chrome", headless: true });
    } catch {
      browser = await chromium.launch({ headless: true });
    }
    const page = await browser.newPage({
      viewport: { width: 960, height: 720 },
      reducedMotion: "reduce",
    });
    page.setDefaultTimeout(15_000);
    await page.clock.setFixedTime(new Date("2026-11-28T12:00:00+09:00"));
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    const base = `http://127.0.0.1:${server.httpServer.address().port}/demo/window-layout.html?lang=en`;
    await page.goto(base);
    const maximize = page.getByRole("button", { name: "Maximize", exact: true });
    const restore = page.getByRole("button", { name: "Restore", exact: true });
    const shell = page.locator('[data-part="app"]');
    await maximize.waitFor();
    await page.waitForFunction(() => window.windowLayoutTest.listenerCount() === 1);

    const screenshotDir = process.env.WINDOW_LAYOUT_SCREENSHOTS;
    const screenshot = async (name) => {
      if (!screenshotDir) return;
      await mkdir(screenshotDir, { recursive: true });
      await page.evaluate(() => document.fonts.ready);
      await page.waitForFunction(() => [...document.images].every((image) => image.complete));
      await page.screenshot({ path: path.join(screenshotDir, name), animations: "disabled" });
    };

    await t.test("maximize and restore update the button and shell corners", async () => {
      await page.waitForFunction(() => document.querySelector("main")?.textContent.length > 100);
      await screenshot("normal-window.png");
      await maximize.click();
      await restore.waitFor();
      assert.equal(await shell.getAttribute("data-maximized"), "true");
      assert.equal(await shell.evaluate((el) => getComputedStyle(el).borderRadius), "0px");
      await page.setViewportSize({ width: 1920, height: 1080 });
      await screenshot("maximized-window.png");
      await restore.click();
      await maximize.waitFor();
      await page.setViewportSize({ width: 960, height: 720 });
      assert.equal(await shell.getAttribute("data-maximized"), "false");
      assert.notEqual(await shell.evaluate((el) => getComputedStyle(el).borderRadius), "0px");
      assert.equal(await page.evaluate(() => window.windowLayoutTest.toggleCount()), 2);
    });

    await t.test("external resize changes sync without clicking the button", async () => {
      await page.evaluate(() => window.windowLayoutTest.resize(true));
      await restore.waitFor();
      await page.evaluate(() => window.windowLayoutTest.resize(false));
      await maximize.waitFor();
      assert.equal(await page.evaluate(() => window.windowLayoutTest.toggleCount()), 2);
    });

    await t.test("a stale native state read cannot overwrite a newer result", async () => {
      await page.evaluate(() => {
        window.windowLayoutTest.deferNextRead();
        window.windowLayoutTest.resize(false);
      });
      await page.waitForFunction(() => window.windowLayoutTest.pendingReadCount() === 1);
      await page.evaluate(() => window.windowLayoutTest.resize(true));
      await restore.waitFor();
      await page.evaluate(async () => {
        window.windowLayoutTest.resolveRead(false);
        await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      });
      assert.equal(await shell.getAttribute("data-maximized"), "true");
    });

    await t.test(
      "listeners are cleaned up even if subscription resolves after unmount",
      async () => {
        await page.evaluate(() => window.windowLayoutTest.unmount());
        await page.waitForFunction(() => window.windowLayoutTest.listenerCount() === 0);
        await page.evaluate(() => {
          window.windowLayoutTest.deferSubscriptions();
          window.windowLayoutTest.mount();
        });
        await page.waitForFunction(() => window.windowLayoutTest.pendingSubscriptionCount() > 0);
        await page.evaluate(() => window.windowLayoutTest.unmount());
        await shell.waitFor({ state: "detached" });
        await page.evaluate(async () => {
          window.windowLayoutTest.flushSubscriptions();
          await new Promise((resolve) =>
            requestAnimationFrame(() => requestAnimationFrame(resolve)),
          );
        });
        assert.equal(await page.evaluate(() => window.windowLayoutTest.listenerCount()), 0);
      },
    );

    for (const route of [
      "/",
      "/week",
      "/month",
      "/history",
      "/categories",
      "/devices",
      "/settings",
      "/ai",
      "/ai/settings",
      "/chat",
    ]) {
      await page.goto(`${base}&route=${encodeURIComponent(route)}`);
      const content = page.locator('[data-part="content"]');
      const view = content.locator(':scope > [class*="_page_"]').first();
      await view.waitFor();
      for (const theme of ["minimal", "flat", "dark"]) {
        await page.evaluate((value) => window.windowLayoutTest.theme(value), theme);
        for (const width of [960, 1920]) {
          await t.test(`${route}, ${theme}, ${width}px fills its content area`, async () => {
            await page.setViewportSize({ width, height: 1080 });
            const box = await view.evaluate((el) => ({
              width: el.getBoundingClientRect().width,
              available: el.parentElement.clientWidth,
              overflow: el.parentElement.scrollWidth - el.parentElement.clientWidth,
            }));
            assert.ok(Math.abs(box.width - box.available) <= 1, JSON.stringify(box));
            assert.ok(box.overflow <= 1, JSON.stringify(box));
          });
        }
      }
    }
    assert.deepEqual(errors, []);
  } finally {
    try {
      await browser?.close();
    } finally {
      await server.close();
    }
  }
});
