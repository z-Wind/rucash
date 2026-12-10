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
    #[instrument(skip(self, book), fields(account_guid = %self.guid, account_name = %self.name))]
    pub async fn balance(&self, book: &Book<Q>) -> Result<crate::Num, Error> {
        let commodity = self.commodity().await?;
        self.balance_in(&commodity, &commodity, book).await
    }

    /// Balance of this subtree converted into `target`; `own` is this account's commodity.
    async fn balance_in(
        &self,
        own: &Commodity<Q>,
        target: &Commodity<Q>,
        book: &Book<Q>,
    ) -> Result<crate::Num, Error> {
        let mut net: crate::Num = self.splits().await?.iter().map(|s| s.quantity).sum();

        for child in self.children().await? {
            let child_commodity = child.commodity().await?;
            net += Box::pin(child.balance_in(&child_commodity, own, book)).await?;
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
    #[cfg(not(feature = "decimal"))]
    use float_cmp::assert_approx_eq;
    #[cfg(feature = "decimal")]
    use rust_decimal::Decimal;

    use super::*;

    #[cfg(feature = "sqlite")]
    mod sqlite {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::SQLiteQuery;
        use crate::query::sqlite::account::Account as AccountBase;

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
            let item = AccountBase {
                guid: "guid".to_string(),
                name: "name".to_string(),
                account_type: "account_type".to_string(),
                commodity_guid: Some("commodity_guid".to_string()),
                commodity_scu: 100,
                non_std_scu: 0,
                parent_guid: Some("parent_guid".to_string()),
                code: Some("code".to_string()),
                description: Some("description".to_string()),
                hidden: Some(0),
                placeholder: Some(1),
            };

            let result = Account::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.name, "name");
            assert_eq!(result.r#type, "account_type");
            assert_eq!(result.commodity_guid, "commodity_guid");
            assert_eq!(result.commodity_scu, 100);
            assert_eq!(result.non_std_scu, false);
            assert_eq!(result.parent_guid, "parent_guid");
            assert_eq!(result.code, "code");
            assert_eq!(result.description, "description");
            assert_eq!(result.hidden, false);
            assert_eq!(result.placeholder, true);
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let splits = account.splits().await.unwrap();
            assert_eq!(splits.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_parent() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap().unwrap();
            assert_eq!(parent.name, "Current");
        }

        #[test(tokio::test)]
        async fn test_no_parent() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Root Account")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap();
            tracing::debug!(?parent);
            assert!(parent.is_none());
        }

        #[test(tokio::test)]
        async fn test_children() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();
            assert_eq!(children.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_children2() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();

            assert_eq!(children.len(), 3);
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Current"),
                "children does not contains Current"
            );
            assert!(
                children.iter().map(|x| &x.name).any(|name| name == "Fixed"),
                "children does not contains Fixed"
            );
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Broker"),
                "children does not contains Broker"
            );
        }

        #[test(tokio::test)]
        async fn test_commodity() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();
            assert_eq!(commodity.mnemonic, "EUR");
        }

        #[test(tokio::test)]
        async fn test_balance_in() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(
                f64,
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                24695.3
            );
            #[cfg(feature = "decimal")]
            assert_eq!(
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                Decimal::new(246_953, 1)
            );
        }

        #[test(tokio::test)]
        async fn test_balance() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, account.balance(&book).await.unwrap(), 4590.0);
            #[cfg(feature = "decimal")]
            assert_eq!(account.balance(&book).await.unwrap(), Decimal::new(4590, 0));
        }
    }

    #[cfg(feature = "mysql")]
    mod mysql {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::MySQLQuery;
        use crate::query::mysql::account::Account as AccountBase;

        use super::*;

        async fn setup() -> MySQLQuery {
            let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";
            MySQLQuery::new(uri).await.unwrap()
        }

        #[test(tokio::test)]
        async fn test_from_with_query() {
            let query = Arc::new(setup().await);
            let item = AccountBase {
                guid: "guid".to_string(),
                name: "name".to_string(),
                account_type: "account_type".to_string(),
                commodity_guid: Some("commodity_guid".to_string()),
                commodity_scu: 100,
                non_std_scu: 0,
                parent_guid: Some("parent_guid".to_string()),
                code: Some("code".to_string()),
                description: Some("description".to_string()),
                hidden: Some(0),
                placeholder: Some(1),
            };

            let result = Account::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.name, "name");
            assert_eq!(result.r#type, "account_type");
            assert_eq!(result.commodity_guid, "commodity_guid");
            assert_eq!(result.commodity_scu, 100);
            assert_eq!(result.non_std_scu, false);
            assert_eq!(result.parent_guid, "parent_guid");
            assert_eq!(result.code, "code");
            assert_eq!(result.description, "description");
            assert_eq!(result.hidden, false);
            assert_eq!(result.placeholder, true);
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let splits = account.splits().await.unwrap();
            assert_eq!(splits.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_parent() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap().unwrap();
            assert_eq!(parent.name, "Current");
        }

        #[test(tokio::test)]
        async fn test_no_parent() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Root Account")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap();
            tracing::debug!(?parent);
            assert!(parent.is_none());
        }

        #[test(tokio::test)]
        async fn test_children() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();
            assert_eq!(children.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_children2() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();

            assert_eq!(children.len(), 3);
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Current"),
                "children does not contains Current"
            );
            assert!(
                children.iter().map(|x| &x.name).any(|name| name == "Fixed"),
                "children does not contains Fixed"
            );
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Broker"),
                "children does not contains Broker"
            );
        }

        #[test(tokio::test)]
        async fn test_commodity() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();
            assert_eq!(commodity.mnemonic, "EUR");
        }

        #[test(tokio::test)]
        async fn test_balance_in() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(
                f64,
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                24695.3
            );
            #[cfg(feature = "decimal")]
            assert_eq!(
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                Decimal::new(246_953, 1)
            );
        }

        #[test(tokio::test)]
        async fn test_balance() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, account.balance(&book).await.unwrap(), 4590.0);
            #[cfg(feature = "decimal")]
            assert_eq!(account.balance(&book).await.unwrap(), Decimal::new(4590, 0));
        }
    }

    #[cfg(feature = "postgresql")]
    mod postgresql {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::PostgreSQLQuery;
        use crate::query::postgresql::account::Account as AccountBase;

        use super::*;

        async fn setup() -> PostgreSQLQuery {
            let uri = "postgresql://user:secret@localhost:5432/complex_sample.gnucash";
            PostgreSQLQuery::new(uri).await.unwrap()
        }

        #[test(tokio::test)]
        async fn test_from_with_query() {
            let query = Arc::new(setup().await);
            let item = AccountBase {
                guid: "guid".to_string(),
                name: "name".to_string(),
                account_type: "account_type".to_string(),
                commodity_guid: Some("commodity_guid".to_string()),
                commodity_scu: 100,
                non_std_scu: 0,
                parent_guid: Some("parent_guid".to_string()),
                code: Some("code".to_string()),
                description: Some("description".to_string()),
                hidden: Some(0),
                placeholder: Some(1),
            };

            let result = Account::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.name, "name");
            assert_eq!(result.r#type, "account_type");
            assert_eq!(result.commodity_guid, "commodity_guid");
            assert_eq!(result.commodity_scu, 100);
            assert_eq!(result.non_std_scu, false);
            assert_eq!(result.parent_guid, "parent_guid");
            assert_eq!(result.code, "code");
            assert_eq!(result.description, "description");
            assert_eq!(result.hidden, false);
            assert_eq!(result.placeholder, true);
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let splits = account.splits().await.unwrap();
            assert_eq!(splits.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_parent() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap().unwrap();
            assert_eq!(parent.name, "Current");
        }

        #[test(tokio::test)]
        async fn test_no_parent() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Root Account")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap();
            tracing::debug!(?parent);
            assert!(parent.is_none());
        }

        #[test(tokio::test)]
        async fn test_children() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();
            assert_eq!(children.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_children2() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();

            assert_eq!(children.len(), 3);
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Current"),
                "children does not contains Current"
            );
            assert!(
                children.iter().map(|x| &x.name).any(|name| name == "Fixed"),
                "children does not contains Fixed"
            );
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Broker"),
                "children does not contains Broker"
            );
        }

        #[test(tokio::test)]
        async fn test_commodity() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();
            assert_eq!(commodity.mnemonic, "EUR");
        }

        #[test(tokio::test)]
        async fn test_balance_in() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(
                f64,
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                24695.3
            );
            #[cfg(feature = "decimal")]
            assert_eq!(
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                Decimal::new(246_953, 1)
            );
        }

        #[test(tokio::test)]
        async fn test_balance() {
            let query = setup().await;
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, account.balance(&book).await.unwrap(), 4590.0);
            #[cfg(feature = "decimal")]
            assert_eq!(account.balance(&book).await.unwrap(), Decimal::new(4590, 0));
        }
    }

    #[cfg(feature = "xml")]
    mod xml {
        use pretty_assertions::assert_eq;
        use test_log::test;

        use crate::XMLQuery;
        use crate::query::xml::account::Account as AccountBase;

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
            let item = AccountBase {
                guid: "guid".to_string(),
                name: "name".to_string(),
                account_type: "account_type".to_string(),
                commodity_guid: Some("commodity_guid".to_string()),
                commodity_scu: 100,
                non_std_scu: 0,
                parent_guid: Some("parent_guid".to_string()),
                code: Some("code".to_string()),
                description: Some("description".to_string()),
                hidden: false,
                placeholder: true,
            };

            let result = Account::from_with_query(&item, query);

            assert_eq!(result.guid, "guid");
            assert_eq!(result.name, "name");
            assert_eq!(result.r#type, "account_type");
            assert_eq!(result.commodity_guid, "commodity_guid");
            assert_eq!(result.commodity_scu, 100);
            assert_eq!(result.non_std_scu, false);
            assert_eq!(result.parent_guid, "parent_guid");
            assert_eq!(result.code, "code");
            assert_eq!(result.description, "description");
            assert_eq!(result.hidden, false);
            assert_eq!(result.placeholder, true);
        }

        #[test(tokio::test)]
        async fn test_splits() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let splits = account.splits().await.unwrap();
            assert_eq!(splits.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_parent() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap().unwrap();
            assert_eq!(parent.name, "Current");
        }

        #[test(tokio::test)]
        async fn test_no_parent() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Root Account")
                .await
                .unwrap()
                .unwrap();
            let parent = account.parent().await.unwrap();
            tracing::debug!(?parent);
            assert!(parent.is_none());
        }

        #[test(tokio::test)]
        async fn test_children() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();
            assert_eq!(children.len(), 3);
        }

        #[test(tokio::test)]
        async fn test_children2() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let children = account.children().await.unwrap();

            assert_eq!(children.len(), 3);
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Current"),
                "children does not contains Current"
            );
            assert!(
                children.iter().map(|x| &x.name).any(|name| name == "Fixed"),
                "children does not contains Fixed"
            );
            assert!(
                children
                    .iter()
                    .map(|x| &x.name)
                    .any(|name| name == "Broker"),
                "children does not contains Broker"
            );
        }

        #[test(tokio::test)]
        async fn test_commodity() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Cash")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();
            assert_eq!(commodity.mnemonic, "EUR");
        }

        #[test(tokio::test)]
        async fn test_balance_in() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Asset")
                .await
                .unwrap()
                .unwrap();
            let commodity = account.commodity().await.unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(
                f64,
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                24695.3
            );
            #[cfg(feature = "decimal")]
            assert_eq!(
                account
                    .balance_in(&commodity, &commodity, &book)
                    .await
                    .unwrap(),
                Decimal::new(246_953, 1)
            );
        }

        #[test(tokio::test)]
        async fn test_balance() {
            let query = setup();
            let book = Book::new(query).await.unwrap();
            let account = book
                .account_contains_name_ignore_case("Current")
                .await
                .unwrap()
                .unwrap();

            #[cfg(not(feature = "decimal"))]
            assert_approx_eq!(f64, account.balance(&book).await.unwrap(), 4590.0);
            #[cfg(feature = "decimal")]
            assert_eq!(account.balance(&book).await.unwrap(), Decimal::new(4590, 0));
        }
    }
}
