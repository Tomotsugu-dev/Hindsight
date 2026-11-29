//! 屏幕记忆库(memory.sqlite)——独立于主库的第二个数据库文件。
//!
//! 独立成库的理由(docs/design/screen-memory.md §5):用户可单独删除/迁移这份资产;
//! 避开主库单连接的写争用。**默认不进云同步**;用户在云同步设置里显式打开
//! 「聊天历史 / 屏幕记忆全文」开关后,由 sync 引擎按 guid 全量推拉(见 sync/engine/datasets.rs)。
//!
//! 本模块只提供连接与 schema;帧登记见 [`frames`],L3 折叠与 FTS 见 [`sessions`]。

pub mod compact;
pub mod digest;
pub mod frames;
pub mod migrations;
pub mod resident;
pub mod scheduled;
pub mod search;
pub mod sessions;
pub(crate) mod snippet;
pub mod status;

use std::path::PathBuf;

use crate::error::Result;
use crate::storage::{downgrade_guard, Connection, DbError, DbResult, SqliteResultExt};
use status::{Failure, MemoryStatus, StatusCell, Step};

/// 记忆库连接——与主库 [`crate::storage::DbPool`] 同样的薄包装,独立类型
/// 防止两个库的连接在函数签名里互相传错。
#[derive(Clone)]
pub struct MemoryDb(pub Connection);

/// A handle to the memory database. Capture, resident OCR, sync and the commands each keep a copy,
/// and call [`Self::get`] each time they use the database.
///
/// Callers must not keep the database that `get` returns: after a failed migration the database
/// is turned off, and `get` returns `None` from then on.
#[derive(Clone, Default)]
pub struct MemoryHandle {
    db: Option<MemoryDb>,
    status: StatusCell,
}

impl MemoryHandle {
    /// Creates the handle from the result of the open. `db` is the opened memory database, or
    /// `None` if the open failed. `status` must be the same `StatusCell` that was passed to
    /// [`MemoryDb::open_at`]: the maintenance task sets it to off when the migration fails.
    pub fn new(db: Option<MemoryDb>, status: StatusCell) -> Self {
        Self { db, status }
    }

    /// Returns the memory database, or `None` if it did not open or was turned off after a failed
    /// migration.
    ///
    /// Before the migration ends, this also returns the memory database. Use [`Self::settled`]
    /// before deleting data.
    pub fn get(&self) -> Option<&MemoryDb> {
        if matches!(self.status.get(), MemoryStatus::Off { .. }) {
            return None;
        }
        self.db.as_ref()
    }

    /// Waits until the migration ends, then returns the memory database. Returns `None` if the
    /// migration failed.
    ///
    /// The delete functions delete from the memory database first, then the screenshots and the
    /// main database. After a failed migration, every call on the memory database fails. When the
    /// memory database fails, the delete functions do not delete the screenshots or the main
    /// database.
    pub async fn settled(&self) -> Option<&MemoryDb> {
        if let (MemoryStatus::Upgrading, Some(db)) = (self.status.get(), &self.db) {
            // The connection runs its tasks in order. This empty task runs after the migration, so
            // the migration has ended when it returns
            let _ = db.0.call(|_| Ok(())).await;
        }
        self.get()
    }

    /// 测试用：迁移正在跑的句柄。往返回的 sender 发一次（或者丢掉它），迁移就失败、记忆库关掉。
    #[cfg(test)]
    pub(crate) async fn upgrading_for_test() -> (Self, std::sync::mpsc::Sender<()>) {
        let db = MemoryDb::open_in_memory().await.unwrap();
        let status = StatusCell::default();
        status.set(MemoryStatus::Upgrading);
        // 假的维护任务：占住连接，等到信号再像 maintain 那样先设成关闭、再关掉连接
        let (fail_tx, fail_rx) = std::sync::mpsc::channel::<()>();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (conn, cell) = (db.0.clone(), status.clone());
        tokio::spawn(async move {
            conn.call(move |c| {
                let _ = started_tx.send(());
                let _ = fail_rx.recv();
                cell.set(MemoryStatus::Off {
                    failure: Failure::new(Step::Migrate, &std::io::Error::other("test")),
                });
                turn_off(c)
            })
            .await
        });
        started_rx.await.unwrap();
        (Self::new(Some(db), status), fail_tx)
    }

    /// 测试用：迁移失败、记忆库已经关掉时的句柄。
    #[cfg(test)]
    pub(crate) async fn off_for_test() -> Self {
        let db = MemoryDb::open_in_memory().await.unwrap();
        db.0.call(turn_off).await.unwrap();
        let status = StatusCell::default();
        status.set(MemoryStatus::Off {
            failure: Failure::new(Step::Migrate, &std::io::Error::other("test")),
        });
        Self::new(Some(db), status)
    }
}

