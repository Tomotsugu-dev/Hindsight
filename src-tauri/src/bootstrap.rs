//! 启动期编排 —— 把 `lib.rs::run` 的 setup 闭包业务拆成有名字的步骤。
//!
//! 设计原则：每个 init_* 函数是「失败就启动失败」级别的步骤，返回 `io::Result` 或
//! 各 repo 层的 `Result`；调用方（lib.rs）选择 `.expect()` 让失败变成快速 panic。
//! 后台任务（icon / 内置分类 backfill / cleanup loop）依然在 lib.rs 里 spawn，
//! 因为它们不阻塞启动，spawn 后启动闭包就走完了。
//!
//! 文件还包含原本的 `data_root` / `set_data_root` —— 给 `db_path()` 提供"DB 该开在哪"
//! 这种 chicken-and-egg 信息。

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use tauri::{App, AppHandle, Manager};

use crate::capture::{CaptureService, FocusChange};
use crate::device::{self, DeviceMeta};
use crate::repo::devices;
use crate::repo::settings::Settings;
use crate::storage::downgrade_guard::NewerLayout;
use crate::storage::SqliteResultExt;
use crate::storage::{db_path, DbPool};
use crate::sync::backend_switch::switch_to_drive_if_old_version_signed_in;
use crate::sync::engine::SyncEngine;
use crate::{account, platform, storage};

#[derive(Default, Serialize, Deserialize)]
struct BootstrapFile {
    #[serde(default)]
    data_path: Option<String>,
}

/// Holds the data folder chosen in Settings, so it is read before the database opens. For a
/// release:
///   Windows: `%APPDATA%\Hindsight\bootstrap.json`
///   macOS:   `~/Library/Application Support/Hindsight/bootstrap.json`
///   Linux:   `~/.config/Hindsight/bootstrap.json`
fn config_file() -> Option<PathBuf> {
    Some(platform::config_dir()?.join("bootstrap.json"))
}

/// The data folder when none is chosen: [`platform::APP_DIR`] in the system data folder.
fn default_data_root() -> PathBuf {
    dirs::data_dir()
        .map(|p| p.join(platform::APP_DIR))
        .unwrap_or_else(|| PathBuf::from("hindsight-data"))
}

/// Returns the data folder in use: `HINDSIGHT_DATA_DIR` if set, then the folder chosen in Settings,
/// then the default.
///
/// The variable is for running two instances on one computer as two devices. Releases do not set
/// it.
pub fn data_root() -> PathBuf {
    if let Ok(env_path) = std::env::var("HINDSIGHT_DATA_DIR") {
        let trimmed = env_path.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(path) = read_custom_data_path() {
        if !path.as_os_str().is_empty() {
            return path;
        }
    }
    default_data_root()
}

fn read_custom_data_path() -> Option<PathBuf> {
    let cfg = config_file()?;
    let s = fs::read_to_string(&cfg).ok()?;
    let b: BootstrapFile = serde_json::from_str(&s).ok()?;
    b.data_path
        .filter(|p| !p.trim().is_empty())
        .map(PathBuf::from)
}

/// 写入新的数据根（不会自动迁移已有数据，下次启动生效）。
pub fn set_data_root(path: &str) -> io::Result<()> {
    let cfg = config_file()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "找不到系统配置目录"))?;
    if let Some(parent) = cfg.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = BootstrapFile {
        data_path: Some(path.to_string()),
    };
    let s = serde_json::to_string_pretty(&body).map_err(|e| io::Error::other(e.to_string()))?;
    fs::write(&cfg, s)
}

// ─────────────────────────────────────────────────────────────────
//  启动 init 步骤
// ─────────────────────────────────────────────────────────────────

/// 第 1 步：装载 device.json + 处理多账号 legacy DB 迁移 + active_uid 日志。
///
/// 必须在打开 DB 之前调（device.json 决定 device_id；active_uid 决定 db_path 选哪份）。
pub async fn init_self_identity() -> io::Result<DeviceMeta> {
    let dev_meta = device::ensure_loaded()?.clone();
    log::info!("device_id: {}", dev_meta.device_id);

    // 多账号：处理老安装升级 / sign-in 后未重启的延迟迁移；之后 db_path()
    // 才知道开哪份 DB（hindsight.sqlite vs hindsight.<uid>.sqlite）。
    let root = data_root();
    if let Err(e) = account::migrate_legacy_db(&root).await {
        log::warn!("legacy DB 迁移失败（继续使用现有 DB）: {e}");
    }
    account::set_db_uid_for_this_run();
    if let Some(uid) = account::active_uid() {
        log::info!("active_uid: {uid}");
    }
    Ok(dev_meta)
}

