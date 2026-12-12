use chrono::NaiveDateTime;
use std::sync::Arc;
use tracing::instrument;

use super::{required, wrap_all};
use crate::error::Error;
use crate::model::{Commodity, Split};
use crate::query::{CommodityQ, Query, SplitQ, TransactionT};

#[derive(Clone, Debug)]
pub struct Transaction<Q>
where
    Q: Query,
{
    query: Arc<Q>,

    pub guid: String,
    pub currency_guid: String,
    pub num: String,
    pub post_datetime: NaiveDateTime,
    pub enter_datetime: NaiveDateTime,
    pub description: String,
}

impl<Q> Transaction<Q>
where
    Q: Query,
{
    pub(crate) fn from_with_query<T: TransactionT>(item: &T, query: Arc<Q>) -> Self {
        Self {
            query,

            guid: item.guid().to_string(),
            currency_guid: item.currency_guid().to_string(),
            num: item.num().to_string(),
            post_datetime: item.post_datetime(),
            enter_datetime: item.enter_datetime(),
            description: item.description().to_string(),
        }
    }

    #[instrument(skip(self), fields(transaction_guid = %self.guid, currency_guid = %self.currency_guid))]
    pub async fn currency(&self) -> Result<Commodity<Q>, Error> {
        let guid = &self.currency_guid;
        let item = required("Commodity", guid, CommodityQ::guid(&*self.query, guid)).await?;
        Ok(Commodity::from_with_query(&item, self.query.clone()))
    }

    #[instrument(skip(self), fields(transaction_guid = %self.guid))]
    pub async fn splits(&self) -> Result<Vec<Split<Q>>, Error> {
        let items = SplitQ::transaction(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Split::from_with_query))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Book;
    use crate::query::TransactionQ;
    use crate::test_support::{Fixture, TRANSACTION, backend_tests};

    async fn from_with_query<Q: Query>(q: Q, _: &Fixture) {
        let item = TransactionQ::guid(&q, TRANSACTION).await.unwrap().unwrap();
        let t = Transaction::from_with_query(&item, Arc::new(q));

        assert_eq!(t.guid, item.guid());
        assert_eq!(t.currency_guid, item.currency_guid());
        assert_eq!(t.num, item.num());
        assert_eq!(t.post_datetime, item.post_datetime());
        assert_eq!(t.enter_datetime, item.enter_datetime());
        assert_eq!(t.description, item.description());
    }

    async fn relations<Q: Query>(q: Q, f: &Fixture) {
        let book = Book::new(q).await.unwrap();
        let transactions = book.transactions().await.unwrap();
        let transaction = transactions.iter().find(|t| t.guid == TRANSACTION).unwrap();

        assert_eq!(transaction.currency().await.unwrap().guid, f.eur);
        assert_eq!(transaction.splits().await.unwrap().len(), 2);
    }

    backend_tests!(from_with_query, relations);
}
