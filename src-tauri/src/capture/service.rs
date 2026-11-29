use std::sync::Arc;
use std::time::Instant;

use chrono::{DateTime, Duration, Local, Timelike};
use serde::Serialize;
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use crate::capture::focus::{self, FocusSource, FocusWaker, WindowInfo};
use crate::capture::idle::{self, IdleSource};
use crate::capture::{browser_url, ignore, screenshot};
use crate::error::Result;
use crate::memory::{frames as memory_frames, MemoryDb, MemoryHandle};
use crate::repo::settings::TimeRange;
use crate::repo::{activities, app_groups, categories, process_paths, purge};
use crate::storage::DbPool;

const POLL_INTERVAL_SECS: u64 = 5;

/// How long in seconds a row stays open in the same window before it ends and the next one
/// starts. Stats count only ended rows, so this is how far behind they can be. Screenshots follow
/// the screenshot interval instead.
const SEAL_EVERY_SECS: u32 = 30;

/// 采集服务对前端的运行时状态快照。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
    /// 后台采集 task 是否在跑
    pub running: bool,
    /// 今日 activities 表行数
    pub today_count: u32,
    /// 最近一次采集成功的 RFC3339 时间；从未采集 None
    pub last_capture_at: Option<String>,
    /// 最近一次 tick 失败的错误描述；成功后清空
    pub last_error: Option<String>,
}

#[derive(Default, Clone)]
struct WorkHoursState {
    enabled: bool,
    ranges: Vec<TimeRange>,
}

#[derive(Clone)]
struct ScreenshotConfig {
    enabled: bool,
    dir: String,
    target_width: u32,
    target_height: u32,
    jpeg_quality: u8,
}

impl Default for ScreenshotConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            dir: String::new(),
            // 与 bootstrap 的存档规格一致(screen-memory.md L2):≤2880/q85
            target_width: 2880,
            target_height: 2880,
            jpeg_quality: 85,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct FocusState {
    app_name: String,
    /// 仅浏览器场景填值；非浏览器为 None。
    /// title 不参与 focus 比较，避免光标位置 / 未保存标记等带来的频繁抖动。
    url: Option<String>,
}

/// A message for subscribers when the focus changes.
#[derive(Clone)]
pub enum FocusChange {
    /// The focus moved to a window
    Window(FocusedWindow),
    /// The user went away, and the statistics stop counting
    Away {
        /// When the user went away
        at: DateTime<Local>,
    },
}

/// The window the focus moved to. It holds the same data as the new session that starts with
/// the change.
#[derive(Clone)]
pub struct FocusedWindow {
    /// When the focus changed to this
    pub at: DateTime<Local>,
    pub app_name: String,
    pub title: String,
    /// The same domain as the activity row stores. None if the window matches a privacy keyword,
    /// or if the user turned off recording website domains
    pub url_host: Option<String>,
    /// The title or the URL matches a privacy keyword
    pub private: bool,
    /// Matches an ignore rule, so it is not counted in the statistics
    pub excluded: bool,
    /// Only for checking whether the focus changed. It holds the full URL, so it is not handed out
    focus: FocusState,
}

#[cfg(test)]
impl FocusedWindow {
    /// 测试用：焦点按应用名和域名算。
    pub fn for_test(app_name: &str, title: &str, url_host: Option<&str>) -> Self {
        Self {
            at: Local::now(),
            app_name: app_name.into(),
            title: title.into(),
            url_host: url_host.map(Into::into),
            private: false,
            excluded: false,
            focus: FocusState {
                app_name: app_name.into(),
                url: url_host.map(Into::into),
            },
        }
    }
}

struct CurrentSession {
    id: i64,
    focus: FocusState,
    last_extend_at: Instant,
}

/// 媒体防睡断言状态——挂机判定的第二信号（见 [`keepawake_active`]）。
/// 取代旧的屏幕帧差探测:断言与截图开关无关(没开截图的用户同样生效),
/// 且监控类软件(AIDA64 仪表盘)刷屏但不申请断言,误判源随之消除。
#[derive(Default)]
struct KeepawakeProbe {
    /// 上次真实查询的时刻（限频窗口起点）
    last_probe_at: Option<Instant>,
    /// 限频窗口内复用的上次判定
    cached_active: bool,
    /// 最近一次确认断言活跃的墙钟时刻；挂机封口用它修正 ended_at
    last_active_at: Option<DateTime<Local>>,
}

/// 防睡断言两次真实查询的最小间隔（秒）。系统调用本身微秒级,
/// 限频只是避免每个 tick 都打一次 syscall 的噪音。
const PROBE_MIN_GAP_SECS: u64 = 20;

/// 键鼠空闲满这么久（秒），前台在播放也算闲置：从最后一次输入起记下的都不算。
const PASSIVE_VIEWING_LIMIT_SECS: u64 = 60 * 60;

/// CaptureService 的内部状态。
///
/// **锁粒度：每个字段一把独立的 `tokio::sync::Mutex`**——故意没合并成单一 Inner Mutex。
/// 原因：`tick()` 单次执行可能花数百毫秒（截图 + DB 写 + 浏览器 URL 抓取），
/// 合并成一把锁会让所有 setter（设置页改完调用的 `set_*`）和 `status()`
/// 在 tick 期间都阻塞；分开锁后 setter 跟 tick 各自只在用到相关字段时短暂相遇。
///
/// **锁顺序约定：`work_hours / idle_threshold_secs` 互斥使用，再到 `current` 再到
/// `interval_secs`**（参见 `tick()` 顺序）。`set_*` 方法仅取单把锁不嵌套，因此也安全。
/// 任何新增字段或新增持锁路径需保持顺序，否则有死锁风险。
///
/// 临界区都极短（克隆配置 / 单赋值 / 取出 Option），不会因细粒度锁产生抖动。
struct Inner {
    pool: DbPool,
    /// 读焦点窗口，见 [`focus::detect`]。不加锁：实现自己负责内部状态。
    focus: Arc<dyn FocusSource>,
    /// 让 tick 循环提前醒来，见 [`FocusSource::watch`]。
    waker: FocusWaker,
    /// 读挂机判定用的信号，见 [`idle::detect`]。不加锁：实现自己负责内部状态。
    idle: Arc<dyn IdleSource>,
    /// Each tick registers its screenshot in this memory database. When `get` returns `None`, the
    /// tick skips the registration and does the rest as usual.
    memory: MemoryHandle,
    interval_secs: Mutex<u32>,
    handle: Mutex<Option<JoinHandle<()>>>,
    last_capture_at: Mutex<Option<String>>,
    last_error: Mutex<Option<String>>,
    work_hours: Mutex<WorkHoursState>,
    screenshot: Mutex<ScreenshotConfig>,
    /// 浏览器 URL 关键词；地址栏 URL 命中其中一条即跳过截图
    privacy_url_keywords: Mutex<Vec<String>>,
    /// 应用 / 标题关键词；app_name 或 window title 命中其中一条即跳过截图
    privacy_app_keywords: Mutex<Vec<String>>,
    /// 「记录浏览器网站域名」开关：关了浏览器会话不再写 url_host(只影响新行)。
    record_browser_host: Mutex<bool>,
    /// Whether to take a screenshot at once when the app or URL changes.
    screenshot_on_switch: Mutex<bool>,
    /// 用户多久不动鼠键就算"挂机"，超过这个秒数 tick 就 seal 当前会话不再延续。
    /// 0 = 关闭挂机检测（永远算在用，回到 idle 检测之前的行为）。
    idle_threshold_secs: Mutex<u32>,
    current: Mutex<Option<CurrentSession>>,
    /// When a screenshot was last due. It counts even when the screenshot switch or a privacy rule
    /// stopped it. Lock order: a leaf lock.
    last_shot_at: Mutex<Option<Instant>>,
    /// Sends focus changes, see [`FocusSender`]. Lock order: a leaf lock. It can be taken while
    /// holding `current`, but not the other way round.
    focus_tx: Mutex<FocusSender>,
    /// 屏幕活跃探测状态（挂机第二信号）。锁顺序：叶子锁，可在持有 `current`
    /// 时获取，反向禁止。
    keepawake: Mutex<KeepawakeProbe>,
    /// 忽略规则：命中的活动行 `excluded = 1`（照常入库/截图，仅不计入统计）。
    /// 锁顺序：叶子锁，可在持有 `current` 时获取，反向禁止（同 keepawake）。
    ignore_rules: Mutex<Vec<ignore::IgnoreRule>>,
    /// 上一次 tick 的墙钟时刻——睡眠 gap 检测用。系统睡眠期间 tick 循环不跑
    /// （`Instant` 在 macOS 还会暂停计时），若两次 tick 的墙钟间隔远超轮询周期，
    /// 说明机器睡过去了：当前会话必须按"最后已知活跃时刻"（= 上次 tick）封口，
    /// 否则整段睡眠会被算成最后聚焦 app 的使用时长。
    /// 锁顺序：独立短锁，取值即放，不与其它锁嵌套。
    last_tick_at: Mutex<Option<DateTime<Local>>>,
}

/// 墙钟 gap 超过多少秒视为"经历了睡眠/进程暂停"。3 个轮询周期：正常 tick 间隔
/// = 5s + tick 自身执行时长（截图/URL 抓取偶尔数百 ms~几秒），15s 留足余量；
/// 误触发也无害——只是把会话在上次 tick 处拆开，少记几秒。
const SLEEP_GAP_SECS: i64 = (POLL_INTERVAL_SECS * 3) as i64;

