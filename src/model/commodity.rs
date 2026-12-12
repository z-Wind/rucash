use std::sync::Arc;

use tracing::instrument;

use super::wrap_all;
use crate::book::Book;
use crate::error::Error;
use crate::model::{Account, Price, Transaction};
use crate::query::{AccountQ, CommodityT, PriceQ, Query, TransactionQ};

#[derive(Clone, Debug)]
pub struct Commodity<Q>
where
    Q: Query,
{
    query: Arc<Q>,

    pub guid: String,
    pub namespace: String,
    pub mnemonic: String,
    pub fullname: String,
    pub cusip: String,
    pub fraction: i64,
    pub quote_flag: bool,
    pub quote_source: String,
    pub quote_tz: String,
}

impl<Q> Commodity<Q>
where
    Q: Query,
{
    pub(crate) fn from_with_query<T: CommodityT>(item: &T, query: Arc<Q>) -> Self {
        Self {
            query,

            guid: item.guid().to_string(),
            namespace: item.namespace().to_string(),
            mnemonic: item.mnemonic().to_string(),
            fullname: item.fullname().to_string(),
            cusip: item.cusip().to_string(),
            fraction: item.fraction(),
            quote_flag: item.quote_flag(),
            quote_source: item.quote_source().to_string(),
            quote_tz: item.quote_tz().to_string(),
        }
    }

    #[instrument(skip(self), fields(commodity_guid = %self.guid, commodity_mnemonic = %self.mnemonic))]
    pub async fn accounts(&self) -> Result<Vec<Account<Q>>, Error> {
        let items = AccountQ::commodity(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Account::from_with_query))
    }

    #[instrument(skip(self), fields(commodity_guid = %self.guid, commodity_mnemonic = %self.mnemonic))]
    pub async fn transactions(&self) -> Result<Vec<Transaction<Q>>, Error> {
        let items = TransactionQ::currency(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Transaction::from_with_query))
    }

    #[instrument(skip(self), fields(commodity_guid = %self.guid))]
    pub async fn as_commodity_prices(&self) -> Result<Vec<Price<Q>>, Error> {
        let items = PriceQ::commodity(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Price::from_with_query))
    }

    #[instrument(skip(self), fields(commodity_guid = %self.guid))]
    pub async fn as_currency_prices(&self) -> Result<Vec<Price<Q>>, Error> {
        let items = PriceQ::currency(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Price::from_with_query))
    }

    #[instrument(skip(self), fields(commodity_guid = %self.guid))]
    pub async fn as_commodity_or_currency_prices(&self) -> Result<Vec<Price<Q>>, Error> {
        let items = PriceQ::commodity_or_currency(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Price::from_with_query))
    }

    /// How much `currency` one unit of this commodity sells for.
    #[instrument(skip(self, currency, book), fields(
        from_mnemonic = %self.mnemonic,
        to_mnemonic = %currency.mnemonic
    ))]
    pub async fn sell(&self, currency: &Self, book: &Book<Q>) -> Option<crate::Num> {
        book.exchange(self, currency).await
    }

    /// How much of this currency it costs to buy one unit of `commodity`.
    #[instrument(skip(self, commodity, book), fields(
        buying_mnemonic = %commodity.mnemonic,
        with_mnemonic = %self.mnemonic
    ))]
    pub async fn buy(&self, commodity: &Self, book: &Book<Q>) -> Option<crate::Num> {
        commodity.sell(self, book).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::CommodityQ;
    use crate::test_support::{Fixture, assert_num, backend_tests};

    async fn find<Q: Query>(book: &Book<Q>, guid: &str) -> Commodity<Q> {
        book.commodities()
            .await
            .unwrap()
            .into_iter()
            .find(|c| c.guid == guid)
            .unwrap()
    }

    async fn from_with_query<Q: Query>(q: Q, f: &Fixture) {
        let item = CommodityQ::guid(&q, f.eur).await.unwrap().unwrap();
        let c = Commodity::from_with_query(&item, Arc::new(q));

        assert_eq!(c.guid, item.guid());
        assert_eq!(c.namespace, item.namespace());
        assert_eq!(c.mnemonic, item.mnemonic());
        assert_eq!(c.fullname, item.fullname());
        assert_eq!(c.cusip, item.cusip());
        assert_eq!(c.fraction, item.fraction());
        assert_eq!(c.quote_flag, item.quote_flag());
        assert_eq!(c.quote_source, item.quote_source());
        assert_eq!(c.quote_tz, item.quote_tz());
    }

    async fn relations<Q: Query>(q: Q, f: &Fixture) {
        let book = Book::new(q).await.unwrap();
        let eur = find(&book, f.eur).await;

        assert_eq!(eur.accounts().await.unwrap().len(), 14);
        assert_eq!(eur.transactions().await.unwrap().len(), 11);
        assert_eq!(eur.as_commodity_prices().await.unwrap().len(), 1);
        assert_eq!(eur.as_currency_prices().await.unwrap().len(), 2);
        let prices = eur.as_commodity_or_currency_prices().await.unwrap();
        assert_eq!(prices.len(), 3);
    }

    async fn rates<Q: Query>(q: Q, f: &Fixture) {
        let book = Book::new(q).await.unwrap();
        let adf = find(&book, f.adf).await;
        let aed = find(&book, f.aed).await;
        let eur = find(&book, f.eur).await;
        let usd = find(&book, f.usd).await;

        // Direct quotes, in both directions of the API.
        assert_num(adf.sell(&aed, &book).await.unwrap(), "1.5");
        assert_num(aed.buy(&adf, &book).await.unwrap(), "1.5");
        assert_num(aed.sell(&eur, &book).await.unwrap(), "0.9");
        assert_num(eur.buy(&aed, &book).await.unwrap(), "0.9");

        // USD -> EUR -> AED: 7/5 * 10/9.
        let rate = usd.sell(&aed, &book).await.unwrap();
        #[cfg(not(feature = "decimal"))]
        float_cmp::assert_approx_eq!(f64, rate, 7.0 / 5.0 * 10.0 / 9.0);
        #[cfg(feature = "decimal")]
        {
            use rust_decimal::Decimal;
            let expected = Decimal::new(7, 0) / Decimal::new(5, 0)
                * (Decimal::new(10, 0) / Decimal::new(9, 0));
            assert_eq!(rate, expected);
        }
    }

    backend_tests!(from_with_query, relations, rates);
}
