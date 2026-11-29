//! OCR 常驻模式:引擎驻留内存,新登记的帧准实时消化。
//!
//! 与批量模式([`super::digest::run`])共用同一个消化核心,差别在生命周期:
//! - 常驻:引擎加载一次挂在循环里(~400MB),每 [`TICK_SECS`] 看一眼登记簿,
//!   有积压就消化;折叠器跨 tick 存活,阅读会话不会被 tick 边界切碎。
//! - 停止:置停止标志,循环在帧间退出(最多等一帧 ~1s),引擎随任务释放。
//! - **电源纪律**(docs/design/screen-memory.md §6"插电常驻,拔电即退"):
//!   电池供电的 tick 不消化并释放引擎;接回电源后下个 tick 懒加载自动恢复、
//!   补消化积压。探测 fail-open(见 [`crate::platform::on_ac_power`])。
//!
//! 由 设置 → 是否常驻 OCR 开关控制,启动期与设置保存时同步启停。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tokio::task::JoinHandle;

use super::digest;
use super::MemoryHandle;

/// 常驻循环检查登记簿的间隔。60s:比采集间隔(30s)略缓,一个 tick 通常
/// 消化 1-2 帧,准实时且开销平滑。
const TICK_SECS: u64 = 60;

/// 常驻消化控制器——tauri managed state。start/stop 幂等。
#[derive(Default)]
pub struct ResidentOcr {
    inner: tokio::sync::Mutex<Option<Running>>,
}

struct Running {
    stop: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}

impl ResidentOcr {
    /// Starts the resident loop, or does nothing if it already runs. The engine loads in the
    /// first tick. If it fails to load (the model download failed, or the runtime is missing), it
    /// logs a warning and tries again in the next tick.
    pub async fn start(&self, mem: MemoryHandle, pool: crate::storage::DbPool) {
        let mut guard = self.inner.lock().await;
        if guard.is_some() {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stop_for_task = Arc::clone(&stop);
        let handle = tokio::spawn(async move {
            let mut pipe = None;
            let mut was_on_ac = true;
            log::info!("resident OCR started");
            loop {
                for _ in 0..TICK_SECS {
                    if stop_for_task.load(Ordering::Relaxed) {
                        log::info!("resident OCR stopped, engine freed");
                        return;
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                // The memory database is off (the migration failed): free the engine, recognize
                // nothing
                let Some(db) = mem.get() else {
                    pipe = None;
                    continue;
                };
                // On battery power, recognize nothing in this tick and free the engine (about
                // 400 MB). Log only when the power source changes, not every minute
                if !crate::platform::on_ac_power() {
                    if was_on_ac {
                        log::info!("on battery power, resident OCR paused until plugged in");
                        was_on_ac = false;
                    }
                    pipe = None;
                    continue;
                }
                if !was_on_ac {
                    log::info!("plugged in, resident OCR resumed");
                    was_on_ac = true;
                }
                if digest::is_running() {
                    // Another batch (manual or scheduled) is running: skip this tick. Building the
                    // pipeline now would kill and restart that batch's worker through set_fast,
                    // and drain would be refused anyway
                    continue;
                }
                if pipe.is_none() {
                    let sources = match crate::repo::settings::load(&pool).await {
                        Ok(settings) => settings.download_sources,
                        Err(err) => {
                            log::warn!("resident OCR could not read the download settings: {err}");
                            continue;
                        }
                    };
                    match digest::Pipeline::new(&sources).await {
                        Ok(p) => pipe = Some(p),
                        Err(err) => {
                            log::warn!(
                                "resident OCR engine failed to load, trying again next tick: {err}"
                            );
                            continue;
                        }
                    }
                }
                let p = pipe.as_mut().expect("loaded just above");
                match digest::drain(db, p, &stop_for_task).await {
                    Ok(_) => {}
                    // A manual batch is already running: skip this tick
                    Err(e) => log::debug!("resident OCR skipped this tick: {e}"),
                }
            }
        });
        *guard = Some(Running { stop, handle });
    }

    /// 停止常驻循环并释放引擎。未在跑则 no-op。
    pub async fn stop(&self) {
        let mut guard = self.inner.lock().await;
        if let Some(running) = guard.take() {
            running.stop.store(true, Ordering::Relaxed);
            // 循环 1s 内看到标志退出;消化中最多再等一帧。不 abort——
            // 帧间退出保证不留半消化状态。
            let _ = running.handle.await;
        }
    }

    /// Starts or stops the resident loop to match the resident OCR setting. It starts the loop
    /// when `enabled` is true and `mem` gives a database. Otherwise it stops the loop.
    pub async fn sync(&self, enabled: bool, mem: MemoryHandle, pool: crate::storage::DbPool) {
        if enabled && mem.get().is_some() {
            self.start(mem, pool).await
        } else {
            self.stop().await
        }
    }
}
