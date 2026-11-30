import type { ReactElement } from "react";
import { describe, expect, it, vi } from "vitest";
import { LegendEntry } from "./PeriodLegend";

vi.mock("../../state/categories", () => ({ useCategories: () => ({ categories: [] }) }));
vi.mock("../../state/superCategories", () => ({ useSuperCategories: () => ({ supers: [] }) }));

const CODE = { id: "code", name: "编程", color: "#8b46d2" };

type Entry = ReactElement<{ onMouseEnter?: () => void; onMouseLeave?: () => void }>;

// 测试环境没有 DOM，直接调用图例项上的鼠标事件
describe("LegendEntry", () => {
  it("鼠标移到图例项上，通知它的 id；移开时通知 null", () => {
    const onHighlight = vi.fn();
    const entry = LegendEntry({ item: CODE, onHighlight }) as Entry;
    entry.props.onMouseEnter?.();
    expect(onHighlight).toHaveBeenLastCalledWith("code");
    entry.props.onMouseLeave?.();
    expect(onHighlight).toHaveBeenLastCalledWith(null);
  });

  it("没有传 onHighlight 时，鼠标移上去什么都不做", () => {
    const entry = LegendEntry({ item: CODE }) as Entry;
    expect(entry.props.onMouseEnter).toBeUndefined();
  });
});
