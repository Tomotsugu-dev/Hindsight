//! Moves screenshots when the screenshot folder changes and relinks stored database paths.
//!
//! The databases store full paths (`<root>/<YYYY-MM-DD>/<file>`). After the user changes the
//! screenshot folder in Settings, existing rows still point at the old location, so paths must
//! be updated whether the app moves the files or the user moves them manually.
//!
//! Entry points:
//! - [`count_screenshots`]: counts movable screenshots in the old folder before a move.
//! - [`move_screenshots`]: moves screenshots to the new folder and updates stored paths.
//! - [`moved_screenshots`]: relinks paths for screenshots already moved into the new folder
//!   (run on startup).
//! - [`screenshot_roots`]: lists all distinct screenshot root folders referenced in both databases.
//!
//! Affected columns: `activities.screenshot_path` in the main database and `frames.path` in the
//! memory database.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::{params, Connection};

use crate::error::{Error, Result};
use crate::memory::MemoryDb;
use crate::storage::{DbPool, DbResult, SqliteResultExt};

/// The `frames.ocr_state` value of a screenshot that waits for OCR (see `memory/mod.rs`).
const OCR_STATE_WAITING: i64 = 0;

/// The marker that OCR writes to `frames.session_id` when the image file is not on disk.
const MISSING_FILE_SESSION_ID: i64 = -1;

/// What one relink changed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RelinkReport {
    /// The number of different old paths that have a new place in the current screenshot folder.
    ///
    /// It also counts the paths that `OR IGNORE` skipped because the new path was taken.
    pub moved: usize,
    /// The frames that OCR skipped because the file was missing, and that now wait for OCR again.
    pub ocr_requeued: usize,
}

/// Updates the broken screenshot paths in both databases whose files are now in `new_root`.
///
/// Each database commits in its own transaction. If the memory database fails after the main
/// database commits, the main database keeps the new paths. Calling this function again is safe,
/// and it finishes the memory database.
///
/// # Errors
///
/// Returns an error if the task that checks the files panics or is cancelled.
pub async fn moved_screenshots(
    pool: &DbPool,
    mem: Option<&MemoryDb>,
    new_root: &Path,
) -> Result<RelinkReport> {
    if new_root.as_os_str().is_empty() {
        return Ok(RelinkReport::default());
    }

    let paths = list_paths(pool, mem).await?;
    let moves = find_moved_paths(paths, new_root.to_path_buf()).await?;
    if moves.is_empty() {
        return Ok(RelinkReport::default());
    }

    let moves_json = serde_json::to_string(&moves)?;
    update_main_paths(pool, moves_json.clone()).await?;
    let ocr_requeued = match mem {
        Some(mem) => update_frame_paths(mem, moves_json).await?,
        None => 0,
    };

    Ok(RelinkReport {
        moved: moves.len(),
        ocr_requeued,
    })
}

/// Counts movable screenshots currently in `root` (used to prompt the user before changing folders).
///
/// Rather than scanning the whole directory, this counts only files that match the same three
/// criteria used by [`move_screenshots`] so unrelated user files are excluded:
/// 1. Recorded in the main or memory database;
/// 2. Located directly under `<root>/<YYYY-MM-DD>/<file>`;
/// 3. Present on disk as a regular file.
///
/// # Errors
///
/// Returns an error if reading either database fails, or if the blocking filesystem task panics
/// or is cancelled.
pub async fn count_screenshots(
    pool: &DbPool,
    mem: Option<&MemoryDb>,
    root: &Path,
) -> Result<usize> {
    let paths = list_paths(pool, mem).await?;
    let root = root.to_path_buf();
    on_blocking_thread(move || screenshots_in(paths, &root).len()).await
}

/// Moves screenshots from `from` into matching date folders under `to`, then updates both databases.
///
/// Selects the same files as [`count_screenshots`]. Existing files at the destination are never
/// overwritten (the original stays in `from`), and a single failed move does not stop the rest.
///
/// # Errors
///
/// Returns an error if reading or updating either database fails, or if the blocking filesystem
/// task panics or is cancelled.
pub async fn move_screenshots(
    pool: &DbPool,
    mem: Option<&MemoryDb>,
    from: &Path,
    to: &Path,
) -> Result<RelinkReport> {
    if to.as_os_str().is_empty() {
        return Ok(RelinkReport::default());
    }

    let paths = list_paths(pool, mem).await?;
    let (from, new_root) = (from.to_path_buf(), to.to_path_buf());
    on_blocking_thread(move || move_files(screenshots_in(paths, &from), &new_root)).await?;
    moved_screenshots(pool, mem, to).await
}

