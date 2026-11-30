import { useCallback } from "react";
import { useTranslation } from "react-i18next";
import type { CategoryTime } from "../api/hindsight";
import { UNGROUPED_COLOR, partTitle, segmentsBySuper } from "../lib/segments";
import { useCategories } from "../state/categories";
import type { BarLevel } from "../state/statsView";
import { useSuperCategories } from "../state/superCategories";

/** One colored part of a bar, ready to draw. */
export interface BarPart {
  id: string;
  /** Empty when the category cannot be found. */
  name: string;
  color: string;
  secs: number;
  /** The tooltip: the name and the time, such as "Coding · 1h 12m". */
  title: string;
}

/** Color of a part whose category cannot be found, for example right after it was deleted. */
const MISSING_COLOR = "var(--cat-fallback, #9ca3af)";

/** Returns a function that turns the segments of one bar into the parts to draw.
 *
 * By category, the parts are the segments in the order given. By super category, they are
 * merged as {@link segmentsBySuper} describes. Either way the parts keep all the seconds, so the
 * bar has the same height at both levels. */
export function useBarParts(level: BarLevel): (segments: CategoryTime[]) => BarPart[] {
  const { t } = useTranslation();
  const { categories, getCategory } = useCategories();
  const { supers } = useSuperCategories();

  return useCallback(
    (segments) => {
      const duration = (secs: number) => {
        const min = Math.round(secs / 60);
        const h = Math.floor(min / 60);
        const m = min % 60;
        if (h === 0) return t("common.duration.tickMinutes", { count: m });
        if (m === 0) return t("common.duration.tickHours", { count: h });
        return t("common.duration.hoursAndMinutesShort", { hours: h, minutes: m });
      };
      if (level === "cats") {
        return segments.map((seg) => {
          const cat = getCategory(seg.categoryId);
          const name = cat?.name ?? "";
          return {
            id: seg.categoryId,
            name,
            color: cat?.color ?? MISSING_COLOR,
            secs: seg.secs,
            title: partTitle(name, duration(seg.secs)),
          };
        });
      }
      const superById = new Map(supers.map((s) => [s.id, s]));
      return segmentsBySuper(segments, categories, supers).map((part) => {
        const sup = superById.get(part.id);
        const name = sup?.name ?? t("categories.super.orphanLabel");
        return {
          id: part.id,
          name,
          color: sup?.color ?? UNGROUPED_COLOR,
          secs: part.secs,
          title: partTitle(name, duration(part.secs)),
        };
      });
    },
    [level, categories, getCategory, supers, t],
  );
}
