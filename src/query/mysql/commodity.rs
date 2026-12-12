// ref: https://piecash.readthedocs.io/en/master/object_model.html
// ref: https://wiki.gnucash.org/wiki/SQL

use tracing::instrument;

use crate::error::Error;
use crate::query::CommodityQ;
use crate::query::mysql::MySQLQuery;
use crate::query::row::CommodityRow;

const SEL: &str = r"
SELECT
guid,
namespace,
mnemonic,
COALESCE(fullname, '') AS fullname,
COALESCE(cusip, '') AS cusip,
fraction,
quote_flag <> 0 AS quote_flag,
COALESCE(quote_source, '') AS quote_source,
COALESCE(quote_tz, '') AS quote_tz
FROM commodities
";

impl CommodityQ for MySQLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<CommodityRow>, Error> {
        tracing::debug!("fetching all commodities from mysql");
        self.fetch_all(SEL.to_string(), &[]).await
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<CommodityRow>, Error> {
        tracing::debug!("fetching commodity by guid from mysql");
        self.fetch_optional(format!("{SEL}\nWHERE guid = ?"), &[guid])
            .await
    }

    #[instrument(skip(self))]
    async fn namespace(&self, namespace: &str) -> Result<Vec<CommodityRow>, Error> {
        tracing::debug!("fetching commodities by namespace from mysql");
        self.fetch_all(format!("{SEL}\nWHERE namespace = ?"), &[namespace])
            .await
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use super::*;

    #[cfg(feature = "schema")]
    // test schemas on compile time
    #[allow(dead_code)]
    fn test_commodity_schemas() {
        let _ = sqlx::query!(
            r"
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
    			",
        );
    }
}