/// 记忆库文件路径:与主库同目录,按账号隔离(`hindsight-memory.<uid>.sqlite`)。
pub fn memory_db_path() -> Result<PathBuf> {
    let dir = crate::storage::db_path_dir()?;
    let name = match crate::account::db_uid() {
        Some(uid) => format!("hindsight-memory.{uid}.sqlite"),
        None => "hindsight-memory.sqlite".to_string(),
    };
    Ok(dir.join(name))
}

/// The statements that create `frames` and its index. New databases and the migration of old ones
/// both use them. Each screenshot takes one row.
///
/// `id` is an explicit primary key: `VACUUM` can renumber the hidden row ids, and then
/// `session_frames` would point to the wrong screenshots (ADR-0021). The index on
/// `(ocr_state, ts)` lets OCR quickly find the screenshots that are not recognized yet.
// TODO: AUTOINCREMENT 只是兜底。有几种删除会在 session_frames 里漏下指向已删截图的段，id 不复用，
// 它们才不会指到新截图上。以后删截图时要一并处理指向它的段（外键或统一的删除入口）
const FRAMES_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS frames (
        id          INTEGER PRIMARY KEY AUTOINCREMENT,
        path        TEXT UNIQUE,                 -- screenshot path
        ts          TEXT NOT NULL,               -- time taken (RFC 3339, local time zone; the first 10 characters are the local date)
        app_id      TEXT,
        title       TEXT,
        ocr_state   INTEGER NOT NULL DEFAULT 0,  -- 0 waiting, 1 done, 2 failed
        attempts    INTEGER NOT NULL DEFAULT 0,  -- failed attempts
        session_id  INTEGER                      -- the text session it belongs to
    );
    CREATE INDEX IF NOT EXISTS idx_frames_state ON frames(ocr_state, ts);";

/// The statement that creates `session_frames`. New databases and the migration of old ones both
/// use it. For each screenshot in a session, it keeps the line of the session text where the
/// screenshot's text starts.
///
/// For example, "0 → A, 3 → B" means lines 0–2 come from screenshot A, and the lines from 3 on
/// come from screenshot B. `WITHOUT ROWID` keeps the table in primary key order, so it needs no
/// separate primary key index.
const SESSION_FRAMES_TABLE: &str = "
    CREATE TABLE IF NOT EXISTS session_frames (
        session_id    INTEGER NOT NULL,
        first_line_no INTEGER NOT NULL,  -- the line of the session text where this run starts
        frame_id      INTEGER,           -- frames.id; NULL when the screenshot is gone
        PRIMARY KEY (session_id, first_line_no)
    ) WITHOUT ROWID;";