/// Lists all distinct screenshot root folders referenced across both databases.
///
/// Parses stored `<root>/<YYYY-MM-DD>/<file>` paths without touching the filesystem, so roots
/// are returned even if the files or folders no longer exist on disk.
///
/// # Errors
///
/// Returns an error if reading either database fails.
pub async fn screenshot_roots(pool: &DbPool, mem: Option<&MemoryDb>) -> Result<BTreeSet<PathBuf>> {
    let paths = list_paths(pool, mem).await?;
    Ok(paths
        .iter()
        .filter_map(|path| root_of(Path::new(path)))
        .map(Path::to_path_buf)
        .collect())
}

// ── Files on disk ────────────────────────────────────────────────────────────

/// Runs filesystem work on a blocking thread so it does not stall the async runtime.
async fn on_blocking_thread<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| Error::Other(format!("screenshot file task failed: {e}")))
}

/// Checks the files on a blocking thread, and maps each broken path to the new place of its file.
async fn find_moved_paths(
    paths: BTreeSet<String>,
    new_root: PathBuf,
) -> Result<BTreeMap<String, String>> {
    on_blocking_thread(move || {
        paths
            .into_iter()
            .filter_map(|old_path| {
                let new_path = resolve_moved_path(&old_path, &new_root)?;
                Some((old_path, new_path))
            })
            .collect()
    })
    .await
}

/// Returns the new path if the old path is gone and `<new_root>/<YYYY-MM-DD>/<file>` exists.
fn resolve_moved_path(old_path: &str, new_root: &Path) -> Option<String> {
    let old_path = Path::new(old_path);
    if old_path.exists() {
        return None;
    }
    let candidate = place_in(new_root, old_path)?;
    candidate
        .is_file()
        .then(|| candidate.to_string_lossy().into_owned())
}

/// Returns `<root>/<YYYY-MM-DD>/<file>` using the date folder and file name from `path`.
///
/// Requires the parent directory name to parse as `YYYY-MM-DD` (the layout written by the
/// screenshot service) so unrelated paths are never treated as screenshots.
fn place_in(root: &Path, path: &Path) -> Option<PathBuf> {
    let date_and_file = path.strip_prefix(root_of(path)?).ok()?;
    Some(root.join(date_and_file))
}

/// Extracts `<root>` from a `<root>/<YYYY-MM-DD>/<file>` path, or returns `None` if it does not match.
fn root_of(path: &Path) -> Option<&Path> {
    path.file_name()?;
    let date_dir = path.parent()?;
    NaiveDate::parse_from_str(date_dir.file_name()?.to_str()?, "%Y-%m-%d").ok()?;
    date_dir.parent()
}

/// Filters `paths` to files that live directly in a date folder under `root` and exist on disk.
fn screenshots_in(paths: BTreeSet<String>, root: &Path) -> Vec<PathBuf> {
    paths
        .into_iter()
        .map(PathBuf::from)
        .filter(|path| place_in(root, path).as_ref() == Some(path) && path.is_file())
        .collect()
}

/// Moves each screenshot into its matching date folder under `new_root`, logging and skipping failures.
fn move_files(screenshots: Vec<PathBuf>, new_root: &Path) {
    for screenshot in screenshots {
        let Some(target) = place_in(new_root, &screenshot) else {
            continue;
        };
        if let Err(e) = move_file(&screenshot, &target) {
            log::warn!("relink: a screenshot was not moved: {e}");
        }
    }
}

/// Moves a single file without overwriting an existing destination.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "the new folder has a file with the same name",
        ));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    // `rename` fails across filesystems; fall back to copy-then-delete. Remove any partial copy
    // on failure so a future run does not treat it as an existing destination file.
    if let Err(e) = std::fs::copy(from, to) {
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    std::fs::remove_file(from)
}

// ── Databases ────────────────────────────────────────────────────────────────

/// Collects all distinct screenshot paths recorded across both databases.
async fn list_paths(pool: &DbPool, mem: Option<&MemoryDb>) -> Result<BTreeSet<String>> {
    let mut paths = list_main_paths(pool).await?;
    if let Some(mem) = mem {
        paths.extend(list_frame_paths(mem).await?);
    }
    Ok(paths)
}