/// 第 2 步：打开 DB + 跑 migrations + 写当前 device 行 + 修 v8 之前的 'local' device_id。
///
/// 返回开好的连接池给后续 init 复用。
pub async fn init_database(dev_meta: &DeviceMeta) -> crate::error::Result<DbPool> {
    let path = db_path()?;
    log::info!("数据库路径: {}", path.display());

    let pool = DbPool::open(&path).await?;
    storage::migrations::run(&pool).await?;
    account::backfill_drive_account(&pool, account::active_uid().as_deref()).await?;
    if switch_to_drive_if_old_version_signed_in(&pool, &dev_meta.device_id).await? {
        log::info!("sync: an older version signed in to Google here; switched back to Drive");
    }

    devices::upsert_self(
        &pool,
        dev_meta.device_id.clone(),
        dev_meta.display_name.clone(),
        dev_meta.color.clone(),
        dev_meta.icon.clone(),
        dev_meta.os.clone(),
    )
    .await?;

    // v8 之前硬编码的 'local' device_id 改成真实 self id（幂等，对老数据一次性生效）
    let self_id_for_fix = dev_meta.device_id.clone();
    let migration = pool
        .0
        .call(move |conn| {
            let n = conn
                .execute(
                    "UPDATE activities SET device_id = ?1 WHERE device_id = 'local'",
                    rusqlite::params![self_id_for_fix],
                )
                .db()?;
            if n > 0 {
                log::info!("把 {} 条 v8 之前的历史活动 device_id 改为 self", n);
            }
            Ok(())
        })
        .await;
    if let Err(e) = migration {
        // 这次 migration 是 best-effort——失败不阻塞启动，但要留痕。失败后下次启动
        // 还会再跑（条件不变 + 没成功改过的行还在），所以是幂等的，长期收敛。
        log::warn!("v8 device_id migration 失败（下次启动会重试）: {e}");
    }
    Ok(pool)
}

/// Shows a dialog that says a newer version of Hindsight has upgraded the main database and asks
/// the user to update to `newer.app_version` or later, and quits when the user clicks OK.
///
/// It is called on the main thread at start. The event loop is then inside its start callback,
/// and handles nothing else until the callback returns. The blocking dialog of
/// `tauri-plugin-dialog` waits for the event loop to show it, so it would hang, and
/// [`show_error`] is used instead. The app language is in the main database, which cannot be
/// read, so the system language is used.
pub fn refuse_newer_database(newer: &NewerLayout) -> ! {
    let text = newer_database_message(platform::system_language(), newer.app_version.as_deref());
    show_error(&text);
    std::process::exit(1);
}

/// Shows `text` in a blocking dialog, and returns when the user clicks OK.
#[cfg(not(target_os = "linux"))]
fn show_error(text: &str) {
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("Backglance")
        .set_description(text)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

/// Shows `text` in a blocking dialog, and returns when the user clicks OK.
///
/// On Linux, rfd hands the dialog to another thread and waits until it is shown. But this thread
/// holds the GTK main loop now, so that thread cannot run it and waits too. Each waits for the
/// other, and the app hangs. So GTK shows the dialog on this thread.
#[cfg(target_os = "linux")]
fn show_error(text: &str) {
    use gtk::prelude::*;
    let dialog = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::MODAL,
        gtk::MessageType::Error,
        gtk::ButtonsType::Ok,
        text,
    );
    dialog.set_title("Backglance");
    dialog.run();
}

/// The text of the [`refuse_newer_database`] dialog. `lang` is one of the six from
/// [`platform::system_language`], and any other value gets English. `app_version` is the oldest
/// version to install; without it, the text asks the user to update to the latest version.
fn newer_database_message(lang: &str, app_version: Option<&str>) -> String {
    match (lang, app_version) {
        ("zh", Some(v)) => format!(
            "本机数据库被更新版本的 Backglance 升级过，当前版本的 Backglance 已经不支持本机数据库，\
             请更新到 {v} 版本以上的 Backglance。"
        ),
        ("zh", None) => "本机数据库被更新版本的 Backglance 升级过，当前版本的 Backglance 已经不支持本机数据库，\
                         请更新到最新版本的 Backglance。"
            .to_string(),
        ("tw", Some(v)) => format!(
            "本機資料庫已被較新版本的 Backglance 升級，目前版本的 Backglance 已不支援本機資料庫，\
             請更新到 {v} 以上版本的 Backglance。"
        ),
        ("tw", None) => "本機資料庫已被較新版本的 Backglance 升級，目前版本的 Backglance 已不支援本機資料庫，\
                         請更新到最新版本的 Backglance。"
            .to_string(),
        ("ja", Some(v)) => format!(
            "このコンピューターのデータベースは新しいバージョンの Backglance でアップグレードされたため、\
             このバージョンの Backglance では使えません。Backglance {v} 以降に更新してください。"
        ),
        ("ja", None) => "このコンピューターのデータベースは新しいバージョンの Backglance でアップグレードされたため、\
                         このバージョンの Backglance では使えません。最新バージョンの Backglance に更新してください。"
            .to_string(),
        ("pt", Some(v)) => format!(
            "O banco de dados deste computador foi atualizado por uma versão mais nova do Backglance, \
             e esta versão do Backglance não oferece mais suporte a ele. Atualize para o Backglance {v} ou posterior."
        ),
        ("pt", None) => "O banco de dados deste computador foi atualizado por uma versão mais nova do Backglance, \
                         e esta versão do Backglance não oferece mais suporte a ele. \
                         Atualize para a versão mais recente do Backglance."
            .to_string(),
        ("es", Some(v)) => format!(
            "La base de datos de este equipo fue actualizada por una versión más reciente de Backglance, \
             y esta versión de Backglance ya no la admite. Actualiza a Backglance {v} o posterior."
        ),
        ("es", None) => "La base de datos de este equipo fue actualizada por una versión más reciente de Backglance, \
                         y esta versión de Backglance ya no la admite. \
                         Actualiza a la versión más reciente de Backglance."
            .to_string(),
        (_, Some(v)) => format!(
            "The database on this computer was upgraded by a newer version of Backglance, \
             and this version of Backglance no longer supports it. Update to Backglance {v} or later."
        ),
        (_, None) => "The database on this computer was upgraded by a newer version of Backglance, \
                      and this version of Backglance no longer supports it. \
                      Update to the latest version of Backglance."
            .to_string(),
    }
}

