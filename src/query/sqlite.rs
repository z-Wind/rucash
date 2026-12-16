pub(crate) mod account;
pub(crate) mod commodity;
pub(crate) mod price;
pub(crate) mod split;
pub(crate) mod transaction;

use r2d2::{ManageConnection, Pool};
use rusqlite::{Connection, OpenFlags, Row};
use std::time::Duration;
use tokio::task::spawn_blocking;
use tracing::instrument;

use super::Query;
use crate::error::Error;

#[derive(Debug, Clone)]
pub struct SQLiteQuery {
    pool: r2d2::Pool<SqliteManager>,
}

impl SQLiteQuery {
    /// Options and flags which can be used to configure a `SQLite` connection.
    /// Described by [`SQLite`](https://www.sqlite.org/uri.html).
    ///
    /// | URI | Description |
    /// | -- | -- |
    /// `file::memory:` | Open an in-memory database. |
    /// `path-to-db/data.db` | Open the file `data.db` |
    /// `file:/path-to-db/data.db` | Open the file `data.db` |
    #[instrument]
    pub fn new(uri: &str) -> Result<Self, Error> {
        tracing::debug!("initializing sqlite connection pool");

        let manager = SqliteManager::new(uri);

        let pool = Pool::builder()
            .max_size(5)
            .connection_timeout(Duration::from_secs(5))
            .build(manager)?;

        tracing::info!("sqlite connection pool established");
        Ok(Self { pool })
    }
}

impl Query for SQLiteQuery {}

/// A nullable text column; `NULL` reads as an empty string.
fn text(row: &Row<'_>, index: usize) -> rusqlite::Result<String> {
    Ok(row.get::<_, Option<String>>(index)?.unwrap_or_default())
}

/// A nullable flag column; `NULL` reads as `false`.
fn flag(row: &Row<'_>, index: usize) -> rusqlite::Result<bool> {
    Ok(row.get::<_, Option<bool>>(index)?.unwrap_or(false))
}

impl SQLiteQuery {
    /// Runs `sql` on a pooled connection (off the async runtime), binding
    /// `binds` to `?1`, `?2`, ..., and maps every row.
    async fn fetch_all<T>(&self, sql: String, binds: &[&str]) -> Result<Vec<T>, Error>
    where
        T: for<'r> TryFrom<&'r Row<'r>, Error = rusqlite::Error> + Send + 'static,
    {
        let pool = self.pool.clone();
        let binds: Vec<String> = binds.iter().map(|b| (*b).to_string()).collect();
        spawn_blocking(move || {
            let conn = pool.get()?;
            let mut stmt = conn.prepare_cached(&sql)?;
            let rows =
                stmt.query_map(rusqlite::params_from_iter(&binds), |row| T::try_from(row))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .map_err(|e| Error::Internal(format!("spawn_blocking join error: {e}")))?
        .inspect_err(|e: &Error| tracing::error!("sqlite query failed: {e}"))
    }

    /// Like [`Self::fetch_all`], for a query that matches at most one row.
    async fn fetch_optional<T>(&self, sql: String, binds: &[&str]) -> Result<Option<T>, Error>
    where
        T: for<'r> TryFrom<&'r Row<'r>, Error = rusqlite::Error> + Send + 'static,
    {
        Ok(self.fetch_all(sql, binds).await?.into_iter().next())
    }
}

#[derive(Debug)]
struct SqliteManager {
    uri: String,
}

impl SqliteManager {
    fn new(uri: impl Into<String>) -> Self {
        Self { uri: uri.into() }
    }
}

impl ManageConnection for SqliteManager {
    type Connection = Connection;
    type Error = rusqlite::Error;

    fn connect(&self) -> Result<Self::Connection, Self::Error> {
        let conn = Connection::open_with_flags(
            &self.uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?;

        // GnuCash-specific optimization
        conn.execute_batch(
            "
                PRAGMA query_only = ON;
                PRAGMA cache_size = -8000;
                PRAGMA temp_store = MEMORY;
                PRAGMA mmap_size = 134217728;
                ",
        )?;

        Ok(conn)
    }

    fn is_valid(&self, conn: &mut Self::Connection) -> Result<(), Self::Error> {
        conn.execute_batch("SELECT 1")
    }

    fn has_broken(&self, conn: &mut Self::Connection) -> bool {
        conn.execute_batch("SELECT 1").is_err()
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use test_log::test;

    use super::*;

    #[test]
    fn test_new() {
        let uri: &str = &format!(
            "{}/tests/db/sqlite/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );

        tracing::debug!("work_dir: {:?}", env::current_dir());
        SQLiteQuery::new(uri).unwrap();
    }

    /// A price edited by another program (`GnuCash`) shows up as stale rates.
    #[test(tokio::test)]
    async fn test_price_edit_makes_the_exchange_graph_stale() {
        let dir = env::temp_dir().join(format!("rucash-sqlite-stale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.gnucash");
        std::fs::copy(
            format!(
                "{}/tests/db/sqlite/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            ),
            &path,
        )
        .unwrap();

        let book = crate::Book::new(SQLiteQuery::new(path.to_str().unwrap()).unwrap())
            .await
            .unwrap();
        assert!(!book.exchange_graph_is_stale().await.unwrap());

        // Another connection, as GnuCash would be.
        let writer = rusqlite::Connection::open(&path).unwrap();
        writer
            .execute("UPDATE prices SET value_num = value_num + 1", [])
            .unwrap();
        assert!(book.exchange_graph_is_stale().await.unwrap());

        book.update_exchange_graph().await.unwrap();
        assert!(!book.exchange_graph_is_stale().await.unwrap());

        writer
            .execute(
                "DELETE FROM prices WHERE rowid = (SELECT MIN(rowid) FROM prices)",
                [],
            )
            .unwrap();
        assert!(book.exchange_graph_is_stale().await.unwrap());

        // Windows cannot delete a file that is still open, so close both
        // first; a leftover temp directory is harmless, so do not fail on it.
        drop(writer);
        drop(book);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Confirms the `SQLITE_OPEN_READ_ONLY` flag + `PRAGMA query_only` guard
    /// actually rejects writes, not just that the `Query` trait happens not
    /// to expose any.
    #[test]
    fn test_write_is_rejected() {
        let uri: &str = &format!(
            "{}/tests/db/sqlite/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );
        let query = SQLiteQuery::new(uri).unwrap();
        let conn = query.pool.get().unwrap();

        let result = conn.execute(
            "INSERT INTO accounts (guid, name, account_type, commodity_scu, non_std_scu)
             VALUES ('rucash_readonly_guard_test0000', 'readonly-guard-test', 'ASSET', 100, 0)",
            [],
        );

        assert!(
            result.is_err(),
            "write should be rejected by the read-only session guard, got: {result:?}"
        );
    }
}
