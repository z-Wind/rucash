#[cfg(feature = "mysql")]
pub(crate) mod mysql;
#[cfg(feature = "postgresql")]
pub(crate) mod postgresql;
#[cfg(feature = "sqlite")]
pub(crate) mod sqlite;
#[cfg(feature = "xml")]
pub(crate) mod xml;

use chrono::NaiveDateTime;

use crate::error::Error;

/// Converts a `GnuCash` fraction (`num / denom`) to [`crate::Num`].
#[cfg(not(feature = "decimal"))]
#[allow(clippy::cast_precision_loss)]
pub(crate) fn fraction(num: i64, denom: std::num::NonZeroI64) -> crate::Num {
    num as f64 / denom.get() as f64
}

/// Converts a `GnuCash` fraction (`num / denom`) to [`crate::Num`].
#[cfg(feature = "decimal")]
pub(crate) fn fraction(num: i64, denom: std::num::NonZeroI64) -> crate::Num {
    rust_decimal::Decimal::new(num, 0) / rust_decimal::Decimal::new(denom.get(), 0)
}

pub trait Query:
    Clone + Sync + Send + AccountQ + CommodityQ + PriceQ + SplitQ + TransactionQ
{
    fn accounts(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<<Self as AccountQ>::Item>, Error>> + Send
    {
        async { AccountQ::all(self).await }
    }
    fn accounts_contains_name_ignore_case(
        &self,
        name: &str,
    ) -> impl std::future::Future<Output = Result<Vec<<Self as AccountQ>::Item>, Error>> + Send
    {
        async { AccountQ::contains_name_ignore_case(self, name).await }
    }
    fn splits(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<<Self as SplitQ>::Item>, Error>> + Send {
        async { SplitQ::all(self).await }
    }
    fn transactions(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<<Self as TransactionQ>::Item>, Error>> + Send
    {
        async { TransactionQ::all(self).await }
    }
    fn prices(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<<Self as PriceQ>::Item>, Error>> + Send {
        async { PriceQ::all(self).await }
    }
    fn currencies(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<<Self as CommodityQ>::Item>, Error>> + Send
    {
        async { CommodityQ::namespace(self, "CURRENCY").await }
    }
    fn commodities(
        &self,
    ) -> impl std::future::Future<Output = Result<Vec<<Self as CommodityQ>::Item>, Error>> + Send
    {
        async { CommodityQ::all(self).await }
    }
}

/// Keeps the accounts whose name contains `needle`, ignoring case (Unicode-aware).
///
/// Every backend's `contains_name_ignore_case` goes through this, so they all
/// agree on what matches; SQL `LIKE` would treat `%`/`_` in the input as
/// wildcards and, in `SQLite`, only folds ASCII case.
pub(crate) fn filter_name_contains_ignore_case<T: AccountT>(
    accounts: Vec<T>,
    needle: &str,
) -> Vec<T> {
    let needle = needle.to_lowercase();
    accounts
        .into_iter()
        .filter(|a| a.name().to_lowercase().contains(&needle))
        .collect()
}

pub trait AccountQ {
    type Item: AccountT;

    fn all(&self) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn guid(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Option<Self::Item>, Error>> + Send;
    fn commodity(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn parent(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn name(
        &self,
        name: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn contains_name_ignore_case(
        &self,
        name: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
}

pub trait CommodityQ {
    type Item: CommodityT;

    fn all(&self) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn guid(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Option<Self::Item>, Error>> + Send;
    fn namespace(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
}

pub trait PriceQ {
    type Item: PriceT;

    fn all(&self) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn guid(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Option<Self::Item>, Error>> + Send;
    fn commodity(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn currency(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn commodity_or_currency(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
}

pub trait SplitQ {
    type Item: SplitT;

    fn all(&self) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn guid(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Option<Self::Item>, Error>> + Send;
    fn account(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn transaction(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
}

pub trait TransactionQ {
    type Item: TransactionT;

    fn all(&self) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
    fn guid(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Option<Self::Item>, Error>> + Send;
    fn currency(
        &self,
        guid: &str,
    ) -> impl std::future::Future<Output = Result<Vec<Self::Item>, Error>> + Send;
}

pub trait AccountT {
    fn guid(&self) -> &str;
    fn name(&self) -> &str;
    fn account_type(&self) -> &str;
    fn commodity_guid(&self) -> &str;
    fn commodity_scu(&self) -> i64;
    fn non_std_scu(&self) -> bool;
    fn parent_guid(&self) -> &str;
    fn code(&self) -> &str;
    fn description(&self) -> &str;
    fn hidden(&self) -> bool;
    fn placeholder(&self) -> bool;
}
pub trait CommodityT {
    fn guid(&self) -> &str;
    fn namespace(&self) -> &str;
    fn mnemonic(&self) -> &str;
    fn fullname(&self) -> &str;
    fn cusip(&self) -> &str;
    fn fraction(&self) -> i64;
    fn quote_flag(&self) -> bool;
    fn quote_source(&self) -> &str;
    fn quote_tz(&self) -> &str;
}
pub trait PriceT {
    fn guid(&self) -> &str;
    fn commodity_guid(&self) -> &str;
    fn currency_guid(&self) -> &str;
    fn datetime(&self) -> NaiveDateTime;
    fn source(&self) -> &str;
    fn r#type(&self) -> &str;
    fn value(&self) -> crate::Num;
}
pub trait SplitT {
    fn guid(&self) -> &str;
    fn tx_guid(&self) -> &str;
    fn account_guid(&self) -> &str;
    fn memo(&self) -> &str;
    fn action(&self) -> &str;
    fn reconcile_state(&self) -> crate::model::ReconcileState;
    fn reconcile_datetime(&self) -> Option<NaiveDateTime>;
    fn lot_guid(&self) -> &str;
    fn value(&self) -> crate::Num;
    fn quantity(&self) -> crate::Num;
}
pub trait TransactionT {
    fn guid(&self) -> &str;
    fn currency_guid(&self) -> &str;
    fn num(&self) -> &str;
    fn post_datetime(&self) -> NaiveDateTime;
    fn enter_datetime(&self) -> NaiveDateTime;
    fn description(&self) -> &str;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{
        ASSET, CASH, CURRENT, Fixture, PRICE, ROOT, SPLIT, TRANSACTION, assert_num, backend_tests,
        datetime,
    };

    mod name_filter {
        use super::*;

        struct Named(&'static str);

        #[allow(clippy::unnecessary_literal_bound)]
        impl AccountT for Named {
            fn guid(&self) -> &str {
                ""
            }
            fn name(&self) -> &str {
                self.0
            }
            fn account_type(&self) -> &str {
                ""
            }
            fn commodity_guid(&self) -> &str {
                ""
            }
            fn commodity_scu(&self) -> i64 {
                0
            }
            fn non_std_scu(&self) -> bool {
                false
            }
            fn parent_guid(&self) -> &str {
                ""
            }
            fn code(&self) -> &str {
                ""
            }
            fn description(&self) -> &str {
                ""
            }
            fn hidden(&self) -> bool {
                false
            }
            fn placeholder(&self) -> bool {
                false
            }
        }

        fn search(needle: &str) -> Vec<&'static str> {
            let accounts = vec![
                Named("Assets"),
                Named("a_b"),
                Named("axb"),
                Named("100% Bond"),
                Named("Ärzte"),
                Named("台股"),
            ];
            filter_name_contains_ignore_case(accounts, needle)
                .into_iter()
                .map(|a| a.0)
                .collect()
        }

        #[test]
        fn wildcards_are_literal() {
            assert_eq!(search("_"), vec!["a_b"]);
            assert_eq!(search("%"), vec!["100% Bond"]);
        }

        #[test]
        fn case_is_ignored_beyond_ascii() {
            assert_eq!(search("aS"), vec!["Assets"]);
            assert_eq!(search("ärz"), vec!["Ärzte"]);
            assert_eq!(search("台"), vec!["台股"]);
        }
    }

    fn guids<T>(items: &[T], guid: impl Fn(&T) -> &str) -> Vec<&str> {
        items.iter().map(guid).collect()
    }

    async fn query<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(q.accounts().await.unwrap().len(), f.accounts);
        let found = q.accounts_contains_name_ignore_case("aS").await.unwrap();
        assert_eq!(found.len(), 3);
        assert_eq!(q.splits().await.unwrap().len(), 25);
        assert_eq!(q.transactions().await.unwrap().len(), 11);
        assert_eq!(q.prices().await.unwrap().len(), 5);
        assert_eq!(q.commodities().await.unwrap().len(), f.commodities);
        assert_eq!(q.currencies().await.unwrap().len(), 4);
    }

    async fn account_q<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(AccountQ::all(&q).await.unwrap().len(), f.accounts);

        let asset = AccountQ::guid(&q, ASSET).await.unwrap().unwrap();
        assert_eq!(asset.guid(), ASSET);

        let by_commodity = AccountQ::commodity(&q, f.eur).await.unwrap();
        assert!(guids(&by_commodity, AccountT::guid).contains(&ASSET));

        let siblings = AccountQ::parent(&q, ASSET).await.unwrap();
        assert!(guids(&siblings, AccountT::guid).contains(&CURRENT));

        let by_name = AccountQ::name(&q, "Asset").await.unwrap();
        assert_eq!(guids(&by_name, AccountT::guid), [ASSET]);

        let found = AccountQ::contains_name_ignore_case(&q, "aS").await.unwrap();
        assert_eq!(found.len(), 3);
    }

    async fn commodity_q<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(CommodityQ::all(&q).await.unwrap().len(), f.commodities);

        let foo = CommodityQ::guid(&q, f.foo).await.unwrap().unwrap();
        assert_eq!(foo.fullname(), "Foo Inc");

        let currencies = CommodityQ::namespace(&q, "CURRENCY").await.unwrap();
        assert_eq!(currencies.len(), 4);
    }

    async fn price_q<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(PriceQ::all(&q).await.unwrap().len(), 5);

        let price = PriceQ::guid(&q, PRICE).await.unwrap().unwrap();
        assert_num(price.value(), "1.5");

        let by_commodity = PriceQ::commodity(&q, f.adf).await.unwrap();
        assert_eq!(guids(&by_commodity, PriceT::guid), [PRICE]);

        let by_currency = PriceQ::currency(&q, f.aed).await.unwrap();
        assert!(guids(&by_currency, PriceT::guid).contains(&PRICE));

        let either = PriceQ::commodity_or_currency(&q, f.aed).await.unwrap();
        assert_eq!(either.len(), 4);
    }

    async fn split_q<Q: Query>(q: Q, _: &Fixture) {
        assert_eq!(SplitQ::all(&q).await.unwrap().len(), 25);

        let split = SplitQ::guid(&q, SPLIT).await.unwrap().unwrap();
        assert_num(split.value(), "150");

        assert_eq!(SplitQ::account(&q, CASH).await.unwrap().len(), 3);
        assert_eq!(SplitQ::transaction(&q, TRANSACTION).await.unwrap().len(), 2);
    }

    async fn transaction_q<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(TransactionQ::all(&q).await.unwrap().len(), 11);

        let tx = TransactionQ::guid(&q, TRANSACTION).await.unwrap().unwrap();
        assert_eq!(tx.guid(), TRANSACTION);

        assert_eq!(TransactionQ::currency(&q, f.eur).await.unwrap().len(), 11);
    }

    async fn account_t<Q: Query>(q: Q, f: &Fixture) {
        let a = AccountQ::guid(&q, ASSET).await.unwrap().unwrap();

        assert_eq!(a.guid(), ASSET);
        assert_eq!(a.name(), "Asset");
        assert_eq!(a.account_type(), "ASSET");
        assert_eq!(a.commodity_guid(), f.eur);
        assert_eq!(a.commodity_scu(), 100);
        assert!(!a.non_std_scu());
        assert_eq!(a.parent_guid(), ROOT);
        assert_eq!(a.code(), "");
        assert_eq!(a.description(), "");
        assert!(!a.hidden());
        assert!(a.placeholder());
    }

    async fn commodity_t<Q: Query>(q: Q, f: &Fixture) {
        let c = CommodityQ::guid(&q, f.eur).await.unwrap().unwrap();

        assert_eq!(c.guid(), f.eur);
        assert_eq!(c.namespace(), "CURRENCY");
        assert_eq!(c.mnemonic(), "EUR");
        assert_eq!(c.fullname(), f.eur_fullname);
        assert_eq!(c.cusip(), f.eur_cusip);
        assert_eq!(c.fraction(), 100);
        assert!(c.quote_flag());
        assert_eq!(c.quote_source(), "currency");
        assert_eq!(c.quote_tz(), "");
    }

    async fn price_t<Q: Query>(q: Q, f: &Fixture) {
        let p = PriceQ::guid(&q, PRICE).await.unwrap().unwrap();

        assert_eq!(p.guid(), PRICE);
        assert_eq!(p.commodity_guid(), f.adf);
        assert_eq!(p.currency_guid(), f.aed);
        assert_eq!(p.datetime(), datetime("2018-02-20 23:00:00"));
        assert_eq!(p.source(), "user:price-editor");
        assert_eq!(p.r#type(), "unknown");
        assert_num(p.value(), "1.5");
    }

    async fn split_t<Q: Query>(q: Q, _: &Fixture) {
        let s = SplitQ::guid(&q, SPLIT).await.unwrap().unwrap();

        assert_eq!(s.guid(), SPLIT);
        assert_eq!(s.tx_guid(), TRANSACTION);
        assert_eq!(s.account_guid(), CASH);
        assert_eq!(s.memo(), "");
        assert_eq!(s.action(), "");
        assert_eq!(
            s.reconcile_state(),
            crate::model::ReconcileState::NotReconciled
        );
        assert_eq!(s.reconcile_datetime(), None);
        assert_eq!(s.lot_guid(), "");
        assert_num(s.value(), "150");
        assert_num(s.quantity(), "150");
    }

    async fn transaction_t<Q: Query>(q: Q, f: &Fixture) {
        let t = TransactionQ::guid(&q, TRANSACTION).await.unwrap().unwrap();

        assert_eq!(t.guid(), TRANSACTION);
        assert_eq!(t.currency_guid(), f.eur);
        assert_eq!(t.num(), "");
        assert_eq!(t.post_datetime(), datetime("2014-12-24 10:59:00"));
        assert_eq!(t.enter_datetime(), datetime("2014-12-25 10:08:15"));
        assert_eq!(t.description(), "income 1");
    }

    backend_tests!(
        query,
        account_q,
        commodity_q,
        price_q,
        split_q,
        transaction_q,
        account_t,
        commodity_t,
        price_t,
        split_t,
        transaction_t,
    );
}