/// 第 3 步：构造 [`CaptureService`] 并按当前 settings 配置一次。
/// 不在这里 start —— 调用方根据 settings.capture_enabled 决定是否启动。
pub async fn init_capture_service(
    pool: DbPool,
    memory: crate::memory::MemoryHandle,
    cfg: &Settings,
    focus_tx: tokio::sync::mpsc::Sender<FocusChange>,
) -> Arc<CaptureService> {
    let svc = Arc::new(CaptureService::new(
        pool,
        memory,
        cfg.capture_interval_seconds,
        focus_tx,
    ));
    svc.set_work_hours(cfg.work_hours_enabled, cfg.work_ranges.clone())
        .await;
    svc.set_screenshot_config(
        // screenshot_enabled 独立开关——capture_enabled=true 控整 service 跑不跑，
        // screenshot_enabled=false 时窗口活动照常落库，仅跳过 take_screenshot
        cfg.screenshot_enabled,
        cfg.screenshot_path.clone(),
        // 存档规格(screen-memory.md L2 定案):上限 2880、q85、Lanczos3。
        // 1× 屏(QHD 2560)从此原生存储,14-16px 正文以原生像素进 OCR;
        // 旧 1280/q80 对 1× 屏的文字是不可逆毁灭,历史无法回填。
        2880,
        2880,
        85,
    )
    .await;
    svc.set_privacy_keywords(
        cfg.privacy_url_keywords.clone(),
        cfg.privacy_app_keywords.clone(),
    )
    .await;
    svc.set_record_browser_host(cfg.record_browser_host).await;
    svc.set_screenshot_on_switch(cfg.screenshot_on_switch).await;
    svc.set_idle_threshold(cfg.idle_threshold_seconds).await;
    svc.set_ignore_rules(cfg.ignore_rules.clone()).await;
    if cfg.capture_enabled {
        svc.start().await;
    }
    svc
}

/// Step 4: starts the sync engine. The engine checks sign-in itself and skips
/// every round while signed out, so it starts unconditionally and begins
/// pushing once the user signs in. `mem` is the memory database, for the
/// optional chat and screen-memory uploads.
pub async fn init_sync_engine(pool: DbPool, mem: crate::memory::MemoryHandle) -> Arc<SyncEngine> {
    let sync_engine = Arc::new(SyncEngine::new(pool, mem).await);
    sync_engine.start().await;
    sync_engine
}

/// 安装系统托盘 + 主窗口的 close handler。
///
/// 抽出来是为了让 `lib.rs::run` 的 setup 闭包瘦身：托盘的 builder 链 + close
/// 行为切换是稳定的"一次性安装"逻辑，跟启动数据流编排关系不大。
///
/// 关闭按钮行为：默认 X = 隐藏到托盘，用户在「设置 → 常规」可改成真正退出
/// （[`crate::MINIMIZE_TO_TRAY`] 控制，settings 改完 store 同步给这里读）。
/// 真正的"退出"在托盘右键菜单。
pub fn install_tray_and_window(app: &mut App) -> tauri::Result<()> {
    let handle = app.handle().clone();

    if let Some(main_window) = handle.get_webview_window("main") {
        platform::apply_window_tweaks(&main_window);
        // 此时窗口还没显示：按文本大小和屏幕工作区调好尺寸，用户看不到跳变
        platform::fit_main_window(&main_window);
        install_window_handlers(&main_window);
    }

    install_tray_icon(app)
}

