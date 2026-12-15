// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use rusqlite::Row;
use tracing::instrument;

use super::{SQLiteQuery, flag, text};
use crate::error::Error;
use crate::query::row::AccountRow;
use crate::query::{AccountQ, filter_name_contains_ignore_case};

impl<'a> TryFrom<&'a Row<'a>> for AccountRow {
    type Error = rusqlite::Error;

    fn try_from(row: &'a Row<'a>) -> Result<Self, Self::Error> {
        Ok(Self {
            guid: row.get(0)?,
            name: row.get(1)?,
            account_type: row.get(2)?,
            commodity_guid: text(row, 3)?,
            commodity_scu: row.get(4)?,
            non_std_scu: row.get(5)?,
            parent_guid: text(row, 6)?,
            code: text(row, 7)?,
            description: text(row, 8)?,
            hidden: flag(row, 9)?,
            placeholder: flag(row, 10)?,
        })
    }
}

const SEL: &str = r"
SELECT
guid,
name,
account_type,
commodity_guid,
commodity_scu,
non_std_scu,
parent_guid,
code,
description,
hidden,
placeholder
FROM accounts
";

impl AccountQ for SQLiteQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<AccountRow>, Error> {
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<AccountRow>, Error> {
        self.fetch_optional(format!("{SEL}\nWHERE guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn commodity(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE commodity_guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn parent(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE parent_guid = ?1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn name(&self, name: &str) -> Result<Vec<AccountRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE name = ?1"), &[name])
            .await
    }

    #[instrument(skip(self))]
    async fn contains_name_ignore_case(&self, name: &str) -> Result<Vec<AccountRow>, Error> {
        // Filtered in Rust rather than with LIKE so every backend matches the same way.
        let accounts = AccountQ::all(self).await?;
        Ok(filter_name_contains_ignore_case(accounts, name))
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
    fn test_account_schema() {
        let uri = format!(
            "{}/tests/db/sqlite/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );
        let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let stmt = conn.prepare(SEL).unwrap();

        assert!(stmt.column_names().eq([
            "guid",
            "name",
            "account_type",
            "commodity_guid",
            "commodity_scu",
            "non_std_scu",
            "parent_guid",
            "code",
            "description",
            "hidden",
            "placeholder",
        ]));
    }
}
