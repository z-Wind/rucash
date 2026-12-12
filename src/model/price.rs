use chrono::NaiveDateTime;
use std::sync::Arc;
use tracing::instrument;

use super::required;
use crate::error::Error;
use crate::model::Commodity;
use crate::query::{CommodityQ, PriceT, Query};

#[derive(Clone, Debug)]
pub struct Price<Q>
where
    Q: Query,
{
    query: Arc<Q>,

    pub guid: String,
    pub commodity_guid: String,
    pub currency_guid: String,
    pub datetime: NaiveDateTime,
    pub source: String,
    pub r#type: String,
    pub value: crate::Num,
}

impl<Q> Price<Q>
where
    Q: Query,
{
    pub(crate) fn from_with_query<T: PriceT>(item: &T, query: Arc<Q>) -> Self {
        Self {
            query,

            guid: item.guid().to_string(),
            commodity_guid: item.commodity_guid().to_string(),
            currency_guid: item.currency_guid().to_string(),
            datetime: item.datetime(),
            source: item.source().to_string(),
            r#type: item.r#type().to_string(),
            value: item.value(),
        }
    }

    #[instrument(skip(self), fields(price_guid = %self.guid, commodity_guid = %self.commodity_guid))]
    pub async fn commodity(&self) -> Result<Commodity<Q>, Error> {
        let guid = &self.commodity_guid;
        let item = required("Commodity", guid, CommodityQ::guid(&*self.query, guid)).await?;
        Ok(Commodity::from_with_query(&item, self.query.clone()))
    }

    #[instrument(skip(self), fields(price_guid = %self.guid, currency_guid = %self.currency_guid))]
    pub async fn currency(&self) -> Result<Commodity<Q>, Error> {
        let guid = &self.currency_guid;
        let item = required("Commodity", guid, CommodityQ::guid(&*self.query, guid)).await?;
        Ok(Commodity::from_with_query(&item, self.query.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Book;
    use crate::query::PriceQ;
    use crate::test_support::{Fixture, PRICE, assert_num, backend_tests};

    async fn from_with_query<Q: Query>(q: Q, _: &Fixture) {
        let item = PriceQ::guid(&q, PRICE).await.unwrap().unwrap();
        let p = Price::from_with_query(&item, Arc::new(q));

        assert_eq!(p.guid, item.guid());
        assert_eq!(p.commodity_guid, item.commodity_guid());
        assert_eq!(p.currency_guid, item.currency_guid());
        assert_eq!(p.datetime, item.datetime());
        assert_eq!(p.source, item.source());
        assert_eq!(p.r#type, item.r#type());
        assert_num(p.value, "1.5");
    }

    async fn relations<Q: Query>(q: Q, f: &Fixture) {
        let book = Book::new(q).await.unwrap();
        let prices = book.prices().await.unwrap();
        let price = prices.iter().find(|p| p.guid == PRICE).unwrap();

        assert_eq!(price.commodity().await.unwrap().guid, f.adf);
        assert_eq!(price.currency().await.unwrap().guid, f.aed);
    }

    backend_tests!(from_with_query, relations);
}
