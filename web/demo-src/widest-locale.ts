// 「最宽语言」：把六种语言合成一份，每条文字取显示时最宽的那个版本。界面检查用它跑一遍，
// 就能看到六种语言里最挤的情况（scripts/tests/layout.test.mjs）。

/** 一份语言文件：键对应文字，或者下一层。 */
export type Messages = { [key: string]: string | Messages };

// 显示时占两个字母宽的字符：中日韩文字、假名、韩文、全角符号
const WIDE =
  /[\u1100-\u115F\u2E80-\uA4CF\uAC00-\uD7A3\uF900-\uFAFF\uFE30-\uFE4F\uFF00-\uFF60\uFFE0-\uFFE6]/u;

/** 估算一段文字显示时有多宽，单位是一个字母；宽字符算两个。 */
export function textWidth(text: string): number {
  let width = 0;
  for (const ch of text) width += WIDE.test(ch) ? 2 : 1;
  return width;
}

/** 把几种语言合成一份：每个键取最宽的文字，只有部分语言有的键也留下。 */
export function widestLocale(locales: Messages[]): Messages {
  const merged: Messages = {};
  for (const locale of locales) {
    for (const [key, value] of Object.entries(locale)) {
      const current = merged[key];
      if (typeof value === "string") {
        if (typeof current !== "string" || textWidth(value) > textWidth(current)) {
          merged[key] = value;
        }
      } else {
        merged[key] = widestLocale(typeof current === "object" ? [current, value] : [value]);
      }
    }
  }
  return merged;
}
