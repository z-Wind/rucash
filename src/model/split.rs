use chrono::NaiveDateTime;
use std::sync::Arc;
use tracing::instrument;

use crate::error::Error;
use crate::model::{Account, Transaction};
use crate::query::{AccountQ, Query, SplitT, TransactionQ};

/// Reconciliation state of a split, as stored by `GnuCash` (`n`/`c`/`y`/`f`/`v`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReconcileState {
    /// `n`: not reconciled.
    #[default]
    NotReconciled,
    /// `c`: cleared.
    Cleared,
    /// `y`: reconciled.
    Reconciled,
    /// `f`: frozen.
    Frozen,
    /// `v`: voided.
    Voided,
}

impl ReconcileState {
    /// The single-letter code `GnuCash` stores.
    #[must_use]
    pub const fn code(self) -> char {
        match self {
            Self::NotReconciled => 'n',
            Self::Cleared => 'c',
            Self::Reconciled => 'y',
            Self::Frozen => 'f',
            Self::Voided => 'v',
        }
    }
}

impl std::str::FromStr for ReconcileState {
    type Err = Error;

    /// Parses a `GnuCash` reconcile code, accepting either case.
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "n" | "N" => Ok(Self::NotReconciled),
            "c" | "C" => Ok(Self::Cleared),
            "y" | "Y" => Ok(Self::Reconciled),
            "f" | "F" => Ok(Self::Frozen),
            "v" | "V" => Ok(Self::Voided),
            _ => Err(Error::InvalidReconcileState(s.to_string())),
        }
    }
}

impl TryFrom<String> for ReconcileState {
    type Error = Error;

    fn try_from(s: String) -> Result<Self, Error> {
        s.parse()
    }
}

#[derive(Clone, Debug)]
pub struct Split<Q>
where
    Q: Query,
{
    query: Arc<Q>,

    pub guid: String,
    pub tx_guid: String,
    pub account_guid: String,
    pub memo: String,
    pub action: String,
    pub reconcile_state: ReconcileState,
    pub reconcile_datetime: Option<NaiveDateTime>,
    pub value: crate::Num,
    pub quantity: crate::Num,
    pub lot_guid: String,
}