/// 焦点采集服务的对外句柄。`Arc<Inner>` 让多个 setter / 后台 tick task 共享内部状态。
pub struct CaptureService {
    inner: Arc<Inner>,
}

impl CaptureService {
    /// Creates the capture service. `interval_secs` is how long the same focus stays before
    /// another screenshot is taken. After the start, `set_interval` keeps it in sync with the
    /// settings. Each focus change, and each time the user goes away, is sent to `focus_tx`.
    pub fn new(
        pool: DbPool,
        memory: MemoryHandle,
        interval_secs: u32,
        focus_tx: mpsc::Sender<FocusChange>,
    ) -> Self {
        Self::with_sources(
            pool,
            memory,
            interval_secs,
            focus_tx,
            focus::detect(),
            idle::detect(),
        )
    }

    /// 同 [`Self::new`]，只是焦点和挂机信号的来源由调用方给。测试用它换上假的来源。
    fn with_sources(
        pool: DbPool,
        memory: MemoryHandle,
        interval_secs: u32,
        focus_tx: mpsc::Sender<FocusChange>,
        focus: Arc<dyn FocusSource>,
        idle: Arc<dyn IdleSource>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                pool,
                focus,
                waker: FocusWaker::default(),
                idle,
                memory,
                interval_secs: Mutex::new(interval_secs),
                handle: Mutex::new(None),
                last_capture_at: Mutex::new(None),
                last_error: Mutex::new(None),
                work_hours: Mutex::new(WorkHoursState::default()),
                screenshot: Mutex::new(ScreenshotConfig::default()),
                privacy_url_keywords: Mutex::new(Vec::new()),
                privacy_app_keywords: Mutex::new(Vec::new()),
                // 真实值由 bootstrap 按 settings 推入。默认 false = fail-closed：
                // 漏推一次最多"少记域名"，绝不会在用户关掉开关后继续记录。
                record_browser_host: Mutex::new(false),
                screenshot_on_switch: Mutex::new(true),
                // 真实值由 lib.rs 启动时根据 settings 写入；此处给个安全默认（180s = 3min），
                // 万一 set 没调到，行为仍然合理。与 settings::Settings::default 保持一致。
                idle_threshold_secs: Mutex::new(180),
                current: Mutex::new(None),
                last_shot_at: Mutex::new(None),
                focus_tx: Mutex::new(FocusSender {
                    tx: focus_tx,
                    last: None,
                }),
                keepawake: Mutex::new(KeepawakeProbe::default()),
                ignore_rules: Mutex::new(Vec::new()),
                last_tick_at: Mutex::new(None),
            }),
        }
    }

    /// 配置截图相关参数：启用 / 目录 / 缩放分辨率 / JPEG 质量。
    /// settings 改完后由 commands 层调一次同步。
    pub async fn set_screenshot_config(
        &self,
        enabled: bool,
        dir: String,
        target_width: u32,
        target_height: u32,
        jpeg_quality: u8,
    ) {
        let mut cfg = self.inner.screenshot.lock().await;
        *cfg = ScreenshotConfig {
            enabled,
            dir,
            target_width,
            target_height,
            jpeg_quality,
        };
    }

    /// 启动后台采集 task。已在跑时是 no-op。
    pub async fn start(&self) {
        let mut h = self.inner.handle.lock().await;
        if h.is_some() {
            return;
        }

        // 启动期清扫：上次进程退出（quit / crash / 重启）时遗留的 unsealed 活跃
        // session 永远拿不回 ended_at —— current_lock 是 in-memory 的，进程一退就丢，
        // 留在 DB 里的 duration_secs=0 + ended_at=started_at 的孤儿行就这么僵着。
        // 这里 spawn 后台 tick 之前先一刀切删掉所有这种孤儿，避免：
        //   1. top_apps / day_hours 的 SUM 不变（孤儿贡献本来就是 0），但 PairingSection
        //      之类按行展示的 UI 会看到一堆 dur=0 的诡异历史
        //   2. push 把它们当今天/历史日的有效行上传 Drive，对端 mirror 进 DB 占空间
        //
        // 注意时序：start() 才刚开始跑，self.inner.current 一定是 None
        // （只有 tick() 才会 set 它），所以无差别 DELETE 不会冲掉"正在 capture 的当前
        // session" —— 当前还没创建呢。
        if let Err(e) = activities::purge_orphan_sessions(&self.inner.pool).await {
            log::warn!("启动期孤儿 session 清理失败: {e}");
        }

        let inner = Arc::clone(&self.inner);
        *h = Some(tokio::spawn(async move {
            // 守卫放在任务里：stop() abort 任务时它跟着被丢弃，监听随之停止
            let _watch = inner.focus.watch(inner.waker.clone());
            loop {
                // 轮询周期到了，或者焦点来源提前叫醒，哪个先到就跑一次 tick
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_secs(POLL_INTERVAL_SECS)) => {}
                    _ = inner.waker.woken() => {}
                }
                if let Err(e) = tick(&inner).await {
                    log::warn!("采集 tick 失败: {e}");
                    let mut le = inner.last_error.lock().await;
                    *le = Some(e.to_string());
                }
            }
        }));
    }

    /// 停止后台采集 task。同时 seal 当前会话写入 outbox，避免数据丢失。
    pub async fn stop(&self) {
        let mut h = self.inner.handle.lock().await;
        if let Some(handle) = h.take() {
            handle.abort();
        }
        // seal 当前会话（如果有），让它进入 outbox 在下次同步推送。
        // 结束时刻做 gap 钳制：机器刚从睡眠醒来、还没跑过一次 tick 用户就退出的话，
        // 按"上次 tick"封口而不是 now——不把整段睡眠算进最后那个 app。
        let end = {
            let lt = self.inner.last_tick_at.lock().await;
            match *lt {
                Some(prev) if (Local::now() - prev).num_seconds() > SLEEP_GAP_SECS => prev,
                _ => Local::now(),
            }
        };
        let mut cur_lock = self.inner.current.lock().await;
        if let Some(prev) = cur_lock.take() {
            drop(cur_lock);
            if let Err(e) = activities::seal_session(&self.inner.pool, prev.id, end).await {
                log::warn!("stop: seal_session 失败 (id={}): {e}", prev.id);
            }
            self.inner.focus_tx.lock().await.away(end);
        }
    }

    /// 在**持有会话锁**的前提下执行清库类操作。
    ///
    /// `purge_local_data` 这类"DELETE 全表"若与 tick 并发：tick 可能在 DELETE 之后
    /// 插入新行、又被随后的 `reset_session` 清掉指针——留下一条永远不会被 seal 的
    /// dur=0 孤儿行（用户刚清完库就多出一条脏数据）。tick 的插入/延长路径都必须先
    /// 拿 `current` 锁（见 [`tick`]），所以整个闭包期间持锁即可完全互斥。
    /// 进入时直接丢弃当前会话（不 seal——它所在的行马上就要被删了）。
    pub async fn run_with_session_cleared<T, F, Fut>(&self, f: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = T>,
    {
        let mut cur = self.inner.current.lock().await;
        *cur = None;
        let out = f().await;
        drop(cur);
        out
    }

    /// 后台采集 task 是否在跑。
    pub async fn is_running(&self) -> bool {
        self.inner.handle.lock().await.is_some()
    }

    /// 更新同焦点强制截图间隔（秒）；clamp 到 1..=600。
    pub async fn set_interval(&self, secs: u32) {
        let secs = secs.clamp(1, 600);
        *self.inner.interval_secs.lock().await = secs;
    }

    /// 更新工作时段：`enabled=false` 表示 24 小时全采集，`true + ranges` 限时段内采集。
    pub async fn set_work_hours(&self, enabled: bool, ranges: Vec<TimeRange>) {
        let mut state = self.inner.work_hours.lock().await;
        *state = WorkHoursState { enabled, ranges };
    }

    /// 更新挂机阈值（秒）。0 = 关闭检测。设置页改完由命令层调一次。
    pub async fn set_idle_threshold(&self, secs: u32) {
        *self.inner.idle_threshold_secs.lock().await = secs.min(3600);
    }

    /// 全量替换忽略规则。规则增删后由 commands 层调一次同步，新会话即时生效；
    /// 历史行的标记由 [`activities::reapply_ignore_rules`] 单独重算。
    pub async fn set_ignore_rules(&self, rules: Vec<ignore::IgnoreRule>) {
        *self.inner.ignore_rules.lock().await = rules;
    }

    /// 更新隐私关键词。设置页改完后由命令层调一次。
    pub async fn set_privacy_keywords(&self, url_keywords: Vec<String>, app_keywords: Vec<String>) {
        *self.inner.privacy_url_keywords.lock().await = url_keywords;
        *self.inner.privacy_app_keywords.lock().await = app_keywords;
    }

    /// 更新「记录浏览器网站域名」开关。设置页改完后由命令层调一次。
    pub async fn set_record_browser_host(&self, enabled: bool) {
        *self.inner.record_browser_host.lock().await = enabled;
    }

    /// Sets "Screenshot on window switch". The settings command calls it after each change.
    pub async fn set_screenshot_on_switch(&self, enabled: bool) {
        *self.inner.screenshot_on_switch.lock().await = enabled;
    }

    /// 拉当前运行时状态（today_count 实时查 DB；其它字段从内存读）。
    pub async fn status(&self) -> CaptureStatus {
        let today_count = activities::today_count(&self.inner.pool)
            .await
            .unwrap_or_else(|e| {
                log::warn!("today_count 查询失败: {e}");
                0
            });
        CaptureStatus {
            running: self.is_running().await,
            today_count,
            last_capture_at: self.inner.last_capture_at.lock().await.clone(),
            last_error: self.inner.last_error.lock().await.clone(),
        }
    }
}