async fn list_main_paths(pool: &DbPool) -> Result<BTreeSet<String>> {
    let paths = pool
        .0
        .call(|conn| {
            let mut stmt = conn
                .prepare("SELECT screenshot_path FROM activities WHERE screenshot_path IS NOT NULL")
                .db()?;
            let paths = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .db()?
                .collect::<rusqlite::Result<BTreeSet<_>>>()
                .db()?;
            Ok(paths)
        })
        .await?;
    Ok(paths)
}

async fn list_frame_paths(mem: &MemoryDb) -> Result<BTreeSet<String>> {
    let paths = mem
        .0
        .call(|conn| {
            let mut stmt = conn
                .prepare("SELECT path FROM frames WHERE path IS NOT NULL")
                .db()?;
            let paths = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .db()?
                .collect::<rusqlite::Result<BTreeSet<_>>>()
                .db()?;
            Ok(paths)
        })
        .await?;
    Ok(paths)
}

/// Fills `temp.relink_moves` with the `(old_path, new_path)` pairs in `moves_json`.
///
/// It uses a temporary table, not one parameter per path, so that a large batch does not hit the
/// SQLite limit on parameters.
fn populate_moves_table(conn: &Connection, moves_json: &str) -> DbResult<()> {
    conn.execute_batch(
        "DROP TABLE IF EXISTS temp.relink_moves;
         CREATE TEMP TABLE relink_moves(old_path TEXT PRIMARY KEY, new_path TEXT NOT NULL);",
    )
    .db()?;
    conn.execute(
        "INSERT INTO temp.relink_moves(old_path, new_path)
         SELECT key, value FROM json_each(?1)",
        [moves_json],
    )
    .db()?;
    Ok(())
}

/// Updates the screenshot paths in `activities` in the main database.
async fn update_main_paths(pool: &DbPool, moves_json: String) -> Result<()> {
    pool.0
        .call(move |conn| {
            let tx = conn.transaction().db()?;
            populate_moves_table(&tx, &moves_json)?;
            tx.execute_batch(
                "UPDATE activities
                    SET screenshot_path = m.new_path
                   FROM temp.relink_moves AS m
                  WHERE activities.screenshot_path = m.old_path;
                 DROP TABLE temp.relink_moves;",
            )
            .db()?;
            tx.commit().db()?;
            Ok(())
        })
        .await?;
    Ok(())
}