/// 主窗口「收起态」几何记忆（逻辑坐标 x, y, w, h）。macOS 关窗销毁路线里，
/// 重建时用它还原用户上次的窗口位置尺寸；只存内存——app 重启回到 tauri.conf
/// 默认，与旧行为一致。
static MAIN_GEOMETRY: std::sync::Mutex<Option<(f64, f64, f64, f64)>> = std::sync::Mutex::new(None);

fn remember_geometry(win: &tauri::WebviewWindow) {
    let (Ok(pos), Ok(size), Ok(scale)) =
        (win.outer_position(), win.inner_size(), win.scale_factor())
    else {
        return;
    };
    let p = pos.to_logical::<f64>(scale);
    let s = size.to_logical::<f64>(scale);
    *MAIN_GEOMETRY.lock().unwrap() = Some((p.x, p.y, s.width, s.height));
}

/// 主窗口事件（初建与重建的窗口都要装）。
///
/// X 关闭（托盘模式）：
/// - macOS：记住几何后**放行销毁**——webview 全家（WebContent / Graphics /
///   AutoFill / Networking 辅助进程，实测约 250MB）整块归还系统；app 靠
///   `platform::handle_run_event` 的 prevent_exit 留在托盘，重开走
///   [`show_or_recreate_main`] 重建（进程重生实测秒内）。
/// - Windows：传统 prevent_close + hide，然后**挂起** webview（TrySuspend，
///   Edge 睡眠标签页机制）：渲染进程脚本全停、工作集交给 OS 回收。销毁重建
///   在 WebView2 上是整个浏览器进程族冷启，代价倒挂，故不销毁。
///
/// 最小化（仅 Windows 有动作）：挂起；还原：恢复。macOS 最小化时 WKWebView
/// 自带渲染停止 + 亚秒定时器节流（实测），无需干预。
///
/// 非托盘模式：关主窗口就退出 app。插件后台窗口开着时，app 不会自己退出。
fn install_window_handlers(window: &tauri::WebviewWindow) {
    let win = window.clone();
    window.on_window_event(move |event| match event {
        tauri::WindowEvent::CloseRequested { api, .. }
            if crate::MINIMIZE_TO_TRAY.load(std::sync::atomic::Ordering::Relaxed) =>
        {
            // macOS：连 Dock 图标一起收，"关窗 = 收进右上角托盘"才成立
            platform::set_dock_icon_visible(win.app_handle(), false);
            if cfg!(target_os = "macos") {
                remember_geometry(&win);
                log::info!("关窗销毁 webview（托盘模式），重开时重建");
            } else {
                api.prevent_close();
                let _ = win.hide();
                platform::schedule_webview_suspend(&win);
            }
        }
        tauri::WindowEvent::CloseRequested { .. } => win.app_handle().exit(0),
        // Windows：最小化 → 挂起，还原 → 恢复。Resized 高频触发，但 resume
        // 内部有"确实请求过挂起才动手"的原子门，拖拽缩放不会反复跨线程调 COM。
        tauri::WindowEvent::Resized(_) => {
            if win.is_minimized().unwrap_or(false) {
                platform::schedule_webview_suspend(&win);
            } else {
                platform::resume_webview_if_suspended(&win);
            }
        }
        _ => {}
    });
}

/// Whether this launch should stay silent: only when it was started by autostart
/// and the user did not ask to show the window.
pub fn silent_autostart(launched_by_autostart: bool, show_window_on_auto_start: bool) -> bool {
    launched_by_autostart && !show_window_on_auto_start
}

