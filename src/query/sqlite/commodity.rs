// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL
use rusqlite::Row;
use tracing::instrument;

use super::{SQLiteQuery, text};
use crate::error::Error;
use crate::query::CommodityQ;
use crate::query::row::CommodityRow;

impl<'a> TryFrom<&'a Row<'a>> for CommodityRow {
    type Error = rusqlite::Error;

    fn try_from(row: &'a Row<'a>) -> Result<Self, Self::Error> {
        Ok(Self {
            guid: row.get(0)?,
            namespace: row.get(1)?,
            mnemonic: row.get(2)?,
            fullname: text(row, 3)?,
            cusip: text(row, 4)?,
            fraction: row.get(5)?,
            quote_flag: row.get(6)?,
            quote_source: text(row, 7)?,
            quote_tz: text(row, 8)?,
        })
    }
}

const SEL: &str = r"
SELECT
guid,
namespace,
mnemonic,
fullname,
cusip,
fraction,
quote_flag,
quote_source,
quote_tz
FROM commodities
";

impl CommodityQ for SQLiteQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<CommodityRow>, Error> {
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<CommodityRow>, Error> {
        self.fetch_optional(format!("{SEL}\nWHERE guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn namespace(&self, namespace: &str) -> Result<Vec<CommodityRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE namespace = ?1"), &[namespace])
            .await
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "schema")]
    use super::*;
    #[cfg(feature = "schema")]
    use rusqlite::{Connection, OpenFlags};

    #[cfg(feature = "schema")]
    #[test]
    fn test_commodity_schema() {
        let uri = format!(
            "{}/tests/db/sqlite/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );
        let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let stmt = conn.prepare(SEL).unwrap();

        assert!(stmt.column_names().eq([
            "guid",
            "namespace",
            "mnemonic",
            "fullname",
            "cusip",
            "fraction",
            "quote_flag",
            "quote_source",
            "quote_tz",
        ]));
    }
}
