// Draws the README banners and the social preview from src/assets/logo.svg.
//
//   npm run shots:banners
//
// The images have no other source: to change the name, the tagline or the chart, change this file
// and run it again. Run it on macOS. The text uses the app's font stack, which is SF Pro there.
import { mkdir, readFile } from "node:fs/promises";
import path from "node:path";
import { parseArgs } from "node:util";
import { launchBrowser } from "./web-demo.mjs";

const SANS = `"Inter", -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif`;
const MONO = `ui-monospace, SFMono-Regular, "SF Mono", Menlo, Consolas, monospace`;

const BANNER_TAGLINE = "Local-first activity log & AI review";
const SOCIAL_TAGLINE = "Local-First Activity Log & AI Review";

// One bar per hour from 06 to 23. Heights in pixels, from the bottom: purple, pink, orange, gray.
const BARS = [
  [0, 0, 0, 8],
  [16, 16, 0, 14],
  [60, 32, 0, 22],
  [140, 38, 0, 26],
  [182, 42, 0, 28],
  [164, 46, 0, 24],
  [22, 34, 18, 16],
  [146, 36, 0, 26],
  [194, 42, 0, 26],
  [178, 44, 0, 28],
  [158, 38, 12, 22],
  [112, 36, 18, 20],
  [30, 28, 28, 18],
  [18, 34, 68, 20],
  [14, 30, 102, 20],
  [8, 22, 86, 18],
  [0, 14, 42, 12],
  [0, 6, 14, 6],
];
// Axis labels: the bar each one is centered under, and its text
const LABELS = [
  [0, "06"],
  [6, "12"],
  [12, "18"],
  [17, "24"],
];

// The README picks the light or dark banner from the reader's color scheme. Both are transparent.
const THEMES = {
  light: {
    file: "readme-banner.png",
    name: "#181820",
    tagline: "#6d6d7a",
    label: "#9295a3",
    bars: ["#7060ec", "#de6498", "#ec944c", "#dadae4"],
  },
  dark: {
    file: "readme-banner-dark.png",
    name: "#ffffff",
    tagline: "#a9abbd",
    label: "#8e92a3",
    bars: ["#7666f0", "#da689c", "#ea9854", "#2c2e3a"],
  },
};

const page = (width, height, body) => `<!doctype html>
<html><head><meta charset="utf-8"><style>
  html, body { margin: 0; width: ${width}px; height: ${height}px; overflow: hidden; background: transparent; }
  body { position: relative; font-family: ${SANS}; -webkit-font-smoothing: antialiased; }
  .abs { position: absolute; }
  .text { white-space: nowrap; line-height: 1; }
  .label { width: 100px; text-align: center; font: 20px ${MONO}; }
</style></head><body>${body}</body></html>`;

function chart(theme) {
  const bottom = 458;
  const bars = BARS.map((segments, i) => {
    const total = segments.reduce((sum, h) => sum + h, 0);
    let below = 0;
    const rects = segments.map((h, k) => {
      if (h === 0) return "";
      // A 2px gap under every segment but the lowest separates the colors
      const gap = below === 0 ? 0 : 2;
      const rect = `<div class="abs" style="left:0;bottom:${below + gap}px;width:32px;height:${h - gap}px;background:${theme.bars[k]}"></div>`;
      below += h;
      return rect;
    });
    return `<div class="abs" style="left:${1480 + 46 * i}px;top:${bottom - total}px;width:32px;height:${total}px;border-radius:5px;overflow:hidden">${rects.join("")}</div>`;
  });
  const labels = LABELS.map(
    ([i, text]) =>
      `<div class="abs text label" style="left:${1480 + 46 * i - 34}px;top:478px;color:${theme.label}">${text}</div>`,
  );
  return bars.join("") + labels.join("");
}

function banner(theme, logo, name) {
  return page(
    2560,
    640,
    `<img class="abs" src="${logo}" style="left:275px;top:182px;width:276px;height:276px">
     <div class="abs text" style="left:628px;top:217px;font-size:130px;font-weight:700;letter-spacing:-3.3px;color:${theme.name}">${name}</div>
     <div class="abs text" style="left:632px;top:378px;font-size:38.4px;color:${theme.tagline}">${BANNER_TAGLINE}</div>
     ${chart(theme)}`,
  );
}

function social(logo, name) {
  return page(
    1200,
    630,
    `<div class="abs" style="inset:0;background:
        radial-gradient(circle at 248px 315px, rgba(160, 105, 250, 0.12), rgba(160, 105, 250, 0.1) 150px,
          rgba(160, 105, 250, 0.05) 230px, rgba(160, 105, 250, 0.02) 270px, rgba(160, 105, 250, 0) 320px),
        linear-gradient(180deg, #181726 0%, #11101a 50%, #0b0a11 100%)"></div>
     <img class="abs" src="${logo}" style="left:119px;top:186px;width:258px;height:258px">
     <div class="abs text" style="left:444px;top:232px;font-size:99px;font-weight:700;letter-spacing:-1.8px;color:#ffffff">${name}</div>
     <div class="abs text" style="left:448px;top:359px;font-size:30.6px;color:#c2c1d8">${SOCIAL_TAGLINE}</div>`,
  );
}

async function render(browser, html, { width, height, file, transparent }) {
  const tab = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 1 });
  await tab.setContent(html);
  await tab.evaluate(() => document.fonts.ready);
  await tab.waitForFunction(() => [...document.images].every((img) => img.complete));
  await tab.screenshot({ path: file, omitBackground: transparent });
  await tab.close();
  console.log(file);
}

const { values } = parseArgs({
  options: {
    out: { type: "string", default: "docs/intro" },
    name: { type: "string", default: "Backglance" },
  },
});

const svg = await readFile("src/assets/logo.svg");
const logo = `data:image/svg+xml;base64,${svg.toString("base64")}`;
await mkdir(values.out, { recursive: true });

const browser = await launchBrowser();
try {
  for (const theme of Object.values(THEMES)) {
    await render(browser, banner(theme, logo, values.name), {
      width: 2560,
      height: 640,
      file: path.join(values.out, theme.file),
      transparent: true,
    });
  }
  await render(browser, social(logo, values.name), {
    width: 1200,
    height: 630,
    file: path.join(values.out, "social-preview.png"),
    transparent: false,
  });
} finally {
  await browser.close();
}