/// 托盘 / Dock Reopen / 单实例二次启动的「显示主窗口」：窗口还在就恢复并聚焦；
/// 已被销毁（macOS 关窗销毁路线）就按 tauri.conf 的主窗口配置重建。
pub fn show_or_recreate_main(app: &AppHandle) {
    platform::set_dock_icon_visible(app, true);
    if let Some(w) = app.get_webview_window("main") {
        platform::resume_webview_if_suspended(&w);
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let t = std::time::Instant::now();
    let Some(cfg) = app
        .config()
        .app
        .windows
        .iter()
        .find(|c| c.label == "main")
        .cloned()
    else {
        log::error!("重建主窗口失败：配置里没有 label=main 的窗口");
        return;
    };
    let geom = *MAIN_GEOMETRY.lock().unwrap();
    let built = tauri::WebviewWindowBuilder::from_config(app, &cfg).and_then(|mut b| {
        // tauri.conf sets the main window to be hidden by default,
        // so we explicitly make it visible here.
        b = b.visible(true);
        if let Some((x, y, w, h)) = geom {
            b = b.position(x, y).inner_size(w, h);
        }
        b.build()
    });
    match built {
        Ok(w) => {
            platform::apply_window_tweaks(&w);
            install_window_handlers(&w);
            let _ = w.set_focus();
            log::info!(
                "主窗口重建完成（Rust 侧 {}ms，前端装载另计）",
                t.elapsed().as_millis()
            );
        }
        Err(e) => log::error!("重建主窗口失败: {e}"),
    }
}

/// 托盘菜单项句柄——存进 app state，让前端切 UI 语言后能 `set_text` 更新文案。
pub struct TrayMenu {
    show: tauri::menu::MenuItem<tauri::Wry>,
    quit: tauri::menu::MenuItem<tauri::Wry>,
}

/// 托盘文案按语言取一套。启动时 lang 来自 [`crate::platform::system_language`]，
/// 运行时由前端经 [`set_tray_labels`] 传 i18n 译文覆盖。
fn tray_labels(lang: &str) -> (&'static str, &'static str) {
    match lang {
        "ja" => ("メインウィンドウを表示", "終了"),
        "en" => ("Show Window", "Quit"),
        "tw" => ("顯示主視窗", "退出"),
        "pt" => ("Mostrar janela", "Sair"),
        "es" => ("Mostrar ventana", "Salir"),
        _ => ("显示主窗口", "退出"),
    }
}

/// 前端切 UI 语言后调用，把托盘菜单文案同步成对应语言。
#[tauri::command]
pub fn set_tray_labels(
    state: tauri::State<'_, TrayMenu>,
    show: String,
    quit: String,
) -> Result<(), String> {
    state.show.set_text(show).map_err(|e| e.to_string())?;
    state.quit.set_text(quit).map_err(|e| e.to_string())?;
    Ok(())
}

/// 托盘图标的两张图：平时的，和右上角带点的。用户还没点开过「设置 → 插件」时用带点的。
pub struct TrayIcons {
    tray: tauri::tray::TrayIcon,
    plain: tauri::image::Image<'static>,
    dotted: tauri::image::Image<'static>,
    as_template: bool,
}

/// 托盘和任务栏上的点的颜色。macOS 的托盘图标是 template，那里的点由系统按菜单栏上色。
const DOT_COLOR: [u8; 3] = [255, 59, 48];

/// 加上或去掉托盘图标上的点，以及任务栏按钮上的红点（Windows）。
#[tauri::command]
pub fn set_plugins_badge(
    window: tauri::Window,
    icons: tauri::State<'_, TrayIcons>,
    show: bool,
) -> Result<(), String> {
    let icon = if show { &icons.dotted } else { &icons.plain };
    // 只用 set_icon 的话，macOS 上图标不再是 template
    icons
        .tray
        .set_icon_with_as_template(Some(icon.clone()), icons.as_template)
        .map_err(|e| e.to_string())?;
    platform::set_taskbar_dot(&window, show.then(|| dot_image(32, DOT_COLOR)))
        .map_err(|e| e.to_string())
}

/// 返回在 `icon` 右上角画了点的图。点外面挖空一圈，点和图标才分得开。
fn with_dot(icon: &tauri::image::Image<'_>, color: [u8; 3]) -> tauri::image::Image<'static> {
    let width = icon.width();
    let size = width as f32;
    let radius = size * 0.16;
    let center = (size - radius, radius);
    let clear = radius + size * 0.07;
    let mut rgba = icon.rgba().to_vec();
    paint_dot(&mut rgba, width, center, radius, clear, color);
    tauri::image::Image::new_owned(rgba, width, icon.height())
}

/// Returns a `size` × `size` image with only a round dot.
fn dot_image(size: u32, color: [u8; 3]) -> tauri::image::Image<'static> {
    let mut rgba = vec![0; (size * size * 4) as usize];
    let half = size as f32 / 2.0;
    paint_dot(&mut rgba, size, (half, half), half - 0.5, half - 0.5, color);
    tauri::image::Image::new_owned(rgba, size, size)
}

/// 在 `rgba` 上画圆心 `(cx, cy)`、半径 `radius` 的点，点外面到 `clear` 为止挖空。
fn paint_dot(
    rgba: &mut [u8],
    width: u32,
    (cx, cy): (f32, f32),
    radius: f32,
    clear: f32,
    color: [u8; 3],
) {
    for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i as u32 % width) as f32 + 0.5;
        let y = (i as u32 / width) as f32 + 0.5;
        let distance = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
        // 边上留半个像素过渡，不然有锯齿
        let below = pixel[3] as f32 / 255.0 * (distance - clear + 0.5).clamp(0.0, 1.0);
        let dot = (radius + 0.5 - distance).clamp(0.0, 1.0);
        let alpha = dot + below * (1.0 - dot);
        if alpha > 0.0 {
            for (channel, &target) in pixel[..3].iter_mut().zip(&color) {
                let mixed = target as f32 * dot + *channel as f32 * below * (1.0 - dot);
                *channel = (mixed / alpha).round() as u8;
            }
        }
        pixel[3] = (alpha * 255.0).round() as u8;
    }
}

