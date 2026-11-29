//! 跨设备应用配对的 Tauri 命令。

use std::sync::Arc;

use tauri::State;

use crate::capture::CaptureService;
use crate::memory::MemoryHandle;
use crate::privacy::purge_private_after_change;
use crate::repo::app_groups::{self, AppGroup};
use crate::repo::categories::PRIVATE_CATEGORY_ID;
use crate::repo::purge::{self, PurgeTarget};
use crate::repo::settings;
use crate::storage::DbPool;
use crate::sync::engine::SyncEngine;

/// 拉所有应用组（含 display_name + members + category_id）。
#[tauri::command]
pub async fn list_app_groups(pool: State<'_, DbPool>) -> Result<Vec<AppGroup>, String> {
    app_groups::list_groups(&pool).await.map_err(Into::into)
}

/// Deletes all data of an app: its activities, screenshot files and screen text, and then marks
/// the group as deleted. See [`app_groups::purge_with_members`] for how it differs from
/// [`purge_app_group`].
///
/// The delete runs inside `run_with_session_cleared`: while the app is being recorded, deleting
/// its rows directly would leave a session that never ends.
#[tauri::command]
pub async fn purge_app_group_data(
    pool: State<'_, DbPool>,
    svc: State<'_, Arc<CaptureService>>,
    mem: State<'_, MemoryHandle>,
    group_id: String,
) -> Result<(), String> {
    let memdb = mem
        .settled()
        .await
        .ok_or_else(|| "屏幕记忆库不可用(打开或升级失败,详见日志)".to_string())?;
    let cfg = settings::load(&pool).await.map_err(String::from)?;
    let root = std::path::PathBuf::from(&cfg.screenshot_path);
    let self_id = crate::device::self_id().map_err(String::from)?;

    let target = PurgeTarget::AppGroup { group_id };
    svc.run_with_session_cleared(|| async {
        purge::purge(&pool, Some(memdb), &root, self_id, &target)
            .await
            .map(|_| ())
            .map_err(String::from)
    })
    .await
}

/// Moves `process_name` into the target group, so the two processes count as one app in the
/// statistics, for example `chrome.exe` and `Google Chrome`.
///
/// Deletes private data after saving.
#[tauri::command]
pub async fn merge_app_group(
    pool: State<'_, DbPool>,
    mem: State<'_, MemoryHandle>,
    svc: State<'_, Arc<CaptureService>>,
    engine: State<'_, Arc<SyncEngine>>,
    process_name: String,
    target_group_id: String,
) -> Result<(), String> {
    app_groups::merge(&pool, &process_name, &target_group_id)
        .await
        .map_err(String::from)?;
    purge_private_after_change(&pool, mem.settled().await, &svc, &engine).await
}

/// 把某 process_name 从所在组拆出来变成单成员独立组。
#[tauri::command]
pub async fn unmerge_app_group(
    pool: State<'_, DbPool>,
    process_name: String,
) -> Result<(), String> {
    app_groups::unmerge(&pool, &process_name)
        .await
        .map_err(Into::into)
}

/// 改组的展示名（不影响成员关系，也不影响 category）。
#[tauri::command]
pub async fn rename_app_group(
    pool: State<'_, DbPool>,
    group_id: String,
    display_name: String,
) -> Result<(), String> {
    app_groups::rename(&pool, &group_id, &display_name)
        .await
        .map_err(Into::into)
}

/// Assigns a category to an app group. A `category_id` of None or an empty string removes the
/// category.
///
/// When set to private, deletes private data after saving.
#[tauri::command]
pub async fn assign_app_group_category(
    pool: State<'_, DbPool>,
    mem: State<'_, MemoryHandle>,
    svc: State<'_, Arc<CaptureService>>,
    engine: State<'_, Arc<SyncEngine>>,
    group_id: String,
    category_id: Option<String>,
) -> Result<(), String> {
    let cat = category_id.and_then(|s| {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });
    let to_private = cat.as_deref() == Some(PRIVATE_CATEGORY_ID);
    app_groups::assign_category(&pool, &group_id, cat)
        .await
        .map_err(String::from)?;
    if to_private {
        purge_private_after_change(&pool, mem.settled().await, &svc, &engine).await?;
    }
    Ok(())
}
