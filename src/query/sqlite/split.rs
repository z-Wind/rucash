// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use rusqlite::Row;
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ValueRef};
use tracing::instrument;

use super::{SQLiteQuery, text};
use crate::error::Error;
use crate::model::ReconcileState;
use crate::query::SplitQ;
use crate::query::row::{QuantitySumRow, SplitRow};

impl FromSql for ReconcileState {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map_err(|e| FromSqlError::Other(Box::new(e)))
    }
}

impl<'a> TryFrom<&'a Row<'a>> for SplitRow {
    type Error = rusqlite::Error;

    fn try_from(row: &'a Row<'a>) -> Result<Self, Self::Error> {
        Ok(Self {
            guid: row.get(0)?,
            tx_guid: row.get(1)?,
            account_guid: row.get(2)?,
            memo: row.get(3)?,
            action: row.get(4)?,
            reconcile_state: row.get(5)?,
            reconcile_date: row.get(6)?,
            value_num: row.get(7)?,
            value_denom: row.get(8)?,
            quantity_num: row.get(9)?,
            quantity_denom: row.get(10)?,
            lot_guid: text(row, 11)?,
        })
    }
}

impl<'a> TryFrom<&'a Row<'a>> for QuantitySumRow {
    type Error = rusqlite::Error;

    fn try_from(row: &'a Row<'a>) -> Result<Self, Self::Error> {
        Ok(Self {
            num: row.get(0)?,
            denom: row.get(1)?,
        })
    }
}

const SEL: &str = r"
SELECT
guid,
tx_guid,
account_guid,
memo,
action,
reconcile_state,
reconcile_date,
value_num,
value_denom,
quantity_num,
quantity_denom,
lot_guid
FROM splits
";

const SUMS: &str = r"
SELECT SUM(quantity_num), quantity_denom
FROM splits
WHERE account_guid = ?1
GROUP BY quantity_denom
";

impl SplitQ for SQLiteQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<SplitRow>, Error> {
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<SplitRow>, Error> {
        self.fetch_optional(format!("{SEL}\nWHERE guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn account(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE account_guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn transaction(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE tx_guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn quantity_sums(&self, account_guid: &str) -> Result<Vec<QuantitySumRow>, Error> {
        self.fetch_all(SUMS.to_string(), &[account_guid]).await
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;
    #[cfg(feature = "schema")]
    use rusqlite::OpenFlags;

    use super::*;

    fn sums_of(rows: &[(i64, i64)]) -> Result<Vec<(i64, i64)>, rusqlite::Error> {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE splits (account_guid TEXT, quantity_num INTEGER, quantity_denom INTEGER)",
        )
        .unwrap();
        for (num, denom) in rows {
            conn.execute(
                "INSERT INTO splits VALUES ('a', ?1, ?2), ('other', 999, 1)",
                (num, denom),
            )
            .unwrap();
        }
        let mut stmt = conn.prepare(SUMS)?;
        let mut rows = stmt.query(["a"])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let sum = QuantitySumRow::try_from(row)?;
            out.push((sum.num, sum.denom.get()));
        }
        out.sort_unstable();
        Ok(out)
    }

    #[test]
    fn test_sums_group_by_denominator_and_ignore_other_accounts() {
        assert_eq!(
            sums_of(&[(100, 100), (-30, 100), (5, 1)]).unwrap(),
            [(5, 1), (70, 100)]
        );
        assert_eq!(sums_of(&[]).unwrap(), [] as [(i64, i64); 0]);
    }

    #[test]
    fn test_sums_reject_a_zero_denominator() {
        assert!(sums_of(&[(1, 0)]).is_err());
    }

    #[test]
    fn test_sums_overflow_is_an_error_not_a_wraparound() {
        assert!(sums_of(&[(i64::MAX, 100), (1, 100)]).is_err());
    }

    #[test]
    fn test_try_from_row_reconcile_state() {
        let conn = Connection::open_in_memory().unwrap();
        let parse = |state: &str| {
            conn.query_row(
                "SELECT 'g', 't', 'a', '', '', ?1, NULL, 1, 1, 1, 1, NULL",
                [state],
                |row| SplitRow::try_from(row),
            )
        };

        assert_eq!(parse("c").unwrap().reconcile_state, ReconcileState::Cleared);
        assert_eq!(
            parse("y").unwrap().reconcile_state,
            ReconcileState::Reconciled
        );
        assert!(parse("x").is_err());
    }

    #[cfg(feature = "schema")]
    #[test]
    fn test_split_schema() {
        let uri = format!(
            "{}/tests/db/sqlite/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );
        let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let stmt = conn.prepare(SEL).unwrap();

        assert!(stmt.column_names().eq([
            "guid",
            "tx_guid",
            "account_guid",
            "memo",
            "action",
            "reconcile_state",
            "reconcile_date",
            "value_num",
            "value_denom",
            "quantity_num",
            "quantity_denom",
            "lot_guid",
        ]));
    }
}