/// 系统托盘：图标用主窗口同款。左键单击 toggle 显示 / 隐藏；
/// 右键 / 菜单提供"显示主窗口" + "退出"。退出走 app.exit(0)。
fn install_tray_icon(app: &mut App) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    use tauri::tray::TrayIconBuilder;

    // 启动时按系统 locale 取初始文案；webview 加载后前端会 set_tray_labels 同步到实际 UI 语言
    let (show_label, quit_label) = tray_labels(crate::platform::system_language());
    let show_item = MenuItemBuilder::with_id("show", show_label).build(app)?;
    let quit_item = MenuItemBuilder::with_id("quit", quit_label).build(app)?;
    let menu = MenuBuilder::new(app)
        .item(&show_item)
        .separator()
        .item(&quit_item)
        .build()?;

    // 存句柄给 set_tray_labels 用（MenuItem 是 Arc 句柄，clone 廉价）
    app.manage(TrayMenu {
        show: show_item.clone(),
        quit: quit_item.clone(),
    });

    // macOS 菜单栏图标必须是 template image（纯黑 + alpha 的单色剪影，
    // icons/tray-icon-macos.png 由 app 图标的眼睛图形按亮度抠出）：
    // icon_as_template 让系统按菜单栏明暗自动渲染黑 / 白 + 选中态反色。
    // 直接塞彩色 app 图标的话在菜单栏里是一块彩色方糖，不符合 macOS HIG。
    #[cfg(all(target_os = "macos", not(debug_assertions)))]
    let (tray_icon, as_template) = (
        tauri::image::Image::from_bytes(include_bytes!("../icons/tray-icon-macos.png"))?,
        true,
    );
    // 其它平台保持彩色 app 图标（Windows 托盘本来就该彩色）。
    // 启动期失败需快速失败：Tauri 总会带默认窗口图标，缺失意味着打包资源错误。
    #[cfg(all(not(target_os = "macos"), not(debug_assertions)))]
    let (tray_icon, as_template) = (
        app.default_window_icon()
            .cloned()
            .expect("default_window_icon 必存在（Tauri 资源缺失）")
            .to_owned(),
        false,
    );
    // A debug build has icons of its own, so it is easy to tell from a release running beside it:
    // a template with DEV along the bottom on macOS, the app icon with an orange DEV band
    // elsewhere. Releases do not compile this, so the two images are not in the release binary
    #[cfg(debug_assertions)]
    let (tray_icon, as_template) = if cfg!(target_os = "macos") {
        let icon = include_bytes!("../icons/dev/tray-macos.png");
        (tauri::image::Image::from_bytes(icon)?, true)
    } else {
        let icon = include_bytes!("../icons/dev/tray.png");
        (tauri::image::Image::from_bytes(icon)?, false)
    };

    let tray = TrayIconBuilder::with_id("hindsight-tray")
        .icon(tray_icon.clone())
        // 非 macOS 平台此标志被忽略
        .icon_as_template(as_template)
        .tooltip(platform::DISPLAY_NAME)
        .menu(&menu)
        // 左键不弹菜单（留给 toggle 显隐）；菜单只在右键 / macOS 上 showMenu 时弹
        .show_menu_on_left_click(false)
        .on_menu_event(handle_tray_menu_event)
        .on_tray_icon_event(handle_tray_icon_event)
        .build(app)?;
    app.manage(TrayIcons {
        tray,
        dotted: with_dot(&tray_icon, DOT_COLOR),
        plain: tray_icon,
        as_template,
    });
    Ok(())
}

fn handle_tray_menu_event(app: &AppHandle, event: tauri::menu::MenuEvent) {
    match event.id.as_ref() {
        // show_or_recreate_main 内部先恢复 Dock 图标再 show——Accessory 下
        // set_focus 抢不到前台
        "show" => show_or_recreate_main(app),
        "quit" => app.exit(0),
        _ => {}
    }
}

fn handle_tray_icon_event(tray: &tauri::tray::TrayIcon, event: tauri::tray::TrayIconEvent) {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
    if let TrayIconEvent::Click {
        button: MouseButton::Left,
        button_state: MouseButtonState::Up,
        ..
    } = event
    {
        let app = tray.app_handle();
        match app.get_webview_window("main") {
            // 可见且未最小化 → 收起（隐藏 + Windows 挂起）；
            // 最小化中的窗口走 else 分支：unminimize + 恢复
            Some(w) if w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false) => {
                let _ = w.hide();
                platform::set_dock_icon_visible(app, false);
                platform::schedule_webview_suspend(&w);
            }
            // 隐藏中 / 已销毁（macOS 关窗后）→ 唤起或重建
            _ => show_or_recreate_main(app),
        }
    }
}

