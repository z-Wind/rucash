#[cfg(feature = "mysql")]
pub(crate) mod mysql;
#[cfg(feature = "postgresql")]
pub(crate) mod postgresql;
pub mod row;
#[cfg(feature = "sqlite")]
pub(crate) mod sqlite;
#[cfg(feature = "xml")]
pub(crate) mod xml;

use std::future::Future;

use crate::error::Error;
use row::{
    AccountRow, CommodityRow, PriceFingerprint, PriceRow, QuantitySumRow, SplitRow, TransactionRow,
};

/// Keeps the accounts whose name contains `needle`, ignoring case (Unicode-aware).
///
/// Every backend's `contains_name_ignore_case` goes through this, so they all
/// agree on what matches; SQL `LIKE` would treat `%`/`_` in the input as
/// wildcards and, in `SQLite`, only folds ASCII case.
#[must_use]
pub fn filter_name_contains_ignore_case(
    accounts: Vec<AccountRow>,
    needle: &str,
) -> Vec<AccountRow> {
    let needle = needle.to_lowercase();
    accounts
        .into_iter()
        .filter(|a| a.name.to_lowercase().contains(&needle))
        .collect()
}

/// A read-only `GnuCash` book. Implemented by every backend.
///
/// To read a book from somewhere else, implement the five query traits below
/// ([`AccountQ`], [`CommodityQ`], [`PriceQ`], [`SplitQ`], [`TransactionQ`]) on a
/// `Clone + Send + Sync` type, using the rows in [`row`], and pass it to
/// [`Book::new`](crate::Book::new). The provided backends are the reference
/// for what each method must return.
pub trait Query:
    Clone + Sync + Send + AccountQ + CommodityQ + PriceQ + SplitQ + TransactionQ
{
}

pub trait AccountQ {
    fn all(&self) -> impl Future<Output = Result<Vec<AccountRow>, Error>> + Send;
    fn guid(&self, guid: &str) -> impl Future<Output = Result<Option<AccountRow>, Error>> + Send;
    fn commodity(&self, guid: &str) -> impl Future<Output = Result<Vec<AccountRow>, Error>> + Send;
    fn parent(&self, guid: &str) -> impl Future<Output = Result<Vec<AccountRow>, Error>> + Send;
    fn name(&self, name: &str) -> impl Future<Output = Result<Vec<AccountRow>, Error>> + Send;
    fn contains_name_ignore_case(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<Vec<AccountRow>, Error>> + Send;
}

pub trait CommodityQ {
    fn all(&self) -> impl Future<Output = Result<Vec<CommodityRow>, Error>> + Send;
    fn guid(&self, guid: &str) -> impl Future<Output = Result<Option<CommodityRow>, Error>> + Send;
    fn namespace(
        &self,
        namespace: &str,
    ) -> impl Future<Output = Result<Vec<CommodityRow>, Error>> + Send;
}

pub trait PriceQ {
    fn all(&self) -> impl Future<Output = Result<Vec<PriceRow>, Error>> + Send;
    fn guid(&self, guid: &str) -> impl Future<Output = Result<Option<PriceRow>, Error>> + Send;
    fn commodity(&self, guid: &str) -> impl Future<Output = Result<Vec<PriceRow>, Error>> + Send;
    fn currency(&self, guid: &str) -> impl Future<Output = Result<Vec<PriceRow>, Error>> + Send;
    fn commodity_or_currency(
        &self,
        guid: &str,
    ) -> impl Future<Output = Result<Vec<PriceRow>, Error>> + Send;
    /// For each (commodity, currency) pair, its most recent price; several if
    /// they share that timestamp. A price table can hold a quote for every
    /// day, so this is what exchange rates are built from.
    fn latest(&self) -> impl Future<Output = Result<Vec<PriceRow>, Error>> + Send;
    /// A summary of the whole price table that is cheap to compute (one
    /// aggregate query), used to tell whether prices changed.
    fn fingerprint(&self) -> impl Future<Output = Result<PriceFingerprint, Error>> + Send;
}

pub trait SplitQ {
    fn all(&self) -> impl Future<Output = Result<Vec<SplitRow>, Error>> + Send;
    fn guid(&self, guid: &str) -> impl Future<Output = Result<Option<SplitRow>, Error>> + Send;
    fn account(&self, guid: &str) -> impl Future<Output = Result<Vec<SplitRow>, Error>> + Send;
    fn transaction(&self, guid: &str) -> impl Future<Output = Result<Vec<SplitRow>, Error>> + Send;
    /// Exact totals of the account's split quantities, one entry per distinct
    /// `quantity_denom`; empty if the account has no splits. Computed by the
    /// backend so that no split has to be loaded just to be added up.
    fn quantity_sums(
        &self,
        account_guid: &str,
    ) -> impl Future<Output = Result<Vec<QuantitySumRow>, Error>> + Send;
}

pub trait TransactionQ {
    fn all(&self) -> impl Future<Output = Result<Vec<TransactionRow>, Error>> + Send;
    fn guid(
        &self,
        guid: &str,
    ) -> impl Future<Output = Result<Option<TransactionRow>, Error>> + Send;
    fn currency(
        &self,
        guid: &str,
    ) -> impl Future<Output = Result<Vec<TransactionRow>, Error>> + Send;
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;

