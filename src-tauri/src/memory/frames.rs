//! frames 表的读写:采集侧登记 + 消化 worker 消费。

use rusqlite::params;

use super::MemoryDb;
use crate::error::Result;
use crate::storage::SqliteResultExt;

/// 失败重试上限:超过后跳过,不让整晚消化卡死在一帧上。
pub const MAX_ATTEMPTS: i64 = 3;

/// 待消化的一帧。
#[derive(Debug, Clone)]
pub struct PendingFrame {
    pub path: String,
    pub ts: String,
    pub app_id: Option<String>,
    pub title: Option<String>,
}

impl PendingFrame {
    /// Returns the local date the screenshot was taken on.
    ///
    /// `ts` is RFC 3339 in the local time zone, so its first 10 characters are the date.
    pub fn local_date(&self) -> &str {
        self.ts.get(..10).unwrap_or(&self.ts)
    }
}

/// 采集侧登记:截图落盘成功后调一次。幂等(同路径重复登记忽略)。
pub async fn register(
    db: &MemoryDb,
    path: String,
    ts: String,
    app_id: Option<String>,
    title: Option<String>,
) -> Result<()> {
    db.0.call(move |conn| {
        conn.execute(
            "INSERT OR IGNORE INTO frames(path, ts, app_id, title) VALUES (?1, ?2, ?3, ?4)",
            params![path, ts, app_id, title],
        )
        .db()?;
        Ok(())
    })
    .await?;
    Ok(())
}

/// 积压计数:与 [`take_pending`] 完全同一口径(待处理 + 可重试失败)。
/// 总结前的 OCR 清积压阶段用它发进度、判终止。
pub async fn count_pending(db: &MemoryDb) -> Result<u64> {
    let n =
        db.0.call(move |conn| {
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM frames
                     WHERE ocr_state = 0 OR (ocr_state = 2 AND attempts < ?1)",
                    params![MAX_ATTEMPTS],
                    |r| r.get(0),
                )
                .db()?;
            Ok(n)
        })
        .await?;
    Ok(n.max(0) as u64)
}

/// 取一批待消化帧:待处理(0)优先,其次可重试的失败帧(2 且未超重试上限),按时间序。
pub async fn take_pending(db: &MemoryDb, limit: i64) -> Result<Vec<PendingFrame>> {
    let rows =
        db.0.call(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT path, ts, app_id, title FROM frames
                     WHERE ocr_state = 0 OR (ocr_state = 2 AND attempts < ?1)
                     ORDER BY ocr_state ASC, ts ASC LIMIT ?2",
                )
                .db()?;
            let out = stmt
                .query_map(params![MAX_ATTEMPTS, limit], |r| {
                    Ok(PendingFrame {
                        path: r.get(0)?,
                        ts: r.get(1)?,
                        app_id: r.get(2)?,
                        title: r.get(3)?,
                    })
                })
                .db()?
                .collect::<rusqlite::Result<Vec<_>>>()
                .db()?;
            Ok(out)
        })
        .await?;
    Ok(rows)
}

/// 消化成功:记完成态 + 会话归属。
pub async fn mark_done(db: &MemoryDb, path: String, session_id: i64) -> Result<()> {
    db.0.call(move |conn| {
        conn.execute(
            "UPDATE frames SET ocr_state = 1, session_id = ?2 WHERE path = ?1",
            params![path, session_id],
        )
        .db()?;
        Ok(())
    })
    .await?;
    Ok(())
}

/// 消化失败:标失败态并累计重试计数(达到上限后 take_pending 不再取它)。
pub async fn mark_failed(db: &MemoryDb, path: String) -> Result<()> {
    db.0.call(move |conn| {
        conn.execute(
            "UPDATE frames SET ocr_state = 2, attempts = attempts + 1 WHERE path = ?1",
            params![path],
        )
        .db()?;
        Ok(())
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn register_take_mark_roundtrip() {
        let db = MemoryDb::open_in_memory().await.unwrap();
        register(
            &db,
            "2026-07-05/a.jpg".into(),
            "2026-07-05T10:00:00+09:00".into(),
            Some("code".into()),
            Some("main.rs".into()),
        )
        .await
        .unwrap();
        // 幂等:重复登记不报错不重复
        register(&db, "2026-07-05/a.jpg".into(), "x".into(), None, None)
            .await
            .unwrap();

        let pending = take_pending(&db, 10).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].ts, "2026-07-05T10:00:00+09:00");

        mark_done(&db, "2026-07-05/a.jpg".into(), 42).await.unwrap();
        assert!(take_pending(&db, 10).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn failed_frame_retries_then_gives_up() {
        let db = MemoryDb::open_in_memory().await.unwrap();
        register(&db, "f.jpg".into(), "t".into(), None, None)
            .await
            .unwrap();
        for _ in 0..MAX_ATTEMPTS {
            assert_eq!(take_pending(&db, 10).await.unwrap().len(), 1);
            mark_failed(&db, "f.jpg".into()).await.unwrap();
        }
        // 达到重试上限 → 不再被取出
        assert!(take_pending(&db, 10).await.unwrap().is_empty());
    }

    /// 删掉最新的截图以后，新截图拿到新的 id。还指着旧 id 的段找不到截图，不会指到新截图上。
    #[tokio::test]
    async fn a_deleted_frame_id_is_not_reused() {
        let db = MemoryDb::open_in_memory().await.unwrap();
        for (path, ts) in [
            ("a.jpg", "2026-07-05T10:00:00+09:00"),
            ("b.jpg", "2026-07-05T10:00:30+09:00"),
        ] {
            register(&db, path.into(), ts.into(), None, None)
                .await
                .unwrap();
        }
        // 会话 1 的第 0 行来自 b。删掉 b，这一段还指着 b 的 id
        db.0.call(|conn| {
            conn.execute_batch(
                "INSERT INTO session_frames(session_id, first_line_no, frame_id)
                     SELECT 1, 0, id FROM frames WHERE path = 'b.jpg';
                 DELETE FROM frames WHERE path = 'b.jpg';",
            )
            .db()
        })
        .await
        .unwrap();
        register(
            &db,
            "c.jpg".into(),
            "2026-07-05T10:01:00+09:00".into(),
            None,
            None,
        )
        .await
        .unwrap();

        let shot =
            db.0.call(|conn| crate::memory::search::screenshot_of_line(conn, 1, 0))
                .await
                .unwrap();
        assert_eq!(shot, None, "旧的段不该指到新截图 c 上");
    }
}
