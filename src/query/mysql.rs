pub(crate) mod account;
pub(crate) mod commodity;
pub(crate) mod price;
pub(crate) mod split;
pub(crate) mod transaction;

use sqlx::mysql::{MySqlPoolOptions, MySqlRow};
use sqlx::{Executor, FromRow};
use std::time::Duration;
use tracing::instrument;

use super::Query;
use crate::error::Error;

const MAX_CONNECTIONS: u32 = 5;
const MIN_CONNECTIONS: u32 = 1;
const ACQUIRE_TIMEOUT_SECS: u64 = 5;
const IDLE_TIMEOUT_SECS: u64 = 600;
const MAX_LIFETIME_SECS: u64 = 1800;

#[derive(Debug, Clone)]
pub struct MySQLQuery {
    pool: sqlx::MySqlPool,
}

impl MySQLQuery {
    /// Options and flags which can be used to configure a `MySQL` connection.
    /// Described by [`MySQL`](https://dev.mysql.com/doc/connector-j/8.0/en/connector-j-reference-jdbc-url-format.html).
    ///
    /// The generic format of the connection URL:
    ///
    /// ```text
    /// mysql://[host][/database][?properties]
    /// ```
    ///
    /// ## Properties
    ///
    /// |Parameter|Default|Description|
    /// |---------|-------|-----------|
    /// | `ssl-mode` | `PREFERRED` | Determines whether or with what priority a secure SSL TCP/IP connection will be negotiated. |
    /// | `ssl-ca` | `None` | Sets the name of a file containing a list of trusted SSL Certificate Authorities. |
    /// | `statement-cache-capacity` | `100` | The maximum number of prepared statements stored in the cache. Set to `0` to disable. |
    /// | `socket` | `None` | Path to the unix domain socket, which will be used instead of TCP if set. |
    ///
    /// ```text
    /// mysql://root:password@localhost/db
    /// ```
    #[instrument]
    pub async fn new(uri: &str) -> Result<Self, Error> {
        tracing::debug!("connecting to mysql database");
        let pool = MySqlPoolOptions::new()
            .max_connections(MAX_CONNECTIONS)
            .min_connections(MIN_CONNECTIONS)
            .acquire_timeout(Duration::from_secs(ACQUIRE_TIMEOUT_SECS))
            .idle_timeout(Duration::from_secs(IDLE_TIMEOUT_SECS))
            .max_lifetime(Duration::from_secs(MAX_LIFETIME_SECS))
            .after_connect(|conn, _meta| {
                Box::pin(async move {
                    conn.execute("SET SESSION TRANSACTION READ ONLY;").await?;
                    Ok(())
                })
            })
            .connect(uri)
            .await
            .inspect_err(|e| tracing::error!("failed to connect to mysql: {e}"))?;

        tracing::info!("mysql connection pool established");
        Ok(Self { pool })
    }
}

impl Query for MySQLQuery {}

impl MySQLQuery {
    /// Runs `sql`, binding `binds` in order, and maps every row.
    async fn fetch_all<T>(&self, sql: String, binds: &[&str]) -> Result<Vec<T>, Error>
    where
        T: for<'r> FromRow<'r, MySqlRow> + Send + Unpin,
    {
        let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql));
        for bind in binds {
            query = query.bind(*bind);
        }
        query
            .fetch_all(&self.pool)
            .await
            .inspect_err(|e| tracing::error!("failed to execute query: {e}"))
            .map_err(Into::into)
    }

    /// Like [`Self::fetch_all`] for a query that matches at most one row.
    async fn fetch_optional<T>(&self, sql: String, binds: &[&str]) -> Result<Option<T>, Error>
    where
        T: for<'r> FromRow<'r, MySqlRow> + Send + Unpin,
    {
        let mut query = sqlx::query_as(sqlx::AssertSqlSafe(sql));
        for bind in binds {
            query = query.bind(*bind);
        }
        query
            .fetch_optional(&self.pool)
            .await
            .inspect_err(|e| tracing::error!("failed to execute query: {e}"))
            .map_err(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use std::env;
    use test_log::test;

    use super::*;

    #[test(tokio::test)]
    async fn test_new() {
        let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";

        tracing::debug!("work_dir: {:?}", env::current_dir());
        MySQLQuery::new(&format!("{uri}?mode=ro")).await.unwrap();
    }

    /// Confirms the `after_connect` session guard actually rejects writes,
    /// not just that the `Query` trait happens not to expose any.
    #[test(tokio::test)]
    async fn test_write_is_rejected() {
        let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";
        let query = MySQLQuery::new(uri).await.unwrap();

        let result = sqlx::query(
            "INSERT INTO accounts (guid, name, account_type, commodity_scu, non_std_scu)
             VALUES ('rucash_readonly_guard_test0000', 'readonly-guard-test', 'ASSET', 100, 0)",
        )
        .execute(&query.pool)
        .await;

        assert!(
            result.is_err(),
            "write should be rejected by the read-only session guard, got: {result:?}"
        );
    }
}
