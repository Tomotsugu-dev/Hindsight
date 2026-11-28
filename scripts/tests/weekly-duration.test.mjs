import assert from "node:assert/strict";
import { test } from "node:test";
import { demoOptions, withDemoPage, withDemoSession } from "../shots/web-demo.mjs";

test("weekly durations stay on one line without clipping or shifting the bars", async (t) => {
  await withDemoSession(async (session) => {
    for (const lang of ["zh-CN", "zh-TW", "en", "ja", "es", "pt-BR"]) {
      for (const theme of ["minimal", "flat"]) {
        const options = await demoOptions({ lang, theme, date: "2026-11-28" });
        await withDemoPage(session, options, async ({ page, labels, errors }) => {
          await page.getByRole("link", { name: labels.nav.items.week, exact: true }).click();
          // PeriodCard renders the previous, current and next periods in that order.
          const chart = page
            .locator('[data-part="chart"]')
            .filter({
              has: page.locator("[data-bar-button]"),
            })
            .nth(1);
          const totals = chart.locator("[data-bar-button] > :last-child");
          await totals.first().waitFor();
          assert.equal(await totals.count(), 7);
          assert.equal(
            await page.locator("html").getAttribute("data-layout"),
            theme === "flat" ? "flat" : "card",
          );

          // Exercise a long localized value and an empty day without private activity data.
          // This tests layout, so the chart's demo segments can remain unchanged.
          const duration = labels.common.duration.hoursAndMinutesShort
            .replace("{{hours}}", "23")
            .replace("{{minutes}}", "59");
          await totals.evaluateAll((elements, text) => {
            elements.forEach((element, index) => {
              element.textContent = index === 0 ? "\u2014" : text;
            });
          }, duration);
          await page.evaluate(() => document.fonts.ready);

          for (const width of [960, 1920]) {
            await page.setViewportSize({ width, height: 1080 });
            for (const scale of [1, 1.25, 1.5]) {
              await t.test(`${lang}, ${theme}, ${width}px, font scale ${scale}`, async () => {
                await page.evaluate((value) => {
                  document.documentElement.style.setProperty("--font-scale", String(value));
                }, scale);
                const measurements = await totals.evaluateAll((elements) =>
                  elements.map((element) => {
                    const range = document.createRange();
                    range.selectNodeContents(element);
                    const text = range.getBoundingClientRect();
                    const box = element.getBoundingClientRect();
                    const row = element.parentElement;
                    const track = row.children[1].getBoundingClientRect();
                    return {
                      lines: range.getClientRects().length,
                      textWidth: text.width,
                      width: box.width,
                      textLeft: text.left,
                      left: box.left,
                      trackRight: track.right,
                      overflow: row.scrollWidth - row.clientWidth,
                    };
                  }),
                );
                for (const measurement of measurements) {
                  assert.equal(measurement.lines, 1, "duration must not wrap");
                  assert.ok(
                    measurement.textWidth <= measurement.width + 1,
                    "duration must fit its column",
                  );
                  assert.ok(
                    measurement.textLeft >= measurement.left - 1,
                    "duration must not overlap the bar",
                  );
                  assert.ok(measurement.overflow <= 1, "row must not overflow");
                }
                const ends = measurements.map((measurement) => measurement.trackRight);
                assert.ok(
                  Math.max(...ends) - Math.min(...ends) <= 1,
                  "bar tracks must stay aligned",
                );
              });
            }
          }
          assert.deepEqual(errors, []);
        });
      }
    }
  });
});
