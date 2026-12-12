use std::sync::Arc;

use tracing::instrument;

use super::{required, wrap_all};
use crate::Book;
use crate::error::Error;
use crate::model::{Commodity, Split};
use crate::query::{AccountQ, AccountT, CommodityQ, Query, SplitQ};

#[derive(Clone, Debug)]
pub struct Account<Q>
where
    Q: Query,
{
    query: Arc<Q>,

    pub guid: String,
    pub name: String,
    pub r#type: String,
    pub commodity_guid: String,
    pub commodity_scu: i64,
    pub non_std_scu: bool,
    pub parent_guid: String,
    pub code: String,
    pub description: String,
    pub hidden: bool,
    pub placeholder: bool,
}

impl<Q> Account<Q>
where
    Q: Query,
{
    pub(crate) fn from_with_query<T: AccountT>(item: &T, query: Arc<Q>) -> Self {
        Self {
            query,

            guid: item.guid().to_string(),
            name: item.name().to_string(),
            r#type: item.account_type().to_string(),
            commodity_guid: item.commodity_guid().to_string(),
            commodity_scu: item.commodity_scu(),
            non_std_scu: item.non_std_scu(),
            parent_guid: item.parent_guid().to_string(),
            code: item.code().to_string(),
            description: item.description().to_string(),
            hidden: item.hidden(),
            placeholder: item.placeholder(),
        }
    }

    #[instrument(skip(self), fields(account_guid = %self.guid, account_name = %self.name))]
    pub async fn splits(&self) -> Result<Vec<Split<Q>>, Error> {
        let items = SplitQ::account(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Split::from_with_query))
    }

    /// The parent account, or `None` for a top-level account (or a dangling parent).
    #[instrument(skip(self), fields(account_guid = %self.guid, parent_guid = %self.parent_guid))]
    pub async fn parent(&self) -> Result<Option<Account<Q>>, Error> {
        if self.parent_guid.is_empty() {
            return Ok(None);
        }
        let item = AccountQ::guid(&*self.query, &self.parent_guid).await?;
        if item.is_none() {
            tracing::warn!("parent account not found");
        }
        Ok(item.map(|a| Account::from_with_query(&a, self.query.clone())))
    }

    #[instrument(skip(self), fields(account_guid = %self.guid))]
    pub async fn children(&self) -> Result<Vec<Account<Q>>, Error> {
        let items = AccountQ::parent(&*self.query, &self.guid).await?;
        Ok(wrap_all(&items, &self.query, Account::from_with_query))
    }

    #[instrument(skip(self), fields(commodity_guid = %self.commodity_guid))]
    pub async fn commodity(&self) -> Result<Commodity<Q>, Error> {
        let guid = &self.commodity_guid;
        let item = required("Commodity", guid, CommodityQ::guid(&*self.query, guid)).await?;
        Ok(Commodity::from_with_query(&item, self.query.clone()))
    }

    /// Balance of this account and all its descendants, in this account's commodity.
    ///
    /// An account without a commodity (the root account) has no natural
    /// currency, and `GnuCash` takes it from a per-user preference that is not
    /// stored in the book. Such an account yields
    /// [`Error::AccountWithoutCommodity`]; use [`Self::balance_in`] to pick the
    /// currency.
    #[instrument(skip(self, book), fields(account_guid = %self.guid, account_name = %self.name))]
    pub async fn balance(&self, book: &Book<Q>) -> Result<crate::Num, Error> {
        if self.commodity_guid.is_empty() {
            return Err(Error::AccountWithoutCommodity {
                guid: self.guid.clone(),
            });
        }
        let commodity = self.commodity().await?;
        self.balance_in(&commodity, book).await
    }

    /// Balance of this account and all its descendants, converted into `target`.
    #[instrument(skip(self, book, target), fields(account_guid = %self.guid, target = %target.mnemonic))]
    pub async fn balance_in(
        &self,
        target: &Commodity<Q>,
        book: &Book<Q>,
    ) -> Result<crate::Num, Error> {
        let own = self.commodity_or(target).await?;
        self.subtree_balance(&own, target, book).await
    }

    /// This account's commodity, or `fallback` for an account that has none.
    async fn commodity_or(&self, fallback: &Commodity<Q>) -> Result<Commodity<Q>, Error> {
        if self.commodity_guid.is_empty() {
            Ok(fallback.clone())
        } else {
            self.commodity().await
        }
    }

    /// Balance of this subtree converted into `target`; `own` is this account's commodity.
    async fn subtree_balance(
        &self,
        own: &Commodity<Q>,
        target: &Commodity<Q>,
        book: &Book<Q>,
    ) -> Result<crate::Num, Error> {
        let mut net: crate::Num = self.splits().await?.iter().map(|s| s.quantity).sum();

        for child in self.children().await? {
            let child_commodity = child.commodity_or(own).await?;
            net += Box::pin(child.subtree_balance(&child_commodity, own, book)).await?;
        }

        if own.guid == target.guid {
            return Ok(net);
        }
        let rate = own
            .sell(target, book)
            .await
            .ok_or_else(|| Error::NoExchangeRate {
                from: own.mnemonic.clone(),
                to: target.mnemonic.clone(),
            })?;
        Ok(net * rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::AccountQ;
    use crate::test_support::{ASSET, Fixture, assert_num, backend_tests};

    async fn named<Q: Query>(book: &Book<Q>, name: &str) -> Account<Q> {
        book.account_contains_name_ignore_case(name)
            .await
            .unwrap()
            .unwrap()
    }

    fn names<Q: Query>(accounts: &[Account<Q>]) -> Vec<&str> {
        let mut names: Vec<_> = accounts.iter().map(|a| a.name.as_str()).collect();
        names.sort_unstable();
        names
    }

    async fn from_with_query<Q: Query>(q: Q, _: &Fixture) {
        let item = AccountQ::guid(&q, ASSET).await.unwrap().unwrap();
        let a = Account::from_with_query(&item, Arc::new(q));

        assert_eq!(a.guid, item.guid());
        assert_eq!(a.name, item.name());
        assert_eq!(a.r#type, item.account_type());
        assert_eq!(a.commodity_guid, item.commodity_guid());
        assert_eq!(a.commodity_scu, item.commodity_scu());
        assert_eq!(a.non_std_scu, item.non_std_scu());
        assert_eq!(a.parent_guid, item.parent_guid());
        assert_eq!(a.code, item.code());
        assert_eq!(a.description, item.description());
        assert_eq!(a.hidden, item.hidden());
        assert_eq!(a.placeholder, item.placeholder());
    }

    async fn relations<Q: Query>(q: Q, _: &Fixture) {
        let book = Book::new(q).await.unwrap();

        let cash = named(&book, "Cash").await;
        assert_eq!(cash.splits().await.unwrap().len(), 3);
        assert_eq!(cash.parent().await.unwrap().unwrap().name, "Current");
        assert_eq!(cash.commodity().await.unwrap().mnemonic, "EUR");

        let root = named(&book, "Root Account").await;
        assert!(root.parent().await.unwrap().is_none());

        let current = named(&book, "Current").await;
        let children = current.children().await.unwrap();
        assert_eq!(children.len(), 3);

        let asset = named(&book, "Asset").await;
        let children = asset.children().await.unwrap();
        assert_eq!(names(&children), ["Broker", "Current", "Fixed"]);
    }

    async fn balance<Q: Query>(q: Q, _: &Fixture) {
        let book = Book::new(q).await.unwrap();

        let asset = named(&book, "Asset").await;
        let eur = asset.commodity().await.unwrap();
        let balance = asset.balance_in(&eur, &book).await.unwrap();
        assert_num(balance, "24695.3");

        let current = named(&book, "Current").await;
        assert_num(current.balance(&book).await.unwrap(), "4590");

        // The root has no commodity: `balance` refuses to pick a currency,
        // `balance_in` totals the whole book in the one given.
        let root = named(&book, "Root Account").await;
        assert!(matches!(
            root.balance(&book).await,
            Err(Error::AccountWithoutCommodity { .. })
        ));

        let eur = asset.commodity().await.unwrap();
        let mut sum = None;
        for a in book.accounts().await.unwrap() {
            if a.parent_guid == root.guid {
                let b = a.balance_in(&eur, &book).await.unwrap();
                sum = Some(sum.map_or(b, |s| s + b));
            }
        }
        let diff = root.balance_in(&eur, &book).await.unwrap() - sum.unwrap();
        // Converting through different rates leaves rounding noise.
        #[cfg(not(feature = "decimal"))]
        let tolerance = 1e-6;
        #[cfg(feature = "decimal")]
        let tolerance = crate::Num::new(1, 6);
        assert!(
            diff.abs() < tolerance,
            "root differs from its children by {diff}"
        );
    }

    backend_tests!(from_with_query, relations, balance);
}
