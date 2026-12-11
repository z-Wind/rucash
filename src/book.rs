use std::sync::Arc;
use tokio::sync::Mutex;
use tracing::instrument;

use crate::error::Error;
use crate::exchange::Exchange;
use crate::model::{Account, Commodity, Price, Split, Transaction, wrap_all};
use crate::query::Query;

#[derive(Debug, Clone)]
pub struct Book<Q>
where
    Q: Query,
{
    pub(crate) query: Arc<Q>,
    pub(crate) exchange_graph: Arc<Mutex<Exchange>>,
}

impl<Q> Book<Q>
where
    Q: Query,
{
    #[instrument(skip(query))]
    pub async fn new(query: Q) -> Result<Self, Error> {
        let query = Arc::new(query);
        let exchange = Exchange::new(query.clone())
            .await
            .inspect_err(|e| tracing::error!("failed to build exchange graph: {e}"))?;
        Ok(Self {
            query,
            exchange_graph: Arc::new(Mutex::new(exchange)),
        })
    }

    #[instrument(skip(self))]
    pub async fn accounts(&self) -> Result<Vec<Account<Q>>, Error> {
        let items = self.query.accounts().await?;
        Ok(wrap_all(&items, &self.query, Account::from_with_query))
    }

    #[instrument(skip(self))]
    pub async fn accounts_contains_name_ignore_case(
        &self,
        name: &str,
    ) -> Result<Vec<Account<Q>>, Error> {
        let items = self.query.accounts_contains_name_ignore_case(name).await?;
        Ok(wrap_all(&items, &self.query, Account::from_with_query))
    }

    #[instrument(skip(self))]
    pub async fn account_contains_name_ignore_case(
        &self,
        name: &str,
    ) -> Result<Option<Account<Q>>, Error> {
        let mut accounts = self.accounts_contains_name_ignore_case(name).await?;
        match accounts.pop() {
            None => {
                tracing::debug!("no account found matching name: {name}");
                Ok(None)
            }
            Some(x) if accounts.is_empty() => {
                tracing::debug!("found single account matching name: {name}");
                Ok(Some(x))
            }
            _ => {
                tracing::warn!("multiple accounts found for name: {name}");
                Err(Error::NameMultipleFound {
                    model: "Account".to_string(),
                    name: name.to_string(),
                })
            }
        }
    }

    #[instrument(skip(self))]
    pub async fn splits(&self) -> Result<Vec<Split<Q>>, Error> {
        let items = self.query.splits().await?;
        Ok(wrap_all(&items, &self.query, Split::from_with_query))
    }

    #[instrument(skip(self))]
    pub async fn transactions(&self) -> Result<Vec<Transaction<Q>>, Error> {
        let items = self.query.transactions().await?;
        Ok(wrap_all(&items, &self.query, Transaction::from_with_query))
    }

    #[instrument(skip(self))]
    pub async fn prices(&self) -> Result<Vec<Price<Q>>, Error> {
        let items = self.query.prices().await?;
        Ok(wrap_all(&items, &self.query, Price::from_with_query))
    }

    #[instrument(skip(self))]
    pub async fn commodities(&self) -> Result<Vec<Commodity<Q>>, Error> {
        let items = self.query.commodities().await?;
        Ok(wrap_all(&items, &self.query, Commodity::from_with_query))
    }

    #[instrument(skip(self))]
    pub async fn currencies(&self) -> Result<Vec<Commodity<Q>>, Error> {
        let items = self.query.currencies().await?;
        Ok(wrap_all(&items, &self.query, Commodity::from_with_query))
    }

    #[instrument(skip(self, commodity, currency), fields(
        commodity_mnemonic = %commodity.mnemonic,
        currency_mnemonic = %currency.mnemonic
    ))]
    pub async fn exchange(
        &self,
        commodity: &Commodity<Q>,
        currency: &Commodity<Q>,
    ) -> Option<crate::Num> {
        let rate = self
            .exchange_graph
            .lock()
            .await
            .calculate(commodity, currency);
        if rate.is_none() {
            tracing::warn!("no exchange rate path found");
        }
        rate
    }

    #[instrument(skip(self))]
    pub async fn update_exchange_graph(&self) -> Result<(), Error> {
        let exchange = Exchange::new(self.query.clone()).await?;
        *self.exchange_graph.lock().await = exchange;
        tracing::info!("exchange graph updated");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "decimal"))]
    use float_cmp::assert_approx_eq;
    #[cfg(feature = "decimal")]
    use rust_decimal::Decimal;
    use tokio::sync::OnceCell;

    use super::*;

    #[cfg(feature = "sqlite")]
    mod sqlite {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::SQLiteQuery;

        use super::*;

        static Q: OnceCell<Book<SQLiteQuery>> = OnceCell::const_new();
        async fn setup() -> &'static Book<SQLiteQuery> {
            Q.get_or_init(|| async {
                let uri: &str = &format!(
                    "{}/tests/db/sqlite/complex_sample.gnucash",
                    env!("CARGO_MANIFEST_DIR")
                );

                tracing::info!("work_dir: {:?}", std::env::current_dir());
                let query = SQLiteQuery::new(uri).unwrap();
                Book::new(query).await.unwrap()
            })
            .await
        }

        #[test(tokio::test)]
        async fn test_new() {
            let uri: &str = &format!(
                "{}/tests/db/sqlite/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            );
            let query = SQLiteQuery::new(uri).unwrap();
            Book::new(query).await.unwrap();
        }

        #[test(tokio::test)]
        async fn test_new_fail() {
            let res = SQLiteQuery::new("tests/sample/no.gnucash");

            assert!(
                matches!(res, Err(crate::Error::R2d2(_))),
                "Expected R2d2 error when file is missing, but got: {res:?}"
            );
        }

        #[test(tokio::test)]
        async fn test_accounts() {
            let book = setup().await;
            let accounts = book.accounts().await.unwrap();
            assert_eq!(accounts.len(), 21);
        }

        #[test(tokio::test)]
        async fn test_accounts_contains_name() {
            let book = setup().await;
            let accounts = book.accounts_contains_name_ignore_case("aS").await.unwrap();
            assert_eq!(accounts.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_account_contains_name() {
            let book = setup().await;
            let account = book
                .account_contains_name_ignore_case("NAS")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(account.name, "NASDAQ");
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let book = setup().await;
            let splits = book.splits().await.unwrap();
            assert_eq!(splits.len(), 25);
        }

        #[test(tokio::test)]
        async fn test_transactions() {
            let book = setup().await;
            let transactions = book.transactions().await.unwrap();
            assert_eq!(transactions.len(), 11);
        }

        #[test(tokio::test)]
        async fn test_prices() {
            let book = setup().await;
            let prices = book.prices().await.unwrap();
            assert_eq!(prices.len(), 5);
        }

        #[test(tokio::test)]
        async fn test_commodities() {
            let book = setup().await;
            let commodities = book.commodities().await.unwrap();
            assert_eq!(commodities.len(), 5);
        }

        #[test(tokio::test)]
        async fn test_currencies() {
            let book = setup().await;
            let currencies = book.currencies().await.unwrap();
            assert_eq!(currencies.len(), 4);
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            let book = setup().await;
            let commodity = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "d821d6776fde9f7c2d01b67876406fd3")
                .unwrap();
            let currency = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "5f586908098232e67edb1371408bfaa8")
                .unwrap();

            let rate = book.exchange(&commodity, &currency).await.unwrap();
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, rate, 1.5);
            #[cfg(feature = "decimal")]
            assert_eq!(rate, Decimal::new(15, 1));
        }
    }

    #[cfg(feature = "mysql")]
    mod mysql {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::MySQLQuery;

        use super::*;

        static Q: OnceCell<Book<MySQLQuery>> = OnceCell::const_new();
        async fn setup() -> &'static Book<MySQLQuery> {
            Q.get_or_init(|| async {
                let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";
                let query = MySQLQuery::new(uri)
                    .await
                    .unwrap_or_else(|e| panic!("{e} uri:{uri:?}"));
                Book::new(query).await.unwrap()
            })
            .await
        }

        #[test(tokio::test)]
        async fn test_new() {
            let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";
            let query = MySQLQuery::new(uri).await.unwrap();
            Book::new(query).await.unwrap();
        }

        #[test(tokio::test)]
        async fn test_new_fail() {
            assert!(matches!(
                MySQLQuery::new("mysql://tests/sample/no.gnucash").await,
                Err(crate::Error::Sql(_))
            ));
        }

        #[test(tokio::test)]
        async fn test_accounts() {
            let book = setup().await;
            let accounts = book.accounts().await.unwrap();
            assert_eq!(accounts.len(), 21);
        }

        #[test(tokio::test)]
        async fn test_accounts_contains_name() {
            let book = setup().await;
            let accounts = book.accounts_contains_name_ignore_case("aS").await.unwrap();
            assert_eq!(accounts.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_account_contains_name() {
            let book = setup().await;
            let account = book
                .account_contains_name_ignore_case("NAS")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(account.name, "NASDAQ");
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let book = setup().await;
            let splits = book.splits().await.unwrap();
            assert_eq!(splits.len(), 25);
        }

        #[test(tokio::test)]
        async fn test_transactions() {
            let book = setup().await;
            let transactions = book.transactions().await.unwrap();
            assert_eq!(transactions.len(), 11);
        }

        #[test(tokio::test)]
        async fn test_prices() {
            let book = setup().await;
            let prices = book.prices().await.unwrap();
            assert_eq!(prices.len(), 5);
        }

        #[test(tokio::test)]
        async fn test_commodities() {
            let book = setup().await;
            let commodities = book.commodities().await.unwrap();
            assert_eq!(commodities.len(), 5);
        }

        #[test(tokio::test)]
        async fn test_currencies() {
            let book = setup().await;
            let currencies = book.currencies().await.unwrap();
            assert_eq!(currencies.len(), 4);
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            let book = setup().await;
            let commodity = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "d821d6776fde9f7c2d01b67876406fd3")
                .unwrap();
            let currency = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "5f586908098232e67edb1371408bfaa8")
                .unwrap();

            let rate = book.exchange(&commodity, &currency).await.unwrap();
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, rate, 1.5);
            #[cfg(feature = "decimal")]
            assert_eq!(rate, Decimal::new(15, 1));
        }
    }

    #[cfg(feature = "postgresql")]
    mod postgresql {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::PostgreSQLQuery;

        use super::*;

        static Q: OnceCell<Book<PostgreSQLQuery>> = OnceCell::const_new();
        async fn setup() -> &'static Book<PostgreSQLQuery> {
            Q.get_or_init(|| async {
                let uri = "postgresql://user:secret@localhost:5432/complex_sample.gnucash";
                let query = PostgreSQLQuery::new(uri)
                    .await
                    .unwrap_or_else(|e| panic!("{e} uri:{uri:?}"));
                Book::new(query).await.unwrap()
            })
            .await
        }

        #[test(tokio::test)]
        async fn test_new() {
            let uri = "postgresql://user:secret@localhost:5432/complex_sample.gnucash";
            let query = PostgreSQLQuery::new(uri).await.unwrap();
            Book::new(query).await.unwrap();
        }

        #[test(tokio::test)]
        async fn test_new_fail() {
            assert!(matches!(
                PostgreSQLQuery::new("postgresql://tests/sample/no.gnucash").await,
                Err(crate::Error::Sql(_))
            ));
        }

        #[test(tokio::test)]
        async fn test_accounts() {
            let book = setup().await;
            let accounts = book.accounts().await.unwrap();
            assert_eq!(accounts.len(), 21);
        }

        #[test(tokio::test)]
        async fn test_accounts_contains_name() {
            let book = setup().await;
            let accounts = book.accounts_contains_name_ignore_case("aS").await.unwrap();
            assert_eq!(accounts.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_account_contains_name() {
            let book = setup().await;
            let account = book
                .account_contains_name_ignore_case("NAS")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(account.name, "NASDAQ");
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let book = setup().await;
            let splits = book.splits().await.unwrap();
            assert_eq!(splits.len(), 25);
        }

        #[test(tokio::test)]
        async fn test_transactions() {
            let book = setup().await;
            let transactions = book.transactions().await.unwrap();
            assert_eq!(transactions.len(), 11);
        }

        #[test(tokio::test)]
        async fn test_prices() {
            let book = setup().await;
            let prices = book.prices().await.unwrap();
            assert_eq!(prices.len(), 5);
        }

        #[test(tokio::test)]
        async fn test_commodities() {
            let book = setup().await;
            let commodities = book.commodities().await.unwrap();
            assert_eq!(commodities.len(), 5);
        }

        #[test(tokio::test)]
        async fn test_currencies() {
            let book = setup().await;
            let currencies = book.currencies().await.unwrap();
            assert_eq!(currencies.len(), 4);
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            let book = setup().await;
            let commodity = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "d821d6776fde9f7c2d01b67876406fd3")
                .unwrap();
            let currency = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "5f586908098232e67edb1371408bfaa8")
                .unwrap();

            let rate = book.exchange(&commodity, &currency).await.unwrap();
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, rate, 1.5);
            #[cfg(feature = "decimal")]
            assert_eq!(rate, Decimal::new(15, 1));
        }
    }

    #[cfg(feature = "xml")]
    mod xml {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::XMLQuery;

        use super::*;

        static Q: OnceCell<Book<XMLQuery>> = OnceCell::const_new();
        async fn setup() -> &'static Book<XMLQuery> {
            Q.get_or_init(|| async {
                let path: &str = &format!(
                    "{}/tests/db/xml/complex_sample.gnucash",
                    env!("CARGO_MANIFEST_DIR")
                );

                tracing::info!("work_dir: {:?}", std::env::current_dir());
                let query = XMLQuery::new(path).unwrap();
                Book::new(query).await.unwrap()
            })
            .await
        }

        #[test(tokio::test)]
        async fn test_new() {
            let path: &str = &format!(
                "{}/tests/db/xml/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            );
            let query = XMLQuery::new(path).unwrap();
            Book::new(query).await.unwrap();
        }

        #[test(tokio::test)]
        async fn test_new_fail() {
            assert!(matches!(
                XMLQuery::new("tests/sample/no.gnucash"),
                Err(crate::Error::IO(_))
            ));
        }

        #[test(tokio::test)]
        async fn test_accounts() {
            let book = setup().await;
            let accounts = book.accounts().await.unwrap();
            // Missing a Template Root
            assert_eq!(accounts.len(), 20);
        }

        #[test(tokio::test)]
        async fn test_accounts_contains_name() {
            let book = setup().await;
            let accounts = book.accounts_contains_name_ignore_case("aS").await.unwrap();
            assert_eq!(accounts.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_account_contains_name() {
            let book = setup().await;
            let account = book
                .account_contains_name_ignore_case("NAS")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(account.name, "NASDAQ");
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let book = setup().await;
            let splits = book.splits().await.unwrap();
            assert_eq!(splits.len(), 25);
        }

        #[test(tokio::test)]
        async fn test_transactions() {
            let book = setup().await;
            let transactions = book.transactions().await.unwrap();
            assert_eq!(transactions.len(), 11);
        }

        #[test(tokio::test)]
        async fn test_prices() {
            let book = setup().await;
            let prices = book.prices().await.unwrap();
            assert_eq!(prices.len(), 5);
        }

        #[test(tokio::test)]
        async fn test_commodities() {
            let book = setup().await;
            let commodities = book.commodities().await.unwrap();
            // Extra template
            assert_eq!(commodities.len(), 6);
        }

        #[test(tokio::test)]
        async fn test_currencies() {
            let book = setup().await;
            let currencies = book.currencies().await.unwrap();
            assert_eq!(currencies.len(), 4);
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            let book = setup().await;
            let commodity = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "CURRENCY::ADF")
                .unwrap();
            let currency = book
                .commodities()
                .await
                .unwrap()
                .into_iter()
                .find(|x| x.guid == "CURRENCY::AED")
                .unwrap();

            let rate = book.exchange(&commodity, &currency).await.unwrap();
            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, rate, 1.5);
            #[cfg(feature = "decimal")]
            assert_eq!(rate, Decimal::new(15, 1));
        }
    }
}