/// Moves autostart from the LaunchAgent that versions before 0.7.8 used to a login item.
///
/// Those versions wrote `~/Library/LaunchAgents/hindsight.plist` (named after the package) when
/// autostart was on. The plugin no longer manages the file: left in place, it starts the app a
/// second time, and it makes the login item show the developer's name.
///
/// The file exists only if the user turned autostart on in an older version, so after removing it
/// this adds the login item again. That goes through System Events and may ask for permission
/// once. If the user refuses, autostart stays off until they turn it on again in Settings.
///
/// Debug builds skip this: the file belongs to the installed release, and the new login item would
/// start the debug build.
#[cfg(target_os = "macos")]
pub fn migrate_autostart_launch_agent(app: &AppHandle) {
    if cfg!(debug_assertions) {
        return;
    }
    let Some(home) = dirs::home_dir() else {
        return;
    };
    let plist = home.join("Library/LaunchAgents/hindsight.plist");
    if !plist.exists() {
        return;
    }
    if let Err(e) = fs::remove_file(&plist) {
        log::warn!("autostart 迁移：删除旧 LaunchAgent plist 失败: {e}");
        return;
    }
    use tauri_plugin_autostart::ManagerExt;
    match app.autolaunch().enable() {
        Ok(()) => log::info!("autostart 已迁移：LaunchAgent → 登录项（登录项列表显示应用名）"),
        Err(e) => log::warn!("autostart 迁移：登录项注册失败（需用户在设置里重开自启）: {e}"),
    }
}

/// 非 macOS 平台：no-op（LaunchAgent 是 macOS 独有机制）。
#[cfg(not(target_os = "macos"))]
pub fn migrate_autostart_launch_agent(_app: &AppHandle) {}

