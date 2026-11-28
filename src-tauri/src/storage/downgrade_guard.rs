//! The layout version of a database, which keeps out older versions that cannot read a newer
//! layout (ADR-0022).
//!
//! The main database and the screen memory database each keep a version in their own table
//! `downgrade_guard`, which has one row. A layout change that older versions cannot read must add
//! 1 to that database's version.

use rusqlite::Connection;

use crate::storage::{DbError, DbResult, SqliteResultExt};

/// The database has a newer layout version than this program knows.
#[derive(Debug, thiserror::Error)]
#[error("the database has layout version {found}, newer than {supported}")]
pub struct NewerLayout {
    pub found: i64,
    pub supported: i64,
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
    let found = read_version(conn)?;
    if found > supported {
        return Err(DbError::Other(Box::new(NewerLayout { found, supported })));
    }
    Ok(())
}

/// Writes the layout version `version` into `downgrade_guard`, which keeps one row.
pub fn record(conn: &Connection, version: i64) -> DbResult<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS downgrade_guard (version INTEGER NOT NULL)",
        [],
    )
    .db()?;
    // Update first, and insert only when there is no row: if it stops between the two, there is
    // just no row, which counts as 0, and the next start writes it
    let changed = conn
        .execute("UPDATE downgrade_guard SET version = ?1", [version])
        .db()?;
    if changed == 0 {
        conn.execute(
            "INSERT INTO downgrade_guard(version) VALUES (?1)",
            [version],
        )
        .db()?;
    }
    Ok(())
}

/// Reads the database's layout version. Without the table `downgrade_guard`, or without a row in
/// it, the version is 0.
fn read_version(conn: &Connection) -> DbResult<i64> {
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master
                            WHERE type = 'table' AND name = 'downgrade_guard')",
            [],
            |r| r.get(0),
        )
        .db()?;
    if !has_table {
        return Ok(0);
    }
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM downgrade_guard",
        [],
        |r| r.get(0),
    )
    .db()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 没有表算 0；写两次只有一行；只拒绝比自己新的版本号。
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
    }
}