async fn tick(inner: &Inner) -> Result<()> {
    // ── 睡眠 gap 检测（最先跑，先于工作时段/挂机分支）──
    // 两次 tick 的墙钟间隔远超轮询周期 = 机器睡过 / 进程被暂停过。当前会话按
    // "最后已知活跃时刻"（上次 tick）封口——不封的话整段睡眠会算进该 app：
    //   合盖 9 小时 → 醒来第一个 tick 若不处理，昨晚的 Chrome 会话吸走 9h。
    // `last_extend_at` 的 `Instant` 在 macOS(Intel) 睡眠期间不走，靠它兜不住。
    let now_tick = Local::now();
    let prev_tick = {
        let mut lt = inner.last_tick_at.lock().await;
        lt.replace(now_tick)
    };
    if let Some(prev) = prev_tick {
        if (now_tick - prev).num_seconds() > SLEEP_GAP_SECS {
            let mut cur_lock = inner.current.lock().await;
            if let Some(prev_sess) = cur_lock.take() {
                drop(cur_lock);
                log::info!(
                    "tick gap {}s（睡眠/暂停），会话 {} 按上次 tick 时刻封口",
                    (now_tick - prev).num_seconds(),
                    prev_sess.id
                );
                if let Err(e) = activities::seal_session(&inner.pool, prev_sess.id, prev).await {
                    log::warn!("seal_session 失败 (睡眠 gap, id={}): {e}", prev_sess.id);
                }
                inner.focus_tx.lock().await.away(prev);
            }
        }
    }

    {
        let wh = inner.work_hours.lock().await;
        if wh.enabled && !wh.ranges.is_empty() {
            let now = Local::now();
            let now_minutes = now.hour() as i32 * 60 + now.minute() as i32;
            if !in_work_hours(now_minutes, &wh.ranges) {
                log::debug!("跳过本次采集：当前不在工作时段");
                // 离开工作时段：seal 当前会话（推到云端） + 清空 current
                let mut cur_lock = inner.current.lock().await;
                if let Some(prev) = cur_lock.take() {
                    drop(cur_lock);
                    if let Err(e) =
                        activities::seal_session(&inner.pool, prev.id, Local::now()).await
                    {
                        log::warn!("seal_session 失败 (离开工作时段, id={}): {e}", prev.id);
                    }
                    inner.focus_tx.lock().await.away(now);
                }
                return Ok(());
            }
        }
    }

    // ── 息屏/锁屏/屏保：人必然不在看，无条件封口 ──
    // AIDA64 传感器面板这类"屏幕永远在变"的前台会让下面的被动观看豁免变成
    // 永动机（离开 9 小时全算使用），系统硬信号在此截断。封口时刻 = 最后键鼠
    // 输入：真人看着屏幕变黑会动鼠标把它点亮，没点亮 = 息屏前那段空闲也没人在；
    // Win+L 主动锁屏时按键本身就是输入，idle≈0 等价于当下。
    // 息屏/锁屏期间每 tick 从这里 return，不开新会话、不截图。
    if inner.idle.screen_unavailable() {
        let mut cur_lock = inner.current.lock().await;
        if let Some(prev) = cur_lock.take() {
            drop(cur_lock);
            let end = Local::now() - Duration::seconds(inner.idle.idle_secs() as i64);
            log::info!(
                "屏幕不可看（息屏/锁屏/屏保），会话 {} 按最后输入时刻封口",
                prev.id
            );
            if let Err(e) = activities::seal_session(&inner.pool, prev.id, end).await {
                log::warn!("seal_session 失败 (息屏/锁屏, id={}): {e}", prev.id);
            }
            inner.focus_tx.lock().await.away(end);
        }
        return Ok(());
    }

    // 挂机检测：用户多久没动鼠键。但键鼠超阈只是"疑似挂机"——看视频/听歌
    // 这类被动观看零输入,不是挂机(否则这类时段只剩开场一帧,
    // 见 docs/design/screen-memory.md"采集层解耦")。判据 = 显示防睡断言:
    // 播放器在放,OS 里必有"别让屏幕睡"的断言;无断言才 seal 并 return,
    // 让真挂机时段不计入使用时长。
    // 已封(current=None)后不再探,等键鼠输入自然开新会话。
    // idle 读一次供两处用：本分支的阈值判断 + 下面 interval-roll 的抑制。
    // 被动观看豁免对桌面前台（Progman/WorkerW）不适用：Wallpaper Engine 等动态
    // 壁纸让桌面永远在变，但没人盯着桌面看——桌面焦点回归纯键鼠挂机语义。
    let idle_now = inner.idle.idle_secs();
    let idle_threshold = *inner.idle_threshold_secs.lock().await;
    if idle_threshold > 0 && idle_now as u32 >= idle_threshold {
        if inner.current.lock().await.is_none() {
            return Ok(());
        }
        if idle_now >= PASSIVE_VIEWING_LIMIT_SECS {
            drop_since_last_input(inner, idle_now).await;
            return Ok(());
        }
        if !crate::platform::is_desktop_foreground() && keepawake_active(inner).await {
            log::debug!("键鼠空闲 {idle_now}s 但有显示防睡断言（媒体播放中），会话延续");
        } else {
            let mut cur_lock = inner.current.lock().await;
            if let Some(prev) = cur_lock.take() {
                drop(cur_lock);
                // 封口时刻 = 最后键鼠输入与屏幕最后变化的较晚者：纯挂机两者相同；
                // 被动观看后离开，最后一次输入远在观看开始之前，按屏幕算才不会
                // 把整段观看吞掉。极端组合下 ended_at < started_at 由 seal_session 钳制。
                let input_end = Local::now() - Duration::seconds(idle_now as i64);
                let media_end = inner.keepawake.lock().await.last_active_at;
                let real_end = idle_seal_end(input_end, media_end);
                if let Err(e) = activities::seal_session(&inner.pool, prev.id, real_end).await {
                    log::warn!(
                        "seal_session 失败 (用户挂机 {idle_now}s, id={}): {e}",
                        prev.id
                    );
                }
                inner.focus_tx.lock().await.away(real_end);
            }
            return Ok(());
        }
    }

    let mut info = match inner.focus.focused_window() {
        Ok(i) => i,
        Err(e) => {
            log::debug!("跳过本次采集：{e}");
            return Ok(());
        }
    };

    if info.app_name.is_empty() || info.app_name == "Unknown" {
        return Ok(());
    }

    // 标题兜底：便宜的读取路径在切换 / 跨 Space 等瞬间会取不到标题，而标题只在会话
    // 开始时取这一次、之后整段沿用（title 不参与 FocusState 比较），一次失手就是一整段
    // "无标题"——实测占 Mac 侧记录的 20.3%，Windows 侧只有 0.5%。有慢速补取的来源
    // （macOS：截图同款的 SCK 枚举，~100ms，故扔 spawn_blocking）在这里补一次，
    // 只在便宜路径失败时才付这个钱；其它来源的默认实现直接返回 None。
    if info.title.trim().is_empty() && info.pid > 0 {
        let focus = Arc::clone(&inner.focus);
        let pid = info.pid;
        if let Ok(Some(title)) = tokio::task::spawn_blocking(move || focus.recover_title(pid)).await
        {
            log::debug!("补取到标题：{} -> {title}", info.app_name);
            info.title = title;
        }
    }

    // 调试字符串残片（如 "8607797 pid=58750 ]"）：进程启动/退出瞬间 AppKit/xcap
    // 偶尔给出的垃圾名。写进 activities 会在前端出现无图标的幽灵应用行，跳过本 tick。
    if focus::is_garbage_window_name(&info.app_name) {
        log::debug!("跳过本次采集：app 名疑似调试残片 ({})", info.app_name);
        return Ok(());
    }

    // 系统占位进程（锁屏 loginwindow / 屏保 ScreenSaverEngine 等）：用户明显挂机但
    // IdleSource::idle_secs 在 macOS 锁屏后有时不增加 → 上面 idle 分支漏判 → 17 分钟
    // 锁屏被记成 17 分钟使用。这里基于"前台是谁"再做一次 force-idle 兜底。
    // 行为跟 idle 分支一致：seal 当前会话 + return，下一 tick 用户回来动鼠键自然开新会话。
    if focus::is_system_idle_proxy(&info.app_name) {
        let mut cur_lock = inner.current.lock().await;
        if let Some(prev) = cur_lock.take() {
            drop(cur_lock);
            if let Err(e) = activities::seal_session(&inner.pool, prev.id, Local::now()).await {
                log::warn!(
                    "seal_session 失败 (系统占位进程 {}, id={}): {e}",
                    info.app_name,
                    prev.id
                );
            }
            inner.focus_tx.lock().await.away(Local::now());
        }
        return Ok(());
    }

    let now = Local::now();

    // 浏览器场景：每次 tick 都抓 URL，因为 URL 是 focus 的一部分（切 URL 要立即触发新会话）。
    // 非浏览器跳过这步，省 50–300ms。
    let is_browser = browser_url::is_browser_app(&info.app_name);
    let fetched_url = if is_browser {
        read_url_in_background(inner, &info).await
    } else {
        None
    };

    let mut current_lock = inner.current.lock().await;

    // URL 抓取的瞬时失败（浏览器还在前台但这次没拿到地址栏）不能当成"URL 变了"：
    // Some -> None 会被 focus 比较判成切换 → 强制开新会话 + 在"恰好没法做 URL 隐私
    // 过滤"的这一刻截图。同 app 且上个会话有已知 URL 时继承之，视为焦点未变。
    // `url_inherited` 记住"这是继承的旧值"：继承只用于焦点连续性判断，**不能**
    // 拿去做隐私判断——抓取持续失败（如中途撤销自动化权限）时旧 URL 会被无限继承，
    // 屏幕上实际可能已是命中关键词的隐私页面，按旧 URL 判会照常截图。
    let (url, url_inherited) = inherit_url(
        fetched_url,
        is_browser,
        &info.app_name,
        current_lock.as_ref().map(|c| &c.focus),
    );

    let new_focus = FocusState {
        app_name: info.app_name.clone(),
        url: url.clone(),
    };

    let interval_secs = *inner.interval_secs.lock().await;
    let last_shot_at = *inner.last_shot_at.lock().await;
    let shot_due = shot_is_due(last_shot_at.map(|t| t.elapsed().as_secs()), interval_secs);
    let shot_on_switch = *inner.screenshot_on_switch.lock().await;
    // 触发新会话的三种情况：
    //   1) 焦点切换（不同 app / 不同 url）—— 立即截图；「切换窗口时截图」关着时不截
    //   2) 同一焦点这一段开满 SEAL_EVERY_SECS —— 封口让统计跟上，不截图
    //   3) 同一焦点距上次截图满 interval_secs —— 补一张图，让长时间停留也有时间序列
    //   2)、3) 在用户已经手离鼠键一阵(idle 超过两个轮询周期)时要看防睡断言:
    //   无断言才**不 roll**——roll 出来的会话按墙钟封口,会把阈值前的挂机
    //   秒数全记成使用;有断言 = 媒体播放中,照常 roll,否则这类时段只剩开场一帧。
    //   例外:idle_threshold == 0 = 用户明确关闭挂机检测("永远算在用")——
    //   此时不按 idle 抑制 roll,断言也不用查。
    let (need_new, shoot) = match current_lock.as_ref() {
        None => (true, shot_on_switch || shot_due),
        Some(cur) => {
            let same_focus = cur.focus == new_focus;
            let roll = match roll_decision(
                same_focus,
                cur.last_extend_at.elapsed().as_secs() as u32,
                shot_due,
                idle_threshold,
                idle_now,
            ) {
                RollDecision::StartNew => true,
                RollDecision::Continue => false,
                // 断言查询有系统调用成本,只有"到点但键鼠已闲"这一种情况才需要问
                RollDecision::StartNewIfMediaPlaying => keepawake_active(inner).await,
            };
            (roll, (!same_focus && shot_on_switch) || shot_due)
        }
    };

    if need_new {
        // 焦点切换 / 到点：先把旧会话钉死（推 outbox），再开新会话
        if let Some(prev) = current_lock.take() {
            if let Err(e) = activities::seal_session(&inner.pool, prev.id, now).await {
                log::warn!("seal_session 失败 (开新会话, id={}): {e}", prev.id);
            }
        }
        // 继承来的 URL 按 None 处理（fail-closed）：它只证明"焦点大概率没变"，
        // 不能证明"当前页面安全"。
        let privacy_url = if url_inherited { None } else { url.as_deref() };
        // Nothing is recorded for apps and websites in the `private` category, and plugins get
        // "away". The domain for this check is read whether or not "record website domains" is
        // on. It is used only here and never written to the database.
        let host = stats_host(privacy_url, is_browser, true);
        if categories::is_private(&inner.pool, &info.app_name, host.as_deref()).await? {
            inner.focus_tx.lock().await.away(now);
            return Ok(());
        }
        // 隐私过滤：标题或 URL（如果有）命中关键词 → 不截图，但活动行照常落库。
        let skip = should_skip_for_privacy(inner, &info, privacy_url, is_browser).await;
        if skip && shoot {
            // TODO: the full URL and title are logged at info level, but the logging rule allows
            // them only at debug
            log::info!(
                "隐私过滤命中，跳过截图 app={} title={:?} url={:?} (inherited={url_inherited})",
                info.app_name,
                info.title,
                url
            );
        }
        if shoot {
            *inner.last_shot_at.lock().await = Some(Instant::now());
        }
        let shot = if skip || !shoot {
            None
        } else {
            match take_screenshot(inner, info.pid).await {
                Some(path) => {
                    // TOCTOU 复核：隐私判断用的是 tick 开始时的标题/URL，截图在几百 ms
                    // 后才拍；同一浏览器进程内切 tab 不换 PID，pre-capture 的 PID 校验
                    // 挡不住。拍完按"现在"的焦点再判一次，命中就丢图（活动行照常落库）。
                    if recheck_privacy_after_shot(inner, &info, is_browser).await {
                        log::info!("隐私复核命中，丢弃截图 app={}", info.app_name);
                        let _ = tokio::fs::remove_file(&path).await;
                        None
                    } else {
                        Some(path)
                    }
                }
                None => None,
            }
        };
        // Register the screenshot in the memory database. OCR reads the screenshots to recognize
        // from there.
        // TODO: the path, time, app and title that are registered are also in the activity row
        // that `insert_new` writes below, and `backfill_from_activities` builds the same records
        // again from activity rows. The same facts are kept twice. Capture could stop writing to
        // the memory database, and OCR could find the screenshots it has not recognized yet in
        // the main database.
        if let Some(path) = shot.as_ref() {
            register_frame(inner.memory.get(), path, now, &info);
        }
        // 忽略规则：命中的行照常入库（截图/OCR 不受影响），仅打 excluded 标记，
        // 统计/报表/AI 总结一律跳过。叶子锁（同 keepawake），持 current 时可取。
        let excluded = {
            let rules = inner.ignore_rules.lock().await;
            ignore::is_excluded(&info.app_name, &info.title, &rules)
        };
        // 网站域名（应用详情「按网站」用）：只存域名，完整 URL 不落盘。
        // 与截图**共用同一个隐私判定** `skip`（URL 关键词 + 应用/标题关键词，
        // 任一命中连域名都不留），并同样 fail-closed：`privacy_url` 在继承时为 None
        // ——继承只证明焦点没变、不证明当前页面；地址栏读取持续失败（如权限被撤）
        // 时旧 URL 会被无限继承，按它记域名会把整段浏览错记到陈旧网站下。
        let url_host = if skip {
            None
        } else {
            let enabled = *inner.record_browser_host.lock().await;
            stats_host(privacy_url, is_browser, enabled)
        };
        inner.focus_tx.lock().await.window(FocusedWindow {
            at: now,
            app_name: info.app_name.clone(),
            title: info.title.clone(),
            url_host: url_host.clone(),
            private: skip,
            excluded,
            focus: new_focus.clone(),
        });
        let id = activities::insert_new(&inner.pool, &info, now, shot, excluded, url_host).await?;
        // 保证这个 process_name 有对应的 app_group / member（首次见到的应用建单成员组）
        if let Err(e) = app_groups::ensure_group(&inner.pool, &info.app_name).await {
            log::warn!("ensure_group 失败 ({}): {e}", info.app_name);
        }
        // A path only changes with the app, so record it once per new activity,
        // not every tick.
        if let Some(path) = info.app_path.as_ref().filter(|p| !p.is_empty()) {
            if let Err(e) = process_paths::upsert(&inner.pool, &info.app_name, path).await {
                log::warn!("process path for {} not recorded: {e}", info.app_name);
            }
        }
        *current_lock = Some(CurrentSession {
            id,
            focus: new_focus,
            last_extend_at: Instant::now(),
        });
    }
    drop(current_lock);

    let mut last_at = inner.last_capture_at.lock().await;
    *last_at = Some(now.to_rfc3339());
    let mut last_err = inner.last_error.lock().await;
    *last_err = None;

    Ok(())
}

