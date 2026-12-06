// 页面里卡片和区块的标题是同一级：页面标题下面一级，比正文大一号。
// 以前各页各写各的（13px、14px、15px），扫一眼分不出哪个是标题、哪个是正文。
// 新加一种页面级的卡片或区块，把它的标题也加到下面这张表里。
import { describe, expect, it } from "vitest";
import SECTION_CSS from "../components/FormLayout/Section.module.css?raw";
import INSIGHT_CSS from "../components/InsightTiles/InsightTiles.module.css?raw";
import PERIOD_CARD_CSS from "../components/PeriodCard/PeriodCard.module.css?raw";
import TOKENS_CSS from "../styles/tokens.css?raw";
import DEVICES_CSS from "./Devices/DevicesPage.module.css?raw";
import HISTORY_CHART_CSS from "./History/HistoryChartCard.module.css?raw";
import HISTORY_CSS from "./History/HistoryPage.module.css?raw";
import MONTH_CSS from "./Month/MonthPage.module.css?raw";
import TODAY_CSS from "./Today/TodayPage.module.css?raw";
import WEEK_CSS from "./Week/WeekPage.module.css?raw";

/** 一个选择器第一次出现时，那段声明里某个属性的值；没有就是 undefined。 */
function value(css: string, selector: string, property: string): string | undefined {
  const text = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const start = text.indexOf(`\n${selector} {`);
  expect(start, selector).toBeGreaterThanOrEqual(0);
  const rule = text.slice(start, text.indexOf("}", start));
  return rule.match(new RegExp(`\\s${property}:\\s*([^;]+);`))?.[1].trim();
}

const TITLES: [string, string, string][] = [
  ["设置页的区块", SECTION_CSS, ".title"],
  ["图表卡片", PERIOD_CARD_CSS, ".cardTitle"],
  ["编辑统计卡片时的卡片库", INSIGHT_CSS, ".trayHead h2"],
  ["日统计的排行卡片", TODAY_CSS, ".cardTitle"],
  ["周统计的排行卡片", WEEK_CSS, ".cardTitle"],
  ["月统计的排行卡片", MONTH_CSS, ".cardTitle"],
  ["全部历史的卡片", HISTORY_CSS, ".cardTitle"],
  ["全部历史的图表卡片", HISTORY_CHART_CSS, ".title"],
  ["设备页的区块", DEVICES_CSS, ".sectionTitle"],
];

describe.each(TITLES)("%s的标题", (_, css, selector) => {
  it("用区块标题的字号", () => {
    expect(value(css, selector, "font-size")).toBe(
      "calc(var(--font-size-title) * var(--font-scale))",
    );
  });

  it("用区块标题的字重", () => {
    expect(value(css, selector, "font-weight")).toBe("var(--font-weight-title)");
  });
});

// 设备页的区块标题下面是卡片，卡片里的主文字低一级。设备卡片和云同步卡片长得一样（图标、主文字、说明），
// 所以设备名和连接状态一样大。以前设备名跟区块标题一样大，分不出哪个是「本机」、哪个是设备
it.each([
  ["设备名", ".deviceName"],
  ["云同步的连接状态", ".syncTitle"],
])("设备页卡片里的%s比区块标题小一号", (_, selector) => {
  expect(value(DEVICES_CSS, selector, "font-size")).toBe(
    "calc(var(--font-size-body-lg) * var(--font-scale))",
  );
  expect(value(DEVICES_CSS, selector, "font-weight")).toBe("var(--font-weight-600)");
});

// 留白扁平主题改的是字重变量，标题跟着变量走。在这里另写死字重，自定义主题改了变量也不生效
it("留白扁平主题不另写设备页标题和主文字的字重", () => {
  expect(DEVICES_CSS).not.toMatch(
    /:global\(\[data-layout="flat"\]\) \.(sectionTitle|syncTitle|deviceName) \{[^}]*font-weight/,
  );
});

/** tokens.css 里一个变量第一次出现时的值，也就是所有主题共用的那一份。 */
function token(name: string): string | undefined {
  return TOKENS_CSS.match(new RegExp(`${name}:\\s*([^;]+);`))?.[1].trim();
}

// 标题只靠字号分级，字重都一样。以前 18px 的大标题是 600，比它下面 15px 的区块标题（650）还细
it("页面标题、大标题和区块标题一样粗", () => {
  expect(token("--font-weight-display")).toBe(token("--font-weight-title"));
  expect(token("--font-weight-headline")).toBe(token("--font-weight-title"));
});

// 标题右边的时间：西班牙语的标题长，以前会把「44 h 21 min」「19/12 sáb」挤成两行。标题可以折行，时间不行
it.each([
  ["日统计", TODAY_CSS],
  ["周统计", WEEK_CSS],
  ["月统计", MONTH_CSS],
  ["全部历史", HISTORY_CSS],
])("%s卡片标题旁的总时长不折行", (_, css) => {
  expect(value(css, ".cardTotal", "white-space")).toBe("nowrap");
});

it.each([
  ["日统计", TODAY_CSS],
  ["周统计", WEEK_CSS],
  ["月统计", MONTH_CSS],
])("%s卡片标题旁选中的时段不折行", (_, css) => {
  expect(value(css, ".selectionLabel", "white-space")).toBe("nowrap");
});