/// Replaces the connection with an empty read-only database in memory, so every later read and
/// write on it fails. The database file is closed and left as it is.
///
/// After a failed migration, the database still has the old layout, and reads and writes on it do
/// not always fail: a new screenshot is skipped without an error. So screen memory and chat
/// history are off for this run, and the next start tries the migration again.
fn turn_off(conn: &mut rusqlite::Connection) -> DbResult<()> {
    *conn =
        rusqlite::Connection::open_in_memory_with_flags(rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .db()?;
    Ok(())
}

/// The maintenance work: moves the database to the new layout if needed, writes the layout
/// version, then runs VACUUM if needed. Records the result in `status`.
///
/// Before a migration, the status is set to upgrading, and only then is `started` called, so the
/// frontend sees it as soon as the open returns. After the migration, the status goes back to
/// ready, and a failed VACUUM does not change it. If the migration fails, the status records why,
/// and the database is turned off: see [`turn_off`].
fn maintain(
    c: &mut rusqlite::Connection,
    status: &StatusCell,
    started: impl FnOnce(),
) -> DbResult<()> {
    // If this check fails, take it as no migration: the migration checks again and reports the
    // same error below
    if migrations::has_session_lines(c).unwrap_or(false) {
        status.set(MemoryStatus::Upgrading);
    }
    started();
    if let Err(e) = migrations::to_session_frames(c) {
        log::error!(
            "memory: migration failed, the memory database is off until the next start: {e}"
        );
        status.set(MemoryStatus::Off {
            failure: Failure::new(Step::Migrate, &e),
        });
        turn_off(c)?;
        return Ok(());
    }
    status.set(MemoryStatus::Ready);
    downgrade_guard::record(c, migrations::LAYOUT_VERSION)?;
    compact::compact(c)?;
    Ok(())
}

impl MemoryDb {
    /// Opens or creates the memory database and makes sure its tables exist.
    /// Calling it again is safe.
    ///
    /// `synchronous = NORMAL` for the same reason as the main database: see
    /// [`crate::storage::DbPool::open`].
    ///
    /// If the database's layout version is newer than this program's, it writes nothing and
    /// returns [`downgrade_guard::NewerLayout`].
    pub async fn open_at(path: &std::path::Path, status: &StatusCell) -> Result<Self> {
        let conn = Connection::open(path).await?;
        conn.call(|c| downgrade_guard::check(c, migrations::LAYOUT_VERSION))
            .await?;
        conn.call(|c| c.execute_batch("PRAGMA synchronous = NORMAL;").db())
            .await?;
        let db = Self(conn);
        db.init_schema().await?;
        db.start_maintenance(status.clone()).await;
        Ok(db)
    }

    /// Starts the maintenance work in the background: see [`maintain`]. Waits only until it starts,
    /// not until it ends.
    ///
    /// The connection runs one task at a time, in the order they were queued. This returns only
    /// after the maintenance has started, so later reads and writes queue up behind it and never
    /// see half-moved tables.
    async fn start_maintenance(&self, status: StatusCell) {
        let (started_tx, started) = tokio::sync::oneshot::channel();
        let conn = self.0.clone();
        tokio::spawn(async move {
            let done = conn
                .call(move |c| {
                    maintain(c, &status, || {
                        let _ = started_tx.send(());
                    })
                })
                .await;
            if let Err(e) = done {
                log::warn!("memory: maintenance failed: {e}");
            }
        });
        // If the connection is already closed, the task never starts and this gets an error.
        // Return anyway.
        let _ = started.await;
    }

    /// 按当前账号的默认路径打开。
    pub async fn open(status: &StatusCell) -> Result<Self> {
        let path = memory_db_path()?;
        Self::open_at(&path, status).await
    }

    /// 内存库,单元测试用。
    #[cfg(test)]
    pub async fn open_in_memory() -> Result<Self> {
        let conn = Connection::open(":memory:").await?;
        let db = Self(conn);
        db.init_schema().await?;
        Ok(db)
    }

    /// schema v2:L2/L3 所需(帧/会话/行/FTS)+ Chat 会话历史。
    /// CREATE 全部 IF NOT EXISTS,可重复执行;旧库重跑同一批次自动补新表,
    /// 无需分支迁移,user_version 仅作世代标记。
    async fn init_schema(&self) -> Result<()> {
        self.0
            .call(|conn| {
                // 启动时的库世代:v5(消息树)的存量串链回填只能跑一次,
                // 必须以"进程看到的旧版本"门控——下面的幂等批次会把
                // user_version 直接写成当前世代,不能事后再读。
                let prev_version: i64 = conn
                    .query_row("PRAGMA user_version", [], |r| r.get(0))
                    .db()?;
                conn.execute_batch("PRAGMA journal_mode = WAL;").db()?;
                conn.execute_batch(FRAMES_TABLE).db()?;
                conn.execute_batch(SESSION_FRAMES_TABLE).db()?;
                conn.execute_batch(
                    "-- L3 文本会话(折叠后的检索单元)
                    CREATE TABLE IF NOT EXISTS text_sessions (
                        id INTEGER PRIMARY KEY,
                        local_date TEXT NOT NULL,
                        started_ts TEXT NOT NULL,
                        ended_ts   TEXT NOT NULL,
                        app_id TEXT,
                        title  TEXT,
                        text   TEXT NOT NULL DEFAULT '',  -- 会话里的各行，按行号用换行连起来
                        guid   TEXT,                      -- 跨设备全局 id(可选上云用)
                        origin_device TEXT                -- NULL=本机;非 NULL=来自该设备
                    );

                    -- 全文索引:挂在会话文本上,trigram 支持中日文子串、语言无关
                    CREATE VIRTUAL TABLE IF NOT EXISTS text_sessions_fts USING fts5(
                        text, content='text_sessions', content_rowid='id',
                        tokenize='trigram'
                    );
                    CREATE TRIGGER IF NOT EXISTS text_sessions_ai
                    AFTER INSERT ON text_sessions BEGIN
                        INSERT INTO text_sessions_fts(rowid, text)
                        VALUES (new.id, new.text);
                    END;
                    CREATE TRIGGER IF NOT EXISTS text_sessions_au
                    AFTER UPDATE OF text ON text_sessions BEGIN
                        INSERT INTO text_sessions_fts(text_sessions_fts, rowid, text)
                        VALUES ('delete', old.id, old.text);
                        INSERT INTO text_sessions_fts(rowid, text)
                        VALUES (new.id, new.text);
                    END;
                    CREATE TRIGGER IF NOT EXISTS text_sessions_ad
                    AFTER DELETE ON text_sessions BEGIN
                        INSERT INTO text_sessions_fts(text_sessions_fts, rowid, text)
                        VALUES ('delete', old.id, old.text);
                    END;

                    -- Chat 会话(默认只在本地;guid 供可选上云时跨设备合并,
                    -- deleted_at 软删让删除能传播到其它设备)
                    -- 定时补识别的持久记账:mark = 'YYYY-MM-DD@HH:MM',
                    -- 每个时间点每天一行;重启不丢,每天至多一次跨进程成立。
                    -- 旧日期行由调度器写入新行时顺手清理。
                    CREATE TABLE IF NOT EXISTS scheduled_ocr_marks (
                        mark TEXT PRIMARY KEY
                    );

                    CREATE TABLE IF NOT EXISTS chat_conversations (
                        id          INTEGER PRIMARY KEY,
                        title       TEXT NOT NULL,   -- 首问截断自动生成,可重命名
                        created_ts  TEXT NOT NULL,
                        updated_ts  TEXT NOT NULL,   -- 最后一次变更时刻,列表按此倒序,同步 LWW 用
                        guid        TEXT,            -- 跨设备全局 id(hex)
                        deleted_at  TEXT             -- 软删时刻;NULL = 存活
                    );

                    -- Chat 消息:user / assistant 各一行;错误消息不落库(前端瞬态展示)
                    CREATE TABLE IF NOT EXISTS chat_messages (
                        id              INTEGER PRIMARY KEY,
                        conversation_id INTEGER NOT NULL,
                        role            TEXT NOT NULL,   -- 'user' | 'assistant'
                        content         TEXT NOT NULL,
                        citations       TEXT,            -- assistant: Vec<Citation> JSON;user: NULL
                        degraded        INTEGER NOT NULL DEFAULT 0,
                        created_ts      TEXT NOT NULL,
                        guid            TEXT,            -- 跨设备全局 id
                        conv_guid       TEXT,            -- 所属会话的 guid(跨设备解析用)
                        prompt_tokens     INTEGER,       -- 本轮上行 token(assistant)
                        completion_tokens INTEGER,       -- 本轮下行 token(assistant)
                        parent_guid     TEXT,            -- 消息树父指针;NULL = 会话根
                        reasoning_tokens  INTEGER,       -- 其中思考消耗(已含在 completion 内)
                        elapsed_ms        INTEGER        -- 本轮墙钟耗时(含工具执行,非纯思考)
                    );
                    CREATE INDEX IF NOT EXISTS idx_chat_messages_conv
                        ON chat_messages(conversation_id, id);

                    PRAGMA user_version = 5;",
                )
                .db()?;

                // ── v3 增量列(旧库补列;新库上面的 CREATE 已带) ──
                // CREATE IF NOT EXISTS 批次没法条件 ALTER,这里逐条加、
                // 重复列错误(duplicate column)视为已就绪静默跳过。
                for sql in [
                    "ALTER TABLE chat_conversations ADD COLUMN guid TEXT",
                    "ALTER TABLE chat_conversations ADD COLUMN deleted_at TEXT",
                    "ALTER TABLE chat_messages ADD COLUMN guid TEXT",
                    "ALTER TABLE chat_messages ADD COLUMN conv_guid TEXT",
                    "ALTER TABLE chat_messages ADD COLUMN prompt_tokens INTEGER",
                    "ALTER TABLE chat_messages ADD COLUMN completion_tokens INTEGER",
                    "ALTER TABLE chat_messages ADD COLUMN parent_guid TEXT",
                    "ALTER TABLE chat_messages ADD COLUMN reasoning_tokens INTEGER",
                    "ALTER TABLE chat_messages ADD COLUMN elapsed_ms INTEGER",
                    "ALTER TABLE text_sessions ADD COLUMN guid TEXT",
                    // 会话来源设备:NULL = 本机产出;非 NULL = 从该设备同步而来
                    "ALTER TABLE text_sessions ADD COLUMN origin_device TEXT",
                ] {
                    if let Err(e) = conn.execute(sql, []) {
                        let msg = e.to_string();
                        if !msg.contains("duplicate column") {
                            return Err(DbError::Rusqlite(e));
                        }
                    }
                }
                // guid 回填(hex(randomblob) 足够全局唯一)+ 唯一索引
                conn.execute_batch(
                    "UPDATE chat_conversations SET guid = lower(hex(randomblob(16)))
                       WHERE guid IS NULL;
                     UPDATE chat_messages SET guid = lower(hex(randomblob(16)))
                       WHERE guid IS NULL;
                     UPDATE chat_messages SET conv_guid =
                         (SELECT guid FROM chat_conversations c
                           WHERE c.id = chat_messages.conversation_id)
                       WHERE conv_guid IS NULL;
                     UPDATE text_sessions SET guid = lower(hex(randomblob(16)))
                       WHERE guid IS NULL;
                     CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_conv_guid
                         ON chat_conversations(guid);
                     CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_msg_guid
                         ON chat_messages(guid);
                     CREATE UNIQUE INDEX IF NOT EXISTS idx_sessions_guid
                         ON text_sessions(guid);
                     PRAGMA user_version = 5;",
                )
                .db()?;
                // ── v5 一次性迁移:存量线性消息串成父子链(树的平凡形态)──
                // 只在旧世代跑:树世代里 parent_guid 为 NULL 是"会话根/根的
                // 编辑分支"的合法状态,重跑会把它们错误串到别的消息底下。
                if prev_version < 5 {
                    conn.execute(
                        "UPDATE chat_messages SET parent_guid =
                             (SELECT m2.guid FROM chat_messages m2
                               WHERE m2.conversation_id = chat_messages.conversation_id
                                 AND m2.id < chat_messages.id
                               ORDER BY m2.id DESC LIMIT 1)
                           WHERE parent_guid IS NULL",
                        [],
                    )
                    .db()?;
                }
                Ok(())
            })
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 状态转成给前端的 JSON。
    fn json(status: &StatusCell) -> serde_json::Value {
        serde_json::to_value(status.get()).unwrap()
    }

    /// schema 建得起来 + trigram FTS 可用(bundled SQLite 版本达标的证明)。
    #[tokio::test]
    async fn schema_and_trigram_fts_work() {
        let db = MemoryDb::open_in_memory().await.unwrap();
        db.0.call(|conn| {
            conn.execute(
                "INSERT INTO text_sessions(local_date, started_ts, ended_ts, app_id, title, text)
                 VALUES ('2026-07-05', 't0', 't1', 'code', '标题', '订单编号八八四二 electric keyboard')",
                [],
            )
            .db()?;
            // 中文子串(非词边界)必须可命中——trigram 的核心诉求
            let hits: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM text_sessions_fts WHERE text_sessions_fts MATCH '单编号'",
                    [],
                    |r| r.get(0),
                )
                .db()?;
            assert_eq!(hits, 1);
            Ok(())
        })
        .await
        .unwrap();
    }

    fn columns(conn: &rusqlite::Connection, table: &str) -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")
            .unwrap();
        stmt.query_map([table], |r| r.get(0))
            .unwrap()
            .map(|name| name.unwrap())
            .collect()
    }

    /// 新库直接是 ADR-0021 的结构：frames 有 id、没有 local_date，没有 session_lines。
    #[tokio::test]
    async fn new_database_has_the_new_layout() {
        let db = MemoryDb::open_in_memory().await.unwrap();
        db.0.call(|conn| {
            assert_eq!(
                columns(conn, "frames"),
                [
                    "id",
                    "path",
                    "ts",
                    "app_id",
                    "title",
                    "ocr_state",
                    "attempts",
                    "session_id"
                ]
            );
            assert_eq!(
                columns(conn, "session_frames"),
                ["session_id", "first_line_no", "frame_id"]
            );
            assert!(columns(conn, "session_lines").is_empty());
            // 新库上迁移什么都不做
            assert!(!migrations::to_session_frames(conn).unwrap());
            Ok(())
        })
        .await
        .unwrap();
    }

    /// 在临时目录里写一个 0.12 的旧库：a 已识别、带一行字，b 待识别。`extra` 最后执行。
    /// 返回临时目录和库文件路径。
    fn old_database(name: &str, extra: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("hindsight-memory-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("memory.sqlite");
        let old = rusqlite::Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE frames (
                 path TEXT PRIMARY KEY, ts TEXT NOT NULL, local_date TEXT NOT NULL,
                 app_id TEXT, title TEXT,
                 ocr_state INTEGER NOT NULL DEFAULT 0, attempts INTEGER NOT NULL DEFAULT 0,
                 session_id INTEGER);
             CREATE TABLE session_lines (
                 session_id INTEGER NOT NULL, line_no INTEGER NOT NULL, text TEXT NOT NULL,
                 first_path TEXT NOT NULL, first_ts TEXT NOT NULL,
                 PRIMARY KEY (session_id, line_no));
             INSERT INTO frames VALUES
                 ('/shots/a.jpg', '2026-11-20T09:00:00+09:00', '2026-11-20', 'editor', 't', 1, 0, 1),
                 ('/shots/b.jpg', '2026-11-20T09:00:05+09:00', '2026-11-20', 'editor', 't', 0, 0, NULL);
             INSERT INTO session_lines VALUES
                 (1, 0, 'alpha line', '/shots/a.jpg', '2026-11-20T09:00:00+09:00');",
        )
        .unwrap();
        // 0.12.2 的其余表（text_sessions），再放进会话 1
        old.execute_batch(V0_12_2_SCHEMA_START).unwrap();
        old.execute(
            "INSERT INTO text_sessions(id, local_date, started_ts, ended_ts, app_id, title, text)
             VALUES (1, '2026-11-20', '2026-11-20T09:00:00+09:00', '2026-11-20T09:00:00+09:00',
                     'editor', 't', 'alpha line')",
            [],
        )
        .unwrap();
        old.execute_batch(extra).unwrap();
        (dir, path)
    }

    /// 迁移失败：之后的调用都报错，不在旧结构上读写；旧库原样留着，下次启动再迁移。
    #[tokio::test]
    async fn calls_fail_after_the_migration_fails() {
        // 先占住 frames_old，迁移第一步改表名就会失败
        let (dir, path) = old_database("migrate-fails", "CREATE TABLE frames_old (x);");

        let db = MemoryDb::open_at(&path, &StatusCell::default())
            .await
            .unwrap();
        let registered = frames::register(
            &db,
            "/shots/c.jpg".to_string(),
            "2026-11-20T09:01:00+09:00".to_string(),
            Some("editor".to_string()),
            None,
        )
        .await;
        assert!(registered.is_err(), "登记新截图应该报错");
        assert!(
            frames::take_pending(&db, 10).await.is_err(),
            "取待识别截图应该报错"
        );
        db.0.close().await.unwrap();

        // 旧库没动：还是两张截图、一行字
        let old = rusqlite::Connection::open(&path).unwrap();
        let count = |sql: &str| old.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(count("SELECT COUNT(*) FROM frames"), 2);
        assert_eq!(count("SELECT COUNT(*) FROM session_lines"), 1);
        drop(old);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 打开旧库后马上读写：排在迁移后面，读到的已经是新结构。
    #[tokio::test]
    async fn calls_after_open_wait_for_the_migration() {
        let (dir, path) = old_database("migrate", "");

        let db = MemoryDb::open_at(&path, &StatusCell::default())
            .await
            .unwrap();
        // 第一个调用：取待识别截图，用的是新结构的列
        let pending = frames::take_pending(&db, 10).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].local_date(), "2026-11-20");
        let (lines_left, runs) =
            db.0.call(|conn| {
                Ok((
                    columns(conn, "session_lines").len(),
                    conn.query_row("SELECT COUNT(*) FROM session_frames", [], |r| {
                        r.get::<_, i64>(0)
                    })?,
                ))
            })
            .await
            .unwrap();
        assert_eq!(lines_left, 0);
        assert_eq!(runs, 1);
        db.0.close().await.unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 新库、迁移过的库：打开后状态都是 ready。
    #[tokio::test]
    async fn status_is_ready_after_a_normal_open() {
        let (dir, path) = old_database("ready", "");
        // 第一次打开把旧库迁移完，第二次打开的就是迁移过的库；第三个是新库
        for path in [&path, &path, &dir.join("new.sqlite")] {
            let status = StatusCell::default();
            let db = MemoryDb::open_at(path, &status).await.unwrap();
            // 排在维护任务后面，返回时维护已经做完
            frames::take_pending(&db, 10).await.unwrap();
            assert_eq!(json(&status), json!({ "state": "ready" }));
            db.0.close().await.unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 不用迁移的库：维护开始时、做完后都是 ready，提示条不会闪一下。
    #[test]
    fn normal_start_never_shows_upgrading() {
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(FRAMES_TABLE).unwrap();
        conn.execute_batch(SESSION_FRAMES_TABLE).unwrap();

        let status = StatusCell::default();
        let mut at_start = None;
        maintain(&mut conn, &status, || at_start = Some(status.get())).unwrap();
        assert_eq!(at_start, Some(MemoryStatus::Ready));
        assert_eq!(status.get(), MemoryStatus::Ready);
    }

    /// 要迁移的库：开始迁移之前就是 upgrading，所以打开返回时前端已经能看到；迁移成功后回到 ready。
    #[test]
    fn status_is_upgrading_while_the_migration_runs() {
        let (dir, path) = old_database("upgrading", "");
        let mut conn = rusqlite::Connection::open(&path).unwrap();

        let status = StatusCell::default();
        let mut at_start = None;
        maintain(&mut conn, &status, || at_start = Some(json(&status))).unwrap();
        assert_eq!(at_start, Some(json!({ "state": "upgrading" })));
        assert_eq!(json(&status), json!({ "state": "ready" }));
        assert!(columns(&conn, "session_lines").is_empty(), "迁移做完了");

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 迁移失败：状态是 off，步骤是 migrate，种类和原始报错都给前端。
    #[tokio::test]
    async fn failed_migration_reports_step_kind_and_detail() {
        // 先占住 frames_old，迁移第一步改表名就会失败
        let (dir, path) = old_database("migrate-fails-status", "CREATE TABLE frames_old (x);");

        let status = StatusCell::default();
        let db = MemoryDb::open_at(&path, &status).await.unwrap();
        // 排在维护任务后面，返回时迁移已经失败了
        assert!(frames::take_pending(&db, 10).await.is_err());
        let v = json(&status);
        assert_eq!(v["state"], "off");
        assert_eq!(v["failure"]["step"], "migrate");
        assert_eq!(v["failure"]["kind"], "other");
        let detail = v["failure"]["detail"].as_str().unwrap();
        assert!(detail.contains("frames_old"), "原始报错：{detail}");

        db.0.close().await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 迁移失败、记忆库关掉以后，句柄不再给出记忆库，和打开失败时一样：各处就会跳过它。
    #[tokio::test]
    async fn get_gives_none_after_a_failed_migration() {
        // 先占住 frames_old，迁移第一步改表名就会失败
        let (dir, path) = old_database("handle-off", "CREATE TABLE frames_old (x);");

        let status = StatusCell::default();
        let db = MemoryDb::open_at(&path, &status).await.unwrap();
        let handle = MemoryHandle::new(Some(db.clone()), status);
        // 排在维护任务后面，返回时迁移已经失败了
        assert!(frames::take_pending(&db, 10).await.is_err());
        assert!(handle.get().is_none(), "关掉的记忆库不该再给出去");

        db.0.close().await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 迁移还在跑：get 照样给出库，settled 要等迁移结束；迁移失败了，settled 给 None。
    #[tokio::test]
    async fn settled_waits_for_the_migration_to_end() {
        let (handle, fail_migration) = MemoryHandle::upgrading_for_test().await;
        assert!(handle.get().is_some(), "迁移还在跑，get 照样给出库");

        let mut settled = std::pin::pin!(handle.settled());
        let waited =
            tokio::time::timeout(std::time::Duration::from_millis(200), &mut settled).await;
        assert!(waited.is_err(), "迁移还没结束，settled 不该返回");

        fail_migration.send(()).unwrap();
        assert!(settled.await.is_none(), "迁移失败了，settled 应该给 None");
    }

    /// 打开失败：文件不是数据库。报错换算成 open 这一步、corrupt，原始报错原样给前端。
    #[tokio::test]
    async fn open_failure_reports_step_open() {
        let dir = std::env::temp_dir().join(format!(
            "hindsight-memory-open-fails-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("memory.sqlite");
        std::fs::write(&path, "not a database. ".repeat(64)).unwrap();

        let Err(e) = MemoryDb::open_at(&path, &StatusCell::default()).await else {
            panic!("打开应该失败");
        };
        let failure = serde_json::to_value(Failure::new(Step::Open, &e)).unwrap();
        assert_eq!(failure["step"], "open");
        assert_eq!(failure["kind"], "corrupt");
        assert_eq!(failure["detail"], e.to_string());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 记忆库按 WAL + NORMAL 打开，和主库一样。
    #[tokio::test]
    async fn open_at_uses_wal_and_normal_sync() {
        let dir =
            std::env::temp_dir().join(format!("hindsight-memory-open-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let db = MemoryDb::open_at(&dir.join("memory.sqlite"), &StatusCell::default())
            .await
            .unwrap();
        let (mode, sync): (String, i64) =
            db.0.call(|c| {
                let mode = c.query_row("PRAGMA journal_mode", [], |r| r.get(0)).db()?;
                let sync = c.query_row("PRAGMA synchronous", [], |r| r.get(0)).db()?;
                Ok((mode, sync))
            })
            .await
            .unwrap();
        assert_eq!(mode, "wal");
        assert_eq!(sync, 1, "1 = NORMAL");
        db.0.close().await.unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// v0.12.2 打开记忆库时执行的语句，原样抄到建 session_lines 为止（中文注释也是原样）。
    /// 退回 0.12 时，它会在迁移过的库里重新建出一张空的 session_lines。
    const V0_12_2_SCHEMA_START: &str = "PRAGMA journal_mode = WAL;

        -- 每个落盘帧一条(采集侧登记,消化 worker 消费)
        CREATE TABLE IF NOT EXISTS frames (
            path        TEXT PRIMARY KEY,   -- 截图相对路径(相对截图根目录)
            ts          TEXT NOT NULL,      -- 拍摄时刻(RFC3339)
            local_date  TEXT NOT NULL,      -- 本地日期(YYYY-MM-DD)
            app_id      TEXT,
            title       TEXT,
            ocr_state   INTEGER NOT NULL DEFAULT 0,  -- 0待 1完 2失败
            attempts    INTEGER NOT NULL DEFAULT 0,  -- 失败重试计数
            session_id  INTEGER             -- L3 文本会话归属
        );
        CREATE INDEX IF NOT EXISTS idx_frames_state
            ON frames(ocr_state, ts);

        -- L3 文本会话(折叠后的检索单元)
        CREATE TABLE IF NOT EXISTS text_sessions (
            id INTEGER PRIMARY KEY,
            local_date TEXT NOT NULL,
            started_ts TEXT NOT NULL,
            ended_ts   TEXT NOT NULL,
            app_id TEXT,
            title  TEXT,
            text   TEXT NOT NULL DEFAULT '',  -- session_lines 的物化拼接
            guid   TEXT,                      -- 跨设备全局 id(可选上云用)
            origin_device TEXT                -- NULL=本机;非 NULL=来自该设备
        );

        -- 行级留痕:每个唯一行 + 首次出现帧(证据卡精确到帧)
        CREATE TABLE IF NOT EXISTS session_lines (
            session_id INTEGER NOT NULL,
            line_no    INTEGER NOT NULL,
            text       TEXT NOT NULL,
            first_path TEXT NOT NULL,
            first_ts   TEXT NOT NULL,
            PRIMARY KEY (session_id, line_no)
        );";

    /// 退回 0.12 再升回来：迁移会再跑一次。截图的 id 不能变，每一行还对到原来的截图。
    #[tokio::test]
    async fn a_second_migration_keeps_frame_ids() {
        let (dir, path) = old_database("second-migration", "");
        // 第一次迁移：a 的 id 是 1，b 是 2
        let db = MemoryDb::open_at(&path, &StatusCell::default())
            .await
            .unwrap();
        frames::take_pending(&db, 10).await.unwrap();
        db.0.close().await.unwrap();

        // 在新结构上留一个 id 空洞：加上 c（id 3，会话 1 从第 1 行起是它的），再删掉 b
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "INSERT INTO frames(id, path, ts, app_id, title, ocr_state, session_id)
                 VALUES (3, '/shots/c.jpg', '2026-11-20T09:00:10+09:00', 'editor', 't', 1, 1);
             INSERT INTO session_frames VALUES (1, 1, 3);
             DELETE FROM frames WHERE path = '/shots/b.jpg';",
        )
        .unwrap();
        // 退回 0.12：它重新建出一张空的 session_lines
        conn.execute_batch(V0_12_2_SCHEMA_START).unwrap();
        drop(conn);

        // 升回来：又迁移一次
        let db = MemoryDb::open_at(&path, &StatusCell::default())
            .await
            .unwrap();
        let (migrated, ids, line_0, line_1) =
            db.0.call(|conn| {
                let mut stmt = conn.prepare("SELECT id, path FROM frames ORDER BY id")?;
                let ids = stmt
                    .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((
                    !migrations::has_session_lines(conn)?,
                    ids,
                    search::screenshot_of_line(conn, 1, 0)?.map(|(path, _)| path),
                    search::screenshot_of_line(conn, 1, 1)?.map(|(path, _)| path),
                ))
            })
            .await
            .unwrap();
        assert!(migrated, "又迁移了一次");
        assert_eq!(
            ids,
            [
                (1, "/shots/a.jpg".to_string()),
                (3, "/shots/c.jpg".to_string())
            ]
        );
        assert_eq!(line_0.as_deref(), Some("/shots/a.jpg"));
        assert_eq!(line_1.as_deref(), Some("/shots/c.jpg"));

        db.0.close().await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// downgrade_guard 里的版本号；没有这张表就是空的。
    fn layout_versions(conn: &rusqlite::Connection) -> Vec<i64> {
        if columns(conn, "downgrade_guard").is_empty() {
            return Vec::new();
        }
        let mut stmt = conn.prepare("SELECT version FROM downgrade_guard").unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .map(|version| version.unwrap())
            .collect()
    }

    /// 库里所有表、索引、触发器的定义。
    fn schema(conn: &rusqlite::Connection) -> Vec<(String, String, Option<String>)> {
        let mut stmt = conn
            .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|row| row.unwrap())
            .collect()
    }

    /// 迁移完的库、新库：维护做完后都记下结构版本号 1，只有一行。
    #[tokio::test]
    async fn the_layout_version_is_recorded() {
        let (dir, path) = old_database("layout-version", "");
        // 第二次打开同一个库：不会多出一行
        for path in [&path, &path, &dir.join("new.sqlite")] {
            let db = MemoryDb::open_at(path, &StatusCell::default())
                .await
                .unwrap();
            frames::take_pending(&db, 10).await.unwrap();
            db.0.close().await.unwrap();

            let conn = rusqlite::Connection::open(path).unwrap();
            assert_eq!(layout_versions(&conn), [1]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 迁移失败的库还是旧结构，不记结构版本号。
    #[tokio::test]
    async fn a_failed_migration_records_no_version() {
        let (dir, path) = old_database("layout-version-failed", "CREATE TABLE frames_old (x);");
        let db = MemoryDb::open_at(&path, &StatusCell::default())
            .await
            .unwrap();
        assert!(frames::take_pending(&db, 10).await.is_err());
        db.0.close().await.unwrap();

        let conn = rusqlite::Connection::open(&path).unwrap();
        assert!(layout_versions(&conn).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 库的结构版本号比这个程序新：打不开，种类是 newer，而且一条都不写。
    #[tokio::test]
    async fn a_newer_layout_is_refused() {
        let (dir, _) = old_database("layout-version-newer", "");
        let path = dir.join("newer.sqlite");
        // 假装更新的版本升级过这个库
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE downgrade_guard (version INTEGER NOT NULL, app_version TEXT);
             INSERT INTO downgrade_guard VALUES (2, '0.99.0');
             PRAGMA user_version = 99;",
        )
        .unwrap();
        let before = schema(&conn);
        drop(conn);

        let Err(e) = MemoryDb::open_at(&path, &StatusCell::default()).await else {
            panic!("应该打不开");
        };
        let failure = serde_json::to_value(Failure::new(Step::Open, &e)).unwrap();
        assert_eq!(failure["step"], "open");
        assert_eq!(failure["kind"], "newer");
        assert_eq!(failure["appVersion"], "0.99.0");
        let detail = failure["detail"].as_str().unwrap();
        assert!(
            detail.contains("0.99.0"),
            "原始报错里有要装的版本：{detail}"
        );

        let conn = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(schema(&conn), before, "表结构没变");
        let user_version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(user_version, 99, "user_version 没被改");
        assert_eq!(layout_versions(&conn), [2]);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