/// Sends focus changes. It remembers the last window sent, so that the same focus is not sent
/// twice, and so that the time of going away is never before that window.
struct FocusSender {
    tx: mpsc::Sender<FocusChange>,
    /// The focus and the time of the last window sent. None if nothing was sent yet, or if the
    /// last change sent was going away
    last: Option<(FocusState, DateTime<Local>)>,
}

impl FocusSender {
    /// Sends the window if its focus is not the same as the last one. Returns `true` if it was
    /// sent.
    ///
    /// The same focus is not sent again: a new session also starts when the same focus stays for
    /// 30 seconds, or for a full screenshot interval.
    fn window(&mut self, window: FocusedWindow) -> bool {
        if self
            .last
            .as_ref()
            .is_some_and(|(focus, _)| *focus == window.focus)
        {
            return false;
        }
        self.last = Some((window.focus.clone(), window.at));
        self.send(FocusChange::Window(window))
    }

    /// Sends an "away" focus change when the user goes away. Returns `true` if it was sent.
    ///
    /// Sends nothing if no window was sent yet, or if the last change was already going away:
    /// plugins think nothing is in focus, so there is nothing to go away from.
    fn away(&mut self, at: DateTime<Local>) -> bool {
        // Take last out, so that it is None afterwards: the last change sent is going away
        let Some((_, last_at)) = self.last.take() else {
            return false;
        };
        // The time of going away comes from the last input. If a window came to the front by
        // itself while the user was away, that time is before the window started. Clamp it to
        // the start, so that the window gets 0 seconds, as in the statistics
        self.send(FocusChange::Away {
            at: at.max(last_at),
        })
    }