    use crate::model::ReconcileState;
    use crate::test_support::{
        ASSET, CASH, CURRENT, Fixture, PRICE, ROOT, SPLIT, TRANSACTION, assert_num, backend_tests,
        datetime,
    };

    use super::*;

    mod name_filter {
        use super::*;

        fn named(name: &'static str) -> AccountRow {
            AccountRow {
                name: name.to_string(),
                ..AccountRow::default()
            }
        }

        fn search(needle: &str) -> Vec<String> {
            let accounts = vec![
                named("Assets"),
                named("a_b"),
                named("axb"),
                named("100% Bond"),
                named("Ärzte"),
                named("台股"),
            ];
            filter_name_contains_ignore_case(accounts, needle)
                .into_iter()
                .map(|a| a.name)
                .collect()
        }

        #[test]
        fn wildcards_are_literal() {
            assert_eq!(search("_"), ["a_b"]);
            assert_eq!(search("%"), ["100% Bond"]);
        }

        #[test]
        fn case_is_ignored_beyond_ascii() {
            assert_eq!(search("aS"), ["Assets"]);
            assert_eq!(search("ärz"), ["Ärzte"]);
            assert_eq!(search("台"), ["台股"]);
        }
    }

    async fn query<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(AccountQ::all(&q).await.unwrap().len(), f.accounts);
        let found = AccountQ::contains_name_ignore_case(&q, "aS").await.unwrap();
        assert_eq!(found.len(), 3);
        assert_eq!(SplitQ::all(&q).await.unwrap().len(), 25);
        assert_eq!(TransactionQ::all(&q).await.unwrap().len(), 11);
        assert_eq!(PriceQ::all(&q).await.unwrap().len(), 5);
        assert_eq!(CommodityQ::all(&q).await.unwrap().len(), f.commodities);
    }

    async fn account_q<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(AccountQ::all(&q).await.unwrap().len(), f.accounts);

        let asset = AccountQ::guid(&q, ASSET).await.unwrap().unwrap();
        assert_eq!(asset.guid, ASSET);

        let by_commodity = AccountQ::commodity(&q, f.eur).await.unwrap();
        assert!(
            by_commodity
                .iter()
                .map(|r| r.guid.as_str())
                .collect::<Vec<_>>()
                .contains(&ASSET)
        );

        let siblings = AccountQ::parent(&q, ASSET).await.unwrap();
        assert!(
            siblings
                .iter()
                .map(|r| r.guid.as_str())
                .collect::<Vec<_>>()
                .contains(&CURRENT)
        );

        let by_name = AccountQ::name(&q, "Asset").await.unwrap();
        assert_eq!(
            by_name.iter().map(|r| r.guid.as_str()).collect::<Vec<_>>(),
            [ASSET]
        );

