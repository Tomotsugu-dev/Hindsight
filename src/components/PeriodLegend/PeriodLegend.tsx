import { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { useCategories } from "../../state/categories";
import type { BarLevel } from "../../state/statsView";
import { useSuperCategories } from "../../state/superCategories";
import { legendItems, type LegendItem } from "../../lib/segments";
import styles from "./PeriodLegend.module.css";

interface PeriodLegendProps {
  /** 工作时段图例条的文案；不传则不渲染那条（Today 才用，Week/Month 不用） */
  workHoursLabel?: string;
  /** The level the bars are colored by. */
  level?: BarLevel;
  /** Shows the super category / category switch at the start of the legend. */
  onLevelChange?: (level: BarLevel) => void;
  /** Gets the id of the entry under the mouse, and null when the mouse leaves it. It must not
   *  change between renders, such as a state setter: the legend calls it with null when it
   *  goes away. */
  onHighlight?: (id: string | null) => void;
}

const LEVELS: BarLevel[] = ["supers", "cats"];

/** 卡片底部图例：分类色块 + 名字 (+ 可选工作时段条带)。
 *  抽自 Today/Week/Month 三页内嵌的 Legend 函数。 */
export function PeriodLegend({
  workHoursLabel,
  level = "cats",
  onLevelChange,
  onHighlight,
}: PeriodLegendProps) {
  const { t } = useTranslation();
  const { categories } = useCategories();
  const { supers } = useSuperCategories();
  const items = legendItems(level, categories, supers, t("categories.super.orphanLabel"));
  // The legend goes away with the bar view, and the mouse never leaves the entry it was on.
  // Without this, the bars would still be faded when they come back.
  useEffect(() => () => onHighlight?.(null), [onHighlight]);
  return (
    <div className={styles.legend}>
      {onLevelChange ? (
        <div
          className={styles.level}
          role="group"
          aria-label={t("components.periodLegend.levelAria")}
        >
          {LEVELS.map((l) => (
            <button
              key={l}
              type="button"
              className={styles.levelBtn}
              data-active={level === l || undefined}
              aria-pressed={level === l}
              onClick={() => onLevelChange(l)}
            >
              {t(`components.periodLegend.${l}`)}
            </button>
          ))}
        </div>
      ) : null}
      {/* The entries wrap on their own, so a second line starts under the first entry and not
          under the switch */}
      <div className={styles.entries}>
        {items.map((item) => (
          <LegendEntry key={item.id} item={item} onHighlight={onHighlight} />
        ))}
        {workHoursLabel ? (
          <span className={styles.legendItem}>
            <span className={styles.legendBand} aria-hidden />
            <span className={styles.legendName}>{workHoursLabel}</span>
          </span>
        ) : null}
      </div>
    </div>
  );
}

/** One category or super category in the legend: a color dot and its name. */
export function LegendEntry({
  item,
  onHighlight,
}: {
  item: LegendItem;
  onHighlight?: (id: string | null) => void;
}) {
  return (
    // The highlight only helps a mouse user see where this category is in the bars. It adds no
    // information and no action, so the entry stays a plain element.
    // eslint-disable-next-line jsx-a11y/no-static-element-interactions
    <span
      className={styles.legendItem}
      onMouseEnter={onHighlight ? () => onHighlight(item.id) : undefined}
      onMouseLeave={onHighlight ? () => onHighlight(null) : undefined}
    >
      <span className={styles.legendDot} style={{ background: item.color }} aria-hidden />
      <span className={styles.legendName}>{item.name}</span>
    </span>
  );
}
