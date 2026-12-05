//! The layout version of a database, which keeps out older versions that cannot read a newer
//! layout (ADR-0022).
//!
//! The main database and the screen memory database each keep a version in their own table
//! `downgrade_guard`, which has one row. A layout change that older versions cannot read must add
//! 1 to that database's version.

use rusqlite::{Connection, OptionalExtension};

use crate::storage::{DbError, DbResult, SqliteResultExt};

/// The database has a newer layout version than this program knows.
#[derive(Debug, thiserror::Error)]
#[error(
    "the database has layout version {found}, newer than {supported}; it needs Backglance {} or later",
    .app_version.as_deref().unwrap_or("?")
)]
pub struct NewerLayout {
    pub found: i64,
    pub supported: i64,
    /// The lowest version of Hindsight that layout version `found` requires.
    pub app_version: Option<String>,
}

impl NewerLayout {
    /// Looks for a [`NewerLayout`] in `error` and in its sources, one by one.
    pub fn find<'a>(error: &'a (dyn std::error::Error + 'static)) -> Option<&'a Self> {
        std::iter::successors(Some(error), |e| e.source()).find_map(|e| e.downcast_ref::<Self>())
    }
}

/// Returns [`NewerLayout`] if the database's layout version is newer than `supported`.
///
/// It only reads, so call it before any table is made or migrated: on an error, the database
/// stays as it was.
pub fn check(conn: &Connection, supported: i64) -> DbResult<()> {
    let (found, app_version) = read_version(conn)?;
    if found > supported {
        return Err(DbError::Other(Box::new(NewerLayout {
            found,
            supported,
            app_version,
        })));
    }
    Ok(())
}

/// Writes the layout version `version` into `downgrade_guard`, which keeps one row.
///
/// Only when the layout version goes up does it also write this program's version into
/// `app_version`, so the row keeps the first version that used the layout. The layout version
/// never goes down.
pub fn record(conn: &Connection, version: i64) -> DbResult<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS downgrade_guard (version INTEGER NOT NULL, app_version TEXT)",
        [],
    )
    .db()?;
    let app_version = env!("CARGO_PKG_VERSION");
    let current: Option<i64> = conn
        .query_row("SELECT version FROM downgrade_guard", [], |r| r.get(0))
        .optional()
        .db()?;
    match current {
        Some(current) if current >= version => {}
        Some(_) => {
            conn.execute(
                "UPDATE downgrade_guard SET version = ?1, app_version = ?2",
                (version, app_version),
            )
            .db()?;
        }
        None => {
            conn.execute(
                "INSERT INTO downgrade_guard(version, app_version) VALUES (?1, ?2)",
                (version, app_version),
            )
            .db()?;
        }
    }
    Ok(())
}

/// Reads the database's layout version and `app_version`. Without the table `downgrade_guard`, or
/// without a row in it, the layout version is 0.
fn read_version(conn: &Connection) -> DbResult<(i64, Option<String>)> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master
                            WHERE type = 'table' AND name = 'downgrade_guard')",
            [],
            |r| r.get(0),
        )
        .db()?;
    if !has_table {
        return Ok((0, None));
    }
    let row = conn
        .query_row(
            "SELECT version, app_version FROM downgrade_guard ORDER BY version DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .db()?;
    Ok(row.unwrap_or((0, None)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app_version(conn: &Connection) -> Option<String> {
        conn.query_row("SELECT app_version FROM downgrade_guard", [], |r| r.get(0))
            .unwrap()
    }

    /// 没有表算 0；写两次只有一行；只拒绝比自己新的版本号，报错里带着把库升上去的版本。
    #[test]
    fn check_refuses_only_a_newer_version() {
        let conn = Connection::open_in_memory().unwrap();
        check(&conn, 0).unwrap();

        record(&conn, 1).unwrap();
        record(&conn, 1).unwrap();
        let rows: i64 = conn
            .query_row("SELECT COUNT(*) FROM downgrade_guard", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 1);

        check(&conn, 1).unwrap();
        check(&conn, 2).unwrap();
        let err = check(&conn, 0).unwrap_err();
        let newer = NewerLayout::find(&err).expect("报错里有 NewerLayout");
        assert_eq!((newer.found, newer.supported), (1, 0));
        assert_eq!(
            newer.app_version.as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }

    /// 结构版本号不变时，app_version 留着第一次写的；结构版本号变了才换成这个程序的版本。
    #[test]
    fn record_writes_the_app_version_only_when_the_layout_changes() {
        let conn = Connection::open_in_memory().unwrap();
        record(&conn, 1).unwrap();
        conn.execute("UPDATE downgrade_guard SET app_version = '0.0.1'", [])
            .unwrap();

        record(&conn, 1).unwrap();
        assert_eq!(app_version(&conn).as_deref(), Some("0.0.1"));

        record(&conn, 2).unwrap();
        assert_eq!(
            app_version(&conn).as_deref(),
            Some(env!("CARGO_PKG_VERSION"))
        );
    }
}
