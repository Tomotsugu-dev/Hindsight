use std::collections::HashMap;

use crate::error::Result;
use crate::storage::{downgrade_guard, DbPool, SqliteResultExt};

const MIGRATIONS: &[&str] = &[
    // v1
    r#"
    CREATE TABLE IF NOT EXISTS activities (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        started_at      TEXT NOT NULL,
        ended_at        TEXT NOT NULL,
        duration_secs   INTEGER NOT NULL,
        local_date      TEXT NOT NULL,
        local_hour      INTEGER NOT NULL,
        process_name    TEXT NOT NULL,
        window_title    TEXT,
        category_id     TEXT NOT NULL,
        screenshot_path TEXT,
        image_hash      INTEGER,
        device_id       TEXT NOT NULL DEFAULT 'local'
    );
    CREATE INDEX IF NOT EXISTS idx_activities_date       ON activities(local_date);
    CREATE INDEX IF NOT EXISTS idx_activities_date_hour  ON activities(local_date, local_hour);
    CREATE INDEX IF NOT EXISTS idx_activities_process    ON activities(process_name);
    CREATE INDEX IF NOT EXISTS idx_activities_device     ON activities(device_id);

    CREATE TABLE IF NOT EXISTS categories (
        id      TEXT PRIMARY KEY,
        name    TEXT NOT NULL,
        color   TEXT NOT NULL,
        builtin INTEGER NOT NULL DEFAULT 0
    );

    CREATE TABLE IF NOT EXISTS app_categories (
        process_name TEXT PRIMARY KEY,
        category_id  TEXT NOT NULL REFERENCES categories(id)
    );
    "#,
    // v2
    r#"
    CREATE TABLE IF NOT EXISTS process_paths (
        process_name      TEXT PRIMARY KEY,
        exe_path          TEXT NOT NULL,
        seen_at           TEXT NOT NULL
    );
    "#,
    // v3：清空旧 seed 写进 app_categories 的假名字
    r#"
    DELETE FROM app_categories;
    "#,
    // v4：清掉历史记录里 process_name 是完整路径的脏数据
    // SQLite 没有 reverse/basename，cleanup 直接删，下次采集会用 basename 重新写入
    r#"
    DELETE FROM activities
    WHERE process_name LIKE '%\%' OR process_name LIKE '%/%';

    DELETE FROM process_paths
    WHERE process_name LIKE '%\%' OR process_name LIKE '%/%';
    "#,
    // v5：取消"内置分类不可删"的设定；同时确保 6 个默认分类存在（仅首启时插入）
    r#"
    UPDATE categories SET builtin = 0;

    INSERT OR IGNORE INTO categories(id, name, color, builtin) VALUES('code',   '编程', '#a78bfa', 0);
    INSERT OR IGNORE INTO categories(id, name, color, builtin) VALUES('browse', '浏览', '#60a5fa', 0);
    INSERT OR IGNORE INTO categories(id, name, color, builtin) VALUES('talk',   '社交', '#34d399', 0);
    INSERT OR IGNORE INTO categories(id, name, color, builtin) VALUES('design', '设计', '#fbbf24', 0);
    INSERT OR IGNORE INTO categories(id, name, color, builtin) VALUES('fun',    '娱乐', '#fb7185', 0);
    INSERT OR IGNORE INTO categories(id, name, color, builtin) VALUES('other',  '其他', '#94a3b8', 0);
    "#,
    // v6：为分类加上图标字段，给 6 个默认分类填好默认图标
    r#"
    ALTER TABLE categories ADD COLUMN icon TEXT NOT NULL DEFAULT 'Tag';

    UPDATE categories SET icon = 'Code'           WHERE id = 'code';
    UPDATE categories SET icon = 'Globe'          WHERE id = 'browse';
    UPDATE categories SET icon = 'MessageCircle'  WHERE id = 'talk';
    UPDATE categories SET icon = 'Brush'          WHERE id = 'design';
    UPDATE categories SET icon = 'Gamepad2'       WHERE id = 'fun';
    UPDATE categories SET icon = 'MoreHorizontal' WHERE id = 'other';
    "#,
    // v7：用户设置（单行 JSON 表）
    r#"
    CREATE TABLE IF NOT EXISTS settings_store (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        data TEXT NOT NULL
    );
    INSERT OR IGNORE INTO settings_store(id, data) VALUES (1, '{}');
    "#,
    // v8：多设备云同步基础设施
    // - 给共享数据加 updated_at + 软删除列（LWW + tombstone）
    // - activities 加 remote_id / updated_at / origin（不软删）
    // - 新表：devices / sync_outbox / sync_cursor / auth_state
    r#"
    ALTER TABLE categories     ADD COLUMN updated_at TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z';
    ALTER TABLE categories     ADD COLUMN deleted_at TEXT;
    ALTER TABLE app_categories ADD COLUMN updated_at TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z';
    ALTER TABLE app_categories ADD COLUMN deleted_at TEXT;
    ALTER TABLE process_paths  ADD COLUMN updated_at TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z';

    ALTER TABLE activities ADD COLUMN remote_id  TEXT;
    ALTER TABLE activities ADD COLUMN updated_at TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z';
    ALTER TABLE activities ADD COLUMN origin     TEXT NOT NULL DEFAULT 'local';

    CREATE UNIQUE INDEX IF NOT EXISTS idx_activities_remote
      ON activities(device_id, remote_id) WHERE remote_id IS NOT NULL;

    CREATE TABLE IF NOT EXISTS devices (
      device_id     TEXT PRIMARY KEY,
      display_name  TEXT NOT NULL,
      color         TEXT NOT NULL DEFAULT '#60a5fa',
      icon          TEXT NOT NULL DEFAULT 'Monitor',
      os            TEXT,
      last_seen_at  TEXT,
      is_self       INTEGER NOT NULL DEFAULT 0,
      updated_at    TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z',
      deleted_at    TEXT
    );

    CREATE TABLE IF NOT EXISTS sync_outbox (
      id            INTEGER PRIMARY KEY AUTOINCREMENT,
      op            TEXT NOT NULL,
      entity        TEXT NOT NULL,
      entity_pk     TEXT NOT NULL,
      payload       TEXT NOT NULL,
      created_at    TEXT NOT NULL,
      attempts      INTEGER NOT NULL DEFAULT 0,
      last_error    TEXT,
      next_retry_at TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_outbox_due ON sync_outbox(next_retry_at);

    CREATE TABLE IF NOT EXISTS sync_cursor (
      entity         TEXT PRIMARY KEY,
      last_pulled_at TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z'
    );

    CREATE TABLE IF NOT EXISTS auth_state (
      id                INTEGER PRIMARY KEY CHECK (id = 1),
      uid               TEXT,
      email             TEXT,
      refresh_token_enc BLOB,
      access_token      TEXT,
      expires_at        TEXT
    );
    INSERT OR IGNORE INTO auth_state(id) VALUES(1);

    -- 把现有 activities 的 updated_at 回填到 ended_at（首次同步会推这批存量）
    UPDATE activities SET updated_at = ended_at WHERE updated_at = '1970-01-01T00:00:00Z';
    "#,
    // v9：切换云同步后端，旧 cursor 名不再使用，outbox 从头开始。
    r#"
    DELETE FROM sync_outbox;
    DELETE FROM sync_cursor;
    "#,
    // v10：把默认分类 'talk' 的名字从 "沟通" 改成 "社交"。
    // 只在用户没改过名字时才动；已改名的不覆盖。同时 bump updated_at 让同步推一次。
    r#"
    UPDATE categories
       SET name = '社交',
           updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
     WHERE id = 'talk' AND name = '沟通';
    "#,
];

/// v11：清掉跨 OS 拉过来的 process_paths / app_categories 脏数据。
/// process_name / exe_path 在不同系统语义不一样：
///   Windows: process_name 形如 "chrome.exe"，exe_path "C:\\..."
///   macOS:   process_name 形如 "Google Chrome"，exe_path "/Applications/.../MacOS/..."
/// 在同步引擎做了 OS 过滤之前，这两张表里混进了别的 OS 的行（key 对不上 / 撞车把本机路径覆盖掉）。
/// activities 不在这里清 —— 跨设备聚合活动时长是 app 的核心价值，Windows 的活动记录留着。
#[cfg(target_os = "macos")]
const CROSS_OS_CLEANUP_SQL: &str = r#"
    DELETE FROM process_paths
    WHERE exe_path = '' OR exe_path NOT LIKE '/%';

    DELETE FROM app_categories
    WHERE process_name LIKE '%.exe' OR process_name LIKE '%.EXE';
"#;

// GLOB '?:\*' / '?:/*' —— Windows 路径形如 C:\... 或 C:/...
#[cfg(target_os = "windows")]
const CROSS_OS_CLEANUP_SQL: &str = r#"
    DELETE FROM process_paths
    WHERE exe_path = '' OR (exe_path NOT GLOB '?:\*' AND exe_path NOT GLOB '?:/*');

    DELETE FROM app_categories
    WHERE process_name NOT LIKE '%.exe';
"#;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const CROSS_OS_CLEANUP_SQL: &str = "";

/// v13：把每个历史 local_date（origin='local'）重新入 outbox，启动后 push tick 会把所有
/// 日期的 ndjson 全量推到 Drive。
///
/// 背景：v9 那次 backend 切换（Firestore → Drive）一刀切清空了 sync_outbox，导致 v9
/// 之前采集的活动数据从未推到 Drive。之后 [activities.rs:seal_session] 只对当前正在
/// 结束的那条会话入 outbox，历史日期没机会被重新触发 → Drive 上缺一大堆 ndjson。
///
/// 这里按 local_date 分组，每个日期一行 outbox：
///   - payload.localDate 是 [group_outbox] 唯一用到的字段（决定文件名 day 部分）
///   - entity_pk 用 MIN(id) 仅满足 NOT NULL 约束；build_activities_day 实际重新查全量
///   - next_retry_at 必须跟 chrono::to_rfc3339() 同格式 ("...+00:00") 才能被字典序对比
///     选中（[engine.rs:read_due_outbox]）。SQLite 的 datetime() 输出 "...Z" 后缀比不过，
///     这里直接写远古时间字面量。
///
/// 副作用：每台老设备启动后会一次性多推几次（每个历史日期一次），其它设备 pull 时会
/// 把 modifiedTime 刷新过的同名文件重新下载一遍，但去重靠 (device_id, remote_id)，
/// LWW 比较 updated_at，本地数据不会丢、不会重复。
const BACKFILL_OUTBOX_SQL: &str = r#"
    INSERT INTO sync_outbox(op, entity, entity_pk, payload, created_at, attempts, next_retry_at)
    SELECT 'upsert', 'activity', CAST(MIN(id) AS TEXT),
           json_object('localDate', local_date),
           '1970-01-01T00:00:00+00:00',
           0,
           '1970-01-01T00:00:00+00:00'
    FROM activities
    WHERE origin = 'local'
    GROUP BY local_date;
"#;

/// v12：占位，无操作。
///
/// 上一版本里这个槽位曾经是个错误的「删除跨 OS activities」迁移，已被 revert，但部分
/// 用户的 schema_version 表里 v12 已被记录为 done。新装机器跑这里 = no-op，老用户
/// 框架直接跳过 —— 两边都对得上，只是 v12 这个版本号永久作废。
const V12_PLACEHOLDER: &str = "";

/// v14：建 app_icons 表，存解码好的 PNG 字节，让 icon 数据跨设备同步。
/// 解决「Mac 看 Windows 同步过来的 activities 拿不到 icon」—— Windows 端的 chrome.exe
/// 在 Mac 上没文件可提取，必须由原始设备把 icon 字节传上来。
///
/// 不做 OS 过滤同步：process_name 跨 OS key 不撞（Win="chrome.exe" / mac="Google Chrome"），
/// 各 OS 上传各自的，对方按 process_name 精确查就能给跨设备的活动行渲染图标。
const APP_ICONS_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS app_icons (
      process_name TEXT PRIMARY KEY,
      icon_png     BLOB NOT NULL,
      updated_at   TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z',
      deleted_at   TEXT
    );
"#;

/// v15：app_groups + app_group_members —— 跨设备配对的核心数据层。
///
/// 解决：xcap 在不同 OS 上对同一 app 返回不同 owner_name（mac="Code" /
/// win="Visual Studio Code"），导致同一 app 在 UI 里出现两条独立记录、分类要分别绑定
/// 两次。新模型把 (display_name, category_id) 挂到 group 上，每个 process_name 通过
/// app_group_members 指向自己的组。
///
/// **关键设计**：group_id 初始值就用 process_name 自身，不用随机 UUID。理由：两台设备
/// 各自跑 backfill 时用同样的 process_name 会产生**同样的 group_id**，跨设备同步后
/// 自然合并。如果用随机 UUID，每台 backfill 出不同 ID，sync 后会出现两个名字相同
/// 但 ID 不同的重复组。
///
/// 跨 OS 同步：app_groups 和 app_group_members 都不做 OS 过滤 —— 这就是这个功能的
/// 核心价值。
///
/// 与 app_categories 的关系：app_groups.category_id 是新的 source of truth；
/// app_categories 表保留作为「组 → 成员分类」的 derived view，由 group 操作的代码
/// 同步维护。下游报表查询 (reports.rs 的 LEFT JOIN app_categories) 不动，依然能拿到
/// 正确的分类。
///
/// Backfill 用临时表保证 (process_name → group_id) 的两次插入用同一个生成的 ID：
const APP_GROUPS_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS app_groups (
      id           TEXT PRIMARY KEY,
      display_name TEXT NOT NULL,
      category_id  TEXT,
      updated_at   TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z',
      deleted_at   TEXT
    );

    CREATE TABLE IF NOT EXISTS app_group_members (
      process_name TEXT PRIMARY KEY,
      group_id     TEXT NOT NULL REFERENCES app_groups(id),
      updated_at   TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z',
      deleted_at   TEXT
    );
    CREATE INDEX IF NOT EXISTS idx_app_group_members_group ON app_group_members(group_id);

    -- Backfill：每个出现过的 process_name（来自 activities 或 app_categories）建一个
    -- 单成员组，group_id = process_name 自身（确定性、跨设备一致）。category_id 从
    -- 现有 app_categories 继承，让老用户配过的分类不丢。
    INSERT INTO app_groups (id, display_name, category_id, updated_at, deleted_at)
    SELECT p.process_name AS id,
           p.process_name AS display_name,
           (SELECT ac.category_id FROM app_categories ac
              WHERE ac.process_name = p.process_name AND ac.deleted_at IS NULL
              LIMIT 1) AS category_id,
           strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
           NULL
    FROM (
        SELECT DISTINCT process_name FROM activities
        UNION
        SELECT DISTINCT process_name FROM app_categories WHERE deleted_at IS NULL
    ) p
    WHERE p.process_name IS NOT NULL
      AND p.process_name <> ''
      AND p.process_name <> 'Unknown'
      AND NOT EXISTS (SELECT 1 FROM app_groups g WHERE g.id = p.process_name);

    INSERT INTO app_group_members (process_name, group_id, updated_at, deleted_at)
    SELECT p.process_name,
           p.process_name,
           strftime('%Y-%m-%dT%H:%M:%fZ', 'now'),
           NULL
    FROM (
        SELECT DISTINCT process_name FROM activities
        UNION
        SELECT DISTINCT process_name FROM app_categories WHERE deleted_at IS NULL
    ) p
    WHERE p.process_name IS NOT NULL
      AND p.process_name <> ''
      AND p.process_name <> 'Unknown'
      AND NOT EXISTS (SELECT 1 FROM app_group_members m WHERE m.process_name = p.process_name);
"#;

/// v16：给 categories 加 sort_order 列，让用户能拖拽排序。回填用现有的稳定可视顺序
/// （'other' 在最后、其它按 id 字典序）作为初始值，前端排序后会把每个 category 的
/// sort_order 改成 0,1,2... 然后跨同步走 category outbox 推到对端，LWW 保证一致。
const ADD_CATEGORY_SORT_ORDER_SQL: &str = r#"
    ALTER TABLE categories ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;

    UPDATE categories SET sort_order = (
        SELECT rn FROM (
            SELECT id,
                   ROW_NUMBER() OVER (ORDER BY (id = 'other') ASC, id) - 1 AS rn
            FROM categories
        ) ranked
        WHERE ranked.id = categories.id
    );
"#;

/// v17：给老安装的隐私 URL 关键词列表补上 `/password`。
/// 原因：v17 之前 default_privacy_url_keywords() 是 9 项，老安装的 settings_store
/// 已固化成 9 项；后端把 `/password` 加进默认（第 10 项）只对新安装生效，老用户列表
/// 里仍没有 `/password`，导致 chrome://password-manager 这类页面拦不住。
///
/// 三种状态分别处理：
/// - 字段不存在（settings JSON 没写过 privacyUrlKeywords）→ 写入完整 10 项默认
/// - 字段存在但列表里**没有** `/password` → append 一项
/// - 已经有 `/password` → 不动
///
/// 用户事后再删掉 `/password` 不会被这条迁移撤销（schema_version 只跑一次）。
const ADD_PASSWORD_TO_PRIVACY_DEFAULT_SQL: &str = r#"
    -- 字段缺失：直接补完整 10 项
    UPDATE settings_store
    SET data = json_set(
        data,
        '$.privacyUrlKeywords',
        json('["/login","/signin","/sign-in","/sign_in","/auth","/oauth","/sso","/logon","/connect/authorize","/password"]')
    )
    WHERE id = 1
      AND json_type(data, '$.privacyUrlKeywords') IS NULL;

    -- 字段已存在但不含 /password：append
    UPDATE settings_store
    SET data = json_insert(data, '$.privacyUrlKeywords[#]', '/password')
    WHERE id = 1
      AND json_type(data, '$.privacyUrlKeywords') = 'array'
      AND NOT EXISTS (
          SELECT 1 FROM json_each(json_extract(data, '$.privacyUrlKeywords'))
          WHERE value = '/password'
      );
"#;

/// v18：AI 总结结果缓存表（Phase 1B-γ）。
///
/// 按 (local_date, segment_idx) 主键缓存每段的 LLM 输出，避免切日期 / 重启后重跑——
/// vision 推理在 CPU 上 5 段 ~2-3 分钟，重算代价很大。
///
/// 字段语义：
/// - segment_idx 是该段在 settings.ai.segments 数组里的下标，用户改段配置后旧总结仍能查到（label/start_hour/end_hour 都冗余存了）
/// - model 存生成时用的 active_main 文件名；用户换模型后旧总结不擦，UI 可显示"由旧模型生成"
/// - status 区分 ok / skipped_no_screenshots / error；error 行 content 为空，error 字段填 fmt_send_err 输出
///
/// 不进 sync_outbox：本地产物 + 模型差异大，跨设备同步无意义。
const AI_SUMMARIES_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS ai_summaries (
      local_date    TEXT NOT NULL,
      segment_idx   INTEGER NOT NULL,
      label         TEXT NOT NULL,
      start_hour    INTEGER NOT NULL,
      end_hour      INTEGER NOT NULL,
      content       TEXT NOT NULL,
      model         TEXT NOT NULL,
      status        TEXT NOT NULL,
      error         TEXT,
      generated_at  TEXT NOT NULL,
      PRIMARY KEY (local_date, segment_idx)
    );
    CREATE INDEX IF NOT EXISTS idx_ai_summaries_date ON ai_summaries(local_date);
"#;

/// v20：给 ai_image_descriptions 加性能采集列（Phase 1B-γ+ 调试 tab）。
///
/// 三列都允许 NULL —— 老行 backfill 不到这些数据；llama-server 偶尔不返 usage 时
/// 也写 NULL，前端 UI 显示"—"兜底。
const AI_IMAGE_DESC_PERF_COLS_SQL: &str = r#"
    ALTER TABLE ai_image_descriptions ADD COLUMN latency_ms INTEGER;
    ALTER TABLE ai_image_descriptions ADD COLUMN prompt_tokens INTEGER;
    ALTER TABLE ai_image_descriptions ADD COLUMN completion_tokens INTEGER;
"#;

/// v21：给 ai_summaries / ai_image_descriptions 加 source 列，PK 含 source。
///
/// 拆分日报（source='daily'）和调试（source='debug'）数据：
/// - 调试 tab 跑总结不再覆盖日报页同日数据
/// - 调试 tab 删除按钮只删自己那一支
/// - DailyTab 读 source='daily'，DebugTab 读 source='debug'
///
/// SQLite 不支持 ALTER PK，走经典 create-new + INSERT SELECT + drop + rename：
/// 老行视为 'daily'（DEFAULT），用户保留所有日报历史。
const AI_TABLES_ADD_SOURCE_SQL: &str = r#"
    CREATE TABLE ai_summaries_new (
      source        TEXT NOT NULL DEFAULT 'daily',
      local_date    TEXT NOT NULL,
      segment_idx   INTEGER NOT NULL,
      label         TEXT NOT NULL,
      start_hour    INTEGER NOT NULL,
      end_hour      INTEGER NOT NULL,
      content       TEXT NOT NULL,
      model         TEXT NOT NULL,
      status        TEXT NOT NULL,
      error         TEXT,
      generated_at  TEXT NOT NULL,
      PRIMARY KEY (source, local_date, segment_idx)
    );
    INSERT INTO ai_summaries_new (
      source, local_date, segment_idx, label, start_hour, end_hour,
      content, model, status, error, generated_at
    )
    SELECT 'daily', local_date, segment_idx, label, start_hour, end_hour,
           content, model, status, error, generated_at
      FROM ai_summaries;
    DROP TABLE ai_summaries;
    ALTER TABLE ai_summaries_new RENAME TO ai_summaries;
    CREATE INDEX IF NOT EXISTS idx_ai_summaries_date
      ON ai_summaries(source, local_date);

    CREATE TABLE ai_image_descriptions_new (
      source            TEXT NOT NULL DEFAULT 'daily',
      local_date        TEXT NOT NULL,
      segment_idx       INTEGER NOT NULL,
      image_index       INTEGER NOT NULL,
      screenshot_path   TEXT NOT NULL,
      description       TEXT NOT NULL,
      model             TEXT NOT NULL,
      generated_at      TEXT NOT NULL,
      latency_ms        INTEGER,
      prompt_tokens     INTEGER,
      completion_tokens INTEGER,
      PRIMARY KEY (source, local_date, segment_idx, image_index)
    );
    INSERT INTO ai_image_descriptions_new (
      source, local_date, segment_idx, image_index, screenshot_path,
      description, model, generated_at, latency_ms, prompt_tokens, completion_tokens
    )
    SELECT 'daily', local_date, segment_idx, image_index, screenshot_path,
           description, model, generated_at, latency_ms, prompt_tokens, completion_tokens
      FROM ai_image_descriptions;
    DROP TABLE ai_image_descriptions;
    ALTER TABLE ai_image_descriptions_new RENAME TO ai_image_descriptions;
    CREATE INDEX IF NOT EXISTS idx_ai_image_desc_segment
      ON ai_image_descriptions(source, local_date, segment_idx);
"#;

/// v19：逐图描述缓存表（Phase 1B-γ 两步生成）。
///
/// 总结流程改成两步：
///   step 1：每张抽帧后的截图独立送 vision LLM 拿到一段描述（多模态调用）
///   step 2：把同段所有描述 + 应用统计拼成纯文本，再送 LLM 写段总结（文本调用）
///
/// 这张表存 step 1 的产物：每张图的描述。前端调试 tab 可以拉来看模型对每张图怎么读，
/// 也方便 step 2 重跑时不用再让模型看图（直接用已有描述节省时间 / token）。
///
/// 主键 (local_date, segment_idx, image_index)；image_index 是抽帧后的 0-based 顺序。
/// 段重跑时整段先 DELETE 再 INSERT，避免新旧抽帧序串场。
const AI_IMAGE_DESCRIPTIONS_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS ai_image_descriptions (
      local_date      TEXT NOT NULL,
      segment_idx     INTEGER NOT NULL,
      image_index     INTEGER NOT NULL,
      screenshot_path TEXT NOT NULL,
      description     TEXT NOT NULL,
      model           TEXT NOT NULL,
      generated_at    TEXT NOT NULL,
      PRIMARY KEY (local_date, segment_idx, image_index)
    );
    CREATE INDEX IF NOT EXISTS idx_ai_image_desc_segment
      ON ai_image_descriptions(local_date, segment_idx);
"#;

/// v22：截图 embedding 缓存表（Phase 1C — 相似度去重）。
///
/// 总结时算 MobileNet 576-dim 向量做余弦阈值去重；首次跑算 + 写表，后续命中即取，
/// 5x 加速大日全段重跑。
///
/// 复合主键 `(screenshot_path, model_id)` —— 将来要 swap 到 DINOv2 或别的 backbone
/// 时换 model_id 即可，旧行自然失效不冲突；不需要单独写迁移擦旧 embedding。
///
/// embedding BLOB = `f32 × dim` 的 little-endian raw bytes（4 字节/float × 576 = 2304 B）。
/// 序列化用 `bytemuck::cast_slice` / `f32::to_le_bytes`，反序列化用 `f32::from_le_bytes`。
const SCREENSHOT_EMBEDDINGS_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS screenshot_embeddings (
        screenshot_path TEXT NOT NULL,
        model_id        TEXT NOT NULL,
        dim             INTEGER NOT NULL,
        embedding       BLOB NOT NULL,
        created_at      TEXT NOT NULL DEFAULT (datetime('now')),
        PRIMARY KEY (screenshot_path, model_id)
    );
    CREATE INDEX IF NOT EXISTS idx_screenshot_embeddings_path
        ON screenshot_embeddings (screenshot_path);
"#;

/// v23：把所有 settings_store 行的 `screenshotEnabled` 重置为 false。
///
/// 背景：截图功能从 v0.5.7 → v0.6.5 一路踩了多屏 / 多 Space / Sequoia TCC 弹框 /
/// xcap 失效 / Finder 黑屏等一长串问题。v0.6.6 起改成"用户主动 opt-in"，所有用户
/// （新装 + 升级）首次进 v0.6.6 都从截图关闭状态开始；要继续用截图，去
/// 设置 → 通用 → 启用截图 手动打开。
///
/// 用 `json_set` 直接 patch settings JSON：
/// - 字段不存在（pre-v0.6.2 老用户）→ 写入 false
/// - 字段存在（v0.6.2-v0.6.5 用户，无论原值 true 还是 false）→ 覆盖为 false
///
/// 用户进入 v0.6.6 后改回 true，下次启动 v23 已 in schema_version 不会再跑。
const RESET_SCREENSHOT_ENABLED_TO_FALSE_SQL: &str = r#"
    UPDATE settings_store
    SET data = json_set(data, '$.screenshotEnabled', json('false'))
    WHERE id = 1;
"#;

/// v24：重置 `drive_files` pull 游标到 epoch，让下次 pull 重新枚举 Drive 上所有文件。
///
/// 背景：v24 之前的 [sync/engine/pull.rs:flush_pull] 有个静默丢数据 bug —— 把 listing
/// 整批的 max(modifiedTime) 直接写回游标，无视 Pass 2 里 download / merge 失败的文件。
/// 下次 pull `modifiedTime > cursor` 查询会跳过那些失败文件；过往日期的 activities ndjson
/// 不会再被源端 republish（[activities.rs:seal_session] 只对当下会话入 outbox），所以
/// **数据永久丢失**在消费端。两台设备「所有设备」聚合长期对不上就是这个原因。
///
/// 修完 pull 路径后，本地 DB 已经有缺失数据。重置游标让下次 pull 走全量；upsert 走
/// `(device_id, remote_id)` 幂等 + LWW updated_at，重复拉无副作用，缺失的行会被补回。
/// 一次性副作用：升级后第一次 pull 比平时慢（要重新下载所有 Drive 文件）。
const RESET_DRIVE_FILES_CURSOR_SQL: &str = r#"
    UPDATE sync_cursor
       SET last_pulled_at = '1970-01-01T00:00:00Z'
     WHERE entity = 'drive_files';
"#;

/// v25：把 push 侧 dead-letter 行重新激活 + 兜底再跑一遍 v13 风格的 activities backfill。
///
/// 背景：[sync/engine/io.rs:MAX_ATTEMPTS] = 10，push 失败走 [bump_outbox_retry] 指数退避
/// 累加计数器，10 次后 `read_due_outbox` 用 `WHERE attempts < MAX_ATTEMPTS` 过滤永远不再选中。
/// 全局 grep `attempts` 唯一的写入位置是累加 1，**没有任何路径把它重置为 0**，UI 也没有
/// 「重试死信」入口。用户上云第一周遇到一次连续失败（Drive 5xx / 网络抖动 / token 续期）
/// 就让对应那天的 outbox 行永久卡住，Drive 上从此缺这天的 ndjson；pull 再幂等也补不回来。
///
/// 第一段：把 `attempts >= 10` 的死信 attempts=0 + next_retry_at=epoch + 清 last_error，
/// 下次 push tick 重新走 [build_activities_day]，按当前本地 DB 全量重写 Drive 文件。
/// 整个流程幂等（成功后 outbox 行 delete）。
///
/// 第二段：兜底重新 enqueue 每个 (origin='local', local_date) 一条 outbox。覆盖
/// "outbox 行从未产生" 的 edge case —— 比如 v9 切后端 + v13 backfill 之后某些天数据漏入。
/// 不是幂等的（INSERT 不带 OR IGNORE），但 push.group_outbox 按 Activities(date) 把
/// 同天的重复行塌成一次 build + 一次上传，最终 Drive 状态正确。
///
/// 一次性副作用：升级后下个 push tick 会一口气把所有死信对应的 ndjson 重推 Drive，
/// 持续几分钟，期间 API quota 会被占用。
const REACTIVATE_DEAD_LETTER_SQL: &str = r#"
    UPDATE sync_outbox
       SET attempts = 0,
           next_retry_at = '1970-01-01T00:00:00+00:00',
           last_error = NULL
     WHERE attempts >= 10;

    INSERT INTO sync_outbox(op, entity, entity_pk, payload, created_at, attempts, next_retry_at)
    SELECT 'upsert', 'activity', CAST(MIN(a.id) AS TEXT),
           json_object('localDate', a.local_date),
           '1970-01-01T00:00:00+00:00',
           0,
           '1970-01-01T00:00:00+00:00'
    FROM activities a
    WHERE a.origin = 'local'
      AND NOT EXISTS (
          SELECT 1 FROM sync_outbox so
          WHERE so.entity = 'activity'
            AND json_extract(so.payload, '$.localDate') = a.local_date
      )
    GROUP BY a.local_date;
"#;

/// v26：activities 行身份对称化。
///
/// 让每条 active activities 行都有 `remote_id`（取自 `id` 本身），把
/// `idx_activities_remote (device_id, remote_id) WHERE remote_id IS NOT NULL`
/// 唯一索引的覆盖范围从「仅 origin='remote' 行」扩展到**所有 active 行**。
///
/// 解决的问题：
///   1. 旧设计本机 local 行 `remote_id=NULL`，[pull.rs] 的 self-skip
///      （`if device_id == self_id { continue; }`）必须存在 —— 不然 pull 自己的
///      ndjson 时 `upsert_remote_activity` 的 `(device_id, remote_id)` 查询碰不到
///      `NULL` 的 local 行，每条会被 INSERT 两份。
///   2. self-skip 一存在，「清空本机数据库」之后 mac 自己永远拉不回 Drive 上的历史
///      —— 即便文件还在 Drive 上。
///
/// 修复后：
///   - local 行也走 `(device_id, remote_id)` 索引，pull 自己的 ndjson 时正常走
///     LWW 路径（找到本机行 + updated_at 比较 + 决定 update / no-op），不会重复 INSERT
///   - 可以安全移除 self-skip，让本机能从 Drive 完整恢复自己的历史
///
/// 两段：
/// 1. 回填存量本机 local 行 `remote_id = CAST(id AS TEXT)`（无副作用，仅设字段）
/// 2. 创建 AFTER INSERT trigger：任何新 INSERT 若 `remote_id IS NULL`，自动设
///    `remote_id = CAST(NEW.id AS TEXT)`。这样 [`activities.rs:insert_new`]
///    无需改代码，未来插入路径也覆盖到
///
/// 副作用：旧 [pull.rs:upsert_remote_activity] 走 INSERT 不带 remote_id；这条迁移之后
/// trigger 不会覆盖那条路径（pull 自己显式传 remote_id），所以 remote 镜像行行为不变。
const ACTIVITIES_LOCAL_REMOTE_ID_SQL: &str = r#"
    UPDATE activities SET remote_id = CAST(id AS TEXT)
     WHERE remote_id IS NULL;

    CREATE TRIGGER IF NOT EXISTS activities_local_remote_id
    AFTER INSERT ON activities
    FOR EACH ROW WHEN NEW.remote_id IS NULL
    BEGIN
        UPDATE activities SET remote_id = CAST(NEW.id AS TEXT) WHERE id = NEW.id;
    END;
"#;

/// v27：新增「隐藏」默认分类。被指派到这分类的应用从所有时长聚合中被排除——
/// 日/周/月统计图表、Top 排行榜、AI 总结都看不到。
///
/// 字段设计：
/// - `builtin = 1` 让 [`categories::delete`](crate::repo::categories::delete) 现有的
///   "内置分类不可删"检查生效。v5 把所有旧默认分类的 builtin 置 0，本次是唯一保留 1 的。
/// - `updated_at = '1970-01-01T00:00:00Z'` epoch 时间戳 → 任何用户改动（rename/换色/换 icon）
///   通过 sync LWW 必然覆盖，跨设备一致。
/// - `sort_order = MAX+1` 排到列表最末（用户主动拖动可改）。
///
/// 不入 outbox：对齐 v5/v6 默认分类的 migration 做法——各端独立 INSERT OR IGNORE 幂等，
/// 改名等用户操作走正常 [`update`](crate::repo::categories::update) 路径 enqueue 同步。
///
/// 软删边界：若用户曾通过非常手段删过 hidden（deleted_at 非空），INSERT OR IGNORE
/// 跳过 → 不自动复活。这是 acceptable 取舍：正常 API 路径有 builtin 守门，不应有此情况。
const ADD_HIDDEN_CATEGORY_SQL: &str = r#"
    INSERT OR IGNORE INTO categories(id, name, color, icon, builtin, sort_order, updated_at)
    VALUES (
        'hidden',
        '隐藏',
        '#64748b',
        'EyeOff',
        1,
        COALESCE((SELECT MAX(sort_order) + 1 FROM categories WHERE deleted_at IS NULL), 0),
        '1970-01-01T00:00:00Z'
    );
"#;

/// v29：默认 seed 「工作」大类 + 「办公」分类，且把 编程 / 办公 默认归入 工作。
/// 跟 v5（默认 6 个分类）+ v27（隐藏分类）同款幂等首启 seed 模式。
///
/// 设计要点：
/// - `INSERT OR IGNORE` —— 已存在（含用户已删的软删行）一律跳过，不抢回。
/// - 默认 assign 走 `super_category_id IS NULL` 的守门：用户已经主动把分类归到别的
///   大类的不动；只把"还没归入任何大类"的 编程 / 办公 默认推进 工作。
/// - 用固定 id `'work'`（不 UUID），方便后续 migration 或前端 i18n 锁定。
/// - epoch updated_at 同 v27：用户后续改名等改动 LWW 必胜。
const SEED_DEFAULT_WORK_SUPER_SQL: &str = r#"
    -- 新增 office 默认分类 —— 但仅当用户没有任何 id 或 name 已匹配"办公/office"的活动分类
    -- （`INSERT OR IGNORE` 只防 id 撞车，用户曾用别的 UUID 手动建了「办公」时拦不住，
    --  所以这里用 SELECT...WHERE NOT EXISTS 双校验：id='office' / name='办公' / name='office'
    --  任一已存在的活动分类即跳过插入）
    INSERT INTO categories(id, name, color, icon, builtin, sort_order, updated_at)
    SELECT 'office', '办公', '#0ea5e9', 'Briefcase', 0,
           COALESCE((SELECT MAX(sort_order) + 1 FROM categories WHERE deleted_at IS NULL), 0),
           '1970-01-01T00:00:00Z'
     WHERE NOT EXISTS (
         SELECT 1 FROM categories
          WHERE deleted_at IS NULL
            AND (id = 'office' OR TRIM(name) = '办公' OR LOWER(TRIM(name)) = 'office')
     );

    -- 新增 work 默认大类（id 固定 'work'，INSERT OR IGNORE 防重复）
    INSERT OR IGNORE INTO super_categories(id, name, color, icon, sort_order, updated_at)
    VALUES (
        'work',
        '工作',
        '#8b5cf6',
        'Briefcase',
        0,
        '1970-01-01T00:00:00Z'
    );

    -- 把 编程 / 任何"办公-like"分类 默认归入 工作 —— 仅当它们还未归入任何大类时。
    -- 用户已自创办公（UUID id）也会被匹配上，跟新 seed 的 office 行为一致。
    UPDATE categories SET super_category_id = 'work', updated_at = '1970-01-01T00:00:00Z'
     WHERE deleted_at IS NULL
       AND super_category_id IS NULL
       AND (
           id = 'code'
           OR id = 'office'
           OR TRIM(name) = '办公'
           OR LOWER(TRIM(name)) = 'office'
       );
"#;

/// v32：「社交」大类，把现有 talk (name='社交') 默认归入。
/// 单子分类大类——后续用户可继续拖别的 social-related 分类（如微信 / Discord 自创）进来。
const SEED_DEFAULT_SOCIAL_SUPER_SQL: &str = r#"
    INSERT OR IGNORE INTO super_categories(id, name, color, icon, sort_order, updated_at)
    VALUES ('social', '社交', '#34d399', 'MessageCircle', 2, '1970-01-01T00:00:00Z');

    UPDATE categories SET super_category_id = 'social', updated_at = '1970-01-01T00:00:00Z'
     WHERE deleted_at IS NULL
       AND super_category_id IS NULL
       AND (id = 'talk' OR TRIM(name) = '社交');
"#;

/// v33：「浏览」大类，把现有 browse (name='浏览') 默认归入。
/// 跟 social 同款单子分类大类；id / color / icon 复用 v5 seed 的 browse 分类，
/// 保持视觉一致（Globe + #60a5fa 蓝）。sort_order=3 接在 social 后面。
const SEED_DEFAULT_BROWSE_SUPER_SQL: &str = r#"
    INSERT OR IGNORE INTO super_categories(id, name, color, icon, sort_order, updated_at)
    VALUES ('browse', '浏览', '#60a5fa', 'Globe', 3, '1970-01-01T00:00:00Z');

    UPDATE categories SET super_category_id = 'browse', updated_at = '1970-01-01T00:00:00Z'
     WHERE deleted_at IS NULL
       AND super_category_id IS NULL
       AND (id = 'browse' OR TRIM(name) = '浏览');
"#;

/// v31：拆解 fun 默认分类 → 引入「娱乐」大类 + 「游戏」「影音」两个子分类。
///
/// 原 v5 的 `fun` (name='娱乐') 是一个粗粒度分类，跟 v29 引入大类后的"娱乐应该是 super"
/// 概念冲突。这里做"破坏性 reset"：
///   1. 清掉 app_groups / app_categories 里所有指向 fun 的 binding（app 落 NULL = 未分类）
///   2. 软删 fun 本身（避免 UI 上出现"娱乐(大类) + 娱乐(分类)"双同名）
///   3. 新建 play 大类 + game / video 两个子分类，auto-assign 子分类到 play
///
/// 用户的 app 绑定丢失但 process_name / activities 数据完全不动；用户可在新分类下重新绑定。
const SEED_DEFAULT_PLAY_SUPER_SQL: &str = r#"
    -- 1. 清掉 app_groups 指向 fun 的归属（app 变成未分类）
    UPDATE app_groups SET category_id = NULL, updated_at = '1970-01-01T00:00:00Z'
     WHERE category_id = 'fun';

    -- 2. 清掉旧 app_categories 镜像表里指向 fun 的行（软删）
    UPDATE app_categories SET deleted_at = '1970-01-01T00:00:00Z',
                              updated_at = '1970-01-01T00:00:00Z'
     WHERE category_id = 'fun' AND deleted_at IS NULL;

    -- 3. 软删 fun 分类本身（builtin=0，没有保护）
    UPDATE categories SET deleted_at = '1970-01-01T00:00:00Z'
     WHERE id = 'fun' AND deleted_at IS NULL;

    -- 4. 新增 play 大类（id 固定，跟 work 同款套路）
    INSERT OR IGNORE INTO super_categories(id, name, color, icon, sort_order, updated_at)
    VALUES ('play', '娱乐', '#ec4899', 'Sparkles', 1, '1970-01-01T00:00:00Z');

    -- 5. 新增 game 分类，直接 super=play
    INSERT INTO categories(id, name, color, icon, builtin, sort_order, super_category_id, updated_at)
    SELECT 'game', '游戏', '#fb7185', 'Gamepad2', 0,
           COALESCE((SELECT MAX(sort_order) + 1 FROM categories WHERE deleted_at IS NULL), 0),
           'play',
           '1970-01-01T00:00:00Z'
     WHERE NOT EXISTS (
         SELECT 1 FROM categories
          WHERE deleted_at IS NULL
            AND (id = 'game' OR TRIM(name) = '游戏')
     );

    -- 6. 新增 video 分类，直接 super=play
    INSERT INTO categories(id, name, color, icon, builtin, sort_order, super_category_id, updated_at)
    SELECT 'video', '影音', '#a855f7', 'Film', 0,
           COALESCE((SELECT MAX(sort_order) + 1 FROM categories WHERE deleted_at IS NULL), 0),
           'play',
           '1970-01-01T00:00:00Z'
     WHERE NOT EXISTS (
         SELECT 1 FROM categories
          WHERE deleted_at IS NULL
            AND (id = 'video' OR TRIM(name) = '影音')
     );

    -- 7. 把所有 game/video-like 分类（含用户自创 UUID）默认归入 play 大类，
    --    仅当它们未归入任何大类时
    UPDATE categories SET super_category_id = 'play', updated_at = '1970-01-01T00:00:00Z'
     WHERE deleted_at IS NULL
       AND super_category_id IS NULL
       AND (id IN ('game', 'video') OR TRIM(name) IN ('游戏', '影音'));
"#;

/// v30：「工作沟通」分类 + 自动归入「工作」大类。跟 v29 的 office 同款幂等 seed
/// 模式：name / id 双校验，已存在则跳过；assign 时仅当 super_category_id IS NULL 才覆盖。
const SEED_DEFAULT_WORKCHAT_SQL: &str = r#"
    INSERT INTO categories(id, name, color, icon, builtin, sort_order, updated_at)
    SELECT 'workchat', '工作沟通', '#14b8a6', 'MessageCircle', 0,
           COALESCE((SELECT MAX(sort_order) + 1 FROM categories WHERE deleted_at IS NULL), 0),
           '1970-01-01T00:00:00Z'
     WHERE NOT EXISTS (
         SELECT 1 FROM categories
          WHERE deleted_at IS NULL
            AND (id = 'workchat' OR TRIM(name) = '工作沟通')
     );

    -- 把所有"工作沟通"-like 分类（不管 id 是新 seed 的 workchat 还是用户自创 UUID）
    -- 默认归入 work 大类——仅当它们还未归入任何大类时。
    UPDATE categories SET super_category_id = 'work', updated_at = '1970-01-01T00:00:00Z'
     WHERE deleted_at IS NULL
       AND super_category_id IS NULL
       AND (id = 'workchat' OR TRIM(name) = '工作沟通');
"#;

/// v28：「大类」(super-category) 容器层。把多个 categories 装进同一个大类，方便用户在
/// 分类很多时按"工作 / 娱乐 / 学习"这种顶层归类组织。
///
/// 设计要点：
/// - 独立表 `super_categories`（不复用 categories 自引用），跟普通 categories 视觉/语义都不同
///   —— 大类只是容器，不参与时长统计的 JOIN 路径（统计仍按 categories 聚合）。
/// - `categories.super_category_id TEXT NULL`：NULL = 未归入大类 = "未归入"行渲染。
///   不加 FK constraint：大类软删后悬挂引用应该被 LEFT JOIN 回退到 orphan，
///   而不是 cascade 把分类删掉。
/// - sort_order / updated_at / deleted_at 全套——为日后接入 sync 留好接口（v43 起上 outbox）。
const ADD_SUPER_CATEGORIES_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS super_categories (
        id          TEXT PRIMARY KEY,
        name        TEXT NOT NULL,
        color       TEXT NOT NULL,
        icon        TEXT NOT NULL,
        sort_order  INTEGER NOT NULL DEFAULT 0,
        updated_at  TEXT NOT NULL DEFAULT '1970-01-01T00:00:00Z',
        deleted_at  TEXT
    );

    ALTER TABLE categories ADD COLUMN super_category_id TEXT;
"#;

/// v34：清理"调试字符串残片"垃圾进程名（如 `"8607797 pid=58750 ]"`）。
///
/// 这些是 AppKit/xcap 在进程启动/退出瞬间偶发给出的碎片名，被 capture 层写进了
/// activities / app_group* 等表，前端表现为无图标、无标题的幽灵应用行。
/// capture 层已加 `is_garbage_window_name` 防护不再产生新行；这里把存量清掉。
/// 真实应用名不会包含 `" pid="`，硬删安全。幂等：重跑命中 0 行。
const CLEANUP_GARBAGE_PROCESS_NAMES_SQL: &str = r#"
    DELETE FROM activities        WHERE process_name LIKE '% pid=%';
    DELETE FROM app_group_members WHERE process_name LIKE '% pid=%';
    DELETE FROM app_groups        WHERE id           LIKE '% pid=%';
    DELETE FROM app_categories    WHERE process_name LIKE '% pid=%';
    DELETE FROM process_paths     WHERE process_name LIKE '% pid=%';
    DELETE FROM app_icons         WHERE process_name LIKE '% pid=%';
"#;

/// v35：截图去重"合并留痕"表。dedup 丢帧时记 member → representative 归属，
/// 让搜索/回溯能把被合并帧折算回代表帧的时间段，也给将来补 OCR/描述留账。
/// 本地派生数据：不同步、purge_local_data / 清空截图时一并清。
const ADD_SCREENSHOT_DEDUP_MAP_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS screenshot_dedup_map (
        member_path TEXT PRIMARY KEY,
        rep_path    TEXT NOT NULL,
        local_date  TEXT NOT NULL,
        created_at  TEXT NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_dedup_map_rep  ON screenshot_dedup_map(rep_path);
    CREATE INDEX IF NOT EXISTS idx_dedup_map_date ON screenshot_dedup_map(local_date);
"#;

/// v36：activities 加 `excluded` 列——忽略规则（进程 + 标题关键词）命中的行不计入
/// 统计/报表/AI 总结，记录与截图本身照常。本机派生标记：不入 outbox、不进 push 的
/// ndjson，pull 的 LWW UPDATE 也不触碰；采集/合并时按本机规则写入，规则变更由
/// `activities::reapply_ignore_rules` 全表重算。
/// 不建索引：excluded=0 覆盖绝大多数行，选择性太低，报表查询走既有日期索引即可。
const ADD_ACTIVITIES_EXCLUDED_SQL: &str = r#"
    ALTER TABLE activities ADD COLUMN excluded INTEGER NOT NULL DEFAULT 0;
"#;

/// v37：activities 加 `url_host` 列——浏览器会话的网站域名（只存域名，如
/// `github.com`，完整 URL 一如既往不落盘），应用详情「按网站」聚合用。
/// 仅浏览器会话且当次读到地址栏时写入；非浏览器 / 读不到 / 浏览器内部页 /
/// 命中隐私 URL 关键词 / 用户关闭「记录浏览器网站域名」时为 NULL。
/// 随 ndjson 同步（对端镜像行也带域名）；历史行无法回填（当时没存 URL）。
/// 不建索引：只在单应用详情里按 (title, host) 聚合，走既有日期索引即可。
const ADD_ACTIVITIES_URL_HOST_SQL: &str = r#"
    ALTER TABLE activities ADD COLUMN url_host TEXT;
"#;

/// v38: drops `app_categories`. Nothing has read it since v0.7.0, nothing has
/// written it since v0.8.23, and push stops publishing it in the same release
/// as this migration. Older migrations still mention the table: on a fresh
/// install they create it and this one drops it again. See ADR-0004.
const DROP_APP_CATEGORIES_SQL: &str = r#"
    DROP TABLE IF EXISTS app_categories;
"#;

/// v39: adds five columns to `auth_state`: the kind of backend this database uses
/// now, its Drive account, the WebDAV server and user name currently connected,
/// and the encrypted WebDAV password (ADR-0011). Existing databases get their
/// Drive account from their file name at startup, in
/// [`crate::account::backfill_drive_account`].
const ADD_AUTH_STATE_ACCOUNTS_SQL: &str = r#"
    ALTER TABLE auth_state ADD COLUMN backend TEXT CHECK (backend IN ('drive', 'webdav'));
    ALTER TABLE auth_state ADD COLUMN drive_account TEXT;
    ALTER TABLE auth_state ADD COLUMN webdav_url TEXT;
    ALTER TABLE auth_state ADD COLUMN webdav_user TEXT;
    ALTER TABLE auth_state ADD COLUMN webdav_password_enc BLOB;
"#;

/// v40: creates `webdav_accounts`, which records the account this database has
/// used on each WebDAV server, one row per server (ADR-0011 §4).
const WEBDAV_ACCOUNTS_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS webdav_accounts (
        host TEXT PRIMARY KEY,
        url  TEXT NOT NULL,
        user TEXT NOT NULL
    );
"#;

/// v41: Make obsolete `fun` assignments eligible for category backfill.
const RESET_GROUPS_ON_DELETED_FUN_SQL: &str = r#"
    UPDATE app_groups SET category_id = NULL
     WHERE category_id = 'fun'
       AND EXISTS (SELECT 1 FROM categories WHERE id = 'fun' AND deleted_at IS NOT NULL);
"#;

/// v42: website rules (ADR-0013). Each row assigns one website to a category,
/// e.g. `bilibili.com` → Entertainment. An empty `browser` or `device` means the
/// rule applies to all browsers or all devices. Removing a rule sets `deleted_at`
/// instead of deleting the row.
const SITE_RULES_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS site_rules (
        host        TEXT NOT NULL,
        browser     TEXT NOT NULL DEFAULT '',
        device      TEXT NOT NULL DEFAULT '',
        category_id TEXT NOT NULL,
        updated_at  TEXT NOT NULL,
        deleted_at  TEXT,
        PRIMARY KEY (host, browser, device)
    );
"#;

/// v43: super-categories start syncing. Existing devices queue the two whole-table
/// files that changed shape (`super_categories` is new; `categories` now carries
/// `superCategoryId`) so their current data reaches the other devices. A fresh
/// install has no activities yet and queues nothing.
const BACKFILL_SUPER_CATEGORY_OUTBOX_SQL: &str = r#"
    INSERT INTO sync_outbox(op, entity, entity_pk, payload, created_at, attempts, next_retry_at)
    SELECT 'upsert', e.entity, '*', '{}', '1970-01-01T00:00:00+00:00', 0, '1970-01-01T00:00:00+00:00'
    FROM (SELECT 'super_category' AS entity UNION ALL SELECT 'category') AS e
    WHERE EXISTS (SELECT 1 FROM activities);
"#;

/// v44: adds `is_default_name` to categories and super-categories. 1 means the name is still
/// the original Chinese name from a migration. It becomes 0 when the name is translated into
/// the UI language, or when the user renames the category (ADR-0015).
const ADD_IS_DEFAULT_NAME_SQL: &str = r#"
    ALTER TABLE categories ADD COLUMN is_default_name INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE super_categories ADD COLUMN is_default_name INTEGER NOT NULL DEFAULT 0;

    UPDATE categories SET is_default_name = 1
     WHERE (id, name) IN (VALUES
         ('code', '编程'), ('browse', '浏览'), ('talk', '社交'), ('design', '设计'),
         ('fun', '娱乐'), ('other', '其他'), ('hidden', '隐藏'), ('office', '办公'),
         ('workchat', '工作沟通'), ('game', '游戏'), ('video', '影音'));

    UPDATE super_categories SET is_default_name = 1
     WHERE (id, name) IN (VALUES
         ('work', '工作'), ('play', '娱乐'), ('social', '社交'), ('browse', '浏览'));
"#;

/// v45: installed plugins, one row each. `permissions` is the permissions the user approved (a
/// JSON array), not the ones the manifest asks for. `storage_mb` is the disk space the user
/// approved, in MB, and NULL if the plugin asked for none. Only on this machine; not synced.
const PLUGINS_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS plugins (
        id                 TEXT PRIMARY KEY,
        name               TEXT NOT NULL,
        version            TEXT NOT NULL,
        enabled            INTEGER NOT NULL DEFAULT 1,
        permissions        TEXT NOT NULL DEFAULT '[]',
        storage_mb         INTEGER,
        has_page           INTEGER NOT NULL,
        opens_in           TEXT,
        window_x           INTEGER,
        window_y           INTEGER,
        window_width       INTEGER NOT NULL,
        window_height      INTEGER NOT NULL,
        runs_in_background INTEGER NOT NULL,
        installed_at       TEXT NOT NULL
    );
"#;

/// v46: daily totals for the reports (ADR-0016). `daily_usage` stores the seconds for each date,
/// device, process and website. Records without a website store '' in `url_host`.
/// `daily_usage_stale` stores the date ranges to recompute before the next query.
///
/// The triggers note the dates a changed row covers, both before and after the change. The last
/// statement notes the dates of the records already in the database, so the first query after the
/// upgrade computes the whole table. The partial index holds only the records that run past
/// midnight, because every recompute reads them.
const DAILY_USAGE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS daily_usage (
        local_date   TEXT NOT NULL,
        device_id    TEXT NOT NULL,
        process_name TEXT NOT NULL,
        url_host     TEXT NOT NULL,
        secs         INTEGER NOT NULL,
        PRIMARY KEY (local_date, device_id, process_name, url_host)
    ) WITHOUT ROWID;

    CREATE TABLE IF NOT EXISTS daily_usage_stale (
        from_date TEXT NOT NULL,
        to_date   TEXT NOT NULL,
        PRIMARY KEY (from_date, to_date)
    ) WITHOUT ROWID;

    CREATE INDEX IF NOT EXISTS idx_activities_past_midnight ON activities(local_date)
     WHERE substr(ended_at, 1, 10) <> local_date;

    CREATE TRIGGER IF NOT EXISTS daily_usage_insert AFTER INSERT ON activities
    BEGIN
        INSERT OR IGNORE INTO daily_usage_stale
        VALUES (NEW.local_date, substr(NEW.ended_at, 1, 10));
    END;

    CREATE TRIGGER IF NOT EXISTS daily_usage_delete AFTER DELETE ON activities
    BEGIN
        INSERT OR IGNORE INTO daily_usage_stale
        VALUES (OLD.local_date, substr(OLD.ended_at, 1, 10));
    END;

    CREATE TRIGGER IF NOT EXISTS daily_usage_update
    AFTER UPDATE OF local_date, device_id, process_name, url_host, duration_secs,
                    started_at, ended_at, excluded
    ON activities
    BEGIN
        INSERT OR IGNORE INTO daily_usage_stale
        VALUES (OLD.local_date, substr(OLD.ended_at, 1, 10)),
               (NEW.local_date, substr(NEW.ended_at, 1, 10));
    END;

    INSERT OR IGNORE INTO daily_usage_stale
    SELECT DISTINCT local_date, substr(ended_at, 1, 10) FROM activities;
"#;

/// v47: the two category changes of ADR-0019.
///
/// 1. Adds the built-in private category: apps and websites in it are not recorded. The name
///    is the original Chinese name with `is_default_name` 1, and is translated once into the UI
///    language after the start (ADR-0015). Nothing goes into the outbox: every device's
///    migration adds this row itself.
/// 2. Renames `hidden` to Excluded from stats, only while its name is still an old default
///    name: it gets the original Chinese name back and `is_default_name` 1, and is translated
///    again after the start. The list holds the old default name in 6 languages (es and pt-BR
///    both use Oculto). A name the user changed stays. `updated_at` does not change and nothing
///    goes into the outbox: names do not sync.
const PRIVATE_CATEGORY_SQL: &str = r#"
    INSERT OR IGNORE INTO categories(
        id, name, color, icon, builtin, sort_order, updated_at, is_default_name)
    VALUES (
        'private',
        '隐私',
        '#475569',
        'Lock',
        1,
        COALESCE((SELECT MAX(sort_order) + 1 FROM categories WHERE deleted_at IS NULL), 0),
        '1970-01-01T00:00:00Z',
        1
    );

    UPDATE categories SET name = '不计入统计', is_default_name = 1
     WHERE id = 'hidden' AND name IN ('隐藏', '隱藏', 'Hidden', '非表示', 'Oculto');
"#;

/// v48: changes the default icons of two built-in categories: `private` from `Lock` to
/// `EyeOff`, and `hidden` from `EyeOff` to `ChartOff`.
///
/// An icon the user changed stays. `updated_at` does not change and nothing goes into the
/// outbox: every device's migration changes the icons itself.
const CATEGORY_ICONS_SQL: &str = r#"
    UPDATE categories SET icon = 'EyeOff' WHERE id = 'private' AND icon = 'Lock';
    UPDATE categories SET icon = 'ChartOff' WHERE id = 'hidden' AND icon = 'EyeOff';
"#;

/// v49: the main window's UI state, such as the language and the theme (ADR-0020). Only on this
/// machine; not synced.
const UI_STATE_TABLE_SQL: &str = r#"
    CREATE TABLE IF NOT EXISTS ui_state (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
"#;

/// v50: Replaces the default colors of the built-in categories and super-categories. Each new
/// color has a contrast of at least 3:1 on every card color, in the light and dark themes.
///
/// Colors that the user changed stay. `updated_at` does not change, and nothing goes to the
/// outbox: the migration on each device changes its own colors.
const DEFAULT_COLORS_SQL: &str = r#"
    UPDATE super_categories SET color = '#9347c1' WHERE id = 'work'   AND color = '#8b5cf6';
    UPDATE super_categories SET color = '#d45abb' WHERE id = 'play'   AND color = '#ec4899';
    UPDATE super_categories SET color = '#2fa534' WHERE id = 'social' AND color = '#34d399';
    UPDATE super_categories SET color = '#4d7dfa' WHERE id = 'browse' AND color = '#60a5fa';

    UPDATE categories SET color = '#8b46d2' WHERE id = 'code'     AND color = '#a78bfa';
    UPDATE categories SET color = '#8e68d2' WHERE id = 'office'   AND color = '#0ea5e9';
    UPDATE categories SET color = '#ba77c7' WHERE id = 'workchat' AND color = '#14b8a6';
    UPDATE categories SET color = '#b135a7' WHERE id = 'game'     AND color = '#fb7185';
    UPDATE categories SET color = '#b3609f' WHERE id = 'video'    AND color = '#a855f7';
    UPDATE categories SET color = '#2fa534' WHERE id = 'talk'     AND color = '#34d399';
    UPDATE categories SET color = '#4d7dfa' WHERE id = 'browse'   AND color = '#60a5fa';
    UPDATE categories SET color = '#ba4c02' WHERE id = 'design'   AND color = '#fbbf24';
    UPDATE categories SET color = '#918f88' WHERE id = 'other'    AND color = '#94a3b8';
    UPDATE categories SET color = '#5f6c74' WHERE id = 'private'  AND color = '#475569';
"#;

/// The main database layout version that this code knows: see
/// [`crate::storage::downgrade_guard`]. The main database has had no layout change that older
/// versions cannot read, so it is 0.
pub const LAYOUT_VERSION: i64 = 0;

/// 跑全部待应用的 schema 迁移。幂等：已应用的版本号在 `schema_version` 表里查到就跳过。
/// 启动期失败应中止应用启动（返回 `Err`，bootstrap.rs 用 `expect` 让 panic 立刻可见）。
pub async fn run(pool: &DbPool) -> Result<()> {
    // v1..v10 是 MIGRATIONS 静态数组，v11+ 平台/运行时拼装放 extras。
    // 顺序就是版本顺序（idx + static_count + 1 = version）。
    let extras: [&'static str; 40] = [
        CROSS_OS_CLEANUP_SQL,                  // v11
        V12_PLACEHOLDER,                       // v12（occupied，no-op）
        BACKFILL_OUTBOX_SQL,                   // v13
        APP_ICONS_TABLE_SQL,                   // v14
        APP_GROUPS_SQL,                        // v15
        ADD_CATEGORY_SORT_ORDER_SQL,           // v16
        ADD_PASSWORD_TO_PRIVACY_DEFAULT_SQL,   // v17
        AI_SUMMARIES_TABLE_SQL,                // v18
        AI_IMAGE_DESCRIPTIONS_TABLE_SQL,       // v19
        AI_IMAGE_DESC_PERF_COLS_SQL,           // v20
        AI_TABLES_ADD_SOURCE_SQL,              // v21
        SCREENSHOT_EMBEDDINGS_SQL,             // v22
        RESET_SCREENSHOT_ENABLED_TO_FALSE_SQL, // v23
        RESET_DRIVE_FILES_CURSOR_SQL,          // v24
        REACTIVATE_DEAD_LETTER_SQL,            // v25
        ACTIVITIES_LOCAL_REMOTE_ID_SQL,        // v26
        ADD_HIDDEN_CATEGORY_SQL,               // v27
        ADD_SUPER_CATEGORIES_SQL,              // v28
        SEED_DEFAULT_WORK_SUPER_SQL,           // v29
        SEED_DEFAULT_WORKCHAT_SQL,             // v30
        SEED_DEFAULT_PLAY_SUPER_SQL,           // v31
        SEED_DEFAULT_SOCIAL_SUPER_SQL,         // v32
        SEED_DEFAULT_BROWSE_SUPER_SQL,         // v33
        CLEANUP_GARBAGE_PROCESS_NAMES_SQL,     // v34
        ADD_SCREENSHOT_DEDUP_MAP_SQL,          // v35
        ADD_ACTIVITIES_EXCLUDED_SQL,           // v36
        ADD_ACTIVITIES_URL_HOST_SQL,           // v37
        DROP_APP_CATEGORIES_SQL,               // v38
        ADD_AUTH_STATE_ACCOUNTS_SQL,           // v39
        WEBDAV_ACCOUNTS_TABLE_SQL,             // v40
        RESET_GROUPS_ON_DELETED_FUN_SQL,       // v41
        SITE_RULES_TABLE_SQL,                  // v42
        BACKFILL_SUPER_CATEGORY_OUTBOX_SQL,    // v43
        ADD_IS_DEFAULT_NAME_SQL,               // v44
        PLUGINS_TABLE_SQL,                     // v45
        DAILY_USAGE_SQL,                       // v46
        PRIVATE_CATEGORY_SQL,                  // v47
        CATEGORY_ICONS_SQL,                    // v48
        UI_STATE_TABLE_SQL,                    // v49
        DEFAULT_COLORS_SQL,                    // v50
    ];
    pool.0
        .call(move |conn| {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY)",
            )
            .db()?;

            let static_count = MIGRATIONS.len();
            let total = static_count + extras.len();
            for idx in 0..total {
                let version = (idx + 1) as i64;
                let already: i64 = conn
                    .query_row(
                        "SELECT COUNT(*) FROM schema_version WHERE version = ?",
                        [version],
                        |r| r.get(0),
                    )
                    .db()?;
                if already > 0 {
                    continue;
                }
                let sql = if idx < static_count {
                    MIGRATIONS[idx]
                } else {
                    extras[idx - static_count]
                };
                // 每个迁移 + 它的版本号写入必须是**一个事务**：execute_batch 自身不带
                // 事务、逐语句自动提交——中途断电/被杀/报错会留下"改了一半但版本没记"
                // 的库，下次启动重跑同一批直接撞 duplicate column → 启动永久 panic。
                // 事务化后要么迁移连版本号一起落盘，要么完全没发生，重跑安全。
                // （迁移里的 CREATE TRIGGER ... BEGIN/END 是 trigger 体语法，不冲突。）
                let tx = conn.transaction().db()?;
                if !sql.trim().is_empty() {
                    tx.execute_batch(sql).db()?;
                }
                tx.execute(
                    "INSERT INTO schema_version VALUES (?)",
                    rusqlite::params![version],
                )
                .db()?;
                tx.commit().db()?;
            }
            downgrade_guard::record(conn, LAYOUT_VERSION)?;
            Ok(())
        })
        .await?;
    Ok(())
}

/// Translates the categories and super-categories whose `is_default_name` is 1 into the UI
/// language, and sets it to 0.
///
/// The second step of v44: migrations do not know the UI language, so the frontend sends the
/// translated names after it starts. `categories` and `super_categories` map an id to its
/// translated name; an empty name is skipped. Does not change `updated_at` and adds nothing
/// to the outbox (ADR-0015).
pub async fn translate_default_names(
    pool: &DbPool,
    categories: HashMap<String, String>,
    super_categories: HashMap<String, String>,
) -> Result<()> {
    pool.0
        .call(move |conn| {
            let tx = conn.transaction().db()?;
            for (table, names) in [
                ("categories", categories),
                ("super_categories", super_categories),
            ] {
                let sql = format!(
                    "UPDATE {table} SET name = ?1, is_default_name = 0
                      WHERE id = ?2 AND is_default_name = 1"
                );
                for (id, name) in names {
                    let name = name.trim();
                    if !name.is_empty() {
                        tx.execute(&sql, rusqlite::params![name, id]).db()?;
                    }
                }
            }
            tx.commit().db()
        })
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn table_names(pool: &DbPool) -> Vec<String> {
        pool.0
            .call(|conn| {
                let mut stmt = conn
                    .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
                    .unwrap();
                let names = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .unwrap()
                    .map(|x| x.unwrap())
                    .collect();
                Ok(names)
            })
            .await
            .unwrap()
    }

    async fn columns(pool: &DbPool, table: &str) -> Vec<String> {
        let table = table.to_string();
        pool.0
            .call(move |conn| {
                let mut stmt = conn
                    .prepare(&format!("PRAGMA table_info({table})"))
                    .unwrap();
                let cols = stmt
                    .query_map([], |r| r.get::<_, String>(1))
                    .unwrap()
                    .map(|x| x.unwrap())
                    .collect();
                Ok(cols)
            })
            .await
            .unwrap()
    }

    async fn count(pool: &DbPool, sql: &str) -> i64 {
        let sql = sql.to_string();
        pool.0
            .call(move |conn| Ok(conn.query_row(&sql, [], |r| r.get::<_, i64>(0)).unwrap()))
            .await
            .unwrap()
    }

    async fn text(pool: &DbPool, sql: &str) -> String {
        let sql = sql.to_string();
        pool.0
            .call(move |conn| Ok(conn.query_row(&sql, [], |r| r.get::<_, String>(0)).unwrap()))
            .await
            .unwrap()
    }

    async fn exec(pool: &DbPool, sql: &str) {
        let sql = sql.to_string();
        pool.0
            .call(move |conn| {
                conn.execute_batch(&sql).unwrap();
                Ok(())
            })
            .await
            .unwrap()
    }

    /// 全新安装以后，把库退回 v46、名字已经翻译过的样子，再升级一次。也返回升级前
    /// `hidden` 的 `updated_at`。
    async fn upgraded_from_v46(hidden_name: &str) -> (DbPool, String) {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        exec(
            &pool,
            &format!(
                "UPDATE categories SET name = '{hidden_name}', is_default_name = 0
                  WHERE id = 'hidden';
                 DELETE FROM categories WHERE id = 'private';
                 DELETE FROM schema_version WHERE version > 46;"
            ),
        )
        .await;
        let updated_at = text(
            &pool,
            "SELECT updated_at FROM categories WHERE id = 'hidden'",
        )
        .await;
        run(&pool).await.unwrap();
        (pool, updated_at)
    }

    /// v47：「隐私」分类是内置的，名字是中文原名、等着翻译；升级时也会加上。
    #[tokio::test]
    async fn private_category_is_added_once() {
        let fresh = DbPool::open_in_memory().await.unwrap();
        run(&fresh).await.unwrap();
        let (upgraded, _) = upgraded_from_v46("Hidden").await;
        for pool in [&fresh, &upgraded] {
            assert_eq!(
                count(
                    pool,
                    "SELECT COUNT(*) FROM categories
                      WHERE id = 'private' AND builtin = 1 AND name = '隐私'
                        AND is_default_name = 1 AND deleted_at IS NULL"
                )
                .await,
                1
            );
        }
    }

    /// v47：还是旧默认名的「隐藏」改回中文原名「不计入统计」，等着重新翻译；updated_at 不变。
    #[tokio::test]
    async fn old_default_hidden_name_becomes_excluded_from_stats() {
        for old in ["隐藏", "隱藏", "Hidden", "非表示", "Oculto"] {
            let (pool, updated_at) = upgraded_from_v46(old).await;
            assert_eq!(
                text(&pool, "SELECT name FROM categories WHERE id = 'hidden'").await,
                "不计入统计",
                "{old}"
            );
            assert_eq!(
                count(
                    &pool,
                    "SELECT COUNT(*) FROM categories WHERE id = 'hidden' AND is_default_name = 1"
                )
                .await,
                1,
                "{old}"
            );
            assert_eq!(
                text(
                    &pool,
                    "SELECT updated_at FROM categories WHERE id = 'hidden'"
                )
                .await,
                updated_at,
                "{old}"
            );
        }
    }

    /// v47：用户自己改过名的「隐藏」不动。
    #[tokio::test]
    async fn renamed_hidden_category_keeps_its_name() {
        let (pool, _) = upgraded_from_v46("私人").await;
        assert_eq!(
            text(&pool, "SELECT name FROM categories WHERE id = 'hidden'").await,
            "私人"
        );
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM categories WHERE id = 'hidden' AND is_default_name = 0"
            )
            .await,
            1
        );
    }

    /// 全新安装以后，把库退回 v47、两个分类是给定图标的样子，再升级一次。也返回升级前
    /// 这两行的 `updated_at`。
    async fn upgraded_from_v47(private_icon: &str, hidden_icon: &str) -> (DbPool, String) {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        exec(
            &pool,
            &format!(
                "UPDATE categories SET icon = '{private_icon}' WHERE id = 'private';
                 UPDATE categories SET icon = '{hidden_icon}' WHERE id = 'hidden';
                 DELETE FROM schema_version WHERE version > 47;"
            ),
        )
        .await;
        let updated_at = text(&pool, BOTH_UPDATED_AT).await;
        run(&pool).await.unwrap();
        (pool, updated_at)
    }

    const BOTH_UPDATED_AT: &str = "SELECT
        (SELECT updated_at FROM categories WHERE id = 'private') || ' | ' ||
        (SELECT updated_at FROM categories WHERE id = 'hidden')";

    /// v48：还是默认图标的「隐私」换成眼睛加一杠，「不计入统计」换成统计图加一杠；
    /// 全新安装也一样；updated_at 不变。
    #[tokio::test]
    async fn default_icons_of_private_and_hidden_change() {
        let fresh = DbPool::open_in_memory().await.unwrap();
        run(&fresh).await.unwrap();
        let (upgraded, updated_at) = upgraded_from_v47("Lock", "EyeOff").await;
        for pool in [&fresh, &upgraded] {
            assert_eq!(
                text(pool, "SELECT icon FROM categories WHERE id = 'private'").await,
                "EyeOff"
            );
            assert_eq!(
                text(pool, "SELECT icon FROM categories WHERE id = 'hidden'").await,
                "ChartOff"
            );
        }
        assert_eq!(text(&upgraded, BOTH_UPDATED_AT).await, updated_at);
    }

    /// v48：用户自己换过的图标不动。
    #[tokio::test]
    async fn changed_icons_of_private_and_hidden_stay() {
        let (pool, _) = upgraded_from_v47("Shield", "Tag").await;
        assert_eq!(
            text(&pool, "SELECT icon FROM categories WHERE id = 'private'").await,
            "Shield"
        );
        assert_eq!(
            text(&pool, "SELECT icon FROM categories WHERE id = 'hidden'").await,
            "Tag"
        );
    }

    /// v50 以前的默认颜色：表、id、颜色。
    const OLD_COLORS: &[(&str, &str, &str)] = &[
        ("super_categories", "work", "#8b5cf6"),
        ("super_categories", "play", "#ec4899"),
        ("super_categories", "social", "#34d399"),
        ("super_categories", "browse", "#60a5fa"),
        ("categories", "code", "#a78bfa"),
        ("categories", "office", "#0ea5e9"),
        ("categories", "workchat", "#14b8a6"),
        ("categories", "game", "#fb7185"),
        ("categories", "video", "#a855f7"),
        ("categories", "talk", "#34d399"),
        ("categories", "browse", "#60a5fa"),
        ("categories", "design", "#fbbf24"),
        ("categories", "other", "#94a3b8"),
        ("categories", "private", "#475569"),
    ];

    /// v50 的默认颜色，顺序跟 OLD_COLORS 一样。
    const NEW_COLORS: &[(&str, &str, &str)] = &[
        ("super_categories", "work", "#9347c1"),
        ("super_categories", "play", "#d45abb"),
        ("super_categories", "social", "#2fa534"),
        ("super_categories", "browse", "#4d7dfa"),
        ("categories", "code", "#8b46d2"),
        ("categories", "office", "#8e68d2"),
        ("categories", "workchat", "#ba77c7"),
        ("categories", "game", "#b135a7"),
        ("categories", "video", "#b3609f"),
        ("categories", "talk", "#2fa534"),
        ("categories", "browse", "#4d7dfa"),
        ("categories", "design", "#ba4c02"),
        ("categories", "other", "#918f88"),
        ("categories", "private", "#5f6c74"),
    ];

    /// 两张表每一行的 `updated_at`，按表和 id 排好拼成一串。
    const ALL_UPDATED_AT: &str = "SELECT group_concat(u, ' | ') FROM (
        SELECT 'c:' || id || '=' || updated_at AS u FROM categories
        UNION ALL SELECT 's:' || id || '=' || updated_at FROM super_categories
        ORDER BY u)";

    async fn color_of(pool: &DbPool, table: &str, id: &str) -> String {
        text(
            pool,
            &format!("SELECT color FROM {table} WHERE id = '{id}'"),
        )
        .await
    }

    /// 全新安装以后，把库退回 v49、默认分类还是旧颜色的样子，再把 `changed` 里的行改成
    /// 用户自己选的颜色，然后升级一次。也返回升级前每一行的 `updated_at`。
    async fn upgraded_from_v49(changed: &[(&str, &str, &str)]) -> (DbPool, String) {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        let mut sql = String::new();
        for (table, id, color) in OLD_COLORS.iter().chain(changed) {
            sql.push_str(&format!(
                "UPDATE {table} SET color = '{color}' WHERE id = '{id}';\n"
            ));
        }
        sql.push_str("DELETE FROM schema_version WHERE version > 49;");
        exec(&pool, &sql).await;
        let updated_at = text(&pool, ALL_UPDATED_AT).await;
        run(&pool).await.unwrap();
        (pool, updated_at)
    }

    /// 线性 RGB，每个分量 0 到 1。`hex` 是 `#rrggbb`。
    fn linear_rgb(hex: &str) -> [f64; 3] {
        let channel = |i: usize| {
            let v = f64::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap()) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        [channel(1), channel(3), channel(5)]
    }

    /// WCAG 2 的相对亮度。`hex` 是 `#rrggbb`。
    fn luminance(hex: &str) -> f64 {
        let [r, g, b] = linear_rgb(hex);
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    /// WCAG 2 的对比度，1 到 21，两个颜色谁前谁后都一样。
    fn contrast(a: &str, b: &str) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// v50：全新安装后，每个分类和大类的颜色对四种卡片底色都至少 3:1：浅色卡片 #ffffff、
    /// 浅色图表卡片 #fbfbfd、深色卡片 #16161a、深色图表卡片 #1d1d23。分类的白色图标画在
    /// 这个颜色上，对比度跟对 #ffffff 的一样，所以也一起满足。
    #[tokio::test]
    async fn default_colors_pass_three_to_one_on_every_card() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        let rows = text(
            &pool,
            "SELECT group_concat(id || ' ' || color, ',') FROM (
                SELECT id, color FROM categories WHERE deleted_at IS NULL
                UNION ALL SELECT id, color FROM super_categories WHERE deleted_at IS NULL)",
        )
        .await;
        for row in rows.split(',') {
            let (id, color) = row.split_once(' ').unwrap();
            for card in ["#ffffff", "#fbfbfd", "#16161a", "#1d1d23"] {
                let ratio = contrast(color, card);
                assert!(ratio >= 3.0, "{id} {color} on {card}: {ratio:.2}");
            }
        }
    }

    /// 正常视力和三种色盲：Machado、Oliveira、Fernandes 2009 年的矩阵，严重度 1.0，
    /// 乘在线性 RGB 上。正常视力不变换。
    const VISIONS: [(&str, Option<[[f64; 3]; 3]>); 4] = [
        ("正常", None),
        (
            "红色盲",
            Some([
                [0.152286, 1.052583, -0.204868],
                [0.114503, 0.786281, 0.099216],
                [-0.003882, -0.048116, 1.051998],
            ]),
        ),
        (
            "绿色盲",
            Some([
                [0.367322, 0.860646, -0.227968],
                [0.280085, 0.672501, 0.047413],
                [-0.01182, 0.04294, 0.968881],
            ]),
        ),
        (
            "蓝色盲",
            Some([
                [1.255528, -0.076749, -0.178779],
                [-0.078411, 0.930809, 0.147602],
                [0.004733, 0.691367, 0.3039],
            ]),
        ),
    ];

    /// `hex` 在 `vision` 这种视觉下的 OKLab 坐标。
    fn oklab(hex: &str, vision: Option<[[f64; 3]; 3]>) -> [f64; 3] {
        let rgb = linear_rgb(hex);
        let [r, g, b] = match vision {
            None => rgb,
            Some(m) => {
                m.map(|row| (row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2]).clamp(0.0, 1.0))
            }
        };
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        [
            0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
            1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
            0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
        ]
    }

    /// v50：全新安装后，在正常视力和三种色盲的模拟下，每两个分类、每两个大类的颜色在 OKLab
    /// 里的距离都至少 0.05。0.02 左右是刚能看出差别；v50 以前的颜色，绿色盲下编程和浏览只差
    /// 0.003。图表一次只按分类或只按大类上色，所以两组分开比。hidden 不出现在图表和图例里，不比。
    #[tokio::test]
    async fn default_colors_stay_apart_for_color_blindness() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        for table in [
            "categories WHERE deleted_at IS NULL AND id != 'hidden'",
            "super_categories WHERE deleted_at IS NULL",
        ] {
            let rows = text(
                &pool,
                &format!("SELECT group_concat(id || ' ' || color, ',') FROM {table}"),
            )
            .await;
            let colors: Vec<(&str, &str)> = rows
                .split(',')
                .map(|row| row.split_once(' ').unwrap())
                .collect();
            for (name, vision) in VISIONS {
                for (i, (a, color_a)) in colors.iter().enumerate() {
                    for (b, color_b) in &colors[i + 1..] {
                        let (p, q) = (oklab(color_a, vision), oklab(color_b, vision));
                        let d = p
                            .iter()
                            .zip(q)
                            .map(|(x, y)| (x - y).powi(2))
                            .sum::<f64>()
                            .sqrt();
                        assert!(d >= 0.05, "{name}: {a} {color_a} / {b} {color_b}: {d:.3}");
                    }
                }
            }
        }
    }

    /// v50：还是旧默认颜色的分类和大类换成新颜色；全新安装也一样；updated_at 不变。
    #[tokio::test]
    async fn default_colors_change() {
        let fresh = DbPool::open_in_memory().await.unwrap();
        run(&fresh).await.unwrap();
        let (upgraded, updated_at) = upgraded_from_v49(&[]).await;
        for pool in [&fresh, &upgraded] {
            for (table, id, color) in NEW_COLORS {
                assert_eq!(color_of(pool, table, id).await, *color, "{table} {id}");
            }
        }
        assert_eq!(text(&upgraded, ALL_UPDATED_AT).await, updated_at);
    }

    /// v50：用户自己选过的颜色不动；同一个库里没改过的照样换。
    #[tokio::test]
    async fn changed_colors_stay() {
        let (pool, _) = upgraded_from_v49(&[
            ("categories", "code", "#123456"),
            ("super_categories", "work", "#654321"),
        ])
        .await;
        assert_eq!(color_of(&pool, "categories", "code").await, "#123456");
        assert_eq!(color_of(&pool, "super_categories", "work").await, "#654321");
        assert_eq!(color_of(&pool, "categories", "office").await, "#8e68d2");
    }

    /// 空库全量跑:35 个版本齐、关键表齐、ALTER 链条的关键列在、种子数据就位。
    /// 任何一条迁移悄悄失效(表名打错/顺序错),这里第一时间红。
    #[tokio::test]
    async fn fresh_db_full_run_builds_expected_schema() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();

        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM schema_version").await,
            50
        );

        let tables = table_names(&pool).await;
        for t in [
            "activities",
            "categories",
            "process_paths",
            "settings_store",
            "devices",
            "sync_outbox",
            "sync_cursor",
            "auth_state",
            "app_icons",
            "app_groups",
            "app_group_members",
            "ai_summaries",
            "ai_image_descriptions",
            "screenshot_embeddings",
            "super_categories",
            "screenshot_dedup_map",
            "webdav_accounts",
            "site_rules",
            "plugins",
            "daily_usage",
            "daily_usage_stale",
            "ui_state",
        ] {
            assert!(tables.iter().any(|x| x == t), "缺表 {t}(现有:{tables:?})");
        }
        assert!(
            !tables.iter().any(|x| x == "app_categories"),
            "app_categories 应已被 v38 删掉(现有:{tables:?})"
        );

        // ALTER 链条抽查:同步三列(v8)+ 忽略标记(v36)+ 网站域名(v37)+ 分类的图标/排序/大类列(v6/v16/v28)
        let a = columns(&pool, "activities").await;
        for c in ["remote_id", "updated_at", "origin", "excluded", "url_host"] {
            assert!(a.iter().any(|x| x == c), "activities 缺列 {c}");
        }
        let cat = columns(&pool, "categories").await;
        for c in [
            "icon",
            "sort_order",
            "updated_at",
            "deleted_at",
            "super_category_id",
        ] {
            assert!(cat.iter().any(|x| x == c), "categories 缺列 {c}");
        }
        let auth = columns(&pool, "auth_state").await;
        for c in [
            "backend",
            "drive_account",
            "webdav_url",
            "webdav_user",
            "webdav_password_enc",
        ] {
            assert!(auth.iter().any(|x| x == c), "auth_state 缺列 {c}");
        }

        // 种子:settings 单行、六内置分类带专属图标、hidden(v27)、office(v29)、大类(v28-33)
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM settings_store WHERE id = 1").await,
            1
        );
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM categories
                 WHERE id IN ('code','browse','talk','design','fun','other')
                   AND icon != 'Tag'"
            )
            .await,
            6
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM categories WHERE id = 'hidden'").await,
            1
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM categories WHERE id = 'office'").await,
            1
        );
        assert!(count(&pool, "SELECT COUNT(*) FROM super_categories").await >= 4);

        // v44:全新安装的默认分类、默认大类都还是中文原名
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM categories WHERE is_default_name = 1"
            )
            .await,
            12
        );
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM super_categories WHERE is_default_name = 1"
            )
            .await,
            4
        );
    }

    /// v41:分类还是已删的 fun 的组改回空值,其他组不动,updated_at 都不变。
    #[tokio::test]
    async fn v41_resets_groups_on_deleted_fun() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        pool.0
            .call(|conn| {
                conn.execute_batch(
                    "INSERT INTO app_groups(id, display_name, category_id, updated_at, deleted_at) VALUES
                       ('Steam', 'Steam', 'fun', '2026-08-01T00:00:00Z', NULL),
                       ('Code', 'Code', 'code', '2026-08-01T00:00:00Z', NULL);",
                )
                .db()?;
                conn.execute_batch(RESET_GROUPS_ON_DELETED_FUN_SQL).db()?;
                Ok(())
            })
            .await
            .unwrap();

        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM app_groups
                 WHERE id = 'Steam' AND category_id IS NULL
                   AND updated_at = '2026-08-01T00:00:00Z'"
            )
            .await,
            1,
            "fun 应改回空值,updated_at 不变"
        );
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM app_groups
                 WHERE id = 'Code' AND category_id = 'code'
                   AND updated_at = '2026-08-01T00:00:00Z'"
            )
            .await,
            1,
            "其他分类的组不动"
        );
    }

    /// v42:规则按 (host, browser, device) 认一行;browser、device 不填就是空字符串。
    #[tokio::test]
    async fn v42_site_rules_keyed_by_host_browser_device() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        let dup = pool
            .0
            .call(|conn| {
                conn.execute_batch(
                    "INSERT INTO site_rules(host, category_id, updated_at)
                       VALUES ('bilibili.com', 'fun', '2026-10-07T00:00:00Z');
                     INSERT INTO site_rules(host, browser, category_id, updated_at)
                       VALUES ('bilibili.com', 'Safari', 'code', '2026-10-07T00:00:00Z');",
                )
                .db()?;
                Ok(conn
                    .execute(
                        "INSERT INTO site_rules(host, category_id, updated_at)
                         VALUES ('bilibili.com', 'code', '2026-10-07T00:00:00Z')",
                        [],
                    )
                    .is_err())
            })
            .await
            .unwrap();

        assert!(dup, "同一个 (host, browser, device) 不能有两行");
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM site_rules
                 WHERE host = 'bilibili.com' AND browser = '' AND device = ''"
            )
            .await,
            1,
            "不填 browser、device 时是空字符串"
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM site_rules").await,
            2,
            "同一个网站、不同浏览器可以各有一行"
        );
    }

    /// v43:有历史数据的老用户升级时,大类整表和分类整表各排一次队;全新安装不排。
    #[tokio::test]
    async fn v43_backfills_outbox_only_for_existing_users() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        let sql = "SELECT COUNT(*) FROM sync_outbox
                   WHERE entity_pk = '*' AND entity IN ('super_category', 'category')";
        assert_eq!(count(&pool, sql).await, 0, "全新安装不排队");

        pool.0
            .call(|conn| {
                conn.execute(
                    "INSERT INTO activities(started_at, ended_at, duration_secs, local_date,
                        local_hour, process_name, window_title, category_id, device_id,
                        remote_id, updated_at, origin)
                     VALUES('2026-05-15T10:00:00Z','2026-05-15T10:00:30Z',30,'2026-05-15',10,
                        'Code','','other','d','r','2026-05-15T10:00:00Z','local')",
                    [],
                )
                .db()?;
                conn.execute_batch(BACKFILL_SUPER_CATEGORY_OUTBOX_SQL)
                    .db()?;
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(count(&pool, sql).await, 2);
    }

    /// v46：升级时库里已有记录，记下每条记录覆盖的日期，第一次查询时整表算出来。
    #[tokio::test]
    async fn v46_notes_every_date_of_an_existing_database() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        // 退回 v46 之前的样子：拆掉它建的东西，放进升级前就有的记录（最后一条跨午夜）
        pool.0
            .call(|conn| {
                conn.execute_batch(
                    "DROP TRIGGER IF EXISTS daily_usage_insert;
                     DROP TRIGGER IF EXISTS daily_usage_update;
                     DROP TRIGGER IF EXISTS daily_usage_delete;
                     DROP TABLE IF EXISTS daily_usage;
                     DROP TABLE IF EXISTS daily_usage_stale;
                     DELETE FROM schema_version WHERE version = 46;
                     INSERT INTO activities(started_at, ended_at, duration_secs, local_date,
                         local_hour, process_name, window_title, category_id, device_id,
                         updated_at, origin)
                     VALUES('2026-05-15T10:00:00Z', '2026-05-15T10:00:30Z', 30, '2026-05-15',
                         10, 'Code', '', 'other', 'd', '2026-05-15T10:00:30Z', 'local'),
                           ('2026-10-21T23:50:00Z', '2026-10-22T00:10:00Z', 1200, '2026-10-21',
                         23, 'Code', '', 'other', 'd', '2026-10-22T00:10:00Z', 'local');",
                )
                .db()?;
                Ok(())
            })
            .await
            .unwrap();

        run(&pool).await.unwrap();

        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM daily_usage_stale
                  WHERE (from_date, to_date) IN (VALUES ('2026-05-15', '2026-05-15'),
                                                        ('2026-10-21', '2026-10-22'))"
            )
            .await,
            2
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM daily_usage_stale").await,
            2
        );
    }

    /// v46：全新安装没有记录，不记任何日期。
    #[tokio::test]
    async fn v46_on_an_empty_database_notes_nothing() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM daily_usage_stale").await,
            0
        );
    }

    /// ADR-0016 的约束：触发器没了，daily_usage 就不会再更新。以后哪条迁移重建 activities 表
    /// 却忘了重建触发器，这里会红。
    #[tokio::test]
    async fn daily_usage_triggers_exist_after_all_migrations() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM sqlite_master
                  WHERE type = 'trigger' AND tbl_name = 'activities'
                    AND name IN ('daily_usage_insert', 'daily_usage_update', 'daily_usage_delete')"
            )
            .await,
            3
        );
    }

    /// v44 第二步:只换 is_default_name 为 1 的,换完变成 0,updated_at 不变,不进 outbox;
    /// 改过名的、没给译名的、译名为空的不动。换过一次,再换成别的语言也不动。
    #[tokio::test]
    async fn translate_default_names_once() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        pool.0
            .call(|conn| {
                conn.execute_batch(
                    "UPDATE categories SET name = 'UI', is_default_name = 0 WHERE id = 'design'",
                )
                .db()
            })
            .await
            .unwrap();
        let outbox_before = count(&pool, "SELECT COUNT(*) FROM sync_outbox").await;
        let names = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
            pairs
                .iter()
                .map(|(id, name)| (id.to_string(), name.to_string()))
                .collect()
        };

        translate_default_names(
            &pool,
            names(&[("code", "Coding"), ("design", "Design"), ("other", " ")]),
            names(&[("work", "Work")]),
        )
        .await
        .unwrap();
        translate_default_names(&pool, names(&[("code", "コーディング")]), names(&[]))
            .await
            .unwrap();

        for (sql, why) in [
            (
                "SELECT COUNT(*) FROM categories WHERE id = 'code' AND name = 'Coding'
                   AND is_default_name = 0 AND updated_at = '1970-01-01T00:00:00Z'",
                "只换一次,updated_at 不变",
            ),
            (
                "SELECT COUNT(*) FROM categories WHERE id = 'design' AND name = 'UI'",
                "改过名的不动",
            ),
            (
                "SELECT COUNT(*) FROM categories
                 WHERE id = 'other' AND name = '其他' AND is_default_name = 1",
                "译名为空的不换",
            ),
            (
                "SELECT COUNT(*) FROM categories
                 WHERE id = 'browse' AND name = '浏览' AND is_default_name = 1",
                "没给译名的不换",
            ),
            (
                "SELECT COUNT(*) FROM super_categories
                 WHERE id = 'work' AND name = 'Work' AND is_default_name = 0",
                "大类也换",
            ),
        ] {
            assert_eq!(count(&pool, sql).await, 1, "{why}");
        }
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM sync_outbox").await,
            outbox_before,
            "不进 outbox"
        );
    }

    /// 幂等:重复 run 不报错、不重复应用(版本数不变、分类不重复种)。
    #[tokio::test]
    async fn run_twice_is_idempotent() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        run(&pool).await.unwrap();
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM schema_version").await,
            50
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM categories WHERE id = 'code'").await,
            1
        );
    }

    /// 跑完迁移，主库记下结构版本号 0；再跑一次也只有一行。
    #[tokio::test]
    async fn migrations_record_the_layout_version() {
        let pool = DbPool::open_in_memory().await.unwrap();
        run(&pool).await.unwrap();
        run(&pool).await.unwrap();
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM downgrade_guard").await,
            1
        );
        assert_eq!(count(&pool, "SELECT version FROM downgrade_guard").await, 0);
    }

    /// 老库续跑:模拟停在 v10(静态段末)的旧安装,带着真实数据升到 35——
    /// 用户数据不丢、v26 回填 remote_id、v34 清垃圾行、新种子照常落地。
    #[tokio::test]
    async fn resumes_from_v10_and_preserves_user_data() {
        let pool = DbPool::open_in_memory().await.unwrap();
        // 手工把库推进到 v10(与 run 的口径一致:逐版本 + 版本号入账)
        pool.0
            .call(|conn| {
                conn.execute_batch(
                    "CREATE TABLE IF NOT EXISTS schema_version (version INTEGER PRIMARY KEY)",
                )
                .unwrap();
                for (i, sql) in MIGRATIONS.iter().enumerate() {
                    conn.execute_batch(sql).unwrap();
                    conn.execute(
                        "INSERT INTO schema_version VALUES (?)",
                        rusqlite::params![(i + 1) as i64],
                    )
                    .unwrap();
                }
                // v10 时代的用户数据:一条正常活动、一条 v34 该清的垃圾行、一个自建分类
                conn.execute_batch(
                    "INSERT INTO activities(started_at, ended_at, duration_secs, local_date,
                        local_hour, process_name, window_title, category_id, device_id)
                     VALUES ('2025-01-01T09:00:00Z','2025-01-01T10:00:00Z',3600,
                        '2025-01-01',9,'Code','main.rs','code','local');
                     INSERT INTO activities(started_at, ended_at, duration_secs, local_date,
                        local_hour, process_name, window_title, category_id, device_id)
                     VALUES ('2025-01-01T11:00:00Z','2025-01-01T11:01:00Z',60,
                        '2025-01-01',11,'8607797 pid=58750 ]',NULL,'other','local');
                     INSERT INTO categories(id, name, color, builtin)
                     VALUES ('mycat','我的分类','#ffffff',0);
                     UPDATE categories SET name = 'UI' WHERE id = 'design';",
                )
                .unwrap();
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM schema_version").await,
            10
        );

        run(&pool).await.unwrap();

        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM schema_version").await,
            50
        );
        // 正常数据完好,且被 v26 回填了 remote_id
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM activities
                 WHERE process_name = 'Code' AND remote_id IS NOT NULL AND origin = 'local'"
            )
            .await,
            1
        );
        // v34:垃圾进程名行被清
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM activities WHERE process_name LIKE '% pid=%'"
            )
            .await,
            0
        );
        // 用户自建分类不动;新种子(hidden/office)照常补上
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM categories WHERE id = 'mycat'").await,
            1
        );
        assert_eq!(
            count(&pool, "SELECT COUNT(*) FROM categories WHERE id = 'hidden'").await,
            1
        );
        // v26 的自动回填触发器已挂上
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'trigger' AND name = 'activities_local_remote_id'"
            )
            .await,
            1
        );
        // v44:改过名的默认分类、自建分类是 0,还是中文原名的是 1
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM categories
                 WHERE id IN ('design', 'mycat') AND is_default_name = 0"
            )
            .await,
            2
        );
        assert_eq!(
            count(
                &pool,
                "SELECT COUNT(*) FROM categories WHERE id = 'code' AND is_default_name = 1"
            )
            .await,
            1
        );
    }
}