impl<Q> Split<Q>
where
    Q: Query,
{
    pub(crate) fn from_with_query<T: SplitT>(item: &T, query: Arc<Q>) -> Self {
        Self {
            query,

            guid: item.guid().to_string(),
            tx_guid: item.tx_guid().to_string(),
            account_guid: item.account_guid().to_string(),
            memo: item.memo().to_string(),
            action: item.action().to_string(),
            reconcile_state: item.reconcile_state(),
            reconcile_datetime: item.reconcile_datetime(),
            lot_guid: item.lot_guid().to_string(),
            value: item.value(),
            quantity: item.quantity(),
        }
    }

    #[instrument(skip(self), fields(split_guid = %self.guid, tx_guid = %self.tx_guid))]
    pub async fn transaction(&self) -> Result<Transaction<Q>, Error> {
        if self.tx_guid.is_empty() {
            tracing::error!("transaction guid is empty");
            return Err(Error::GuidNotFound {
                model: "Transaction".to_string(),
                guid: self.tx_guid.clone(),
            });
        }

        tracing::debug!("fetching transaction for split");
        let transaction = TransactionQ::guid(&*self.query, &self.tx_guid)
            .await
            .inspect_err(|e| tracing::error!("failed to fetch transaction: {e}"))?;

        if let Some(t) = transaction {
            tracing::debug!("transaction found for split");
            Ok(Transaction::from_with_query(&t, self.query.clone()))
        } else {
            tracing::error!("transaction not found");
            Err(Error::GuidNotFound {
                model: "Transaction".to_string(),
                guid: self.tx_guid.clone(),
            })
        }
    }

    #[instrument(skip(self), fields(split_guid = %self.guid, account_guid = %self.account_guid))]
    pub async fn account(&self) -> Result<Account<Q>, Error> {
        if self.account_guid.is_empty() {
            tracing::error!("account guid is empty");
            return Err(Error::GuidNotFound {
                model: "Account".to_string(),
                guid: self.account_guid.clone(),
            });
        }

        tracing::debug!("fetching account for split");
        let account = AccountQ::guid(&*self.query, &self.account_guid)
            .await
            .inspect_err(|e| tracing::error!("failed to fetch account: {e}"))?;

        if let Some(a) = account {
            tracing::debug!("account found for split");
            Ok(Account::from_with_query(&a, self.query.clone()))
        } else {
            tracing::error!("account not found");
            Err(Error::GuidNotFound {
                model: "Account".to_string(),
                guid: self.account_guid.clone(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Book;

    use super::*;

    #[test]
    fn test_reconcile_state_codes() {
        for (code, state) in [
            ("n", ReconcileState::NotReconciled),
            ("c", ReconcileState::Cleared),
            ("y", ReconcileState::Reconciled),
            ("f", ReconcileState::Frozen),
            ("v", ReconcileState::Voided),
        ] {
            assert_eq!(code.parse::<ReconcileState>().unwrap(), state);
            assert_eq!(
                code.to_uppercase().parse::<ReconcileState>().unwrap(),
                state
            );
            assert_eq!(state.code().to_string(), code);
        }
        assert!(matches!(
            "x".parse::<ReconcileState>(),
            Err(Error::InvalidReconcileState(s)) if s == "x"
        ));
        assert!("".parse::<ReconcileState>().is_err());
    }

    #[cfg(not(feature = "decimal"))]
    use float_cmp::assert_approx_eq;
    #[cfg(feature = "decimal")]
    use rust_decimal::Decimal;

    #[cfg(feature = "sqlite")]
    mod sqlite {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::SQLiteQuery;
        use crate::query::sqlite::split::Split as SplitBase;

        use super::*;

        #[allow(clippy::unused_async)]
        async fn setup() -> SQLiteQuery {
            let uri: &str = &format!(
                "{}/tests/db/sqlite/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            );

            tracing::info!("work_dir: {:?}", std::env::current_dir());
            SQLiteQuery::new(uri).unwrap()
        }

        #[test(tokio::test)]
        async fn test_from_with_query() {
            let query = Arc::new(setup().await);
            let item = SplitBase {
                guid: "guid".to_string(),
                tx_guid: "tx_guid".to_string(),
                account_guid: "account_guid".to_string(),
                memo: "memo".to_string(),
                action: "action".to_string(),
                reconcile_state: ReconcileState::NotReconciled,
                reconcile_date: NaiveDateTime::parse_from_str(
                    "2014-12-24 10:59:00",
                    "%Y-%m-%d %H:%M:%S",
                )
                .ok(),
                lot_guid: Some("lot_guid".to_string()),

                value_num: 1000,
                value_denom: std::num::NonZeroI64::new(10).unwrap(),
                quantity_num: 1100,
                quantity_denom: std::num::NonZeroI64::new(10).unwrap(),
            };

            let result = Split::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.tx_guid, "tx_guid");
            assert_eq!(result.account_guid, "account_guid");
            assert_eq!(result.memo, "memo");
            assert_eq!(result.action, "action");
            assert_eq!(result.reconcile_state, ReconcileState::NotReconciled);
            assert_eq!(
                result.reconcile_datetime,
                NaiveDateTime::parse_from_str("2014-12-24 10:59:00", "%Y-%m-%d %H:%M:%S").ok()
            );
            assert_eq!(result.lot_guid, "lot_guid");
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.value, 100.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.value, Decimal::new(100, 0));
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.quantity, 110.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.quantity, Decimal::new(110, 0));
        }

        #[test(tokio::test)]
        async fn transaction() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let transaction = split.transaction().await.unwrap();
            assert_eq!(transaction.description, "income 1");
        }

        #[test(tokio::test)]
        async fn account() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let account = split.account().await.unwrap();
            assert_eq!(account.name, "Cash");
        }
    }

    #[cfg(feature = "mysql")]
    mod mysql {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::MySQLQuery;
        use crate::query::mysql::split::Split as SplitBase;

        use super::*;

        async fn setup() -> MySQLQuery {
            let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";
            MySQLQuery::new(uri).await.unwrap()
        }

        #[test(tokio::test)]
        async fn test_from_with_query() {
            let query = Arc::new(setup().await);
            let item = SplitBase {
                guid: "guid".to_string(),
                tx_guid: "tx_guid".to_string(),
                account_guid: "account_guid".to_string(),
                memo: "memo".to_string(),
                action: "action".to_string(),
                reconcile_state: ReconcileState::NotReconciled,
                reconcile_date: NaiveDateTime::parse_from_str(
                    "2014-12-24 10:59:00",
                    "%Y-%m-%d %H:%M:%S",
                )
                .ok(),
                lot_guid: Some("lot_guid".to_string()),

                value_num: 1000,
                value_denom: std::num::NonZeroI64::new(10).unwrap(),
                quantity_num: 1100,
                quantity_denom: std::num::NonZeroI64::new(10).unwrap(),
            };

            let result = Split::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.tx_guid, "tx_guid");
            assert_eq!(result.account_guid, "account_guid");
            assert_eq!(result.memo, "memo");
            assert_eq!(result.action, "action");
            assert_eq!(result.reconcile_state, ReconcileState::NotReconciled);
            assert_eq!(
                result.reconcile_datetime,
                NaiveDateTime::parse_from_str("2014-12-24 10:59:00", "%Y-%m-%d %H:%M:%S").ok()
            );
            assert_eq!(result.lot_guid, "lot_guid");
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.value, 100.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.value, Decimal::new(100, 0));
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.quantity, 110.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.quantity, Decimal::new(110, 0));
        }

        #[test(tokio::test)]
        async fn transaction() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let transaction = split.transaction().await.unwrap();
            assert_eq!(transaction.description, "income 1");
        }

        #[test(tokio::test)]
        async fn account() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let account = split.account().await.unwrap();
            assert_eq!(account.name, "Cash");
        }
    }

    #[cfg(feature = "postgresql")]
    mod postgresql {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::PostgreSQLQuery;
        use crate::query::postgresql::split::Split as SplitBase;

        use super::*;

        async fn setup() -> PostgreSQLQuery {
            let uri = "postgresql://user:secret@localhost:5432/complex_sample.gnucash";
            PostgreSQLQuery::new(uri).await.unwrap()
        }

        #[test(tokio::test)]
        async fn test_from_with_query() {
            let query = Arc::new(setup().await);
            let item = SplitBase {
                guid: "guid".to_string(),
                tx_guid: "tx_guid".to_string(),
                account_guid: "account_guid".to_string(),
                memo: "memo".to_string(),
                action: "action".to_string(),
                reconcile_state: ReconcileState::NotReconciled,
                reconcile_date: NaiveDateTime::parse_from_str(
                    "2014-12-24 10:59:00",
                    "%Y-%m-%d %H:%M:%S",
                )
                .ok(),
                lot_guid: Some("lot_guid".to_string()),

                value_num: 1000,
                value_denom: std::num::NonZeroI64::new(10).unwrap(),
                quantity_num: 1100,
                quantity_denom: std::num::NonZeroI64::new(10).unwrap(),
            };

            let result = Split::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.tx_guid, "tx_guid");
            assert_eq!(result.account_guid, "account_guid");
            assert_eq!(result.memo, "memo");
            assert_eq!(result.action, "action");
            assert_eq!(result.reconcile_state, ReconcileState::NotReconciled);
            assert_eq!(
                result.reconcile_datetime,
                NaiveDateTime::parse_from_str("2014-12-24 10:59:00", "%Y-%m-%d %H:%M:%S").ok()
            );
            assert_eq!(result.lot_guid, "lot_guid");
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.value, 100.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.value, Decimal::new(100, 0));
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.quantity, 110.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.quantity, Decimal::new(110, 0));
        }

        #[test(tokio::test)]
        async fn transaction() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let transaction = split.transaction().await.unwrap();
            assert_eq!(transaction.description, "income 1");
        }

        #[test(tokio::test)]
        async fn account() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let account = split.account().await.unwrap();
            assert_eq!(account.name, "Cash");
        }
    }

    #[cfg(feature = "xml")]
    mod xml {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::XMLQuery;
        use crate::query::xml::split::Split as SplitBase;

        use super::*;

        fn setup() -> XMLQuery {
            let path: &str = &format!(
                "{}/tests/db/xml/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            );

            tracing::info!("work_dir: {:?}", std::env::current_dir());
            XMLQuery::new(path).unwrap()
        }

        #[test(tokio::test)]
        async fn test_from_with_query() {
            let query = Arc::new(setup());
            let item = SplitBase {
                guid: "guid".to_string(),
                tx_guid: "tx_guid".to_string(),
                account_guid: "account_guid".to_string(),
                memo: "memo".to_string(),
                action: "action".to_string(),
                reconcile_state: ReconcileState::NotReconciled,
                reconcile_date: NaiveDateTime::parse_from_str(
                    "2014-12-24 10:59:00",
                    "%Y-%m-%d %H:%M:%S",
                )
                .ok(),
                lot_guid: Some("lot_guid".to_string()),

                value_num: 1000,
                value_denom: std::num::NonZeroI64::new(10).unwrap(),
                quantity_num: 1100,
                quantity_denom: std::num::NonZeroI64::new(10).unwrap(),
            };

            let result = Split::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.tx_guid, "tx_guid");
            assert_eq!(result.account_guid, "account_guid");
            assert_eq!(result.memo, "memo");
            assert_eq!(result.action, "action");
            assert_eq!(result.reconcile_state, ReconcileState::NotReconciled);
            assert_eq!(
                result.reconcile_datetime,
                NaiveDateTime::parse_from_str("2014-12-24 10:59:00", "%Y-%m-%d %H:%M:%S").ok()
            );
            assert_eq!(result.lot_guid, "lot_guid");
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.value, 100.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.value, Decimal::new(100, 0));
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, result.quantity, 110.0);
            #[cfg(feature = "decimal")]
            assert_eq!(result.quantity, Decimal::new(110, 0));
        }

        #[test(tokio::test)]
        async fn transaction() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let transaction = split.transaction().await.unwrap();
            assert_eq!(transaction.description, "income 1");
        }

        #[test(tokio::test)]
        async fn account() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let split = book
                .splits()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "de832fe97e37811a7fff7e28b3a43425")
                .unwrap();
            let account = split.account().await.unwrap();
            assert_eq!(account.name, "Cash");
        }
    }
}