/// Runs the startup backfills in the background: pair cross-OS aliases, then
/// assign built-in categories, in that order. Both skip what already exists,
/// so every launch after the first costs a few queries. Nothing waits for it.
pub fn spawn_backfill_tasks(pool: DbPool) {
    tokio::spawn(async move {
        // 必须**顺序**跑：先跨 OS 别名配对，再内置分类回填。pair_existing 会把
        // Win "chrome.exe" 这类默认 solo 组合并到 canonical "Google Chrome"，让
        // 随后的 builtin backfill 看到的已经是 canonical 组（display_name =
        // canonical name 才能命中 [builtin_categories] 字典）。拆成两个并发 task
        // 会竞态：builtin 先跑就按非 canonical 名匹配、全部落空，应用整个会话
        // 保持未分类。两者都幂等，重启重跑零代价。
        match crate::repo::cross_os_aliases::pair_existing(&pool).await {
            Ok(n) if n > 0 => {
                log::info!("cross-OS alias backfill: 合并 {n} 个 app_group_member")
            }
            Ok(_) => {}
            Err(e) => log::warn!("cross-OS alias backfill 失败: {e}"),
        }

        match crate::repo::builtin_categories::backfill_builtin_categories(&pool).await {
            Ok(n) if n > 0 => {
                log::info!("builtin category backfill: 自动归类 {n} 个 app_group")
            }
            Ok(_) => {}
            Err(e) => log::warn!("builtin category backfill 失败: {e}"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{dot_image, silent_autostart, tray_labels, with_dot};

    // 点在右上角，点外面一圈是空的，离点远的像素不变
    #[test]
    fn the_dot_goes_in_the_top_right_corner() {
        let gray = [100, 100, 100, 255];
        let icon = tauri::image::Image::new_owned(gray.repeat(44 * 44), 44, 44);
        let dotted = with_dot(&icon, [255, 0, 0]);
        let at = |x: usize, y: usize| &dotted.rgba()[(y * 44 + x) * 4..][..4];

        assert_eq!(at(36, 7), [255, 0, 0, 255]);
        assert_eq!(at(36, 16)[3], 0);
        assert_eq!(at(10, 30), gray);
    }

    // 调试版的两张托盘图标都能解码。macOS 那张和正式版一样大、只有黑色：系统按菜单栏的
    // 明暗给 template 图上色，带了别的颜色就不是单色了
    #[test]
    fn debug_tray_icons_decode_and_the_macos_one_is_a_template() {
        use tauri::image::Image;
        let release = Image::from_bytes(include_bytes!("../icons/tray-icon-macos.png")).unwrap();
        let dev = Image::from_bytes(include_bytes!("../icons/dev/tray-macos.png")).unwrap();
        assert_eq!(
            (dev.width(), dev.height()),
            (release.width(), release.height())
        );
        assert!(dev.rgba().chunks(4).all(|pixel| pixel[..3] == [0, 0, 0]));
        Image::from_bytes(include_bytes!("../icons/dev/tray.png")).unwrap();
    }

    // 任务栏上的点占满整张图，角上是空的
    #[test]
    fn the_taskbar_dot_fills_its_image() {
        let dot = dot_image(32, [255, 0, 0]);
        let at = |x: usize, y: usize| &dot.rgba()[(y * 32 + x) * 4..][..4];

        assert_eq!(at(16, 16), [255, 0, 0, 255]);
        assert_eq!(at(16, 1)[3], 255);
        assert_eq!(at(0, 0)[3], 0);
    }

    // system_language 返回的每种语言，托盘文案都和前端的 tray.show / tray.quit 一样。
    // 前端加了新语言、这里没跟上时，语言数对不上，测试挂掉
    #[test]
    fn tray_labels_match_every_system_language() {
        let cases = [
            ("zh", ("显示主窗口", "退出")),
            ("tw", ("顯示主視窗", "退出")),
            ("ja", ("メインウィンドウを表示", "終了")),
            ("pt", ("Mostrar janela", "Sair")),
            ("es", ("Mostrar ventana", "Salir")),
            ("en", ("Show Window", "Quit")),
        ];
        for (lang, labels) in cases {
            assert_eq!(tray_labels(lang), labels, "{lang}");
        }

        let locales = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/i18n/locales");
        let count = std::fs::read_dir(locales)
            .unwrap()
            .filter(|entry| {
                entry.as_ref().unwrap().path().extension() == Some(std::ffi::OsStr::new("json"))
            })
            .count();
        assert_eq!(
            count,
            cases.len(),
            "前端的语言数变了：tray_labels 和 system_language 也要加上新语言"
        );
    }

    // 用户手动启动：不管「静默启动」开没开，都要看到窗口
    #[test]
    fn manual_launch_is_never_silent() {
        assert!(!silent_autostart(false, false));
        assert!(!silent_autostart(false, true));
    }

    // 开机拉起 + 设置要求显示：窗口照常出现
    #[test]
    fn autostart_is_not_silent_when_setting_asks_for_window() {
        assert!(!silent_autostart(true, true));
    }

    // 开机拉起 + 设置不要求显示：窗口不出现，只留托盘
    #[test]
    fn autostart_is_silent_when_setting_does_not_ask_for_window() {
        assert!(silent_autostart(true, false));
    }

    // 调试版（npm run tauri dev）的 bootstrap.json 和默认数据目录都在 Hindsight Dev 里。
    // 和装好的正式版同时开时，不读写同一份数据库，在调试版里改数据目录也不会改到正式版
    #[test]
    #[cfg(debug_assertions)]
    fn debug_builds_keep_their_files_apart_from_the_release() {
        use super::{config_file, default_data_root};
        let dev = std::path::Path::new("Hindsight Dev");
        assert!(config_file().unwrap().ends_with(dev.join("bootstrap.json")));
        assert!(default_data_root().ends_with(dev));
    }

    // 主库被更新版本升级过时对话框的文字：六种语言，有要装的版本就写出来，没有就请用户更新到
    // 最新版本；认不出的语言用英文
    #[test]
    fn newer_database_message_per_language() {
        use super::newer_database_message;
        let v = Some("0.13.0");
        assert_eq!(
            newer_database_message("zh", v),
            "本机数据库被更新版本的 Backglance 升级过，当前版本的 Backglance 已经不支持本机数据库，\
             请更新到 0.13.0 版本以上的 Backglance。"
        );
        assert_eq!(
            newer_database_message("zh", None),
            "本机数据库被更新版本的 Backglance 升级过，当前版本的 Backglance 已经不支持本机数据库，\
             请更新到最新版本的 Backglance。"
        );
        assert_eq!(
            newer_database_message("tw", v),
            "本機資料庫已被較新版本的 Backglance 升級，目前版本的 Backglance 已不支援本機資料庫，\
             請更新到 0.13.0 以上版本的 Backglance。"
        );
        assert_eq!(
            newer_database_message("en", v),
            "The database on this computer was upgraded by a newer version of Backglance, \
             and this version of Backglance no longer supports it. Update to Backglance 0.13.0 or later."
        );
        assert_eq!(
            newer_database_message("en", None),
            "The database on this computer was upgraded by a newer version of Backglance, \
             and this version of Backglance no longer supports it. Update to the latest version of Backglance."
        );
        assert_eq!(
            newer_database_message("ja", v),
            "このコンピューターのデータベースは新しいバージョンの Backglance でアップグレードされたため、\
             このバージョンの Backglance では使えません。Backglance 0.13.0 以降に更新してください。"
        );
        assert_eq!(
            newer_database_message("pt", v),
            "O banco de dados deste computador foi atualizado por uma versão mais nova do Backglance, \
             e esta versão do Backglance não oferece mais suporte a ele. Atualize para o Backglance 0.13.0 ou posterior."
        );
        assert_eq!(
            newer_database_message("es", v),
            "La base de datos de este equipo fue actualizada por una versión más reciente de Backglance, \
             y esta versión de Backglance ya no la admite. Actualiza a Backglance 0.13.0 o posterior."
        );
        for lang in ["tw", "ja", "pt", "es"] {
            let latest = newer_database_message(lang, None);
            assert!(!latest.contains("0.13.0"), "{lang}：{latest}");
            assert_ne!(
                latest,
                newer_database_message("en", None),
                "{lang} 不是英文"
            );
        }
        assert_eq!(
            newer_database_message("xx", v),
            newer_database_message("en", v)
        );
    }
}
