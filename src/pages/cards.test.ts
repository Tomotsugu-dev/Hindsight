// 页面上的卡片：鼠标或键盘焦点在哪张卡片里，那张卡片的边框就变清楚，扫一眼知道自己在哪。
// 以前边框一直是很浅的 1px，鼠标移进去也没有变化。
// 新加一种页面级的卡片，把它也加到下面这张表里。
import { describe, expect, it } from "vitest";
import SECTION_CSS from "../components/FormLayout/Section.module.css?raw";
import PERIOD_CARD_CSS from "../components/PeriodCard/PeriodCard.module.css?raw";
import CARD_STATES_CSS from "../styles/cardStates.module.css?raw";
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

const CARDS: [string, string, string][] = [
  ["图表卡片", PERIOD_CARD_CSS, ".card"],
  ["日统计的排行卡片", TODAY_CSS, ".card"],
  ["周统计的排行卡片", WEEK_CSS, ".card"],
  ["月统计的排行卡片", MONTH_CSS, ".card"],
  ["全部历史的卡片", HISTORY_CSS, ".card"],
  ["全部历史的图表卡片", HISTORY_CHART_CSS, ".card"],
  ["云同步卡片", DEVICES_CSS, ".syncCard"],
  ["设备卡片", DEVICES_CSS, ".deviceRow"],
  ["设置页的区块", SECTION_CSS, ".card"],
];

// 边框怎么变只在 cardStates.module.css 里写一次，各处卡片用 composes 引用
it.each(CARDS)("%s的边框会跟着鼠标和键盘变", (_, css, selector) => {
  expect(value(css, selector, "composes")).toBe('states from "../../styles/cardStates.module.css"');
});

describe("卡片边框", () => {
  it("鼠标在卡片里时用 --card-border-hover", () => {
    expect(value(CARD_STATES_CSS, ".states:hover", "border-color")).toBe(
      "var(--card-border-hover)",
    );
  });

  // 只认键盘焦点：用鼠标点一下按钮不算，不然点完以后边框一直亮着
  it("键盘焦点在卡片里时用 --card-border-focus", () => {
    expect(value(CARD_STATES_CSS, ".states:has(:focus-visible)", "border-color")).toBe(
      "var(--card-border-focus)",
    );
  });

  it("两种边框颜色都是主题能改的变量", () => {
    expect(TOKENS_CSS).toMatch(/:root \{[^}]*--card-border-hover:/);
    expect(TOKENS_CSS).toMatch(/:root \{[^}]*--card-border-focus:/);
  });
});

// 排行卡片右上角的总时长和卡片标题一样大、一样粗：标题是这张卡片的名字，总时长只是下面列表的汇总，
// 不能比标题大
it.each([
  ["日统计", TODAY_CSS],
  ["周统计", WEEK_CSS],
  ["月统计", MONTH_CSS],
  ["全部历史", HISTORY_CSS],
])("%s卡片的总时长和标题一样大", (_, css) => {
  for (const property of ["font-size", "font-weight"]) {
    expect(value(css, ".cardTotal", property)).toBe(value(css, ".cardTitle", property));
  }
});
