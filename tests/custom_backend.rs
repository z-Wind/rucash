//! A backend written outside the crate: everything needed to implement
//! `Query` must be reachable through the public API.

use chrono::NaiveDateTime;
use rucash::Book;
use rucash::query::row::{
    AccountRow, CommodityRow, PriceFingerprint, PriceRow, QuantitySumRow, SplitRow, TransactionRow,
};
use rucash::query::{
    AccountQ, CommodityQ, PriceQ, Query, SplitQ, TransactionQ, filter_name_contains_ignore_case,
};
use rucash::{Decimal, Error};
use std::num::NonZeroI64;

/// A tiny book held in memory: a root, a `Cash` account in EUR, three splits.
#[derive(Clone)]
struct Memory;

fn account(guid: &str, name: &str, parent: &str, commodity: &str) -> AccountRow {
    AccountRow {
        guid: guid.to_string(),
        name: name.to_string(),
        parent_guid: parent.to_string(),
        commodity_guid: commodity.to_string(),
        ..AccountRow::default()
    }
}

fn accounts() -> Vec<AccountRow> {
    vec![
        account("root", "Root Account", "", ""),
        account("cash", "Cash", "root", "eur"),
    ]
}

fn splits() -> Vec<SplitRow> {
    let split = |guid: &str, num: i64| SplitRow {
        guid: guid.to_string(),
        tx_guid: "tx".to_string(),
        account_guid: "cash".to_string(),
        memo: String::new(),
        action: String::new(),
        reconcile_state: Default::default(),
        reconcile_date: None,
        value_num: num,
        value_denom: NonZeroI64::new(100).unwrap(),
        quantity_num: num,
        quantity_denom: NonZeroI64::new(100).unwrap(),
        lot_guid: String::new(),
    };
    vec![split("s1", 1050), split("s2", -250), split("s3", 700)]
}

impl AccountQ for Memory {
    async fn all(&self) -> Result<Vec<AccountRow>, Error> {
        Ok(accounts())
    }
    async fn guid(&self, guid: &str) -> Result<Option<AccountRow>, Error> {
        Ok(accounts().into_iter().find(|a| a.guid == guid))
    }
    async fn commodity(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        Ok(accounts()
            .into_iter()
            .filter(|a| a.commodity_guid == guid)
            .collect())
    }
    async fn parent(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        Ok(accounts()
            .into_iter()
            .filter(|a| a.parent_guid == guid)
            .collect())
    }
    async fn name(&self, name: &str) -> Result<Vec<AccountRow>, Error> {
        Ok(accounts().into_iter().filter(|a| a.name == name).collect())
    }
    async fn contains_name_ignore_case(&self, name: &str) -> Result<Vec<AccountRow>, Error> {
        Ok(filter_name_contains_ignore_case(accounts(), name))
    }
}

impl CommodityQ for Memory {
    async fn all(&self) -> Result<Vec<CommodityRow>, Error> {
        Ok(vec![CommodityRow {
            guid: "eur".to_string(),
            namespace: "CURRENCY".to_string(),
            mnemonic: "EUR".to_string(),
            ..CommodityRow::default()
        }])
    }
    async fn guid(&self, guid: &str) -> Result<Option<CommodityRow>, Error> {
        Ok(CommodityQ::all(self)
            .await?
            .into_iter()
            .find(|c| c.guid == guid))
    }
    async fn namespace(&self, namespace: &str) -> Result<Vec<CommodityRow>, Error> {
        Ok(CommodityQ::all(self)
            .await?
            .into_iter()
            .filter(|c| c.namespace == namespace)
            .collect())
    }
}

impl PriceQ for Memory {
    async fn all(&self) -> Result<Vec<PriceRow>, Error> {
        Ok(Vec::new())
    }
    async fn guid(&self, _: &str) -> Result<Option<PriceRow>, Error> {
        Ok(None)
    }
    async fn commodity(&self, _: &str) -> Result<Vec<PriceRow>, Error> {
        Ok(Vec::new())
    }
    async fn currency(&self, _: &str) -> Result<Vec<PriceRow>, Error> {
        Ok(Vec::new())
    }
    async fn commodity_or_currency(&self, _: &str) -> Result<Vec<PriceRow>, Error> {
        Ok(Vec::new())
    }
    async fn latest(&self) -> Result<Vec<PriceRow>, Error> {
        Ok(Vec::new())
    }
    async fn fingerprint(&self) -> Result<PriceFingerprint, Error> {
        Ok(PriceFingerprint::of(&PriceQ::all(self).await?))
    }
}

impl SplitQ for Memory {
    async fn all(&self) -> Result<Vec<SplitRow>, Error> {
        Ok(splits())
    }
    async fn guid(&self, guid: &str) -> Result<Option<SplitRow>, Error> {
        Ok(splits().into_iter().find(|s| s.guid == guid))
    }
    async fn account(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        Ok(splits()
            .into_iter()
            .filter(|s| s.account_guid == guid)
            .collect())
    }
    async fn transaction(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        Ok(splits().into_iter().filter(|s| s.tx_guid == guid).collect())
    }
    async fn quantity_sums(&self, account_guid: &str) -> Result<Vec<QuantitySumRow>, Error> {
        let num = SplitQ::account(self, account_guid)
            .await?
            .iter()
            .map(|s| s.quantity_num)
            .sum();
        Ok(vec![QuantitySumRow {
            num,
            denom: NonZeroI64::new(100).unwrap(),
        }])
    }
}

impl TransactionQ for Memory {
    async fn all(&self) -> Result<Vec<TransactionRow>, Error> {
        Ok(Vec::new())
    }
    async fn guid(&self, _: &str) -> Result<Option<TransactionRow>, Error> {
        Ok(None)
    }
    async fn currency(&self, _: &str) -> Result<Vec<TransactionRow>, Error> {
        Ok(Vec::new())
    }
}

impl Query for Memory {}

#[tokio::test]
async fn a_book_can_be_served_by_a_backend_outside_the_crate() {
    let book = Book::new(Memory).await.unwrap();

    let cash = book
        .account_contains_name_ignore_case("cash")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cash.parent().await.unwrap().unwrap().name, "Root Account");
    assert_eq!(cash.splits().await.unwrap().len(), 3);
    assert_eq!(cash.balance(&book).await.unwrap(), Decimal::new(1500, 2));

    let eur = cash.commodity().await.unwrap();
    let root = book
        .account_contains_name_ignore_case("root")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        root.balance_in(&eur, &book).await.unwrap(),
        Decimal::new(1500, 2)
    );
    assert!(!book.exchange_graph_is_stale().await.unwrap());
}

#[test]
fn rows_can_be_built_and_read_from_outside() {
    let price = PriceRow {
        guid: "p".to_string(),
        commodity_guid: "a".to_string(),
        currency_guid: "b".to_string(),
        date: NaiveDateTime::default(),
        source: String::new(),
        r#type: String::new(),
        value_num: 3,
        value_denom: NonZeroI64::new(2).unwrap(),
    };
    assert_eq!(price.value(), Decimal::new(15, 1));
    assert_eq!(PriceFingerprint::of([&price]).count, 1);
}
