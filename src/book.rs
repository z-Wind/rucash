use rust_decimal::Decimal;
use std::sync::Arc;
use tokio::sync::RwLock;
use tracing::instrument;

use crate::error::Error;
use crate::exchange::Exchange;
use crate::model::{Account, Commodity, Price, Split, Transaction, wrap_all};
use crate::query::row::PriceFingerprint;
use crate::query::{AccountQ, CommodityQ, PriceQ, Query, SplitQ, TransactionQ};

#[derive(Debug, Clone)]
pub struct Book<Q>
where
    Q: Query,
{
    pub(crate) query: Arc<Q>,
    /// Exchange rates as of the last [`Self::update_exchange_graph`].
    pub(crate) exchange_graph: Arc<RwLock<Rates>>,
}

/// The exchange graph together with the state of the price table it was built from.
#[derive(Debug)]
pub(crate) struct Rates {
    pub(crate) exchange: Exchange,
    fingerprint: PriceFingerprint,
}

impl Rates {
    async fn load<Q: Query>(query: &Q) -> Result<Self, Error> {
        // Taken first: a price that changes while the graph is being built
        // then makes the book look stale, never the other way round.
        let fingerprint = PriceQ::fingerprint(query).await?;
        let exchange = Exchange::new(query)
            .await
            .inspect_err(|e| tracing::error!("failed to build exchange graph: {e}"))?;
        Ok(Self {
            exchange,
            fingerprint,
        })
    }
}

