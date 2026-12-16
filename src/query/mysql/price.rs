// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use tracing::instrument;

use crate::error::Error;
use crate::query::PriceQ;
use crate::query::mysql::MySQLQuery;
use crate::query::row::{PriceFingerprint, PriceRow};

const SEL: &str = r"
SELECT
guid,
commodity_guid,
currency_guid,
date,
COALESCE(source, '') AS source,
COALESCE(type, '') AS type,
value_num,
value_denom
FROM prices
";

/// The newest price of each (commodity, currency) pair, as one result set.
fn latest_sql() -> String {
    format!(
        "{SEL}JOIN (
SELECT commodity_guid AS c, currency_guid AS u, MAX(date) AS d
FROM prices
GROUP BY commodity_guid, currency_guid
) AS newest ON commodity_guid = c AND currency_guid = u AND date = d"
    )
}

const FINGERPRINT: &str = r"
SELECT
COUNT(*) AS count,
MAX(date) AS newest,
CAST(COALESCE(SUM(value_num % 1000003 + value_denom % 1000003), 0) AS SIGNED) AS checksum
FROM prices
";

impl PriceQ for MySQLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<PriceRow>, Error> {
        tracing::debug!("fetching all prices from mysql");
        self.fetch_all(SEL.to_string(), &[]).await
    }
    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<PriceRow>, Error> {
        tracing::debug!("fetching price by guid from mysql");
        self.fetch_optional(format!("{SEL}\nWHERE guid = ?"), &[guid])
            .await
    }
    #[instrument(skip(self))]
    async fn commodity(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        tracing::debug!("fetching prices by commodity_guid from mysql");
        self.fetch_all(format!("{SEL}\nWHERE commodity_guid = ?"), &[guid])
            .await
    }
    #[instrument(skip(self))]
    async fn currency(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        tracing::debug!("fetching prices by currency_guid from mysql");
        self.fetch_all(format!("{SEL}\nWHERE currency_guid = ?"), &[guid])
            .await
    }
    #[instrument(skip(self))]
    async fn commodity_or_currency(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        tracing::debug!("fetching prices by commodity or currency guid from mysql");
        self.fetch_all(
            format!("{SEL}\nWHERE commodity_guid = ? OR currency_guid = ?"),
            &[guid, guid],
        )
        .await
    }

    #[instrument(skip(self))]
    async fn latest(&self) -> Result<Vec<PriceRow>, Error> {
        tracing::debug!("fetching latest prices from mysql");
        self.fetch_all(latest_sql(), &[]).await
    }

    #[instrument(skip(self))]
    async fn fingerprint(&self) -> Result<PriceFingerprint, Error> {
        tracing::debug!("fetching the price fingerprint from mysql");
        self.fetch_optional(FINGERPRINT.to_string(), &[])
            .await?
            .ok_or_else(|| Error::Internal("price fingerprint query returned no row".to_string()))
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "schema")]
    use chrono::NaiveDateTime;
    use pretty_assertions::assert_eq;
    use std::env;
    use test_log::test;
    use tokio::sync::OnceCell;

    use super::*;

    static Q: OnceCell<MySQLQuery> = OnceCell::const_new();
    async fn setup() -> &'static MySQLQuery {
        Q.get_or_init(|| async {
            let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";

            tracing::debug!("work_dir: {:?}", env::current_dir());
            MySQLQuery::new(&format!("{uri}?mode=ro")).await.unwrap()
        })
        .await
    }

    #[cfg(feature = "schema")]
    // test schemas on compile time
    // `query!` rather than `query_as!(Price, ..)`: the macro assigns fields with
    // `.into()`, which cannot express the fallible i64 -> NonZeroI64 conversion
    // that `FromRow` performs via `#[sqlx(try_from = "i64")]`.
    #[allow(dead_code)]
    fn test_price_schemas() {
        let _ = sqlx::query!(
            r#"
    			SELECT
    			guid,
    			commodity_guid,
    			currency_guid,
    			date as "date: NaiveDateTime",
    			source,
    			type,
    			value_num,
    			value_denom
    			FROM prices
    			"#,
        );
    }

    #[test(tokio::test)]
    async fn test_zero_denominator_is_rejected() {
        let query = setup().await;
        let fetch = |denom: i64| {
            sqlx::query_as::<_, PriceRow>(
                r"SELECT 'g' AS guid, 'c' AS commodity_guid, 'cur' AS currency_guid,
                CAST('2024-01-01 00:00:00' AS DATETIME) AS date,
                '' AS source, '' AS type,
                CAST(3 AS SIGNED) AS value_num, CAST(? AS SIGNED) AS value_denom",
            )
            .bind(denom)
            .fetch_one(&query.pool)
        };

        assert_eq!(fetch(2).await.unwrap().value_denom.get(), 2);
        assert!(matches!(
            fetch(0).await,
            Err(sqlx::Error::ColumnDecode { .. })
        ));
    }
}
