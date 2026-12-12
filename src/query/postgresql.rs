pub(crate) mod account;
pub(crate) mod commodity;
pub(crate) mod price;
pub(crate) mod split;
pub(crate) mod transaction;

use sqlx::Executor;
use tracing::instrument;

use super::Query;
use crate::error::Error;

const MAX_CONNECTIONS: u32 = 5;
const MIN_CONNECTIONS: u32 = 1;
const ACQUIRE_TIMEOUT_SECS: u64 = 5;
const IDLE_TIMEOUT_SECS: u64 = 600;
const MAX_LIFETIME_SECS: u64 = 1800;

#[derive(Debug, Clone)]
pub struct PostgreSQLQuery {
    pool: sqlx::PgPool,
}

impl PostgreSQLQuery {
    /// Options and flags which can be used to configure a `PostgreSQL` connection.
    /// Described by [libpq](https://www.postgresql.org/docs/current/libpq-connect.html#LIBPQ-CONNSTRING).
    ///
    /// The general form for a connection URI is:
    ///
    /// ```text
    /// postgresql://[user[:password]@][host][:port][/dbname][?param1=value1&...]
    /// ```
    ///
    /// ## Parameters
    ///
    /// |Parameter|Default|Description|
    /// |---------|-------|-----------|
    /// | `sslmode` | `prefer` | Determines whether or with what priority a secure SSL TCP/IP connection will be negotiated |
    /// | `sslrootcert` | `None` | Sets the name of a file containing a list of trusted SSL Certificate Authorities. |
    /// | `statement-cache-capacity` | `100` | The maximum number of prepared statements stored in the cache. Set to `0` to disable. |
    /// | `host` | `None` | Path to the directory containing a `PostgreSQL` unix domain socket, which will be used instead of TCP if set. |
    /// | `hostaddr` | `None` | Same as `host`, but only accepts IP addresses. |
    /// | `application-name` | `None` | The name will be displayed in the `pg_stat_activity` view and included in CSV log entries. |
    /// | `user` | result of `whoami` |  `PostgreSQL` user name to connect as. |
    /// | `password` | `None` | Password to be used if the server demands password authentication. |
    /// | `port` | `5432` | Port number to connect to at the server host, or socket file name extension for Unix-domain connections. |
    /// | `dbname` | `None` | The database name. |
    ///
    /// The URI scheme designator can be either `postgresql://` or `postgres://`.
    /// Each of the URI parts is optional.
    ///
    /// ```text
    /// postgresql://
    /// postgresql://localhost
    /// postgresql://localhost:5433
    /// postgresql://localhost/mydb
    /// postgresql://user@localhost
    /// postgresql://user:secret@localhost
    /// postgresql://localhost?dbname=mydb&user=postgres&password=postgres
    /// ```
    #[instrument]
    pub async fn new(uri: &str) -> Result<Self, Error> {
        tracing::debug!("connecting to postgresql database");
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(MAX_CONNECTIONS)
            .min_connections(MIN_CONNECTIONS)
            .acquire_timeout(std::time::Duration::from_secs(ACQUIRE_TIMEOUT_SECS))
            .idle_timeout(std::time::Duration::from_secs(IDLE_TIMEOUT_SECS))
            .max_lifetime(std::time::Duration::from_secs(MAX_LIFETIME_SECS))
            .after_connect(|conn, _meta| {
                Box::pin(async move {
                    conn.execute("SET default_transaction_read_only = ON;")
                        .await?;
                    Ok(())
                })
            })
            .connect(uri)
            .await
            .inspect_err(|e| tracing::error!("failed to connect to postgresql: {e}"))?;

        tracing::info!("postgresql connection pool established");
        Ok(Self { pool })
    }
}

impl Query for PostgreSQLQuery {}

impl PostgreSQLQuery {
    /// Runs `sql`, binding `binds` in order, and maps every row.
    async fn fetch_all<T>(&self, sql: String, binds: &[&str]) -> Result<Vec<T>, Error>
    where
        T: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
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
        T: for<'r> sqlx::FromRow<'r, sqlx::postgres::PgRow> + Send + Unpin,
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
    use test_log::test;

    use super::*;

    #[test(tokio::test)]
    async fn test_new() {
        let uri: &str = "postgresql://user:secret@localhost:5432/complex_sample.gnucash";

        tracing::debug!("work_dir: {:?}", std::env::current_dir());
        PostgreSQLQuery::new(uri).await.unwrap();
    }

    /// Confirms the `after_connect` session guard actually rejects writes,
    /// not just that the `Query` trait happens not to expose any.
    #[test(tokio::test)]
    async fn test_write_is_rejected() {
        let uri: &str = "postgresql://user:secret@localhost:5432/complex_sample.gnucash";
        let query = PostgreSQLQuery::new(uri).await.unwrap();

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
