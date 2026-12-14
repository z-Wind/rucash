// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use rusqlite::Row;
use tracing::instrument;

use super::{SQLiteQuery, text};
use crate::error::Error;
use crate::query::TransactionQ;
use crate::query::row::TransactionRow;

impl<'a> TryFrom<&'a Row<'a>> for TransactionRow {
    type Error = rusqlite::Error;

    fn try_from(row: &'a Row<'a>) -> Result<Self, Self::Error> {
        Ok(Self {
            guid: row.get(0)?,
            currency_guid: row.get(1)?,
            num: row.get(2)?,
            post_date: row.get(3)?,
            enter_date: row.get(4)?,
            description: text(row, 5)?,
        })
    }
}

const SEL: &str = r"
SELECT
guid,
currency_guid,
num,
post_date,
enter_date,
description
FROM transactions
";

impl TransactionQ for SQLiteQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<TransactionRow>, Error> {
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<TransactionRow>, Error> {
        self.fetch_optional(format!("{SEL}\nWHERE guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn currency(&self, guid: &str) -> Result<Vec<TransactionRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE currency_guid = ?1"), &[guid])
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
    fn test_transaction_schema() {
        let uri = format!(
            "{}/tests/db/sqlite/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );
        let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let stmt = conn.prepare(SEL).unwrap();

        assert!(stmt.column_names().eq([
            "guid",
            "currency_guid",
            "num",
            "post_date",
            "enter_date",
            "description",
        ]));
    }
}