impl<Q> Book<Q>
where
    Q: Query,
{
    #[instrument(skip(query))]
    pub async fn new(query: Q) -> Result<Self, Error> {
        let query = Arc::new(query);
        let rates = Rates::load(&*query).await?;
        Ok(Self {
            query,
            exchange_graph: Arc::new(RwLock::new(rates)),
        })
    }

    #[instrument(skip(self))]
    pub async fn accounts(&self) -> Result<Vec<Account<Q>>, Error> {
        let items = AccountQ::all(&*self.query).await?;
        Ok(wrap_all(items, &self.query, Account::from_row))
    }

    #[instrument(skip(self))]
    pub async fn accounts_contains_name_ignore_case(
        &self,
        name: &str,
    ) -> Result<Vec<Account<Q>>, Error> {
        let items = AccountQ::contains_name_ignore_case(&*self.query, name).await?;
        Ok(wrap_all(items, &self.query, Account::from_row))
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
        let items = SplitQ::all(&*self.query).await?;
        Ok(wrap_all(items, &self.query, Split::from_row))
    }

    #[instrument(skip(self))]
    pub async fn transactions(&self) -> Result<Vec<Transaction<Q>>, Error> {
        let items = TransactionQ::all(&*self.query).await?;
        Ok(wrap_all(items, &self.query, Transaction::from_row))
    }

    #[instrument(skip(self))]
    pub async fn prices(&self) -> Result<Vec<Price<Q>>, Error> {
        let items = PriceQ::all(&*self.query).await?;
        Ok(wrap_all(items, &self.query, Price::from_row))
    }

    #[instrument(skip(self))]
    pub async fn commodities(&self) -> Result<Vec<Commodity<Q>>, Error> {
        let items = CommodityQ::all(&*self.query).await?;
        Ok(wrap_all(items, &self.query, Commodity::from_row))
    }

    #[instrument(skip(self))]
    pub async fn currencies(&self) -> Result<Vec<Commodity<Q>>, Error> {
        let items = CommodityQ::namespace(&*self.query, "CURRENCY").await?;
        Ok(wrap_all(items, &self.query, Commodity::from_row))
    }

    /// Exchange rate from `commodity` to `currency`: `1 commodity = rate currency`.
    ///
    /// Rates come from the prices as they were when the book was opened or
    /// last refreshed with [`Self::update_exchange_graph`]; prices added since
    /// are not seen until you refresh. `None` if no conversion path exists or
    /// the rate overflows.
    #[instrument(skip(self, commodity, currency), fields(
        commodity_mnemonic = %commodity.mnemonic,
        currency_mnemonic = %currency.mnemonic
    ))]
    pub async fn exchange(
        &self,
        commodity: &Commodity<Q>,
        currency: &Commodity<Q>,
    ) -> Option<Decimal> {
        let rate = self
            .exchange_graph
            .read()
            .await
            .exchange
            .rate(&commodity.guid, &currency.guid);
        if rate.is_none() {
            tracing::warn!("no exchange rate path found");
        }
        rate
    }

    /// Re-reads the prices, so that later conversions use their current values.
    #[instrument(skip(self))]
    pub async fn update_exchange_graph(&self) -> Result<(), Error> {
        let rates = Rates::load(&*self.query).await?;
        *self.exchange_graph.write().await = rates;
        tracing::info!("exchange graph updated");
        Ok(())
    }

    /// Whether the prices changed since the exchange rates were last loaded, in
    /// which case [`Self::update_exchange_graph`] brings them up to date.
    ///
    /// This costs one aggregate query over the price table, far less than
    /// rebuilding the graph. It compares a summary of the table (the number of
    /// prices, the newest date and a checksum of the values), so adding,
    /// removing or editing a price is detected, apart from changes that cancel
    /// each other out exactly.
    #[instrument(skip(self))]
    pub async fn exchange_graph_is_stale(&self) -> Result<bool, Error> {
        let current = PriceQ::fingerprint(&*self.query).await?;
        Ok(current != self.exchange_graph.read().await.fingerprint)
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::{Fixture, assert_num, backend_tests};

    use super::*;

    async fn book<Q: Query>(query: Q) -> Book<Q> {
        Book::new(query).await.unwrap()
    }

    async fn find_commodity<Q: Query>(book: &Book<Q>, guid: &str) -> Commodity<Q> {
        book.commodities()
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.guid == guid)
            .unwrap()
    }

    async fn lists<Q: Query>(q: Q, f: &Fixture) {
        let book = book(q).await;
        assert_eq!(book.accounts().await.unwrap().len(), f.accounts);
        let found = book.accounts_contains_name_ignore_case("aS").await.unwrap();
        assert_eq!(found.len(), 3);
        assert_eq!(book.splits().await.unwrap().len(), 25);
        assert_eq!(book.transactions().await.unwrap().len(), 11);
        assert_eq!(book.prices().await.unwrap().len(), 5);
        assert_eq!(book.commodities().await.unwrap().len(), f.commodities);
        assert_eq!(book.currencies().await.unwrap().len(), 4);
    }

    async fn account_contains_name<Q: Query>(q: Q, _: &Fixture) {
        let book = book(q).await;
        let nasdaq = book.account_contains_name_ignore_case("NAS").await.unwrap();
        assert_eq!(nasdaq.unwrap().name, "NASDAQ");

        let none = book.account_contains_name_ignore_case("no such account");
        assert!(none.await.unwrap().is_none());

        let many = book.account_contains_name_ignore_case("aS").await;
        assert!(matches!(many, Err(Error::NameMultipleFound { .. })));
    }

    async fn exchange<Q: Query>(q: Q, f: &Fixture) {
        let book = book(q).await;
        let adf = find_commodity(&book, f.adf).await;
        let aed = find_commodity(&book, f.aed).await;
        assert_num(book.exchange(&adf, &aed).await.unwrap(), "1.5");

        book.update_exchange_graph().await.unwrap();
        assert_num(book.exchange(&adf, &aed).await.unwrap(), "1.5");
    }

    async fn a_book_is_not_stale_until_prices_change<Q: Query>(q: Q, _: &Fixture) {
        let book = book(q).await;
        assert!(!book.exchange_graph_is_stale().await.unwrap());

        // Refreshing an unchanged book keeps it fresh.
        book.update_exchange_graph().await.unwrap();
        assert!(!book.exchange_graph_is_stale().await.unwrap());
    }

    backend_tests!(
        lists,
        account_contains_name,
        exchange,
        a_book_is_not_stale_until_prices_change
    );

    /// Opening a missing book fails with the backend's own error.
    mod open_missing {
        #[cfg(any(
            feature = "sqlite",
            feature = "mysql",
            feature = "postgresql",
            feature = "xml"
        ))]
        use crate::Error;
        #[cfg(feature = "mysql")]
        use crate::MySQLQuery;
        #[cfg(feature = "postgresql")]
        use crate::PostgreSQLQuery;
        #[cfg(feature = "sqlite")]
        use crate::SQLiteQuery;
        #[cfg(feature = "xml")]
        use crate::XMLQuery;

        #[cfg(feature = "sqlite")]
        #[test]
        fn sqlite() {
            let res = SQLiteQuery::new("tests/sample/no.gnucash");
            assert!(matches!(res, Err(Error::R2d2(_))), "{res:?}");
        }

        #[cfg(feature = "mysql")]
        #[tokio::test]
        async fn mysql() {
            let res = MySQLQuery::new("mysql://tests/sample/no.gnucash").await;
            assert!(matches!(res, Err(Error::Sql(_))));
        }

        #[cfg(feature = "postgresql")]
        #[tokio::test]
        async fn postgresql() {
            let res = PostgreSQLQuery::new("postgresql://tests/sample/no.gnucash").await;
            assert!(matches!(res, Err(Error::Sql(_))));
        }

        #[cfg(feature = "xml")]
        #[test]
        fn xml() {
            let res = XMLQuery::new("tests/sample/no.gnucash");
            assert!(matches!(res, Err(Error::IO(_))));
        }
    }
}