/// Updates `frames.path` in the memory database, and puts the frames that OCR skipped because
/// their file was missing back in the OCR queue.
///
/// When OCR cannot find an image, it sets `session_id` to [`MISSING_FILE_SESSION_ID`] so that it
/// does not try again and again. Once the path is fixed, these frames are reset to
/// [`OCR_STATE_WAITING`].
async fn update_frame_paths(mem: &MemoryDb, moves_json: String) -> Result<usize> {
    let ocr_requeued = mem
        .0
        .call(move |conn| {
            let tx = conn.transaction().db()?;
            populate_moves_table(&tx, &moves_json)?;
            // OR IGNORE: skip a frame when another frame already has its new path (`frames.path`
            // is unique). Without it, one conflict rolls back the whole batch, and every startup
            // gets stuck here
            tx.execute(
                "UPDATE OR IGNORE frames
                    SET path = m.new_path
                   FROM temp.relink_moves AS m
                  WHERE frames.path = m.old_path",
                [],
            )
            .db()?;
            let ocr_requeued = tx
                .execute(
                    "UPDATE frames
                        SET ocr_state = ?1, session_id = NULL, attempts = 0
                      WHERE session_id = ?2
                        AND path IN (SELECT new_path FROM temp.relink_moves)",
                    params![OCR_STATE_WAITING, MISSING_FILE_SESSION_ID],
                )
                .db()?;
            tx.execute_batch("DROP TABLE temp.relink_moves").db()?;
            tx.commit().db()?;
            Ok(ocr_requeued)
        })
        .await?;
    Ok(ocr_requeued)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repo::test_util::fresh_test_pool;

    /// 每个测试独立的临时目录，包含 `old/`（旧目录）与 `new/`（当前目录）。
    struct TestDirs {
        base: PathBuf,
    }

    impl TestDirs {
        fn new() -> Self {
            let base = std::env::temp_dir().join(format!("hs-relink-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&base).unwrap();
            Self { base }
        }

        fn old_root(&self) -> PathBuf {
            self.base.join("old")
        }

        fn old_path(&self, rel: &str) -> String {
            self.old_root().join(rel).to_string_lossy().into_owned()
        }

        fn root(&self) -> PathBuf {
            self.base.join("new")
        }

        fn new_path(&self, rel: &str) -> String {
            self.root().join(rel).to_string_lossy().into_owned()
        }
    }

    impl Drop for TestDirs {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.base);
        }
    }

    fn write_fake_screenshot(path: &str) {
        let path = Path::new(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fake-jpg").unwrap();
    }

    /// 向主库插入一条带截图路径的活动。
    async fn seed_activity(pool: &DbPool, path: &str) {
        let path = path.to_string();
        pool.0
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO activities(started_at, ended_at, duration_secs, local_date,
                                            local_hour, process_name, window_title,
                                            category_id, screenshot_path)
                     VALUES('2026-11-20T10:00:00Z','2026-11-20T10:05:00Z',300,'2026-11-20',
                            10, 'Code', 'title', 'other', ?1)",
                    [&path],
                )
                .db()?;
                Ok(())
            })
            .await
            .unwrap();
    }

    /// 读 [`seed_activity`] 插入的那条活动的截图路径。
    async fn read_activity_path(pool: &DbPool) -> String {
        pool.0
            .call(|conn| {
                conn.query_row("SELECT screenshot_path FROM activities", [], |r| r.get(0))
                    .db()
            })
            .await
            .unwrap()
    }

    async fn seed_frame(mem: &MemoryDb, path: &str, ocr_state: i64, session_id: Option<i64>) {
        let path = path.to_string();
        mem.0
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO frames(path, ts, ocr_state, session_id)
                     VALUES(?1, '2026-11-20T10:00:00+09:00', ?2, ?3)",
                    params![path, ocr_state, session_id],
                )
                .db()?;
                Ok(())
            })
            .await
            .unwrap();
    }

    async fn read_frames(mem: &MemoryDb) -> Vec<(String, i64, Option<i64>)> {
        mem.0
            .call(|conn| {
                let mut stmt = conn
                    .prepare("SELECT path, ocr_state, session_id FROM frames ORDER BY id")
                    .db()?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                    .db()?
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .db()?;
                Ok(rows)
            })
            .await
            .unwrap()
    }

    const SHOT: &str = "2026-11-20/101530_123.jpg";

    async fn run_relink(pool: &DbPool, mem: Option<&MemoryDb>, dirs: &TestDirs) -> RelinkReport {
        moved_screenshots(pool, mem, &dirs.root()).await.unwrap()
    }

    /// 截图（连同日期目录）搬到新目录后，两个库里的路径都更新，且保留已有 OCR 结果。
    #[tokio::test]
    async fn moved_screenshot_points_to_its_new_place_everywhere() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        let (old, new) = (dirs.old_path(SHOT), dirs.new_path(SHOT));
        write_fake_screenshot(&new);
        seed_activity(&pool, &old).await;
        seed_frame(&mem, &old, 1, Some(7)).await;

        let report = run_relink(&pool, Some(&mem), &dirs).await;

        assert_eq!(report.moved, 1);
        assert_eq!(report.ocr_requeued, 0);
        assert_eq!(read_activity_path(&pool).await, new);
        assert_eq!(read_frames(&mem).await, vec![(new, 1, Some(7))]);
    }

    /// 旧路径仍在磁盘上时，即使新目录存在同名相对路径文件也不改写。
    #[tokio::test]
    async fn screenshot_still_in_place_is_left_alone() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        let old = dirs.old_path(SHOT);
        write_fake_screenshot(&old);
        write_fake_screenshot(&dirs.new_path(SHOT));
        seed_activity(&pool, &old).await;
        seed_frame(&mem, &old, 1, Some(7)).await;

        let report = run_relink(&pool, Some(&mem), &dirs).await;

        assert_eq!(report, RelinkReport::default());
        assert_eq!(read_activity_path(&pool).await, old);
        assert_eq!(read_frames(&mem).await, vec![(old, 1, Some(7))]);
    }

    /// 新旧位置都找不到文件时（如已被保留策略清理），原记录保持不变。
    #[tokio::test]
    async fn screenshot_missing_everywhere_is_left_alone() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let old = dirs.old_path(SHOT);
        std::fs::create_dir_all(dirs.root()).unwrap();
        seed_activity(&pool, &old).await;

        let report = run_relink(&pool, None, &dirs).await;

        assert_eq!(report, RelinkReport::default());
        assert_eq!(read_activity_path(&pool).await, old);
    }

    /// 父目录名不是 `YYYY-MM-DD` 的路径会被忽略，避免误改非截图路径。
    #[tokio::test]
    async fn path_without_date_folder_is_left_alone() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let old = dirs.old_path("misc/101530_123.jpg");
        write_fake_screenshot(&dirs.new_path("misc/101530_123.jpg"));
        seed_activity(&pool, &old).await;

        let report = run_relink(&pool, None, &dirs).await;

        assert_eq!(report, RelinkReport::default());
        assert_eq!(read_activity_path(&pool).await, old);
    }

    /// 因文件缺失被 OCR 跳过（`session_id = -1`）的帧会重置为待处理；已完成 OCR 的帧状态不变。
    #[tokio::test]
    async fn screenshot_skipped_by_ocr_goes_back_to_ocr() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        let (skipped, done) = (
            dirs.old_path(SHOT),
            dirs.old_path("2026-11-20/101535_456.jpg"),
        );
        write_fake_screenshot(&dirs.new_path(SHOT));
        write_fake_screenshot(&dirs.new_path("2026-11-20/101535_456.jpg"));
        seed_frame(&mem, &skipped, 1, Some(MISSING_FILE_SESSION_ID)).await;
        seed_frame(&mem, &done, 1, Some(7)).await;

        let report = run_relink(&pool, Some(&mem), &dirs).await;

        assert_eq!(report.moved, 2);
        assert_eq!(report.ocr_requeued, 1);
        assert_eq!(
            read_frames(&mem).await,
            vec![
                (dirs.new_path(SHOT), OCR_STATE_WAITING, None),
                (dirs.new_path("2026-11-20/101535_456.jpg"), 1, Some(7)),
            ]
        );
    }

    /// 目标路径已被其他帧占用时（`frames.path` 唯一），冲突行跳过，其余帧正常更新。
    #[tokio::test]
    async fn taken_path_is_skipped_and_other_screenshots_still_move() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        let (a, b) = ("2026-11-20/a.jpg", "2026-11-20/b.jpg");
        let (a_old, a_new) = (dirs.old_path(a), dirs.new_path(a));
        let (b_old, b_new) = (dirs.old_path(b), dirs.new_path(b));
        write_fake_screenshot(&a_new);
        write_fake_screenshot(&b_new);
        seed_frame(&mem, &a_old, 1, Some(7)).await;
        seed_frame(&mem, &a_new, 1, Some(8)).await;
        seed_frame(&mem, &b_old, 1, Some(9)).await;

        run_relink(&pool, Some(&mem), &dirs).await;

        assert_eq!(
            read_frames(&mem).await,
            vec![
                (a_old, 1, Some(7)),
                (a_new, 1, Some(8)),
                (b_new, 1, Some(9)),
            ]
        );
    }

    /// 记忆库不可用时，主库路径仍正常更新。
    #[tokio::test]
    async fn main_database_relinks_without_the_memory_database() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let (old, new) = (dirs.old_path(SHOT), dirs.new_path(SHOT));
        write_fake_screenshot(&new);
        seed_activity(&pool, &old).await;

        let report = run_relink(&pool, None, &dirs).await;

        assert_eq!(report.moved, 1);
        assert_eq!(read_activity_path(&pool).await, new);
    }

    /// 每次启动都会执行，重关联完成后再次运行应当无副作用。
    #[tokio::test]
    async fn second_run_changes_nothing() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        let old = dirs.old_path(SHOT);
        write_fake_screenshot(&dirs.new_path(SHOT));
        seed_activity(&pool, &old).await;
        seed_frame(&mem, &old, 1, Some(MISSING_FILE_SESSION_ID)).await;

        run_relink(&pool, Some(&mem), &dirs).await;
        let second = run_relink(&pool, Some(&mem), &dirs).await;

        assert_eq!(second, RelinkReport::default());
    }

    // ── 搬移截图 ──

    /// 写一个假截图文件，并在主库里记下它的路径。
    async fn seed_stored_screenshot(pool: &DbPool, path: &str) {
        write_fake_screenshot(path);
        seed_activity(pool, path).await;
    }

    async fn run_move(pool: &DbPool, mem: Option<&MemoryDb>, dirs: &TestDirs) -> RelinkReport {
        move_screenshots(pool, mem, &dirs.old_root(), &dirs.root())
            .await
            .unwrap()
    }

    /// 只数库里记着、在旧文件夹的日期文件夹下、文件还在的截图；两个库里的同一张只算一次。
    /// 搬移用同一套挑选规则，所以这些情况不在搬移的测试里重复。
    #[tokio::test]
    async fn count_counts_stored_screenshots_in_the_folder() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        let in_both = dirs.old_path("2026-11-20/a.jpg");
        let frame_only = dirs.old_path("2026-11-21/b.jpg");
        seed_stored_screenshot(&pool, &in_both).await;
        seed_frame(&mem, &in_both, 1, Some(7)).await;
        write_fake_screenshot(&frame_only);
        seed_frame(&mem, &frame_only, 1, Some(8)).await;
        // 不算的：不在日期文件夹下、文件已经没了、在别的文件夹、库里没记着
        seed_stored_screenshot(&pool, &dirs.old_path("misc/c.jpg")).await;
        seed_activity(&pool, &dirs.old_path("2026-11-22/gone.jpg")).await;
        seed_stored_screenshot(&pool, &dirs.new_path(SHOT)).await;
        write_fake_screenshot(&dirs.old_path("2026-11-20/not-stored.jpg"));

        let count = count_screenshots(&pool, Some(&mem), &dirs.old_root())
            .await
            .unwrap();

        assert_eq!(count, 2);
    }

    /// 文件搬到新文件夹的同名日期文件夹下，两个库里的路径跟着改，OCR 结果保留。
    #[tokio::test]
    async fn moved_screenshot_is_in_the_new_folder_and_its_paths_follow() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        let (old, new) = (dirs.old_path(SHOT), dirs.new_path(SHOT));
        seed_stored_screenshot(&pool, &old).await;
        seed_frame(&mem, &old, 1, Some(7)).await;

        let report = run_move(&pool, Some(&mem), &dirs).await;

        assert_eq!(report.moved, 1);
        assert!(!Path::new(&old).exists());
        assert_eq!(read_activity_path(&pool).await, new);
        assert_eq!(read_frames(&mem).await, vec![(new, 1, Some(7))]);
    }

    /// 新文件夹里已有同名文件时不覆盖；原件和它的路径都不动。
    #[tokio::test]
    async fn screenshot_whose_name_is_taken_stays_in_the_old_folder() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let (old, new) = (dirs.old_path(SHOT), dirs.new_path(SHOT));
        seed_stored_screenshot(&pool, &old).await;
        write_fake_screenshot(&new);
        std::fs::write(&new, b"taken").unwrap();

        let report = run_move(&pool, None, &dirs).await;

        assert_eq!(report, RelinkReport::default());
        assert!(Path::new(&old).is_file());
        assert_eq!(std::fs::read(&new).unwrap(), b"taken");
        assert_eq!(read_activity_path(&pool).await, old);
    }

    /// 一个日期文件夹搬不动（这里新文件夹里同名的位置是个文件），别的日期照样搬。
    #[tokio::test]
    async fn a_failed_date_folder_does_not_stop_the_others() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let (stuck, moving) = ("2026-11-20/a.jpg", "2026-11-21/b.jpg");
        seed_stored_screenshot(&pool, &dirs.old_path(stuck)).await;
        seed_stored_screenshot(&pool, &dirs.old_path(moving)).await;
        write_fake_screenshot(&dirs.new_path("2026-11-20"));

        let report = run_move(&pool, None, &dirs).await;

        assert_eq!(report.moved, 1);
        assert!(Path::new(&dirs.old_path(stuck)).is_file());
        assert!(Path::new(&dirs.new_path(moving)).is_file());
    }

    // ── 截图文件夹 ──

    /// 两个库里的路径都算，同一个文件夹只出现一次。只看路径，文件在不在都不影响。
    #[tokio::test]
    async fn roots_are_the_folders_above_the_date_folders() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        let mem = MemoryDb::open_in_memory().await.unwrap();
        seed_activity(&pool, &dirs.old_path("2026-11-20/a.jpg")).await;
        seed_activity(&pool, &dirs.old_path("2026-11-21/b.jpg")).await;
        seed_frame(&mem, &dirs.new_path("2026-11-22/c.jpg"), 1, Some(7)).await;

        let roots = screenshot_roots(&pool, Some(&mem)).await.unwrap();

        assert_eq!(roots, BTreeSet::from([dirs.old_root(), dirs.root()]));
    }

    /// 不在日期文件夹下的路径不算，否则会多放行它上上级的文件夹。
    #[tokio::test]
    async fn path_without_date_folder_gives_no_root() {
        let dirs = TestDirs::new();
        let pool = fresh_test_pool().await;
        seed_activity(&pool, &dirs.old_path("misc/c.jpg")).await;

        let roots = screenshot_roots(&pool, None).await.unwrap();

        assert!(roots.is_empty());
    }
}
