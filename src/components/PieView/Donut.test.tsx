import { renderToStaticMarkup } from "react-dom/server";
import { Code, Gamepad2, Globe } from "lucide-react";
import { describe, expect, it } from "vitest";
import { Donut, type DonutSegment } from "./Donut";

const GREEN = "#34d399";
const VIOLET = "#8b5cf6";

function render(segments: DonutSegment[], size?: number) {
  return renderToStaticMarkup(<Donut segments={segments} size={size} thickness={20} />);
}

describe("Donut icons", () => {
  it("draws each segment's icon when the segment is long enough", () => {
    const html = render([
      { id: "a", color: GREEN, value: 50, icon: Code },
      { id: "b", color: VIOLET, value: 50, icon: Globe },
    ]);
    expect(html).toContain("lucide-code");
    expect(html).toContain("lucide-globe");
  });

  it("leaves the icon off a segment too short to hold it", () => {
    const html = render([
      { id: "a", color: GREEN, value: 98, icon: Code },
      { id: "b", color: VIOLET, value: 2, icon: Globe },
    ]);
    expect(html).toContain("lucide-code");
    expect(html).not.toContain("lucide-globe");
  });

  it("fits icons on shorter segments when the donut is larger", () => {
    // 4% 的段：180px 的环放不下，400px 的环放得下。全屏时环如果变大，图标跟着变多
    const segments: DonutSegment[] = [
      { id: "a", color: GREEN, value: 96, icon: Code },
      { id: "b", color: VIOLET, value: 4, icon: Gamepad2 },
    ];
    expect(render(segments, 180)).not.toContain("lucide-gamepad");
    expect(render(segments, 400)).toContain("lucide-gamepad");
  });

  it("draws every icon in white, whatever the segment's color", () => {
    // 跟同心环一样统一白色，浅色段也不换
    const html = render([
      { id: "a", color: GREEN, value: 50, icon: Code },
      { id: "b", color: VIOLET, value: 50, icon: Globe },
    ]);
    const svgOf = (name: string) => html.match(new RegExp(`<svg[^>]*lucide-${name}[^>]*>`))![0];
    expect(svgOf("code")).toContain('stroke="#fff"');
    expect(svgOf("globe")).toContain('stroke="#fff"');
  });

  it("draws no icon for a segment without one", () => {
    const html = render([
      { id: "a", color: GREEN, value: 50 },
      { id: "b", color: VIOLET, value: 50 },
    ]);
    expect(html).not.toContain("lucide");
  });
});
