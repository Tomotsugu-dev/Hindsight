// 段 chip 颜色解析的单一来源。
//
// 历史 bug：AISettings 的 SegmentList 里"未配置颜色"会回退到按时段中点
// 自动 HSL 渐变（早亮晚暗），而 AISummary 的 DailyTab
// 写了 fallback = 固定 #cbd5e1 浅灰。同一个 seg 在两个页面颜色不同。
// 抽成共用工具，两处都调它，保证设置和总结视觉一致。
import { contrastRatio, relativeLuminance } from "../lib/iconContrast";

type HSL = { h: number; s: number; l: number };

/** sRGB channels, 0 to 255. */
type Rgb = [number, number, number];

/** Dark text on a segment. The other choice is white. */
export const SEGMENT_DARK_TEXT = "#1d1c25";

const COLOR_STOPS: Array<{ hour: number; hsl: HSL }> = [
  { hour: 0, hsl: { h: 228, s: 50, l: 70 } },
  { hour: 5, hsl: { h: 258, s: 55, l: 76 } },
  { hour: 7.5, hsl: { h: 28, s: 78, l: 86 } },
  { hour: 10.5, hsl: { h: 45, s: 75, l: 82 } },
  { hour: 14, hsl: { h: 22, s: 65, l: 80 } },
  { hour: 17, hsl: { h: 345, s: 62, l: 82 } },
  { hour: 20, hsl: { h: 275, s: 45, l: 76 } },
  { hour: 23, hsl: { h: 228, s: 50, l: 68 } },
  { hour: 24, hsl: { h: 228, s: 50, l: 70 } },
];

function lerpHue(a: number, b: number, t: number): number {
  const diff = ((b - a + 540) % 360) - 180;
  return (a + diff * t + 360) % 360;
}

function hourColor(h: number): HSL {
  const clamped = Math.max(0, Math.min(24, h));
  for (let i = 0; i < COLOR_STOPS.length - 1; i++) {
    const a = COLOR_STOPS[i];
    const b = COLOR_STOPS[i + 1];
    if (clamped >= a.hour && clamped <= b.hour) {
      const t = (clamped - a.hour) / (b.hour - a.hour);
      return {
        h: lerpHue(a.hsl.h, b.hsl.h, t),
        s: a.hsl.s + (b.hsl.s - a.hsl.s) * t,
        l: a.hsl.l + (b.hsl.l - a.hsl.l) * t,
      };
    }
  }
  return COLOR_STOPS[0].hsl;
}

function hslStr({ h, s, l }: HSL): string {
  return `hsl(${h.toFixed(0)}, ${s.toFixed(0)}%, ${l.toFixed(0)}%)`;
}

/** The channels of a segment color: `#rrggbb`, or `hsl(h, s%, l%)` as hslStr writes it. Null for anything else. */
export function segmentRgb(color: string): Rgb | null {
  const hex = /^#([0-9a-f]{6})$/i.exec(color);
  if (hex) {
    const n = parseInt(hex[1], 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  const hsl = /^hsl\((\d+), (\d+)%, (\d+)%\)$/.exec(color);
  if (!hsl) return null;
  const [h, s, l] = [Number(hsl[1]), Number(hsl[2]) / 100, Number(hsl[3]) / 100];
  const a = s * Math.min(l, 1 - l);
  const channel = (n: number) => {
    const k = (n + h / 30) % 12;
    return Math.round((l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1))) * 255);
  };
  return [channel(0), channel(8), channel(4)];
}

const DARK_TEXT_LUMINANCE = relativeLuminance(...(segmentRgb(SEGMENT_DARK_TEXT) as Rgb));

/** Whether dark text has more contrast on the color than white text. Colors it cannot read count as light. */
export function isLightColor(color: string): boolean {
  const rgb = segmentRgb(color);
  if (!rgb) return true;
  const bg = relativeLuminance(...rgb);
  return contrastRatio(DARK_TEXT_LUMINANCE, bg) >= contrastRatio(1, bg);
}

interface SegmentColorInput {
  startHour: number;
  endHour: number;
  color: string;
}

/**
 * Resolves the background of a segment chip: the color the user set, or else a color from the
 * time of day at the middle of the segment.
 *
 * `isLight` is true when the chip text should be SEGMENT_DARK_TEXT rather than white.
 */
export function resolveSegmentChip(seg: SegmentColorInput): {
  background: string;
  isLight: boolean;
} {
  const hasCustom = seg.color && seg.color.trim().length > 0;
  const background = hasCustom ? seg.color : hslStr(hourColor((seg.startHour + seg.endHour) / 2));
  return { background, isLight: isLightColor(background) };
}

/**
 * 段标识**色点**用色——AI 总结页的"色点 + 中性文字"标签（文字不再压在色块上）。
 * 与 chip 背景同源；自动渐变色是给大块底色调的粉彩（l 70–86），8px 小点在浅底上
 * 会看不清，压暗到 l=58、饱和度略提。用户配过的 hex 原样用（那是明确意图）。
 */
export function resolveSegmentDotColor(seg: SegmentColorInput): string {
  const hasCustom = seg.color && seg.color.trim().length > 0;
  if (hasCustom) return seg.color;
  const mid = (seg.startHour + seg.endHour) / 2;
  const { h, s } = hourColor(mid);
  return `hsl(${h.toFixed(0)}, ${Math.min(85, s + 10).toFixed(0)}%, 58%)`;
}
