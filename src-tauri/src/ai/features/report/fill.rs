//! Fills missing daily summaries for a week before generating its weekly report.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use chrono::NaiveDate;

use crate::ai::engine::EngineSupervisor;
use crate::ai::features::report::daily::{DaySummaryRunner, DAILY_SOURCE};
use crate::ai::features::report::progress::{ProgressSink, SummaryProgress};
use crate::ai::features::report::weekly::{precheck_week, WEEKLY_SOURCE};
use crate::ai::policy::{ProfileChoice, Report};
use crate::error::{Error, Result};
use crate::repo::reports::DeviceFilter;
use crate::storage::DbPool;

/// Generates missing daily summaries for past days in the week starting at `week_start`.
///
/// Only days strictly before `today` that have activity and no existing daily summary are
/// filled. Each day runs with the automatic daily profile across all devices and skips
/// already-succeeded segments. Emits a weekly `filling_daily` progress event before starting
/// each day. Per-segment failures stay recorded on that day and do not stop subsequent days.
///
/// # Errors
///
/// Returns [`Error::SummaryCancelled`] if `cancel` is set, or propagates any error that prevents
/// a day's run from starting (for example, an unavailable model).
pub(super) async fn fill_missing_dailies<S: ProgressSink + Clone>(
    pool: &DbPool,
    supervisor: &Arc<EngineSupervisor>,
    sink: &S,
    cancel: &Arc<AtomicBool>,
    week_start: NaiveDate,
    today: NaiveDate,
) -> Result<()> {
    let profile = ProfileChoice::Auto(Report::Daily);
    let week = precheck_week(pool, week_start, &profile).await?;
    // Skip today: the day is still in progress, so its daily summary would be incomplete.
    let days: Vec<NaiveDate> = week_start
        .iter_days()
        .zip(week.days)
        .filter(|(date, day)| *date < today && day.has_activity && !day.has_daily)
        .map(|(date, _)| date)
        .collect();

    let total = days.len() as u32;
    let week_key = week_start.format("%Y-%m-%d").to_string();
    let runner = DaySummaryRunner::new(
        pool.clone(),
        Arc::clone(supervisor),
        sink.clone(),
        Arc::clone(cancel),
    );
    for (index, date) in (0..).zip(days) {
        // `DaySummaryRunner::run` returns `Ok(())` on cancellation, so check `cancel` explicitly.
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::SummaryCancelled);
        }
        let mut p = SummaryProgress::base(
            WEEKLY_SOURCE.to_string(),
            week_key.clone(),
            "filling_daily",
            1,
        );
        let date_key = date.format("%Y-%m-%d").to_string();
        p.fill_date = Some(date_key.clone());
        p.fill_index = Some(index);
        p.fill_total = Some(total);
        sink.emit_progress(p);
        if let Err(e) = runner.run(date, DeviceFilter::All, false, &profile).await {
            // The daily runner sends no final event on an error. Send it here, or the daily
            // page keeps showing this day as running.
            let mut p = SummaryProgress::base(DAILY_SOURCE.to_string(), date_key, "error", 0);
            p.message = Some(e.to_string());
            sink.emit_progress(p);
            return Err(e);
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(Error::SummaryCancelled);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use crate::ai::config::{DaySegment, VisibilityProfile};
    use crate::ai::features::report::progress::SummaryProgress;
    use crate::ai::features::report::test_util::{
        seed_cloud_settings, seed_missing_local_model, spawn_scripted_openai_server, Canned,
        RecordingSink,
    };
    use crate::ai::features::report::weekly::{WeekSummaryRunner, WEEKLY_SOURCE};
    use crate::ai::policy::ProfileChoice;
    use crate::error::Error;
    use crate::repo::ai_summaries::{self, SegmentSummaryRow};
    use crate::repo::reports::test_seed::{insert_activity, seed_solo_group};
    use crate::repo::settings as settings_repo;
    use crate::repo::test_util::{fresh_test_pool, TEST_SELF_ID};

    // 2026-07-20 是周一；测试里的今天是周四
    const MON: &str = "2026-07-20";
    const TUE: &str = "2026-07-21";
    const WED: &str = "2026-07-22";
    const THU: &str = "2026-07-23";

    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    /// 云端模型，一个覆盖全天的时段：有活动的一天恰好发一个请求。
    async fn seed_settings(pool: &DbPool, port: u16) {
        let all_day = DaySegment {
            label: "全天".to_string(),
            start_hour: 0,
            end_hour: 24,
            color: String::new(),
        };
        seed_cloud_settings(pool, port, vec![all_day]).await;
    }

    async fn seed_daily(pool: &DbPool, day: &str, content: &str) {
        let row = SegmentSummaryRow {
            source: "daily".to_string(),
            local_date: day.to_string(),
            segment_idx: 0,
            label: "全天".to_string(),
            start_hour: 0,
            end_hour: 24,
            content: content.to_string(),
            model: "test".to_string(),
            status: "ok".to_string(),
            error: None,
            generated_at: "2026-07-26T00:00:00Z".to_string(),
        };
        ai_summaries::upsert_segment(pool, &row).await.unwrap();
    }

    async fn run(pool: &DbPool, sink: RecordingSink, cancel: Arc<AtomicBool>) -> Result<()> {
        WeekSummaryRunner::new(
            pool.clone(),
            Arc::new(EngineSupervisor::new()),
            sink,
            cancel,
        )
        .run_after_filling(date(MON), date(THU), false, &ProfileChoice::Main)
        .await
    }

    /// 某一天日报各时段的（状态, 正文）。
    async fn daily(pool: &DbPool, day: &str) -> Vec<(String, String)> {
        ai_summaries::get_day(pool, "daily", day)
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.status, r.content))
            .collect()
    }

    async fn weekly(pool: &DbPool) -> Vec<(String, String)> {
        ai_summaries::get_day(pool, WEEKLY_SOURCE, MON)
            .await
            .unwrap()
            .into_iter()
            .map(|r| (r.status, r.content))
            .collect()
    }

    fn ok(content: &str) -> Vec<(String, String)> {
        vec![("ok".to_string(), content.to_string())]
    }

    /// 周报自己的事件，按顺序只留 phase。
    fn weekly_phases(events: &[SummaryProgress]) -> Vec<&'static str> {
        events
            .iter()
            .filter(|p| p.source == WEEKLY_SOURCE)
            .map(|p| p.phase)
            .collect()
    }

    /// 每条 filling_daily 的（哪一天, 第几天, 一共几天）。
    fn fills(events: &[SummaryProgress]) -> Vec<(Option<String>, Option<u32>, Option<u32>)> {
        events
            .iter()
            .filter(|p| p.phase == "filling_daily")
            .map(|p| (p.fill_date.clone(), p.fill_index, p.fill_total))
            .collect()
    }

    /// 今天以前、有活动、没有日报的天才补；已有日报的天和今天不动。补完生成周报。
    #[tokio::test]
    async fn fills_past_days_without_daily_then_generates_weekly() {
        let pool = fresh_test_pool().await;
        for day in [MON, TUE, WED, THU] {
            insert_activity(&pool, TEST_SELF_ID, day, "VSCode", 600).await;
        }
        seed_daily(&pool, TUE, "周二旧日报").await;
        let (port, bodies) = spawn_scripted_openai_server(vec![
            Canned::Ok("周一日报"),
            Canned::Ok("周三日报"),
            Canned::Ok("周报"),
        ])
        .await;
        seed_settings(&pool, port).await;

        run(
            &pool,
            RecordingSink::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .unwrap();

        assert_eq!(daily(&pool, MON).await, ok("周一日报"));
        assert_eq!(daily(&pool, TUE).await, ok("周二旧日报"));
        assert_eq!(daily(&pool, WED).await, ok("周三日报"));
        assert!(daily(&pool, THU).await.is_empty(), "今天不补");
        assert_eq!(weekly(&pool).await, ok("周报"));
        // 两天日报加一份周报
        assert_eq!(bodies.lock().unwrap().len(), 3);
    }

    /// 每补一天之前发一条周报的 filling_daily，带上哪一天、第几天、一共几天。
    #[tokio::test]
    async fn reports_each_day_before_filling_it() {
        let pool = fresh_test_pool().await;
        for day in [MON, WED] {
            insert_activity(&pool, TEST_SELF_ID, day, "VSCode", 600).await;
        }
        let (port, _) = spawn_scripted_openai_server(vec![
            Canned::Ok("周一日报"),
            Canned::Ok("周三日报"),
            Canned::Ok("周报"),
        ])
        .await;
        seed_settings(&pool, port).await;
        let sink = RecordingSink::default();

        run(&pool, sink.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .unwrap();

        let events = sink.events.lock().unwrap().clone();
        assert_eq!(
            fills(&events),
            vec![
                (Some(MON.to_string()), Some(0), Some(2)),
                (Some(WED.to_string()), Some(1), Some(2)),
            ]
        );
        assert_eq!(
            weekly_phases(&events),
            vec![
                "filling_daily",
                "filling_daily",
                "summarizing",
                "segment_done",
                "all_done"
            ]
        );
        // 周报的事件都挂在周一上，前端按周一认
        assert!(events
            .iter()
            .filter(|p| p.source == WEEKLY_SOURCE)
            .all(|p| p.date == MON));
    }

    /// 某天有时段失败：这天留着失败，接着补下一天，最后照样生成周报。
    #[tokio::test]
    async fn failed_slot_does_not_stop_the_next_day() {
        let pool = fresh_test_pool().await;
        for day in [MON, WED] {
            insert_activity(&pool, TEST_SELF_ID, day, "VSCode", 600).await;
        }
        let (port, _) = spawn_scripted_openai_server(vec![
            Canned::Http500,
            Canned::Ok("周三日报"),
            Canned::Ok("周报"),
        ])
        .await;
        seed_settings(&pool, port).await;

        run(
            &pool,
            RecordingSink::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .unwrap();

        let mon = daily(&pool, MON).await;
        assert_eq!(mon.len(), 1);
        assert_eq!(mon[0].0, "error");
        assert_eq!(daily(&pool, WED).await, ok("周三日报"));
        assert_eq!(weekly(&pool).await, ok("周报"));
    }

    /// 整天跑不起来（模型文件不在）：停在这一天，返回这个错误，后面的天和周报都不跑。
    #[tokio::test]
    async fn day_that_cannot_run_stops_with_its_error() {
        let pool = fresh_test_pool().await;
        for day in [MON, WED] {
            insert_activity(&pool, TEST_SELF_ID, day, "VSCode", 600).await;
        }
        seed_missing_local_model(&pool).await;
        let sink = RecordingSink::default();

        let res = run(&pool, sink.clone(), Arc::new(AtomicBool::new(false))).await;

        assert!(matches!(res, Err(Error::ModelFileMissing(_))), "{res:?}");
        let events = sink.events.lock().unwrap().clone();
        assert_eq!(fills(&events).len(), 1, "第二天不该开始");
        assert!(daily(&pool, WED).await.is_empty());
        assert!(weekly(&pool).await.is_empty());
    }

    /// 某天跑不起来时，那天的日报以 error 收尾：日报页不会一直显示在生成。
    #[tokio::test]
    async fn day_that_cannot_run_ends_its_daily_with_an_error() {
        let pool = fresh_test_pool().await;
        insert_activity(&pool, TEST_SELF_ID, MON, "VSCode", 600).await;
        seed_missing_local_model(&pool).await;
        let sink = RecordingSink::default();

        let _ = run(&pool, sink.clone(), Arc::new(AtomicBool::new(false))).await;

        let events = sink.events.lock().unwrap().clone();
        let daily_events: Vec<(&str, &str)> = events
            .iter()
            .filter(|p| p.source == "daily")
            .map(|p| (p.phase, p.date.as_str()))
            .collect();
        assert_eq!(daily_events, vec![("engine_starting", MON), ("error", MON)]);
        let error = events.iter().find(|p| p.phase == "error").unwrap();
        assert!(error.message.is_some(), "日报页要显示失败原因");
    }

    /// 一天的时段刚做完就按停止：下一天不补，周报也不生成，周报发 cancelled。
    #[tokio::test]
    async fn stop_after_a_day_skips_the_rest_and_the_weekly() {
        let pool = fresh_test_pool().await;
        for day in [MON, WED] {
            insert_activity(&pool, TEST_SELF_ID, day, "VSCode", 600).await;
        }
        let (port, bodies) = spawn_scripted_openai_server(vec![Canned::Ok("周一日报")]).await;
        seed_settings(&pool, port).await;
        let cancel = Arc::new(AtomicBool::new(false));
        let sink = RecordingSink {
            events: Arc::new(Mutex::new(Vec::new())),
            cancel_on_segment_done: Some(cancel.clone()),
        };

        run(&pool, sink.clone(), cancel).await.unwrap();

        assert_eq!(daily(&pool, MON).await, ok("周一日报"));
        assert!(daily(&pool, WED).await.is_empty());
        assert!(weekly(&pool).await.is_empty());
        assert_eq!(bodies.lock().unwrap().len(), 1);
        let events = sink.events.lock().unwrap().clone();
        assert_eq!(weekly_phases(&events), vec!["filling_daily", "cancelled"]);
    }

    /// 没有要补的天：不发 filling_daily，直接生成周报。
    #[tokio::test]
    async fn nothing_to_fill_goes_straight_to_the_weekly() {
        let pool = fresh_test_pool().await;
        // 周二有日报，周四是今天
        for day in [TUE, THU] {
            insert_activity(&pool, TEST_SELF_ID, day, "VSCode", 600).await;
        }
        seed_daily(&pool, TUE, "周二旧日报").await;
        let (port, bodies) = spawn_scripted_openai_server(vec![Canned::Ok("周报")]).await;
        seed_settings(&pool, port).await;
        let sink = RecordingSink::default();

        run(&pool, sink.clone(), Arc::new(AtomicBool::new(false)))
            .await
            .unwrap();

        let events = sink.events.lock().unwrap().clone();
        assert_eq!(
            weekly_phases(&events),
            vec!["summarizing", "segment_done", "all_done"]
        );
        assert_eq!(bodies.lock().unwrap().len(), 1);
        assert_eq!(weekly(&pool).await, ok("周报"));
    }

    /// 有没有活动按自动日报的配置看：配置里看不到的活动，那天不补。
    #[tokio::test]
    async fn days_hidden_by_the_automatic_daily_profile_are_not_filled() {
        let pool = fresh_test_pool().await;
        seed_solo_group(&pool, "VSCode", "code").await;
        seed_solo_group(&pool, "Slack", "browse").await;
        insert_activity(&pool, TEST_SELF_ID, MON, "VSCode", 600).await;
        insert_activity(&pool, TEST_SELF_ID, WED, "Slack", 600).await;
        let (port, bodies) =
            spawn_scripted_openai_server(vec![Canned::Ok("周一日报"), Canned::Ok("周报")]).await;
        seed_settings(&pool, port).await;
        // 自动日报用「工作」配置，只看得到「编程」
        let mut s = settings_repo::load(&pool).await.unwrap();
        s.ai.visibility.profiles.insert(
            "p_work".to_string(),
            VisibilityProfile {
                name: "工作".to_string(),
                categories: vec!["code".to_string()],
            },
        );
        s.ai.visibility.auto.daily = Some("p_work".to_string());
        settings_repo::save(&pool, &s).await.unwrap();

        run(
            &pool,
            RecordingSink::default(),
            Arc::new(AtomicBool::new(false)),
        )
        .await
        .unwrap();

        assert_eq!(daily(&pool, MON).await, ok("周一日报"));
        assert!(daily(&pool, WED).await.is_empty());
        assert_eq!(bodies.lock().unwrap().len(), 2);
    }
}