    /// Puts the change into the queue without waiting. If the queue is full, the change is
    /// dropped.
    fn send(&self, change: FocusChange) -> bool {
        if let Err(e) = self.tx.try_send(change) {
            log::warn!("capture: focus change dropped: {e}");
            return false;
        }
        true
    }
}

/// 屏幕是否仍在变化——挂机判定的第二信号。
///
/// 键鼠空闲只能证明"手不在"，不能证明"人不在"：全屏视频/盯编译时零输入但屏幕
/// 持续变化。这里抓焦点窗口缩成 256×144 灰度，与上次探测的缩略图逐像素比较，
/// 纯内存、不编码、不落盘。规则：
///
/// 媒体防睡断言探测（被动观看豁免的唯一信号）：
/// - 限频 [`PROBE_MIN_GAP_SECS`]，窗口内直接复用上次判定；
/// - 信号 = [`IdleSource::display_keepawake_active`]：播放器/浏览器播放时
///   向 OS 申请"别让屏幕睡"，与截图开关无关、静音播放也成立；
/// - 平台 API 失败视为无断言（fail-closed），放行挂机封口——回到纯键鼠语义。
async fn keepawake_active(inner: &Inner) -> bool {
    let mut probe = inner.keepawake.lock().await;
    if let Some(at) = probe.last_probe_at {
        if at.elapsed().as_secs() < PROBE_MIN_GAP_SECS {
            return probe.cached_active;
        }
    }
    probe.last_probe_at = Some(Instant::now());
    let active = inner.idle.display_keepawake_active();
    probe.cached_active = active;
    if active {
        probe.last_active_at = Some(Local::now());
    }
    active
}

fn parse_hm(s: &str) -> i32 {
    let mut parts = s.split(':');
    let h: i32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let m: i32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    h * 60 + m
}

/// 当前时刻(当日分钟数)是否落在任一工作时段内;跨零点段(如 22:00-06:00)按环形判。
fn in_work_hours(now_minutes: i32, ranges: &[TimeRange]) -> bool {
    ranges.iter().any(|r| {
        let start = parse_hm(&r.start);
        let end = parse_hm(&r.end);
        if start <= end {
            now_minutes >= start && now_minutes < end
        } else {
            now_minutes >= start || now_minutes < end
        }
    })
}

/// 同焦点会话的"是否开新会话"决策(纯分类;断言查询留给调用方惰性执行)。
#[derive(Debug, PartialEq, Eq)]
enum RollDecision {
    /// 焦点变了 / 到点且用户仍活跃:立即开新会话
    StartNew,
    /// 没到点:延续当前会话
    Continue,
    /// 到点但键鼠已闲:仅当媒体播放(防睡断言)时才 roll,否则维持现状
    StartNewIfMediaPlaying,
}

/// Returns whether a full screenshot interval has passed since the last screenshot was due.
///
/// Before the first screenshot, one is always due.
fn shot_is_due(since_last_shot: Option<u64>, interval_secs: u32) -> bool {
    since_last_shot.is_none_or(|s| s >= u64::from(interval_secs))
}

/// 「到点」指这一段开满了 [`SEAL_EVERY_SECS`]，或者截图到点了。
fn roll_decision(
    same_focus: bool,
    row_secs: u32,
    shot_due: bool,
    idle_threshold: u32,
    idle_now: u64,
) -> RollDecision {
    if !same_focus {
        return RollDecision::StartNew;
    }
    if row_secs < SEAL_EVERY_SECS && !shot_due {
        return RollDecision::Continue;
    }
    if idle_threshold == 0 || idle_now < POLL_INTERVAL_SECS * 2 {
        RollDecision::StartNew
    } else {
        RollDecision::StartNewIfMediaPlaying
    }
}

/// Ends the current session, and deletes the activities, screenshots and screen text recorded
/// after the last input.
async fn drop_since_last_input(inner: &Inner, idle_now: u64) {
    let Some(prev) = inner.current.lock().await.take() else {
        return;
    };
    let last_input = Local::now() - Duration::seconds(idle_now as i64);
    log::info!("no input for {idle_now}s, dropping the records since the last input");
    if let Err(e) = activities::seal_session(&inner.pool, prev.id, last_input).await {
        log::warn!("could not end session {} at the idle limit: {e}", prev.id);
    }
    let root = std::path::PathBuf::from(&inner.screenshot.lock().await.dir);
    let mem = inner.memory.settled().await;
    let dropped = async {
        let self_id = crate::device::self_id()?;
        purge::truncate_at(&inner.pool, mem, &root, self_id, last_input).await
    };
    if let Err(e) = dropped.await {
        log::warn!("could not delete the records since the last input: {e}");
    }
    inner.focus_tx.lock().await.away(last_input);
}

/// 挂机封口时刻 = 最后键鼠输入与媒体断言最后活跃的较晚者(无断言记录按输入算)。
fn idle_seal_end(
    input_end: DateTime<Local>,
    media_end: Option<DateTime<Local>>,
) -> DateTime<Local> {
    media_end.map_or(input_end, |t| t.max(input_end))
}

/// 活动行该落哪个网站域名：仅浏览器 + 开关开时取 [`browser_url::host_for_stats`]，
/// 其余一律 None。隐私关键词命中与"继承的 URL 视为未知"两道闸在调用方
/// （与截图共用同一个 skip 判定、同一个 privacy_url），这里不重复实现。
fn stats_host(url: Option<&str>, is_browser: bool, enabled: bool) -> Option<String> {
    let u = url?;
    if !is_browser || !enabled {
        return None;
    }
    browser_url::host_for_stats(u)
}

/// 浏览器 URL 的继承判定:本次没抓到 URL、但同 app 的上个会话有已知 URL 时继承,
/// 返回 (url, 是否继承)。继承只用于焦点连续性,隐私判断必须把继承视为未知。
fn inherit_url(
    fetched: Option<String>,
    is_browser: bool,
    app_name: &str,
    current: Option<&FocusState>,
) -> (Option<String>, bool) {
    match (&fetched, current) {
        (None, Some(cur)) if is_browser && cur.app_name == app_name && cur.url.is_some() => {
            (cur.url.clone(), true)
        }
        _ => (fetched, false),
    }
}

/// 隐私关键词是否命中本次焦点。
///
/// fail-closed：浏览器在前台、配置了 URL 关键词、但这次没拿到 URL（连继承都没有，
/// 比如浏览器刚启动的第一个 tick）→ 视为命中跳过截图。没法判定就不拍。
async fn should_skip_for_privacy(
    inner: &Inner,
    info: &WindowInfo,
    url: Option<&str>,
    is_browser: bool,
) -> bool {
    let url_kw = inner.privacy_url_keywords.lock().await.clone();
    let app_kw = inner.privacy_app_keywords.lock().await.clone();
    if url_kw.is_empty() && app_kw.is_empty() {
        return false;
    }
    if is_browser && url.is_none() && !url_kw.is_empty() {
        return true;
    }
    screenshot::policy::should_skip_screenshot(&info.app_name, &info.title, url, &url_kw, &app_kw)
}

/// 截图后的隐私复核：按"现在"的窗口标题（浏览器再抓一次 URL）重跑同一套隐私规则。
/// 返回 true = 应丢弃这张图。判定不了（窗口解析失败 / 前台进程已换）也返回 true——
/// 无法证明安全就不留。没配任何关键词时直接 false，零开销。
async fn recheck_privacy_after_shot(
    inner: &Inner,
    expected: &WindowInfo,
    is_browser: bool,
) -> bool {
    let url_kw = inner.privacy_url_keywords.lock().await.clone();
    let app_kw = inner.privacy_app_keywords.lock().await.clone();
    if url_kw.is_empty() && app_kw.is_empty() {
        return false;
    }
    let now_info = match inner.focus.focused_window() {
        Ok(i) => i,
        Err(_) => return true,
    };
    if now_info.pid != expected.pid || now_info.app_name != expected.app_name {
        // 前台已换进程：这张图的归属都不确定了，丢弃
        return true;
    }
    let url = if is_browser && !url_kw.is_empty() {
        read_url_in_background(inner, &now_info).await
    } else {
        None
    };
    should_skip_for_privacy(inner, &now_info, url.as_deref(), is_browser).await
}

/// Reads the address of the browser window `window` on a background thread, see
/// [`FocusSource::read_url`].
async fn read_url_in_background(inner: &Inner, window: &WindowInfo) -> Option<String> {
    let (focus, window) = (Arc::clone(&inner.focus), window.clone());
    tokio::task::spawn_blocking(move || focus.read_url(&window))
        .await
        .ok()
        .flatten()
}

async fn take_screenshot(inner: &Inner, expected_pid: u32) -> Option<String> {
    let cfg = inner.screenshot.lock().await.clone();
    if !cfg.enabled || cfg.dir.trim().is_empty() {
        return None;
    }
    let path = std::path::PathBuf::from(&cfg.dir);
    match screenshot::capture_active_window(
        path,
        cfg.target_width,
        cfg.target_height,
        cfg.jpeg_quality,
        expected_pid,
    )
    .await
    {
        Ok(p) => p,
        Err(e) => {
            log::warn!("截图失败: {e}");
            None
        }
    }
}

