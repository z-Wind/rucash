// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use tracing::instrument;

use crate::error::Error;
use crate::query::TransactionQ;
use crate::query::postgresql::PostgreSQLQuery;
use crate::query::row::TransactionRow;

const SEL: &str = r"
SELECT
guid,
currency_guid,
num,
post_date,
enter_date,
COALESCE(description, '') AS description
FROM transactions
";

impl TransactionQ for PostgreSQLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<TransactionRow>, Error> {
        tracing::debug!("fetching all transactions from postgresql");
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<TransactionRow>, Error> {
        tracing::debug!("fetching transaction by guid from postgresql");
        self.fetch_optional(format!("{SEL}\nWHERE guid = $1"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn currency(&self, guid: &str) -> Result<Vec<TransactionRow>, Error> {
        tracing::debug!("fetching transactions by currency_guid from postgresql");
        self.fetch_all(format!("{SEL}\nWHERE currency_guid = $1"), &[guid])
            .await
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
    #[allow(dead_code)]
    fn test_transaction_schemas() {
        let _ = sqlx::query!(
            r#"
    			SELECT
    			guid,
    			currency_guid,
    			num,
    			post_date as "post_date!: NaiveDateTime",
    			enter_date as "enter_date!: NaiveDateTime",
    			description
    			FROM transactions
    			"#,
        );
    }
}