        let found = AccountQ::contains_name_ignore_case(&q, "aS").await.unwrap();
        assert_eq!(found.len(), 3);
    }

    async fn commodity_q<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(CommodityQ::all(&q).await.unwrap().len(), f.commodities);

        let foo = CommodityQ::guid(&q, f.foo).await.unwrap().unwrap();
        assert_eq!(foo.fullname, "Foo Inc");

        let currencies = CommodityQ::namespace(&q, "CURRENCY").await.unwrap();
        assert_eq!(currencies.len(), 4);
    }

    async fn price_q<Q: Query>(q: Q, f: &Fixture) {
        assert_eq!(PriceQ::all(&q).await.unwrap().len(), 5);

        let price = PriceQ::guid(&q, PRICE).await.unwrap().unwrap();
        assert_num(price.value(), "1.5");

        let by_commodity = PriceQ::commodity(&q, f.adf).await.unwrap();
        assert_eq!(
            by_commodity
                .iter()
                .map(|r| r.guid.as_str())
                .collect::<Vec<_>>(),
            [PRICE]
        );

        let by_currency = PriceQ::currency(&q, f.aed).await.unwrap();
        assert!(
            by_currency
                .iter()
                .map(|r| r.guid.as_str())
                .collect::<Vec<_>>()
                .contains(&PRICE)
        );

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
        assert_eq!(tx.guid, TRANSACTION);

        assert_eq!(TransactionQ::currency(&q, f.eur).await.unwrap().len(), 11);
    }

    async fn account_t<Q: Query>(q: Q, f: &Fixture) {
        let a = AccountQ::guid(&q, ASSET).await.unwrap().unwrap();

        assert_eq!(a.guid, ASSET);
        assert_eq!(a.name, "Asset");
        assert_eq!(a.account_type, "ASSET");
        assert_eq!(a.commodity_guid, f.eur);
        assert_eq!(a.commodity_scu, 100);
        assert!(!a.non_std_scu);
        assert_eq!(a.parent_guid, ROOT);
        assert_eq!(a.code, "");
        assert_eq!(a.description, "");
        assert!(!a.hidden);
        assert!(a.placeholder);
    }

    async fn commodity_t<Q: Query>(q: Q, f: &Fixture) {
        let c = CommodityQ::guid(&q, f.eur).await.unwrap().unwrap();

        assert_eq!(c.guid, f.eur);
        assert_eq!(c.namespace, "CURRENCY");
        assert_eq!(c.mnemonic, "EUR");
        assert_eq!(c.fullname, f.eur_fullname);
        assert_eq!(c.cusip, f.eur_cusip);
        assert_eq!(c.fraction, 100);
        assert!(c.quote_flag);
        assert_eq!(c.quote_source, "currency");
        assert_eq!(c.quote_tz, "");
    }

    /// The SQL aggregates must agree with the formula the XML backend (and the
    /// docs) use, or a book would look stale right after opening.
    async fn price_fingerprint<Q: Query>(q: Q, _: &Fixture) {
        let prices = PriceQ::all(&q).await.unwrap();
        let fingerprint = PriceQ::fingerprint(&q).await.unwrap();

        assert_eq!(fingerprint, PriceFingerprint::of(&prices));
        assert_eq!(fingerprint.count, 5);
        assert_eq!(fingerprint.newest, prices.iter().map(|p| p.date).max());
        assert_ne!(fingerprint.checksum, 0);
    }

    async fn price_t<Q: Query>(q: Q, f: &Fixture) {
        let p = PriceQ::guid(&q, PRICE).await.unwrap().unwrap();

        assert_eq!(p.guid, PRICE);
        assert_eq!(p.commodity_guid, f.adf);
        assert_eq!(p.currency_guid, f.aed);
        assert_eq!(p.date, datetime("2018-02-20 23:00:00"));
        assert_eq!(p.source, "user:price-editor");
        assert_eq!(p.r#type, "unknown");
        assert_num(p.value(), "1.5");
    }

    async fn split_t<Q: Query>(q: Q, _: &Fixture) {
        let s = SplitQ::guid(&q, SPLIT).await.unwrap().unwrap();

        assert_eq!(s.guid, SPLIT);
        assert_eq!(s.tx_guid, TRANSACTION);
        assert_eq!(s.account_guid, CASH);
        assert_eq!(s.memo, "");
        assert_eq!(s.action, "");
        assert_eq!(s.reconcile_state, ReconcileState::NotReconciled);
        assert_eq!(s.lot_guid, "");
        assert_num(s.value(), "150");
        assert_num(s.quantity(), "150");
    }

    /// `latest` is each pair's newest price(s): the same rows a full scan finds.
    async fn latest_prices<Q: Query>(q: Q, _: &Fixture) {
        let all = PriceQ::all(&q).await.unwrap();
        let mut expected: Vec<String> = all
            .iter()
            .filter(|p| {
                all.iter()
                    .filter(|o| {
                        (&o.commodity_guid, &o.currency_guid)
                            == (&p.commodity_guid, &p.currency_guid)
                    })
                    .all(|o| o.date <= p.date)
            })
            .map(|p| p.guid.clone())
            .collect();
        let mut latest: Vec<String> = PriceQ::latest(&q)
            .await
            .unwrap()
            .into_iter()
            .map(|p| p.guid)
            .collect();
        expected.sort();
        latest.sort();

        assert_ne!(latest, [] as [String; 0]);
        assert_eq!(latest, expected);
    }

    /// The backend-side totals agree with adding up the splits one by one.
    async fn quantity_sums<Q: Query>(q: Q, _: &Fixture) {
        for account in AccountQ::all(&q).await.unwrap() {
            let splits = SplitQ::account(&q, &account.guid).await.unwrap();
            let sums = SplitQ::quantity_sums(&q, &account.guid).await.unwrap();

            let by_split: Decimal = splits.iter().map(SplitRow::quantity).sum();
            let by_sum: Decimal = sums.iter().map(QuantitySumRow::total).sum();
            assert_num(by_sum, &by_split.to_string());
            assert_eq!(sums.is_empty(), splits.is_empty(), "{}", account.name);
        }

        let cash = SplitQ::quantity_sums(&q, CASH).await.unwrap();
        assert_eq!(cash.len(), 1);
        assert_num(cash[0].total(), "220");

        assert_eq!(
            SplitQ::quantity_sums(&q, "no such account").await.unwrap(),
            [] as [row::QuantitySumRow; 0]
        );
    }

    async fn transaction_t<Q: Query>(q: Q, f: &Fixture) {
        let t = TransactionQ::guid(&q, TRANSACTION).await.unwrap().unwrap();

        assert_eq!(t.guid, TRANSACTION);
        assert_eq!(t.currency_guid, f.eur);
        assert_eq!(t.num, "");
        assert_eq!(t.post_date, datetime("2014-12-24 10:59:00"));
        assert_eq!(t.enter_date, datetime("2014-12-25 10:08:15"));
        assert_eq!(t.description, "income 1");
    }

    backend_tests!(
        query,
        account_q,
        commodity_q,
        price_q,
        price_fingerprint,
        split_q,
        transaction_q,
        account_t,
        commodity_t,
        price_t,
        split_t,
        quantity_sums,
        latest_prices,
        transaction_t,
    );
}
