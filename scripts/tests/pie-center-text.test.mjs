import assert from "node:assert/strict";
import { test } from "node:test";
import { demoOptions, withDemoPage, withDemoSession } from "../shots/web-demo.mjs";

/** Width of the total in the middle of the pie chart, and of the hole in the ring. */
function measure(svg) {
  // The track circle runs along the middle of the ring.
  const track = svg.querySelector("circle");
  const hole =
    2 * (Number(track.getAttribute("r")) - Number(track.getAttribute("stroke-width")) / 2);
  const text = svg.querySelector("text");
  return { hole, width: text.getBBox().width, label: text.textContent };
}

test("the total in the middle of the pie chart fits inside the ring", async (t) => {
  await withDemoSession(async (session) => {
    for (const lang of ["zh-CN", "zh-TW", "en", "ja", "es", "pt-BR"]) {
      for (const theme of ["minimal", "flat"]) {
        // The month total on this day has three-digit hours, the longest total in the demo.
        const options = await demoOptions({ lang, theme, date: "2026-11-30" });
        await withDemoPage(session, options, async ({ page, labels, errors }) => {
          await page.evaluate(() => {
            localStorage.setItem("hindsight.stats.view.month", "pie");
            localStorage.setItem("hindsight.stats.pieDepth.month", "supers");
          });
          await page.reload({ waitUntil: "networkidle" });
          await page.getByRole("link", { name: labels.nav.items.month, exact: true }).click();
          // Only the chart of the current month carries the view transition name.
          const donut = page.locator('svg[style*="super-donut"]');
          await donut.locator("text").first().waitFor();
          await page.evaluate(() => document.fonts.ready);
          await page.evaluate(
            () =>
              new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))),
          );

          await t.test(`${lang}, ${theme}`, async () => {
            assert.deepEqual(errors, []);
            const { hole, width, label } = await donut.evaluate(measure);
            assert.ok(
              width <= hole,
              `"${label}" is ${width.toFixed(1)}px wide, the hole is ${hole.toFixed(1)}px`,
            );
          });
        });
      }
    }
  });
});