/// Registers a screenshot in the memory database in a background task, without waiting for it to
/// finish. If the registration fails, it only logs a warning.
///
/// The memory database connection runs one task at a time, and the migration and `VACUUM` at
/// start can keep it busy for a long time. If capture waited, no app switch would be recorded
/// during that time.
fn register_frame(memory: Option<&MemoryDb>, path: &str, at: DateTime<Local>, info: &WindowInfo) {
    let Some(mem) = memory else {
        return;
    };
    let (mem, path, ts) = (mem.clone(), path.to_string(), at.to_rfc3339());
    let (app, title) = (info.app_name.clone(), info.title.clone());
    tokio::spawn(async move {
        if let Err(e) =
            memory_frames::register(&mem, path.clone(), ts, Some(app), Some(title)).await
        {
            log::warn!("帧登记失败 ({path}): {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::categories::assign_app;

    fn tr(start: &str, end: &str) -> TimeRange {
        TimeRange {
            start: start.into(),
            end: end.into(),
        }
    }

    /// 一次切换：焦点按应用名和完整网址算，域名只取到 `/` 之前。
    fn window(app: &str, url: Option<&str>, title: &str) -> FocusedWindow {
        FocusedWindow {
            at: Local::now(),
            app_name: app.into(),
            title: title.into(),
            url_host: url.map(|u| u.split('/').next().unwrap().into()),
            private: false,
            excluded: false,
            focus: FocusState {
                app_name: app.into(),
                url: url.map(Into::into),
            },
        }
    }

    fn sender(capacity: usize) -> (FocusSender, mpsc::Receiver<FocusChange>) {
        let (tx, rx) = mpsc::channel(capacity);
        (FocusSender { tx, last: None }, rx)
    }

    /// 队列里的每一条，窗口用标题表示，离开是 "away"。
    fn received(rx: &mut mpsc::Receiver<FocusChange>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .map(|c| match c {
                FocusChange::Window(w) => w.title,
                FocusChange::Away { .. } => "away".into(),
            })
            .collect()
    }

    /// 焦点变了才推：只改了标题不算，同一网站换了页面算；推出去的每一条都按顺序收到。
    #[test]
    fn window_only_when_the_focus_changes() {
        let (mut s, mut rx) = sender(8);
        assert!(s.window(window("Code", None, "a.rs")));
        assert!(!s.window(window("Code", None, "b.rs")));
        let first = window("Chrome", Some("youtube.com/watch?v=1"), "第一个视频");
        let second = window("Chrome", Some("youtube.com/watch?v=2"), "第二个视频");
        assert!(s.window(first));
        assert!(s.window(second));
        assert_eq!(received(&mut rx), ["a.rs", "第一个视频", "第二个视频"]);
    }

    /// 离开只推一次，回来时焦点和离开前一样也推；离开的时刻早于上一条时钳到上一条。
    #[test]
    fn away_once_and_never_before_the_last_window() {
        let (mut s, mut rx) = sender(8);
        // 还没推过窗口，没有可离开的
        assert!(!s.away(Local::now()));

        let code = window("Code", None, "a.rs");
        let code_at = code.at;
        s.window(code);
        assert!(s.away(code_at - Duration::minutes(1)));
        assert!(!s.away(code_at + Duration::minutes(5)));
        assert!(s.window(window("Code", None, "a.rs")));

        let got: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(matches!(got[1], FocusChange::Away { at } if at == code_at));
        assert_eq!(got.len(), 3);
    }

    /// 队列排满时丢掉这一条，不等待。
    #[test]
    fn a_full_queue_drops_the_change() {
        let (mut s, mut rx) = sender(1);
        assert!(s.window(window("Code", None, "a.rs")));
        assert!(!s.window(window("Chrome", None, "GitHub")));
        assert_eq!(received(&mut rx), ["a.rs"]);
    }

    #[test]
    fn parse_hm_variants() {
        assert_eq!(parse_hm("09:30"), 570);
        assert_eq!(parse_hm("00:00"), 0);
        assert_eq!(parse_hm("23:59"), 23 * 60 + 59);
        // 残缺/垃圾输入回退 0,不 panic
        assert_eq!(parse_hm("9"), 540);
        assert_eq!(parse_hm(""), 0);
        assert_eq!(parse_hm("ab:cd"), 0);
    }

    #[test]
    fn work_hours_normal_range() {
        let ranges = [tr("09:00", "18:00")];
        assert!(!in_work_hours(parse_hm("08:59"), &ranges));
        assert!(in_work_hours(parse_hm("09:00"), &ranges)); // 起点含
        assert!(in_work_hours(parse_hm("17:59"), &ranges));
        assert!(!in_work_hours(parse_hm("18:00"), &ranges)); // 终点不含
    }

    #[test]
    fn work_hours_overnight_wraps_midnight() {
        // 22:00-06:00 跨零点:深夜与凌晨都在段内,白天不在
        let ranges = [tr("22:00", "06:00")];
        assert!(in_work_hours(parse_hm("23:00"), &ranges));
        assert!(in_work_hours(parse_hm("01:30"), &ranges));
        assert!(in_work_hours(parse_hm("22:00"), &ranges));
        assert!(!in_work_hours(parse_hm("06:00"), &ranges));
        assert!(!in_work_hours(parse_hm("12:00"), &ranges));
    }

    #[test]
    fn work_hours_multiple_ranges_any_hit() {
        let ranges = [tr("09:00", "12:00"), tr("14:00", "18:00")];
        assert!(in_work_hours(parse_hm("10:00"), &ranges));
        assert!(!in_work_hours(parse_hm("13:00"), &ranges)); // 午休缝隙
        assert!(in_work_hours(parse_hm("14:00"), &ranges));
    }

    #[test]
    fn roll_decision_matrix() {
        use RollDecision::*;
        // 焦点变了:无条件开新会话(其余参数不看)
        assert_eq!(roll_decision(false, 0, false, 180, 999), StartNew);
        // 同焦点、不满 30 秒、截图没到点:延续
        assert_eq!(roll_decision(true, 29, false, 180, 0), Continue);
        // 开满 30 秒且用户活跃(idle < 2 个轮询周期):roll
        assert_eq!(roll_decision(true, 30, false, 180, 9), StartNew);
        // 截图到点(间隔短于 30 秒):不满 30 秒也 roll
        assert_eq!(roll_decision(true, 5, true, 180, 0), StartNew);
        // 到点但键鼠已闲:要问媒体断言
        assert_eq!(
            roll_decision(true, 30, false, 180, 10),
            StartNewIfMediaPlaying
        );
        // 挂机检测关闭(阈值 0):永远算在用,直接 roll
        assert_eq!(roll_decision(true, 30, false, 0, 9999), StartNew);
    }

    #[test]
    fn shot_is_due_after_a_full_interval() {
        assert!(shot_is_due(None, 600), "还没截过");
        assert!(!shot_is_due(Some(599), 600));
        assert!(shot_is_due(Some(600), 600));
    }

    #[test]
    fn idle_seal_end_picks_later_signal() {
        let input = Local::now();
        // 无媒体记录:按最后输入
        assert_eq!(idle_seal_end(input, None), input);
        // 媒体活跃晚于输入(被动观看后离开):按媒体
        let later = input + Duration::seconds(300);
        assert_eq!(idle_seal_end(input, Some(later)), later);
        // 媒体记录早于输入(纯挂机):按输入
        let earlier = input - Duration::seconds(300);
        assert_eq!(idle_seal_end(input, Some(earlier)), input);
    }

    /// 域名落盘的闸：非浏览器 / 开关关 / 内部页 / 无 URL（未抓到或继承，调用方
    /// 传 None）→ None；正常网页取规范化域名。隐私关键词那道闸在调用方的 skip 判定里。
    #[test]
    fn stats_host_gates() {
        let u = Some("https://www.GitHub.com/Tomotsugu-dev/Hindsight");
        assert_eq!(stats_host(u, true, true), Some("github.com".into()));
        assert_eq!(stats_host(u, false, true), None, "非浏览器不记");
        assert_eq!(stats_host(u, true, false), None, "开关关不记");
        assert_eq!(
            stats_host(Some("chrome://settings"), true, true),
            None,
            "内部页不是网站"
        );
        assert_eq!(
            stats_host(None, true, true),
            None,
            "继承/未抓到的 URL 由调用方传 None"
        );
    }

    #[test]
    fn inherit_url_only_for_same_browser_app_with_known_url() {
        let cur = FocusState {
            app_name: "Chrome".into(),
            url: Some("https://a.com".into()),
        };
        // 本次没抓到 + 同 app + 有旧 URL:继承,并标记 inherited
        assert_eq!(
            inherit_url(None, true, "Chrome", Some(&cur)),
            (Some("https://a.com".into()), true)
        );
        // 抓到了新 URL:直接用,不算继承
        assert_eq!(
            inherit_url(Some("https://b.com".into()), true, "Chrome", Some(&cur)),
            (Some("https://b.com".into()), false)
        );
        // 换了 app:不继承(焦点已变,该开新会话)
        assert_eq!(inherit_url(None, true, "Safari", Some(&cur)), (None, false));
        // 非浏览器:从不继承
        assert_eq!(
            inherit_url(None, false, "Chrome", Some(&cur)),
            (None, false)
        );
        // 没有当前会话:无从继承
        assert_eq!(inherit_url(None, true, "Chrome", None), (None, false));
        // 旧会话本来就没 URL:没得继承
        let no_url = FocusState {
            app_name: "Chrome".into(),
            url: None,
        };
        assert_eq!(
            inherit_url(None, true, "Chrome", Some(&no_url)),
            (None, false)
        );
    }

    /// 测试用的挂机信号：三个值直接给定。
    struct FakeIdle {
        idle_secs: u64,
        screen_unavailable: bool,
        keepawake: bool,
    }

    impl IdleSource for FakeIdle {
        fn idle_secs(&self) -> u64 {
            self.idle_secs
        }

        fn screen_unavailable(&self) -> bool {
            self.screen_unavailable
        }

        fn display_keepawake_active(&self) -> bool {
            self.keepawake
        }
    }

    /// 测试用的焦点来源：永远读不到窗口，只记被问了几次。
    #[derive(Default)]
    struct NoWindow(std::sync::atomic::AtomicUsize);

    impl FocusSource for NoWindow {
        fn focused_window(&self) -> Result<WindowInfo> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(crate::error::Error::Capture("没有焦点窗口".into()))
        }
    }

    struct Ticked {
        pool: DbPool,
        /// tick 之前正在记录的会话
        id: i64,
        /// tick 之后还在记录的会话；None = 被封口了
        current: Option<i64>,
        /// tick 读了几次焦点
        focus_reads: usize,
    }

    /// 10 分钟前开始记录一段会话，然后用给定的挂机信号跑一次 tick。挂机阈值是默认的 180 秒。
    async fn tick_with(idle: FakeIdle) -> Ticked {
        tick_on(idle, 180, Local::now() - Duration::minutes(10)).await
    }

    /// 同 [`tick_with`]，挂机阈值和当前会话的开始时刻由测试给。
    async fn tick_on(idle: FakeIdle, idle_threshold: u32, started: DateTime<Local>) -> Ticked {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let focus = Arc::new(NoWindow::default());
        let (tx, _rx) = mpsc::channel(8);
        let service = CaptureService::with_sources(
            pool.clone(),
            MemoryHandle::default(),
            30,
            tx,
            focus.clone(),
            Arc::new(idle),
        );
        service.set_idle_threshold(idle_threshold).await;
        let info = WindowInfo {
            app_name: "Code".into(),
            title: "main.rs".into(),
            app_path: None,
            pid: 1,
        };
        let id = activities::insert_new(&pool, &info, started, None, false, None)
            .await
            .unwrap();
        *service.inner.current.lock().await = Some(CurrentSession {
            id,
            focus: FocusState {
                app_name: "Code".into(),
                url: None,
            },
            last_extend_at: Instant::now(),
        });

        tick(&service.inner).await.unwrap();

        let current = service.inner.current.lock().await.as_ref().map(|s| s.id);
        let focus_reads = focus.0.load(std::sync::atomic::Ordering::SeqCst);
        Ticked {
            pool,
            id,
            current,
            focus_reads,
        }
    }

    /// 会话的结束时刻离现在多少秒。
    async fn ended_secs_ago(pool: &DbPool, id: i64) -> i64 {
        use crate::storage::SqliteResultExt;
        let ended: String = pool
            .0
            .call(move |conn| {
                conn.query_row("SELECT ended_at FROM activities WHERE id = ?1", [id], |r| {
                    r.get(0)
                })
                .db()
            })
            .await
            .unwrap();
        let ended = DateTime::parse_from_rfc3339(&ended).unwrap();
        (Local::now() - ended.with_timezone(&Local)).num_seconds()
    }

    #[tokio::test]
    async fn screen_unavailable_seals_at_the_last_input() {
        // 锁屏前 2 分钟没碰键鼠：会话记到最后一次输入，不读焦点
        let t = tick_with(FakeIdle {
            idle_secs: 120,
            screen_unavailable: true,
            keepawake: false,
        })
        .await;
        assert_eq!(t.current, None);
        assert!((ended_secs_ago(&t.pool, t.id).await - 120).abs() <= 2);
        assert_eq!(t.focus_reads, 0);
    }

    #[tokio::test]
    async fn idle_over_the_threshold_seals_at_the_last_input() {
        let t = tick_with(FakeIdle {
            idle_secs: 400,
            screen_unavailable: false,
            keepawake: false,
        })
        .await;
        assert_eq!(t.current, None);
        assert!((ended_secs_ago(&t.pool, t.id).await - 400).abs() <= 2);
        assert_eq!(t.focus_reads, 0);
    }

    #[tokio::test]
    async fn keepawake_keeps_the_session_while_idle() {
        // 在看视频：键鼠超过阈值没动，但播放器要求屏幕别睡，会话继续，照常读焦点
        let t = tick_with(FakeIdle {
            idle_secs: 400,
            screen_unavailable: false,
            keepawake: true,
        })
        .await;
        assert_eq!(t.current, Some(t.id));
        assert_eq!(t.focus_reads, 1);
    }

    /// 会话那一行还在不在。
    async fn row_exists(pool: &DbPool, id: i64) -> bool {
        use crate::storage::SqliteResultExt;
        pool.0
            .call(move |conn| {
                conn.query_row("SELECT COUNT(*) FROM activities WHERE id = ?1", [id], |r| {
                    r.get::<_, i64>(0)
                })
                .db()
            })
            .await
            .unwrap()
            == 1
    }

    #[tokio::test]
    async fn viewing_past_the_limit_counts_nothing_after_the_last_input() {
        // 开着视频睡着了：键鼠满一小时没动，最后一次输入以后开始的会话整条删掉
        let watching = || FakeIdle {
            idle_secs: PASSIVE_VIEWING_LIMIT_SECS,
            screen_unavailable: false,
            keepawake: true,
        };
        let t = tick_with(watching()).await;
        assert_eq!(t.current, None);
        assert_eq!(t.focus_reads, 0);
        assert!(!row_exists(&t.pool, t.id).await);

        // 最后一次输入之前就开始的会话：只记到最后一次输入
        let t = tick_on(watching(), 180, Local::now() - Duration::minutes(70)).await;
        assert_eq!(t.current, None);
        assert!((ended_secs_ago(&t.pool, t.id).await - 3600).abs() <= 2);
    }

    #[tokio::test]
    async fn the_limit_is_off_when_idle_detection_is_off() {
        // 挂机检测关了（阈值 0）：一直算在用，空闲多久都不删
        let t = tick_on(
            FakeIdle {
                idle_secs: PASSIVE_VIEWING_LIMIT_SECS * 2,
                screen_unavailable: false,
                keepawake: false,
            },
            0,
            Local::now() - Duration::minutes(10),
        )
        .await;
        assert_eq!(t.current, Some(t.id));
        assert!(row_exists(&t.pool, t.id).await);
    }

    #[tokio::test]
    async fn idle_under_the_threshold_keeps_the_session() {
        let t = tick_with(FakeIdle {
            idle_secs: 10,
            screen_unavailable: false,
            keepawake: false,
        })
        .await;
        assert_eq!(t.current, Some(t.id));
        assert_eq!(t.focus_reads, 1);
    }

    // ───────────── 隐私分类：不记录 ─────────────

    /// 测试用的焦点来源：前台窗口和浏览器的网址由测试随时换。窗口标题就是应用名。
    #[derive(Default)]
    struct FakeFocus(std::sync::Mutex<(String, Option<String>)>);

    impl FakeFocus {
        fn show(&self, app: &str, url: Option<&str>) {
            *self.0.lock().unwrap() = (app.into(), url.map(Into::into));
        }
    }

    impl FocusSource for FakeFocus {
        fn focused_window(&self) -> Result<WindowInfo> {
            let app = self.0.lock().unwrap().0.clone();
            Ok(WindowInfo {
                title: app.clone(),
                app_name: app,
                app_path: None,
                pid: 1,
            })
        }

        fn read_url(&self, _window: &WindowInfo) -> Option<String> {
            self.0.lock().unwrap().1.clone()
        }
    }

    /// 一个用假焦点来源的采集服务，人一直在电脑前。返回服务、焦点来源、插件收到的消息。
    fn fake_service(
        pool: &DbPool,
    ) -> (CaptureService, Arc<FakeFocus>, mpsc::Receiver<FocusChange>) {
        fake_service_idle(pool, 0)
    }

    /// 同 [`fake_service`]，键鼠已经空闲了 `idle_secs` 秒。
    fn fake_service_idle(
        pool: &DbPool,
        idle_secs: u64,
    ) -> (CaptureService, Arc<FakeFocus>, mpsc::Receiver<FocusChange>) {
        let focus = Arc::new(FakeFocus::default());
        let idle = FakeIdle {
            idle_secs,
            screen_unavailable: false,
            keepawake: false,
        };
        let (tx, rx) = mpsc::channel(8);
        let service = CaptureService::with_sources(
            pool.clone(),
            MemoryHandle::default(),
            30,
            tx,
            focus.clone(),
            Arc::new(idle),
        );
        (service, focus, rx)
    }

    /// 写进库里的活动行：应用和域名，按先后排。
    async fn recorded(pool: &DbPool) -> Vec<(String, Option<String>)> {
        use crate::storage::SqliteResultExt;
        pool.0
            .call(|conn| {
                let mut stmt = conn
                    .prepare("SELECT process_name, url_host FROM activities ORDER BY id")
                    .db()?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .db()?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .db()?;
                Ok(rows)
            })
            .await
            .unwrap()
    }

    /// 隐私应用在前台：不写活动行，也没有正在记录的一段。
    #[tokio::test]
    async fn private_app_is_not_recorded() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        assign_app(&pool, "Signal", "private").await.unwrap();
        let (service, focus, _rx) = fake_service(&pool);

        focus.show("Signal", None);
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await, []);
        assert!(service.inner.current.lock().await.is_none());
    }

    /// 从普通应用切到隐私应用：上一段在这一刻结束，隐私应用不开新的一段。
    #[tokio::test]
    async fn switching_to_a_private_app_ends_the_previous_session() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        assign_app(&pool, "Signal", "private").await.unwrap();
        let (service, focus, _rx) = fake_service(&pool);
        let info = WindowInfo {
            app_name: "Code".into(),
            title: "Code".into(),
            app_path: None,
            pid: 1,
        };
        let started = Local::now() - Duration::minutes(10);
        let id = activities::insert_new(&pool, &info, started, None, false, None)
            .await
            .unwrap();
        *service.inner.current.lock().await = Some(CurrentSession {
            id,
            focus: FocusState {
                app_name: "Code".into(),
                url: None,
            },
            last_extend_at: Instant::now(),
        });

        focus.show("Signal", None);
        tick(&service.inner).await.unwrap();

        assert!(ended_secs_ago(&pool, id).await <= 2, "Code 记到现在");
        assert_eq!(recorded(&pool).await, [("Code".to_string(), None)]);
        assert!(service.inner.current.lock().await.is_none());
    }

    /// 切到隐私应用，插件收到「离开」；一直停在上面，不再重复发。
    #[tokio::test]
    async fn focus_on_a_private_app_sends_away() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        assign_app(&pool, "Signal", "private").await.unwrap();
        let (service, focus, mut rx) = fake_service(&pool);

        focus.show("Code", None);
        tick(&service.inner).await.unwrap();
        focus.show("Signal", None);
        tick(&service.inner).await.unwrap();
        tick(&service.inner).await.unwrap();

        assert_eq!(received(&mut rx), ["Code", "away"]);
    }

    /// 隐私网站不记录，同一个浏览器里别的网站照常记录。
    #[tokio::test]
    async fn private_site_is_not_recorded_but_other_sites_are() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        crate::repo::site_rules::set(&pool, "google.com", "private")
            .await
            .unwrap();
        let (service, focus, _rx) = fake_service(&pool);
        service.set_record_browser_host(true).await;

        focus.show("Firefox", Some("https://gemini.google.com/app"));
        tick(&service.inner).await.unwrap();
        focus.show("Firefox", Some("https://github.com/Tomotsugu-dev"));
        tick(&service.inner).await.unwrap();

        assert_eq!(
            recorded(&pool).await,
            [("Firefox".to_string(), Some("github.com".to_string()))]
        );
    }

    /// 「记录网站域名」关着，也能认出隐私网站：判断用的域名只在内存里，不写进库。
    #[tokio::test]
    async fn private_site_is_found_with_host_recording_off() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        crate::repo::site_rules::set(&pool, "google.com", "private")
            .await
            .unwrap();
        let (service, focus, _rx) = fake_service(&pool);

        focus.show("Firefox", Some("https://gemini.google.com/app"));
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await, []);
    }

    /// 读不到网址时只看应用：浏览器不是隐私的，就照常记录。
    #[tokio::test]
    async fn unknown_url_counts_as_not_private() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        crate::repo::site_rules::set(&pool, "google.com", "private")
            .await
            .unwrap();
        let (service, focus, _rx) = fake_service(&pool);

        focus.show("Firefox", None);
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await, [("Firefox".to_string(), None)]);
    }

    // ───────────── 截图间隔：记录每 30 秒封口，截图另外计时 ─────────────

    /// 把正在记录的那一段的开始往前拨 `secs` 秒。
    async fn age_current(service: &CaptureService, secs: u64) {
        let mut cur = service.inner.current.lock().await;
        cur.as_mut().unwrap().last_extend_at -= std::time::Duration::from_secs(secs);
    }

    /// 截图间隔 10 分钟，同一个窗口待满 30 秒：这一段封口，开下一段。
    #[tokio::test]
    async fn same_window_ends_the_row_every_30_seconds() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service(&pool);
        service.set_interval(600).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();

        age_current(&service, 30).await;
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await.len(), 2);
    }

    /// 不满 30 秒、截图也没到点：还是同一段。
    #[tokio::test]
    async fn same_window_keeps_the_row_before_30_seconds() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service(&pool);
        service.set_interval(600).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();

        age_current(&service, 25).await;
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await.len(), 1);
    }

    /// 距上次该截图过了几秒；None = 还没截过。
    async fn secs_since_shot(service: &CaptureService) -> Option<u64> {
        let last = *service.inner.last_shot_at.lock().await;
        last.map(|t| t.elapsed().as_secs())
    }

    /// 把上次该截图的时刻设成 `secs` 秒前。
    async fn shot_secs_ago(service: &CaptureService, secs: u64) {
        let at = Instant::now() - std::time::Duration::from_secs(secs);
        *service.inner.last_shot_at.lock().await = Some(at);
    }

    /// 封口开的下一段，截图没到点就不截。
    #[tokio::test]
    async fn the_next_row_takes_no_screenshot_before_the_interval() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service(&pool);
        service.set_interval(600).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();
        shot_secs_ago(&service, 30).await;

        age_current(&service, 30).await;
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await.len(), 2);
        assert_eq!(secs_since_shot(&service).await, Some(30));
    }

    /// 同一个窗口，距上次截图满了间隔：开下一段，并截图。
    #[tokio::test]
    async fn same_window_takes_a_screenshot_when_the_interval_is_up() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service(&pool);
        service.set_interval(600).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();
        shot_secs_ago(&service, 600).await;

        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await.len(), 2);
        assert_eq!(secs_since_shot(&service).await, Some(0));
    }

    /// 切换窗口：截图没到点也立刻截。
    #[tokio::test]
    async fn switching_windows_takes_a_screenshot_at_once() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service(&pool);
        service.set_interval(600).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();
        shot_secs_ago(&service, 10).await;

        focus.show("Firefox", None);
        tick(&service.inner).await.unwrap();

        assert_eq!(secs_since_shot(&service).await, Some(0));
    }

    /// 关了「切换窗口时截图」：切换窗口照样开新的一段，但截图没到点就不截。
    #[tokio::test]
    async fn switching_windows_takes_no_screenshot_when_turned_off() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service(&pool);
        service.set_interval(600).await;
        service.set_screenshot_on_switch(false).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();
        shot_secs_ago(&service, 10).await;

        focus.show("Firefox", None);
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await.len(), 2);
        assert_eq!(secs_since_shot(&service).await, Some(10));
    }

    /// 关了「切换窗口时截图」：截图到点时照样截，不管窗口换没换。
    #[tokio::test]
    async fn switching_windows_takes_a_due_screenshot_when_turned_off() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service(&pool);
        service.set_interval(600).await;
        service.set_screenshot_on_switch(false).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();
        shot_secs_ago(&service, 600).await;

        focus.show("Firefox", None);
        tick(&service.inner).await.unwrap();

        assert_eq!(secs_since_shot(&service).await, Some(0));
    }

    /// 键鼠空闲了一会儿（还没到空闲阈值）、也没在播放：满 30 秒也不封口，
    /// 等到了空闲阈值再按最后一次输入封口。
    #[tokio::test]
    async fn idle_user_keeps_the_row_past_30_seconds() {
        let pool = crate::repo::test_util::fresh_test_pool().await;
        let (service, focus, _rx) = fake_service_idle(&pool, 60);
        service.set_interval(600).await;
        focus.show("Code", None);
        tick(&service.inner).await.unwrap();

        age_current(&service, 30).await;
        tick(&service.inner).await.unwrap();

        assert_eq!(recorded(&pool).await.len(), 1);
    }

    /// 记忆库正忙（比如启动时在迁移）：登记截图不等它，马上返回；记忆库空下来以后，截图照样登记进去。
    #[tokio::test]
    async fn registering_a_frame_does_not_wait_for_a_busy_memory_db() {
        use crate::storage::SqliteResultExt;
        let mem = MemoryDb::open_in_memory().await.unwrap();

        // 占住记忆库的连接，直到测试放开它
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let conn = mem.0.clone();
        let busy = tokio::spawn(async move {
            conn.call(move |_| {
                let _ = started_tx.send(());
                let _ = release_rx.recv();
                Ok(())
            })
            .await
        });
        started_rx.await.unwrap();

        let info = WindowInfo {
            app_name: "Code".into(),
            title: "main.rs".into(),
            app_path: None,
            pid: 1,
        };
        let returned = tokio::time::timeout(std::time::Duration::from_secs(1), async {
            register_frame(Some(&mem), "/shots/a.jpg", Local::now(), &info)
        })
        .await;
        release_tx.send(()).unwrap();
        busy.await.unwrap().unwrap();
        assert!(returned.is_ok(), "记忆库忙的时候，登记要马上返回");

        let mut frames = 0;
        for _ in 0..100 {
            frames = mem
                .0
                .call(|c| {
                    c.query_row("SELECT COUNT(*) FROM frames", [], |r| r.get::<_, i64>(0))
                        .db()
                })
                .await
                .unwrap();
            if frames == 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(frames, 1, "记忆库空下来以后，截图登记进去了");
    }
}
