// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use rusqlite::Row;
use tracing::instrument;

use super::{SQLiteQuery, text};
use crate::error::Error;
use crate::query::PriceQ;
use crate::query::row::{PriceFingerprint, PriceRow};

impl<'a> TryFrom<&'a Row<'a>> for PriceRow {
    type Error = rusqlite::Error;

    fn try_from(row: &'a Row<'a>) -> Result<Self, Self::Error> {
        Ok(Self {
            guid: row.get(0)?,
            commodity_guid: row.get(1)?,
            currency_guid: row.get(2)?,
            date: row.get(3)?,
            source: text(row, 4)?,
            r#type: text(row, 5)?,
            value_num: row.get(6)?,
            value_denom: row.get(7)?,
        })
    }
}

const SEL: &str = r"
SELECT
guid,
commodity_guid,
currency_guid,
date,
source,
type,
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

impl<'a> TryFrom<&'a Row<'a>> for PriceFingerprint {
    type Error = rusqlite::Error;

    fn try_from(row: &'a Row<'a>) -> Result<Self, Self::Error> {
        Ok(Self {
            count: row.get(0)?,
            newest: row.get(1)?,
            checksum: row.get(2)?,
        })
    }
}

const FINGERPRINT: &str = r"
SELECT
COUNT(*),
MAX(date),
COALESCE(SUM(value_num % 1000003 + value_denom % 1000003), 0)
FROM prices
";

impl PriceQ for SQLiteQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<PriceRow>, Error> {
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<PriceRow>, Error> {
        self.fetch_optional(format!("{SEL}\nWHERE guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn commodity(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE commodity_guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn currency(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE currency_guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn commodity_or_currency(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        self.fetch_all(
            format!("{SEL}\nWHERE commodity_guid = ?1 OR currency_guid = ?1"),
            &[guid],
        )
        .await
    }

    #[instrument(skip(self))]
    async fn latest(&self) -> Result<Vec<PriceRow>, Error> {
        self.fetch_all(latest_sql(), &[]).await
    }

    #[instrument(skip(self))]
    async fn fingerprint(&self) -> Result<PriceFingerprint, Error> {
        self.fetch_optional(FINGERPRINT.to_string(), &[])
            .await?
            .ok_or_else(|| Error::Internal("price fingerprint query returned no row".to_string()))
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;
    #[cfg(feature = "schema")]
    use rusqlite::OpenFlags;

    use super::*;

    #[test]
    fn test_try_from_row_zero_denom() {
        let conn = Connection::open_in_memory().unwrap();
        let parse = |denom: i64| {
            conn.query_row(
                "SELECT 'g', 'c', 'cur', '2024-01-01 00:00:00', NULL, NULL, 3, ?1",
                [denom],
                |row| PriceRow::try_from(row),
            )
        };

        assert_eq!(parse(2).unwrap().value_denom.get(), 2);
        assert!(parse(0).is_err());
    }

    #[cfg(feature = "schema")]
    #[test]
    fn test_price_schema() {
        let uri = format!(
            "{}/tests/db/sqlite/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );
        let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let stmt = conn.prepare(SEL).unwrap();

        assert!(stmt.column_names().eq([
            "guid",
            "commodity_guid",
            "currency_guid",
            "date",
            "source",
            "type",
            "value_num",
            "value_denom",
        ]));
    }
}
