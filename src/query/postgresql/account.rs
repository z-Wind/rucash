// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use tracing::instrument;

use crate::error::Error;
use crate::query::postgresql::PostgreSQLQuery;
use crate::query::row::AccountRow;
use crate::query::{AccountQ, filter_name_contains_ignore_case};

const SEL: &str = r"
SELECT
guid,
name,
account_type,
COALESCE(commodity_guid, '') AS commodity_guid,
commodity_scu::BIGINT AS commodity_scu,
non_std_scu <> 0 AS non_std_scu,
COALESCE(parent_guid, '') AS parent_guid,
COALESCE(code, '') AS code,
COALESCE(description, '') AS description,
COALESCE(hidden, 0) <> 0 AS hidden,
COALESCE(placeholder, 0) <> 0 AS placeholder
FROM accounts
";

impl AccountQ for PostgreSQLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<AccountRow>, Error> {
        tracing::debug!("fetching all accounts from postgresql");
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<AccountRow>, Error> {
        tracing::debug!("fetching account by guid from postgresql");
        self.fetch_optional(format!("{SEL}\nWHERE guid = $1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn commodity(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        tracing::debug!("fetching accounts by commodity_guid from postgresql");
        self.fetch_all(format!("{SEL}\nWHERE commodity_guid = $1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn parent(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        tracing::debug!("fetching accounts by parent_guid from postgresql");
        self.fetch_all(format!("{SEL}\nWHERE parent_guid = $1"), &[guid])
            .await
    }

    async fn name(&self, name: &str) -> Result<Vec<AccountRow>, Error> {
        self.fetch_all(format!("{SEL}\nWHERE name = $1"), &[name])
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
    #[allow(unused_imports)]
    use super::*;

    #[cfg(feature = "schema")]
    // test schemas on compile time
    #[allow(dead_code)]
    fn test_account_schemas() {
        let _ = sqlx::query!(
            r"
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
    			"
        );
    }
}
