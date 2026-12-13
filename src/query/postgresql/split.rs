// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use tracing::instrument;

use crate::error::Error;
use crate::query::SplitQ;
use crate::query::postgresql::PostgreSQLQuery;
use crate::query::row::{QuantitySumRow, SplitRow};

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
COALESCE(lot_guid, '') AS lot_guid
FROM splits
";

const SUMS: &str = r"
SELECT CAST(SUM(quantity_num) AS BIGINT) AS num, quantity_denom AS denom
FROM splits
WHERE account_guid = $1
GROUP BY quantity_denom
";

impl SplitQ for PostgreSQLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<SplitRow>, Error> {
        tracing::debug!("fetching all splits from postgresql");
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<SplitRow>, Error> {
        tracing::debug!("fetching split by guid from postgresql");
        self.fetch_optional(format!("{SEL}\nWHERE guid = $1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn account(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        tracing::debug!("fetching splits by account_guid from postgresql");
        self.fetch_all(format!("{SEL}\nWHERE account_guid = $1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn transaction(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        tracing::debug!("fetching splits by tx_guid from postgresql");
        self.fetch_all(format!("{SEL}\nWHERE tx_guid = $1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn quantity_sums(&self, account_guid: &str) -> Result<Vec<QuantitySumRow>, Error> {
        tracing::debug!("summing split quantities by account_guid from postgresql");
        self.fetch_all(SUMS.to_string(), &[account_guid]).await
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use super::*;
    #[cfg(feature = "schema")]
    use chrono::NaiveDateTime;

    #[cfg(feature = "schema")]
    // test schemas on compile time
    // `query!` rather than `query_as!(Split, ..)`: the macro assigns fields with
    // `.into()`, which cannot express the fallible i64 -> NonZeroI64 conversion
    // that `FromRow` performs via `#[sqlx(try_from = "i64")]`.
    #[allow(dead_code)]
    fn test_split_schemas() {
        let _ = sqlx::query!(
            r#"
    			SELECT
    			guid,
    			tx_guid,
    			account_guid,
    			memo,
    			action,
    			reconcile_state,
    			reconcile_date as "reconcile_date: NaiveDateTime",
    			value_num,
    			value_denom,
    			quantity_num,
    			quantity_denom,
    			lot_guid
    			FROM splits
    			"#,
        );
    }
}
