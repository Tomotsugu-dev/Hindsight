//! Records how the screen memory database opened and migrated at this start, for the notice at
//! the top of the window.

use std::sync::{Arc, Mutex};

use rusqlite::ffi::ErrorCode;
use serde::Serialize;

use crate::storage::downgrade_guard::NewerLayout;

/// The state of the screen memory database. In JSON it is `{"state": "ready"}`,
/// `{"state": "upgrading"}` or `{"state": "off", "failure": {...}}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum MemoryStatus {
    /// It can be used.
    #[default]
    Ready,
    /// It is moving to the new layout. Reads and writes wait until the move is done.
    Upgrading,
    /// It cannot be used until the next start.
    Off { failure: Failure },
}

/// Why it cannot be used.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub step: Step,
    pub kind: FailureKind,
    /// The error as it is. The notice shows it, and the user can copy it into an issue.
    pub detail: String,
    /// The lowest version of Hindsight that can open this database.
    pub app_version: Option<String>,
}

/// The step that failed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    Open,
    Migrate,
}

/// The kind of failure. The notice uses it to tell the user what to do.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureKind {
    DiskFull,
    Busy,
    IoError,
    Corrupt,
    /// A newer version of Hindsight has changed the layout of the database, and this version
    /// cannot read it.
    Newer,
    Other,
}

impl Failure {
    /// Records `error`, which happened at `step`.
    pub fn new(step: Step, error: &(dyn std::error::Error + 'static)) -> Self {
        Self {
            step,
            kind: FailureKind::of(error),
            detail: error.to_string(),
            app_version: NewerLayout::find(error).and_then(|n| n.app_version.clone()),
        }
    }
}

impl FailureKind {
    /// Finds a [`NewerLayout`] or a SQLite error code in `error`, and returns its kind.
    ///
    /// The error can be wrapped in other errors, for example an app error that holds a database
    /// error, so this goes through the sources one by one. Without either of them, the kind is
    /// `Other`.
    pub fn of(error: &(dyn std::error::Error + 'static)) -> Self {
        if NewerLayout::find(error).is_some() {
            return Self::Newer;
        }
        let code = std::iter::successors(Some(error), |e| e.source())
            .find_map(|e| e.downcast_ref::<rusqlite::Error>()?.sqlite_error_code());
        match code {
            Some(ErrorCode::DiskFull) => Self::DiskFull,
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Busy,
            Some(ErrorCode::SystemIoFailure) => Self::IoError,
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase) => Self::Corrupt,
            _ => Self::Other,
        }
    }
}

/// Holds a [`MemoryStatus`]. All clones share the same value.
#[derive(Clone, Default)]
pub struct StatusCell(Arc<Mutex<MemoryStatus>>);

impl StatusCell {
    pub fn get(&self) -> MemoryStatus {
        self.0.lock().unwrap().clone()
    }

    pub fn set(&self, status: MemoryStatus) {
        *self.0.lock().unwrap() = status;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::DbError;
    use rusqlite::ffi;

    fn sqlite(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(ffi::Error::new(code), None)
    }

    fn kind_name(error: &(dyn std::error::Error + 'static)) -> serde_json::Value {
        serde_json::to_value(FailureKind::of(error)).unwrap()
    }

    /// SQLite 错误码换算成提示条用的种类，JSON 里的名字也一起锁住。
    #[test]
    fn error_codes_map_to_kinds() {
        let cases = [
            (ffi::SQLITE_FULL, "diskFull"),
            (ffi::SQLITE_BUSY, "busy"),
            (ffi::SQLITE_LOCKED, "busy"),
            (ffi::SQLITE_IOERR, "ioError"),
            // 扩展错误码也按大类算
            (ffi::SQLITE_IOERR_WRITE, "ioError"),
            (ffi::SQLITE_CORRUPT, "corrupt"),
            (ffi::SQLITE_NOTADB, "corrupt"),
            (ffi::SQLITE_ERROR, "other"),
            (ffi::SQLITE_CANTOPEN, "other"),
        ];
        for (code, name) in cases {
            assert_eq!(kind_name(&sqlite(code)), name, "错误码 {code}");
        }

        // 包了几层也认得出来：数据库调用的报错、整个程序的报错
        let db = DbError::Rusqlite(sqlite(ffi::SQLITE_FULL));
        assert_eq!(kind_name(&db), "diskFull");
        let app = crate::error::Error::Db(DbError::Rusqlite(sqlite(ffi::SQLITE_FULL)));
        assert_eq!(kind_name(&app), "diskFull");

        // 不是 SQLite 的报错
        assert_eq!(kind_name(&DbError::ConnectionClosed), "other");
    }

    /// 版本更新时，提示从 appVersion 拿到要装的版本；其它原因时 appVersion 是 null。
    #[test]
    fn newer_failure_carries_the_app_version() {
        let newer = DbError::Other(Box::new(NewerLayout {
            found: 2,
            supported: 1,
            app_version: Some("0.99.0".into()),
        }));
        let failure = serde_json::to_value(Failure::new(Step::Open, &newer)).unwrap();
        assert_eq!(failure["kind"], "newer");
        assert_eq!(failure["appVersion"], "0.99.0");

        // 字段一直在，不是省掉
        let full = DbError::Rusqlite(sqlite(ffi::SQLITE_FULL));
        let failure = serde_json::to_value(Failure::new(Step::Migrate, &full)).unwrap();
        assert_eq!(failure.get("appVersion"), Some(&serde_json::Value::Null));
    }
}
