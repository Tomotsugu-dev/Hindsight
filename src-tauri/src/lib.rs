mod account;
mod ai;
mod bootstrap;
mod capture;
mod commands;
mod device;
mod error;
mod icons;
mod island;
mod memory;
mod permissions;
mod platform;
mod plugins;
mod privacy;
mod repo;
mod storage;
mod sync;
mod themes;

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use ai::engine::EngineSupervisor;
use repo::{activities, relink, settings};
use storage::DbPool;
use tauri::Manager;

const CLEANUP_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// 关闭按钮的行为标志（true = 隐藏到托盘 / false = 直接退出）。
/// 由 settings.minimize_to_tray 同步：启动时从 DB 载入一次，commands::settings
/// update 后写一次。close handler 在 window 事件回调里读，避免每次点 X 都查 DB。
pub static MINIMIZE_TO_TRAY: AtomicBool = AtomicBool::new(true);

/// 应用主入口。`main.rs` 唯一调用的函数。
/// 跑 env_logger 初始化、子进程保护、Tauri builder + setup + invoke_handler，最后 block 在 Tauri 主循环。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // OCR worker 分叉:必须在**一切**之前——尤其是单实例插件(它会把重入的
    // worker 当成第二个实例直接终结)和 Job Object 初始化(worker 该是父进程
    // Job 的成员,不该自建)。run_worker 永不返回。
    {
        let argv: Vec<String> = std::env::args().collect();
        if argv.iter().any(|a| a == "--ocr-worker") {
            let fast = argv.iter().any(|a| a == "--fast");
            let parent_pid = argv
                .iter()
                .position(|a| a == "--parent-pid")
                .and_then(|i| argv.get(i + 1))
                .and_then(|s| s.parse().ok());
            ai::ocr_worker::run_worker(fast, parent_pid);
        }
    }

    // 默认开 hindsight=info（用户可用 RUST_LOG 覆盖）。隐私命中 / 同步错误 / 启动信息
    // 都是 info 级别，普通运行也能在终端看到。
    let _ = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("hindsight=info"),
    )
    .try_init();

    // macOS: migrate a pre-rebrand `.app` bundle before single-instance checks because relaunching
    // exits this process and an already-running old bundle would otherwise intercept the launch.
    platform::rename_migration::migrate_app_bundle();

    // 防孤儿子进程：Windows Job Object 把所有 spawn 出来的 child 绑到本进程上，
    // Hindsight 死（panic / Ctrl+C / taskkill）→ OS 内核同步杀光所有 child，
    // 不再依赖 RunEvent::Exit 钩子。Linux / macOS 是 no-op。
    if let Err(e) = ai::job_guard::init_global_job() {
        log::warn!("init Windows Job Object 失败（孤儿防护退化为仅 Exit hook）: {e}");
    }

    // AI 引擎子进程守护者：lazy spawn，app 退出时 stop
    let engine_supervisor = Arc::new(EngineSupervisor::new());
    let engine_for_exit = engine_supervisor.clone();

    // 单实例守门：第二个进程一启动就把现有窗口拉到前台再自己退出。
    // 必须在 .setup 之前的最前面注册——后续 plugin / setup 都默认假设
    // "整个进程内 capture / DB / sync 单例运行"。
    //
    // 本地多设备同步测试场景（[`docs/internal/local-multi-device-test.md`]）需要
    // 同一台机器跑两个独立实例 → 设 `HINDSIGHT_MULTI_INSTANCE=1` 跳过 single instance
    // 守门，让两个进程各起一个窗口、各用各的 data_dir。生产路径不会设这个变量。
    let multi_instance_test = std::env::var("HINDSIGHT_MULTI_INSTANCE")
        .map(|v| !v.trim().is_empty())
        .unwrap_or(false);
    // macOS uses AppleScript login items instead of LaunchAgent so System Settings lists the app
    // name and icon under "Open at Login" rather than the code-signing developer name under
    // "Allow in the Background" (legacy LaunchAgents are removed by
    // `bootstrap::migrate_autostart_launch_agent`).
    // Windows Run entries pass `AUTOSTART_ARG` to detect login launches; macOS login items do not
    // pass arguments (see `platform::launched_by_autostart`).
    let autostart = tauri_plugin_autostart::Builder::new()
        .args([platform::AUTOSTART_ARG])
        .app_name(platform::autostart_name());
    #[cfg(target_os = "macos")]
    let autostart = autostart.macos_launcher(tauri_plugin_autostart::MacosLauncher::AppleScript);

    // Changed before the app is built, because plugins read the identifier when they start
    let mut context = tauri::generate_context!();
    platform::use_debug_identity(context.config_mut());
    #[cfg(all(debug_assertions, not(target_os = "macos")))]
    platform::use_debug_window_icon(&mut context);

    let mut builder = tauri::Builder::default();
    if !multi_instance_test {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // 二次启动 = 用户想看到窗口。主窗可能收在托盘（macOS 下连 Dock 图标
            // 都没有）甚至已被销毁（关窗销毁路线）——统一走"唤起或重建"。
            bootstrap::show_or_recreate_main(app);
        }));
    } else {
        log::warn!(
            "HINDSIGHT_MULTI_INSTANCE 已设：跳过 single instance gate（仅测试用，生产请勿设）"
        );
    }
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(autostart.build())
        .plugin(plugins::navigation::guard())
        // Plugin file reader, see plugins::file_reader. Files are read on another thread so the
        // UI does not freeze
        .register_asynchronous_uri_scheme_protocol(
            plugins::file_reader::SCHEME,
            |_ctx, request, responder| {
                let uri = request.uri().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    responder.respond(plugins::file_reader::read(&plugins::plugins_dir(), &uri));
                });
            },
        )
        .setup(move |app| {
            let handle = app.handle().clone();

            let launched_by_autostart = platform::launched_by_autostart();

            // asset 协议默认 scope 只放行 $HOME/**（见 tauri.conf.json）。用户把数据
            // 目录改到 $HOME 之外（比如别的盘）后，<data_root>/icons/*.png 落在 scope
            // 外，图标的 asset:// 请求被拒，前端显示破图。这里在启动时把当前实际
            // data_root 递归加进白名单，让自定义目录下的图标也能正常加载。
            let data_root = bootstrap::data_root();
            if let Err(e) = app.asset_protocol_scope().allow_directory(&data_root, true) {
                log::warn!(
                    "把 data_root 加入 asset 协议白名单失败（自定义目录下图标可能显示不出）: {e}"
                );
            }

            // 托盘 + 关闭行为：稳定的一次性安装逻辑，挪到 bootstrap 里
            bootstrap::install_tray_and_window(app)?;

            // 插件窗口最小化、还原时告诉插件，见 plugins::pages。这里在主线程上
            plugins::pages::watch_minimize(&handle);

            // macOS：老版本 LaunchAgent 自启迁移到登录项（显示 app 名）；无 plist 时 no-op
            bootstrap::migrate_autostart_launch_agent(&handle);

            // Linux: restore the GNOME dock favorite after the `.desktop` filename changed. Runs
            // `gsettings` off the main thread.
            tauri::async_runtime::spawn_blocking(platform::rename_migration::migrate_dock_favorite);

            // ort load-dynamic 找 onnxruntime DLL 用（OCR 引擎依赖）。
            // 必须在任何 ONNX session 创建之前完成。
            crate::ai::embedding_runtime::init_dylib_path();

            tauri::async_runtime::block_on(async move {
                // OCR worker 空闲回收器:持 Weak,app 活多久它跑多久;
                // JoinHandle 落地即分离(drop 不终止任务)。
                // **必须在 block_on 里**——它要 tokio::spawn,而 setup 闭包
                // 本身跑在主线程、不在运行时上下文;放外面 = 启动即 panic,
                // 且 panic 点在 tao 的 did_finish_launching(不可展开)= 整个
                // app 直接 abort。0.8.15 就是这样变砖的。
                let _watcher = crate::ai::ocr_supervisor::global().spawn_idle_watcher();
                // 平台权限：macOS 上的 Screen Recording。没拿到 xcap 拿不到其它进程
                // 的窗口，焦点采集功能整个废掉，但不会报错（CG API 静默降级），所以
                // 必须先在启动早期触发系统弹框请求权限。
                // 阻塞调用：用户没决定前 macOS 不返回。授权后 TCC 在下次进程启动时缓存。
                let perm = permissions::ensure_screen_recording();
                log::info!("Screen Recording permission: {:?}", perm);

                // 启动期失败需快速失败：device 身份 / DB / migrations 任一失败应用都跑不起来；
                // expect 让用户立刻看到原因，而不是后续命令一连串报"未初始化"
                let dev_meta = bootstrap::init_self_identity()
                    .await
                    .expect("加载设备身份失败");
                let pool = match bootstrap::init_database(&dev_meta).await {
                    Ok(pool) => pool,
                    Err(e) => match storage::downgrade_guard::NewerLayout::find(&e) {
                        Some(newer) => {
                            log::error!("main database: {e}");
                            bootstrap::refuse_newer_database(newer);
                        }
                        None => panic!("初始化数据库失败: {e:?}"),
                    },
                };

                let cfg = settings::load(&pool).await.expect("读取设置");
                MINIMIZE_TO_TRAY
                    .store(cfg.minimize_to_tray, std::sync::atomic::Ordering::Relaxed);

                // Whether to show the app's main window when the computer starts up
                if bootstrap::silent_autostart(launched_by_autostart, cfg.show_window_on_auto_start)
                {
                    // Do not show in the macOS Dock
                    platform::set_dock_icon_visible(&handle, false);
                } else {
                    bootstrap::show_or_recreate_main(&handle);
                }

                allow_screenshot_dir(&handle, &cfg.screenshot_path);

                // Migrate any autostart entry left under the previous app name. Runs off the main
                // thread because macOS queries System Events.
                if cfg.auto_start {
                    let handle = handle.clone();
                    tauri::async_runtime::spawn_blocking(move || {
                        platform::rename_migration::migrate_autostart(&handle)
                    });
                }

                // Windows 自启动自愈:HKCU Run 项在旧版卸载(双装迁移清理)时会被
                // 连带删除,而它原本只在用户切设置开关时写入。设置说开就每次启动
                // 重新断言一次——幂等,顺带把路径刷成当前 exe,换安装位置也不失效。
                // 只做 Windows:macOS 登录项不会被卸载器清理,且 AppleScript 注册
                // 重复执行的行为不可靠。
                // debug 构建跳过:dev 实例跑这段自愈会把 Run 项刷成 target/debug
                // 的 exe——开发者测完 dev 直接重启电脑,开机就会拉起一个连不上
                // vite 的开发构建(裸控制台 + 拒绝连接的空窗)。开发机上的自启
                // 路径交给安装版下次启动时自愈。
                #[cfg(target_os = "windows")]
                if cfg.auto_start && !cfg!(debug_assertions) {
                    use tauri_plugin_autostart::ManagerExt;
                    if let Err(e) = handle.autolaunch().enable() {
                        log::warn!("自启动注册断言失败(可在设置里重新开关一次): {e}");
                    }
                }

                // 屏幕记忆库(L2):打开失败不阻塞启动,采集端只是不登记帧
                let memory_status = memory::status::StatusCell::default();
                let memdb = match memory::MemoryDb::open(&memory_status).await {
                    Ok(db) => Some(db),
                    Err(e) => {
                        log::warn!("屏幕记忆库打开失败,帧登记停用: {e}");
                        memory_status.set(memory::status::MemoryStatus::Off {
                            failure: memory::status::Failure::new(memory::status::Step::Open, &e),
                        });
                        None
                    }
                };
                let memdb = memory::MemoryHandle::new(memdb, memory_status.clone());
                handle.manage(memory_status);
                // The queue of focus changes, see plugins::events::focus. Capture runs every 5 seconds,
                // so the queue is full only if nothing is taken from it for 5 minutes
                let (focus_tx, focus_rx) = tokio::sync::mpsc::channel(64);
                let svc =
                    bootstrap::init_capture_service(pool.clone(), memdb.clone(), &cfg, focus_tx)
                        .await;
                // OCR 常驻模式:按设置启停(设置保存时由 commands::settings 再同步)
                let resident = std::sync::Arc::new(memory::resident::ResidentOcr::default());
                resident
                    .sync(cfg.memory_ocr_resident, memdb.clone(), pool.clone())
                    .await;
                handle.manage(resident);
                let memdb_for_sync = memdb.clone();
                let memdb_for_cleanup = memdb.clone();
                handle.manage(memdb);
                spawn_cleanup_task(handle.clone(), pool.clone(), memdb_for_cleanup);
                bootstrap::spawn_backfill_tasks(pool.clone());
                let sync_engine = bootstrap::init_sync_engine(pool.clone(), memdb_for_sync).await;

                handle.manage(pool.clone());
                handle.manage(svc);
                handle.manage(sync_engine);
                // 启动 idle watcher：跑完日报 N 秒无新请求 → 自动 stop 释放显存。
                // watcher 持 Weak<EngineSupervisor>，supervisor drop 后自然退出，无需手动取消。
                let _watcher = engine_supervisor.spawn_idle_watcher();
                handle.manage(engine_supervisor);
                // AI 总结取消信号——单例，前端调 cancel_day_summary 设 true，
                // 日报、周报检查到后停下；在途的模型请求和引擎加载也会被中断。
                handle.manage(commands::ai_summary::SummaryCancel::default());
                // Chat 生成中注册表：同会话并发拒 + 停止按钮取消 + 重开会话恢复状态
                handle.manage(commands::chat::ChatInflight::default());
                handle.manage(commands::ai_summary::RunLock::default());
                // Plugin background window, see plugins::background_window
                // Must run after every manage() above. On Windows, creating a window also
                // handles the requests the main window has waiting, so frontend commands run
                // here and need their state.
                plugins::background_window::refresh(&handle, &pool).await;
                // Send focus changes to plugins, see plugins::events::focus
                tauri::async_runtime::spawn(plugins::events::focus::run(
                    handle.clone(),
                    pool.clone(),
                    focus_rx,
                ));
                // 自动总结调度:按 ai.auto_summary 开关自动补昨日日报/上周周报。
                // 必须在上面全部 manage 之后 spawn——任务内按需取 managed state。
                ai::features::report::spawn_schedule(handle.clone());
                // 定时补识别:settings.memory_ocr_daily_at 设了时刻才实际工作
                memory::scheduled::spawn(handle.clone());
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            // --- capture: 焦点采集 ---
            commands::capture::start_capture,
            commands::capture::stop_capture,
            commands::capture::get_capture_status,
            #[cfg(target_os = "linux")]
            commands::gnome_extension::get_gnome_extension_status,
            #[cfg(target_os = "linux")]
            commands::gnome_extension::enable_gnome_extension,
            // --- data: 报表查询 ---
            commands::data::get_day_hours,
            commands::data::get_day_apps,
            commands::data::get_hour_apps,
            commands::data::get_app_buckets,
            commands::data::get_app_titles,
            commands::data::get_week_days,
            commands::data::get_week_apps,
            commands::data::get_month_days,
            commands::data::get_month_apps,
            commands::data::get_range_category_time,
            commands::data::get_range_apps,
            commands::data::get_app_range_detail,
            // --- categories: 分类管理 ---
            commands::categories::list_categories,
            commands::categories::create_category,
            commands::categories::update_category,
            commands::categories::delete_category,
            commands::categories::reorder_categories,
            commands::categories::assign_app_to_category,
            commands::categories::unassign_app,
            commands::categories::list_unclassified_apps,
            commands::categories::translate_default_category_names,
            commands::categories::purge_private_data,
            commands::categories::count_target_data,
            // --- site_rules: website rules (ADR-0013) ---
            commands::site_rules::list_sites,
            commands::site_rules::set_site_rule,
            commands::site_rules::remove_site_rule,
            commands::site_rules::purge_site_data,
            // --- site_icons: website icons (ADR-0014) ---
            commands::site_icons::get_site_icons,
            commands::site_icons::download_site_icons,
            // --- super_categories: 大类容器（v28，写入经 outbox 云同步） ---
            commands::super_categories::list_super_categories,
            commands::super_categories::create_super_category,
            commands::super_categories::update_super_category,
            commands::super_categories::reorder_super_categories,
            commands::super_categories::delete_super_category,
            commands::super_categories::assign_category_to_super,
            // --- app_groups: 应用分组（多个进程合一组） ---
            commands::app_groups::list_app_groups,
            commands::app_groups::purge_app_group_data,
            commands::app_groups::merge_app_group,
            commands::app_groups::unmerge_app_group,
            commands::app_groups::rename_app_group,
            commands::app_groups::assign_app_group_category,
            // --- icons: 应用图标 ---
            commands::icons::get_app_icon,
            commands::icons::get_app_icon_data_url,
            // --- settings: 全局设置 ---
            commands::settings::get_settings,
            commands::settings::update_settings,
            commands::settings::add_ignore_rule,
            commands::settings::remove_ignore_rule,
            // --- ui_state: the main window's UI state ---
            commands::ui_state::get_ui_state,
            commands::ui_state::set_ui_state,
            commands::ui_state::import_ui_state,
            // --- 托盘菜单文案随 UI 语言同步 ---
            bootstrap::set_tray_labels,
            bootstrap::set_plugins_badge,
            // --- storage: 存储 / 数据目录 ---
            commands::storage::get_storage_info,
            commands::storage::purge_local_data,
            commands::storage::purge_screenshots,
            commands::storage::purge_cloud_data,
            commands::storage::forget_remote_device,
            commands::storage::open_screenshots_dir,
            commands::storage::count_screenshots,
            commands::storage::move_screenshots,
            commands::storage::get_data_root,
            commands::storage::set_data_root,
            commands::storage::write_text_file,
            // --- export: 使用统计导出(xlsx 写入 + 「全部」范围起点) ---
            commands::export::export_usage_xlsx,
            commands::export::earliest_activity_date,
            // --- devices: 设备列表 ---
            commands::devices::list_devices,
            commands::devices::update_self_device,
            // --- auth: Google OAuth ---
            commands::auth::auth_status,
            commands::auth::sign_in_with_google,
            commands::auth::sign_out,
            commands::auth::connect_webdav,
            // --- sync: 云同步 ---
            commands::sync::sync_status,
            commands::sync::sync_now,
            commands::sync::sync_retry_failed,
            commands::sync::set_sync_paused,
            // --- ai: endpoint 测试 ---
            commands::ai_endpoint::test_ai_endpoint,
            commands::ai_endpoint::test_ai_chat,
            // --- ai: 引擎运行时 ---
            commands::ai_engine::get_engine_status,
            commands::ai_engine::test_ai_connections,
            commands::ai_engine::stop_engine,
            commands::ai_engine::set_task_model,
            // --- ai: binary ---
            commands::ai_binary::download_binary,
            commands::ai_binary::delete_binary,
            commands::ai_binary::download_ocr_runtime,
            commands::ai_binary::delete_ocr_runtime,
            commands::ai_binary::open_engine_dir,
            // --- ai: 模型管理 ---
            commands::ai_models::list_local_models,
            commands::ai_models::delete_model,
            commands::ai_models::list_recommended_models,
            commands::ai_models::download_model,
            commands::ai_models::import_model,
            commands::ai_models::cancel_model_download,
            commands::ai_models::list_partial_downloads,
            // --- 屏幕记忆(L2/L3) ---
            commands::screen_memory::memory_status,
            commands::screen_memory::memory_backfill,
            commands::screen_memory::memory_digest_now,
            commands::screen_memory::memory_digest_stop,
            commands::screen_memory::memory_pending_stats,
            commands::screen_memory::memory_search,
            commands::screen_memory::memory_locate,
            commands::screen_memory::memory_session_text,
            // --- chat: 屏幕记忆问答 + 会话管理 ---
            commands::chat::chat_ask,
            commands::chat::chat_regenerate,
            commands::chat::chat_inflight,
            commands::chat::chat_cancel,
            commands::chat::chat_list_conversations,
            commands::chat::chat_get_messages,
            commands::chat::chat_rename_conversation,
            commands::chat::chat_delete_conversation,
            // --- ai: 总结 ---
            commands::ai_summary::generate_day_summary,
            commands::ai_summary::retry_summary_segment,
            commands::ai_summary::cancel_day_summary,
            commands::ai_summary::get_day_summary,
            commands::ai_summary::edit_summary_segment,
            commands::ai_summary::clear_day_summary,
            // --- ai: 周报 ---
            commands::ai_summary::generate_week_summary,
            commands::ai_summary::get_week_summary,
            commands::ai_summary::clear_week_summary,
            commands::ai_summary::precheck_week_summary,
            // --- plugins: plugin market and installed plugins ---
            commands::plugins::plugin_open_market,
            commands::plugins::plugin_install,
            commands::plugins::plugin_install_online,
            commands::plugins::plugin_uninstall,
            commands::plugins::plugin_set_enabled,
            commands::plugins::plugin_set_permissions,
            commands::plugins::plugin_open_zips_folder,
            commands::plugins::plugin_background_list,
            commands::plugins::plugin_pages,
            commands::plugins::plugin_icons,
            commands::plugins::plugin_set_opens_in,
            commands::plugins::plugin_open_window,
            commands::plugins::plugin_call,
            commands::plugins::plugin_stopped,
            // --- themes: custom themes in the theme library ---
            commands::themes::theme_list,
            commands::themes::theme_css,
            commands::themes::theme_import,
            commands::themes::theme_delete,
            commands::themes::theme_open_folder,
            // --- island: the page of the island (menu bar on macOS, floating on Windows) ---
            commands::island::island_content,
            commands::island::island_measured,
            commands::island::island_ready,
            commands::island::island_clicked,
            commands::island::island_hover,
            commands::island::island_drag,
        ])
        .build(context)
        // 启动期失败需快速失败：generate_context! / build() 失败 = Tauri runtime
        // 自身无法初始化（资源缺失 / capabilities 配置错），应用无法运行
        .expect("启动 Tauri 应用失败")
        .run(move |app, event| {
            #[cfg(all(target_os = "macos", debug_assertions))]
            if matches!(&event, tauri::RunEvent::Ready) {
                platform::use_debug_dock_icon();
            }

            // app 真正退出前等 llama-server 子进程收尸——避免遗留孤儿进程
            // 一直 hold 着模型在内存里。block_on 是同步等，因为 Exit 已经是 final。
            if matches!(&event, tauri::RunEvent::Exit) {
                // 先封存进行中的会话,再收子进程。
                //
                // 不封的话:活动行在 insert 时 started_at == ended_at、duration=0,
                // 会话期间从不延长(全仓唯一写 ended_at 的地方是 seal_session),
                // 于是下次启动被 purge_orphan_sessions 当"上次没关干净的残留"删掉——
                // 每一次正常退出都丢掉最后一段(上限 = 采集间隔,挂机时可达挂机阈值)。
                //
                // 放在最前面:seal 是一次极短的 DB 写,不该被后面的子进程收尸拖延。
                // stop() 内含睡眠 gap 钳制,不会把整段睡眠算给最后那个 app。
                if let Some(svc) = app.try_state::<Arc<capture::CaptureService>>() {
                    let svc = svc.inner().clone();
                    tauri::async_runtime::block_on(async move { svc.stop().await });
                }
                // OCR worker 同步收尸(拿不到锁就交给 stdin EOF 兜底,不硬等)
                tauri::async_runtime::block_on(async {
                    ai::ocr_supervisor::global().stop().await;
                });
                let s = engine_for_exit.clone();
                tauri::async_runtime::block_on(async move {
                    let _ = s.stop().await;
                });
            }
            platform::handle_run_event(app, event);
        });
}

fn spawn_cleanup_task(app: tauri::AppHandle, pool: DbPool, mem: memory::MemoryHandle) {
    tokio::spawn(async move {
        // Before the first cleanup, so that the cleanup can find and delete moved screenshots
        // that are too old
        relink_moved_screenshots(&pool, &mem).await;
        // Run after relink so screenshots already moved into the current folder do not keep old
        // folders allowlisted.
        allow_stored_screenshot_dirs(&app, &pool, &mem).await;
        loop {
            match settings::load(&pool).await {
                Ok(cfg) => {
                    match activities::delete_screenshots_older_than(&pool, cfg.retention_days).await
                    {
                        Ok(n) if n > 0 => log::info!("清理了 {n} 张过期截图"),
                        Ok(_) => {}
                        Err(e) => log::warn!("清理过期截图失败: {e}"),
                    }
                }
                Err(e) => log::warn!("清理任务读取设置失败: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(CLEANUP_INTERVAL_SECS)).await;
        }
    });
}

/// Reads the screenshot folder from the settings, and updates the paths of the screenshots that
/// were moved into it.
///
/// On failure it only writes a log, so that the cleanup after startup still runs.
async fn relink_moved_screenshots(pool: &DbPool, mem: &memory::MemoryHandle) {
    let cfg = match settings::load(pool).await {
        Ok(cfg) => cfg,
        Err(e) => {
            log::warn!("relink: could not read the settings: {e}");
            return;
        }
    };
    let root = std::path::Path::new(&cfg.screenshot_path);
    match relink::moved_screenshots(pool, mem.settled().await, root).await {
        Ok(r) if r.moved > 0 => log::info!(
            "relink: {} moved screenshots updated, {} requeued for OCR",
            r.moved,
            r.ocr_requeued
        ),
        Ok(_) => {}
        Err(e) => log::warn!("relink: failed: {e}"),
    }
}

/// Adds every screenshot root folder referenced in the databases to Tauri's `asset://` allowlist.
///
/// Startup only allowlists the current screenshot folder; when the user switches folders without
/// moving old screenshots, this step lets those older previews keep loading. Database read errors
/// are logged and ignored.
async fn allow_stored_screenshot_dirs(
    app: &tauri::AppHandle,
    pool: &DbPool,
    mem: &memory::MemoryHandle,
) {
    match relink::screenshot_roots(pool, mem.settled().await).await {
        Ok(roots) => {
            for root in roots {
                allow_screenshot_dir(app, &root.to_string_lossy());
            }
        }
        Err(e) => log::warn!(
            "could not list the screenshot folders, so old screenshots may not show: {e}"
        ),
    }
}

/// Recursively adds `path` to Tauri's `asset://` protocol allowlist so the frontend can display
/// screenshots stored outside `$HOME` (the static scope in `tauri.conf.json` only allows
/// `$HOME/**`).
///
/// Called on startup and whenever the user changes the screenshot folder so previews load without
/// restarting. Errors are logged and ignored.
pub(crate) fn allow_screenshot_dir(app: &tauri::AppHandle, path: &str) {
    if path.trim().is_empty() {
        return;
    }
    if let Err(e) = app.asset_protocol_scope().allow_directory(path, true) {
        log::warn!("could not allow the screenshot folder, so its screenshots may not show: {e}");
    }
}
