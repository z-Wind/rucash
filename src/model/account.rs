use std::collections::HashMap;
use std::sync::Arc;

use tokio::sync::OnceCell;
use tracing::instrument;

use super::{required, wrap_all};
use crate::error::Error;
use crate::exchange::Exchange;
use crate::model::{Commodity, Split};
use crate::query::row::{AccountRow, CommodityRow};
use crate::query::{AccountQ, CommodityQ, Query, SplitQ, fraction};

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
    pub(crate) fn from_row(row: AccountRow, query: Arc<Q>) -> Self {
        Self {
            query,

            guid: row.guid,
            name: row.name,
            r#type: row.account_type,
            commodity_guid: row.commodity_guid,
            commodity_scu: row.commodity_scu,
            non_std_scu: row.non_std_scu,
            parent_guid: row.parent_guid,
            code: row.code,
            description: row.description,
            hidden: row.hidden,
            placeholder: row.placeholder,
        }
    }

    #[instrument(skip(self), fields(account_guid = %self.guid, account_name = %self.name))]
    pub async fn splits(&self) -> Result<Vec<Split<Q>>, Error> {
        let items = SplitQ::account(&*self.query, &self.guid).await?;
        Ok(wrap_all(items, &self.query, Split::from_row))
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
        Ok(item.map(|a| Account::from_row(a, self.query.clone())))
    }

    #[instrument(skip(self), fields(account_guid = %self.guid))]
    pub async fn children(&self) -> Result<Vec<Account<Q>>, Error> {
        let items = AccountQ::parent(&*self.query, &self.guid).await?;
        Ok(wrap_all(items, &self.query, Account::from_row))
    }

    #[instrument(skip(self), fields(commodity_guid = %self.commodity_guid))]
    pub async fn commodity(&self) -> Result<Commodity<Q>, Error> {
        let guid = &self.commodity_guid;
        let item = required("Commodity", guid, CommodityQ::guid(&*self.query, guid)).await?;
        Ok(Commodity::from_row(item, self.query.clone()))
    }

    /// Balance of this account and all its descendants, in this account's commodity.
    ///
    /// An account without a commodity (the root account) has no natural
    /// currency, and `GnuCash` takes it from a per-user preference that is not
    /// stored in the book. Such an account yields
    /// [`Error::AccountWithoutCommodity`]; use [`Self::balance_in`] to pick the
    /// currency.
    #[instrument(skip(self), fields(account_guid = %self.guid, account_name = %self.name))]
    pub async fn balance(&self) -> Result<crate::Num, Error> {
        if self.commodity_guid.is_empty() {
            return Err(Error::AccountWithoutCommodity {
                guid: self.guid.clone(),
            });
        }
        self.balance_in(&self.commodity().await?).await
    }

    /// Balance of this account and all its descendants, converted into `target`.
    ///
    /// Each subaccount is converted into its parent's commodity on the way up,
    /// using the prices as they are now.
    #[instrument(skip(self, target), fields(account_guid = %self.guid, target = %target.mnemonic))]
    pub async fn balance_in(&self, target: &Commodity<Q>) -> Result<crate::Num, Error> {
        let query = &*self.query;
        let mut children: HashMap<String, Vec<AccountRow>> = HashMap::new();
        for account in AccountQ::all(query).await? {
            children
                .entry(account.parent_guid.clone())
                .or_default()
                .push(account);
        }
        let commodities: HashMap<String, CommodityRow> = CommodityQ::all(query)
            .await?
            .into_iter()
            .map(|c| (c.guid.clone(), c))
            .collect();

        let tree = Tree {
            query,
            children,
            commodities,
            exchange: OnceCell::new(),
        };
        let own = if self.commodity_guid.is_empty() {
            &target.guid
        } else {
            &self.commodity_guid
        };
        tree.balance(&self.guid, own, &target.guid).await
    }
}

/// The account tree and the data needed to total it up, loaded once per balance.
struct Tree<'a, Q: Query> {
    query: &'a Q,
    children: HashMap<String, Vec<AccountRow>>,
    commodities: HashMap<String, CommodityRow>,
    /// Built on first use: a tree in a single commodity never needs it.
    exchange: OnceCell<Exchange>,
}

impl<Q: Query> Tree<'_, Q> {
    /// Balance of the subtree at `guid`, whose commodity is `own`, in `target`
    /// (both commodity guids).
    async fn balance(&self, guid: &str, own: &str, target: &str) -> Result<crate::Num, Error> {
        let mut net: crate::Num = SplitQ::quantity_sums(self.query, guid)
            .await?
            .into_iter()
            .map(|s| fraction(s.num, s.denom))
            .sum();

        for child in self.children.get(guid).into_iter().flatten() {
            // An account without a commodity (e.g. a placeholder) counts in its parent's.
            let child_commodity = if child.commodity_guid.is_empty() {
                own
            } else {
                &child.commodity_guid
            };
            net += Box::pin(self.balance(&child.guid, child_commodity, own)).await?;
        }

        if own == target {
            return Ok(net);
        }
        let exchange = self
            .exchange
            .get_or_try_init(|| Exchange::new(self.query))
            .await?;
        let rate = exchange
            .rate_by_guid(own, target)
            .ok_or_else(|| Error::NoExchangeRate {
                from: self.mnemonic(own),
                to: self.mnemonic(target),
            })?;
        Ok(net * rate)
    }

    fn mnemonic(&self, guid: &str) -> String {
        self.commodities
            .get(guid)
            .map_or(guid, |c| &c.mnemonic)
            .to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Book;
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
        let a = Account::from_row(item.clone(), Arc::new(q));

        assert_eq!(a.guid, item.guid);
        assert_eq!(a.name, item.name);
        assert_eq!(a.r#type, item.account_type);
        assert_eq!(a.commodity_guid, item.commodity_guid);
        assert_eq!(a.commodity_scu, item.commodity_scu);
        assert_eq!(a.non_std_scu, item.non_std_scu);
        assert_eq!(a.parent_guid, item.parent_guid);
        assert_eq!(a.code, item.code);
        assert_eq!(a.description, item.description);
        assert_eq!(a.hidden, item.hidden);
        assert_eq!(a.placeholder, item.placeholder);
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
        let balance = asset.balance_in(&eur).await.unwrap();
        assert_num(balance, "24695.3");

        let current = named(&book, "Current").await;
        assert_num(current.balance().await.unwrap(), "4590");

        // The root has no commodity: `balance` refuses to pick a currency,
        // `balance_in` totals the whole book in the one given.
        let root = named(&book, "Root Account").await;
        assert!(matches!(
            root.balance().await,
            Err(Error::AccountWithoutCommodity { .. })
        ));

        let eur = asset.commodity().await.unwrap();
        let mut sum = None;
        for a in book.accounts().await.unwrap() {
            if a.parent_guid == root.guid {
                let b = a.balance_in(&eur).await.unwrap();
                sum = Some(sum.map_or(b, |s| s + b));
            }
        }
        let diff = root.balance_in(&eur).await.unwrap() - sum.unwrap();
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
