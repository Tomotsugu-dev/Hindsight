import { useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { useTranslation } from "react-i18next";
import { DevicePicker } from "../../components/DevicePicker/DevicePicker";
import { ExportUsageButton } from "../../components/ExportUsageButton/ExportUsageButton";
import { ScrollBox } from "../../components/ScrollBox/ScrollBox";
import { PeriodCard } from "../../components/PeriodCard/PeriodCard";
import { PeriodLegend } from "../../components/PeriodLegend/PeriodLegend";
import { EmptyHint } from "../../components/EmptyHint/EmptyHint";
import { InsightTiles } from "../../components/InsightTiles/InsightTiles";
import { useWeekCache } from "../../hooks/useWeekCache";
import { useSelectedDayApps } from "../../hooks/useSelectedDayApps";
import { useClickOutsideBars } from "../../hooks/useClickOutsideBars";
import { useDeviceFilter } from "../../state/deviceFilter";
import { usePeriodNavigation } from "../../hooks/usePeriodNavigation";
import { usePeriodRankings } from "../../hooks/usePeriodRankings";
import { useAppFocus } from "../../hooks/useAppFocus";
import { insightFocusOf } from "../../hooks/useInsightData";
import {
  useSuperCategoryBreakdown,
  catMinutesFromSegments,
  completedDaysOf,
} from "../../hooks/useSuperCategoryBreakdown";
import { useDurationFormatter } from "../../utils/duration";
import { withViewTransition } from "../../utils/viewTransition";
import { WeeklyBarChart } from "./WeeklyBarChart";
import { RankedList } from "../../components/RankedList/RankedList";
import {
  AppDetailDrawer,
  type AppDetailTarget,
} from "../../components/AppDetailDrawer/AppDetailDrawer";
import { ViewToggle } from "../../components/ViewToggle/ViewToggle";
import { PieView } from "../../components/PieView/PieView";
import { PageTitle } from "../../components/PageTitle/PageTitle";
import {
  getBarLevel,
  getPieDepth,
  getStatsView,
  setBarLevel,
  setPieDepth,
  setStatsView,
  subscribeStatsView,
  type PieDepth,
} from "../../state/statsView";
import type { DaySummary } from "../../api/hindsight";
import { appsInCategories } from "../../utils/appCategoryTime";
import styles from "./WeekPage.module.css";

/** 把 days[i].date 折算成相对今天的 dayOffset（0=今天，-1=昨天）。
 *  用 startOfDay 做差，避免时区/夏令时错位一格。 */
function dayOffsetForDate(date: Date): number {
  const a = new Date(date);
  a.setHours(0, 0, 0, 0);
  const b = new Date();
  b.setHours(0, 0, 0, 0);
  return Math.round((a.getTime() - b.getTime()) / 86400000);
}

export default function WeekPage() {
  const { t } = useTranslation();
  const { selectedDeviceId } = useDeviceFilter();
  const { offset, delta, transitioning, canGoForward, frameRef, commit, jumpToCurrent } =
    usePeriodNavigation();
  const { get: getWeek } = useWeekCache(offset, selectedDeviceId);
  const fmtHM = useDurationFormatter();

  const { days, apps } = useMemo(() => getWeek(offset), [getWeek, offset]);

  /** 「时段 / 占比」segmented + drill state（跟 TodayPage 同款，见那边注释；
   *  切周不清 drill——钉着大类翻上/下周对比才是动线）。
   *  view 本页独立记忆并持久化（state/statsView.ts，scope="week"）。 */
  const view = useSyncExternalStore(subscribeStatsView, () => getStatsView("week"));
  const [drillId, setDrillId] = useState<string | null>(null);
  /** 占比视图里选中的小类（跟 TodayPage 同款） */
  const [catId, setCatId] = useState<string | null>(null);
  /** 占比视图显示哪一层（跟 TodayPage 同款） */
  const pieDepth = useSyncExternalStore(subscribeStatsView, () => getPieDepth("week"));
  /** Whether the bar chart is colored by category or by super category (same as TodayPage). */
  const barLevel = useSyncExternalStore(subscribeStatsView, () => getBarLevel("week"));
  const changePieDepth = (d: PieDepth) => {
    setPieDepth("week", d);
    if (d === "supers") setCatId(null);
  };
  useEffect(() => {
    setDrillId(null);
    setCatId(null);
  }, [selectedDeviceId, view]);

  // 周日期范围文案
  const fmtRange = (list: DaySummary[]): string => {
    if (list.length === 0) return "";
    const first = list[0].date;
    const last = list[list.length - 1].date;
    const sameMonth = first.getMonth() === last.getMonth();
    if (sameMonth) {
      return t("week.rangeSameMonth", {
        month: first.getMonth() + 1,
        startDay: first.getDate(),
        endDay: last.getDate(),
      });
    }
    return t("week.rangeCrossMonth", {
      startMonth: first.getMonth() + 1,
      startDay: first.getDate(),
      endMonth: last.getMonth() + 1,
      endDay: last.getDate(),
    });
  };

  // 周切换 pill 的本地化文案
  const weekLabel = (off: number): string => {
    if (off === 0) return t("week.weekNav.thisWeek");
    if (off === -1) return t("week.weekNav.lastWeek");
    if (off < -1) return t("week.weekNav.weeksAgo", { count: -off });
    return t("week.weekNav.weeksLater", { count: off });
  };

  const totalMinutes = useMemo(
    () =>
      Math.round(days.reduce((sum, d) => sum + d.segments.reduce((s, x) => s + x.secs, 0), 0) / 60),
    [days],
  );

  // 「日均」统一口径:已完成自然天的总时长 ÷ 已完成天数(今天从分子分母一起
  // 排除——半天的数据配一天的分母是失真源;过去周期天然 = 全部 7 天)。
  // 周一(一个完整天都没有)→ undefined:顶部 meta 显示 —,日均 tile 整块隐藏。
  const completedDays = useMemo(() => completedDaysOf(days), [days]);
  const completedMinutes = useMemo(
    () =>
      Math.round(
        completedDays.reduce((sum, d) => sum + d.segments.reduce((s, x) => s + x.secs, 0), 0) / 60,
      ),
    [completedDays],
  );
  const avgPerCompletedDay =
    completedDays.length > 0 ? Math.round(completedMinutes / completedDays.length) : undefined;

  // 点某天 → 该 day index 高亮，其它淡化；toggle
  const [selectedIndex, setSelectedIndex] = useState<number | null>(null);
  // 点应用 → 详情抽屉；切周 / 切设备时关掉
  const [selectedApp, setSelectedApp] = useState<AppDetailTarget | null>(null);
  // 鼠标停在哪个应用上（占比视图下圆环和统计卡片突出它）
  const [hoverAppId, setHoverAppId] = useState<string | null>(null);
  // The legend entry under the mouse: the bars fade every other category
  const [legendHighlight, setLegendHighlight] = useState<string | null>(null);
  useEffect(() => {
    setSelectedIndex(null);
    setSelectedApp(null);
    setHoverAppId(null);
  }, [offset, selectedDeviceId]);
  const handleDayClick = (i: number) => setSelectedIndex((prev) => (prev === i ? null : i));
  useClickOutsideBars(selectedIndex !== null, () => setSelectedIndex(null));

  const selectedDay = selectedIndex !== null ? days[selectedIndex] : null;
  const selectedDayOffset = selectedDay ? dayOffsetForDate(selectedDay.date) : null;
  const dayApps = useSelectedDayApps(selectedDayOffset, selectedDeviceId);

  const segmentsForRanks = useMemo(
    () => (selectedIndex === null || !days[selectedIndex] ? days : [days[selectedIndex]]),
    [days, selectedIndex],
  );
  // 跟 segmentsForRanks 同 scope 的总时长：选中某天时就是该天总和，否则全周。
  // 卡片右上角"总时长"用这个值才跟下方 apps 列表对齐。
  const scopedMinutes = useMemo(
    () =>
      Math.round(
        segmentsForRanks.reduce((sum, d) => sum + d.segments.reduce((s, x) => s + x.secs, 0), 0) /
          60,
      ),
    [segmentsForRanks],
  );
  const appsForRanks = useMemo(
    () => (selectedIndex === null ? apps : (dayApps.apps ?? apps)),
    [selectedIndex, apps, dayApps.apps],
  );
  // The switch is only in the bar chart's legend, so the share view keeps ranking by category.
  const rankLevel = view === "bars" ? barLevel : "cats";
  const { categoryRanks, appRanks } = usePeriodRankings(segmentsForRanks, appsForRanks, rankLevel);

  // —— 占比视图三 slide 的 super-category 聚合 ——
  const prevDaysData = useMemo(() => getWeek(offset - 1).days, [getWeek, offset]);
  const nextDaysData = useMemo(() => getWeek(offset + 1).days, [getWeek, offset]);
  const prevCatMinutes = useMemo(() => catMinutesFromSegments(prevDaysData), [prevDaysData]);
  const currCatMinutes = useMemo(() => catMinutesFromSegments(days), [days]);
  const nextCatMinutes = useMemo(() => catMinutesFromSegments(nextDaysData), [nextDaysData]);
  const prevBreakdown = useSuperCategoryBreakdown(prevCatMinutes);
  const currBreakdown = useSuperCategoryBreakdown(currCatMinutes);
  const nextBreakdown = useSuperCategoryBreakdown(nextCatMinutes);

  const selectionLabel =
    selectedDay !== null
      ? t("week.selection.label", {
          month: selectedDay.date.getMonth() + 1,
          day: selectedDay.date.getDate(),
        })
      : null;

  // drill 状态下：底部两卡片同步缩进到该大类范围（详见 TodayPage 同名块注释）
  const drilledSlice =
    drillId !== null ? (currBreakdown.slices.find((s) => s.id === drillId) ?? null) : null;
  const childCatIds = useMemo(
    () => (drilledSlice ? new Set(drilledSlice.cats.map((c) => c.id)) : null),
    [drilledSlice],
  );
  const pickedCat =
    catId !== null
      ? (currBreakdown.slices.flatMap((s) => s.cats).find((c) => c.id === catId) ?? null)
      : null;
  const displayedAppRanks = useMemo(
    () =>
      pickedCat
        ? appsInCategories(appRanks, new Set([pickedCat.id]))
        : childCatIds
          ? appsInCategories(appRanks, childCatIds)
          : appRanks,
    [appRanks, childCatIds, pickedCat],
  );
  const displayedCategoryRanks = useMemo(
    () => (childCatIds ? categoryRanks.filter((r) => childCatIds.has(r.id)) : categoryRanks),
    [categoryRanks, childCatIds],
  );
  const appsTitle =
    pickedCat || drilledSlice ? t("today.pie.drill.appsTitle") : t("week.ranks.topApps");
  const categoriesTitle = drilledSlice
    ? t("today.pie.drill.categoriesTitle")
    : rankLevel === "supers"
      ? t("week.ranks.topSupers")
      : t("week.ranks.topCategories");

  // 鼠标停在某个应用上：圆环展开它，统计卡片只算它；否则按选中的小类、点进的大类缩小
  const appFocus = useAppFocus({ hoverId: hoverAppId, enabled: view === "pie", apps });
  const insightFocus = insightFocusOf(
    appFocus.app,
    pickedCat?.id ?? null,
    drilledSlice?.id ?? null,
  );

  return (
    <div className={styles.page}>
      <header className={styles.header}>
        <PageTitle className={styles.title}>{t("week.title")}</PageTitle>
        <p className={styles.meta}>
          {t("week.meta", {
            range: fmtRange(days),
            avg: avgPerCompletedDay != null ? fmtHM(avgPerCompletedDay) : "—",
          })}
        </p>
      </header>

      <PeriodCard
        title={view === "bars" ? t("week.chart.title") : t("today.pie.weekCardTitle")}
        headLeftExtras={
          <ViewToggle
            view={view}
            bar="day"
            onChange={(v) => withViewTransition(() => setStatsView("week", v))}
          />
        }
        pillLabel={weekLabel(offset)}
        pillTooltip={t("week.weekNav.backToThisWeek")}
        prevAriaLabel={t("week.weekNav.prev")}
        nextAriaLabel={t("week.weekNav.next")}
        offset={offset}
        transitioning={transitioning}
        delta={delta}
        frameRef={frameRef}
        canGoForward={canGoForward}
        onPrev={() => commit(-1)}
        onNext={() => commit(1)}
        onJumpToCurrent={jumpToCurrent}
        rightExtras={
          <>
            <ExportUsageButton defaultQuick="week" />
            <DevicePicker />
          </>
        }
        footer={
          view === "bars" ? (
            <PeriodLegend
              level={barLevel}
              onLevelChange={(l) => setBarLevel("week", l)}
              onHighlight={setLegendHighlight}
            />
          ) : null
        }
        slides={
          view === "bars"
            ? [
                <WeeklyBarChart key="prev" days={getWeek(offset - 1).days} level={barLevel} />,
                <WeeklyBarChart
                  key="current"
                  days={days}
                  selectedIndex={selectedIndex}
                  onIndexClick={handleDayClick}
                  level={barLevel}
                  highlightedId={legendHighlight}
                />,
                <WeeklyBarChart key="next" days={getWeek(offset + 1).days} level={barLevel} />,
              ]
            : [
                <PieView
                  key={`pie-prev-${offset - 1}`}
                  slices={prevBreakdown.slices}
                  total={prevBreakdown.total}
                  interactive={false}
                  depth={pieDepth}
                />,
                // 当前 slide 始终是 PieView；点击 toggle drillId（详见 TodayPage 同名块）
                <PieView
                  key={`pie-curr-${offset}`}
                  slices={currBreakdown.slices}
                  total={currBreakdown.total}
                  // drill 跨周期保留后 drillId 可能在当前周期没有对应切片（ghost）——
                  // 直接传会让 PieView 把所有行/圆环置灰且无高亮。解析得到才 pin。
                  pinnedId={drilledSlice ? drillId : null}
                  onDrill={(id) => {
                    setDrillId((prev) => (prev === id ? null : id));
                    setCatId(null);
                  }}
                  focusApp={appFocus.focusApp}
                  pickedCatId={pickedCat?.id ?? null}
                  onCatPick={(id) => setCatId((prev) => (prev === id ? null : id))}
                  depth={pieDepth}
                  onDepthChange={changePieDepth}
                />,
                <PieView
                  key={`pie-next-${offset + 1}`}
                  slices={nextBreakdown.slices}
                  total={nextBreakdown.total}
                  interactive={false}
                  depth={pieDepth}
                />,
              ]
        }
      />

      {/* 仅占比视图显示：tile 是饼图的数字摘要（drill 联动 / 主力 / 构成） */}
      {view === "pie" && (
        <InsightTiles
          scope="week"
          offset={offset}
          focus={insightFocus}
          accent={appFocus.color ?? drilledSlice?.color}
        />
      )}

      <div className={styles.ranks}>
        <section className={styles.card} data-part="card" data-keeps-bar-selection>
          <header className={styles.cardHead}>
            <h2 className={styles.cardTitle}>{appsTitle}</h2>
            <div className={styles.cardHeadRight}>
              {selectionLabel && <span className={styles.selectionLabel}>{selectionLabel}</span>}
              {/* 总活动时间（跟 TodayPage 同款语义）：
                  选中某天 → 该天总时长；否则选中小类 → 小类小计；否则 drill → 大类小计；否则全周。 */}
              <span className={styles.cardTotal}>
                {fmtHM(
                  selectedIndex !== null
                    ? scopedMinutes
                    : pickedCat
                      ? pickedCat.minutes
                      : drilledSlice
                        ? drilledSlice.minutes
                        : totalMinutes,
                )}
              </span>
            </div>
          </header>
          {displayedAppRanks.length > 0 ? (
            <ScrollBox maxHeight={280}>
              <RankedList
                items={displayedAppRanks}
                onItemHover={view === "pie" ? (item) => setHoverAppId(item?.id ?? null) : undefined}
                onItemClick={(item) =>
                  setSelectedApp({
                    name: item.name,
                    groupId: item.id,
                    iconProcess: item.iconProcess ?? item.id,
                    categoryLabel: item.subtitle,
                    color: item.color,
                    minutes: item.minutes,
                  })
                }
              />
            </ScrollBox>
          ) : (
            <EmptyHint />
          )}
        </section>

        <section className={styles.card} data-part="card" data-keeps-bar-selection>
          <header className={styles.cardHead}>
            <h2 className={styles.cardTitle}>{categoriesTitle}</h2>
            {selectionLabel && <span className={styles.selectionLabel}>{selectionLabel}</span>}
          </header>
          {displayedCategoryRanks.length > 0 ? (
            <ScrollBox maxHeight={280}>
              <RankedList items={displayedCategoryRanks} />
            </ScrollBox>
          ) : (
            <EmptyHint />
          )}
        </section>
      </div>

      {/* 选中了某一天就按那天看详情:上面的排行已经切成当天数据了,
          详情再给整周会对不上号(点周五的浏览器,看到的却是全周) */}
      <AppDetailDrawer
        app={selectedApp}
        scope={selectedDayOffset !== null ? "day" : "week"}
        offset={selectedDayOffset ?? offset}
        deviceId={selectedDeviceId}
        onClose={() => setSelectedApp(null)}
      />
    </div>
  );
}
