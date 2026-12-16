pub(crate) mod account;
pub(crate) mod commodity;
pub(crate) mod price;
pub(crate) mod split;
pub(crate) mod transaction;

use chrono::{DateTime, NaiveDateTime};
use flate2::read::GzDecoder;
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::num::NonZeroI64;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;
use tracing::instrument;

use super::Query;
use crate::error::Error;
use crate::query::row::AccountRow;
use crate::query::row::CommodityRow;
use crate::query::row::PriceRow;
use crate::query::row::SplitRow;
use crate::query::row::TransactionRow;

type AccountMap = Arc<HashMap<String, Arc<AccountRow>>>;
type AccountsMap = Arc<HashMap<String, Vec<Arc<AccountRow>>>>;

type CommodityMap = Arc<HashMap<String, Arc<CommodityRow>>>;
type CommoditiesMap = Arc<HashMap<String, Vec<Arc<CommodityRow>>>>;

type PriceMap = Arc<HashMap<String, Arc<PriceRow>>>;
type PricesMap = Arc<HashMap<String, Vec<Arc<PriceRow>>>>;

type SplitMap = Arc<HashMap<String, Arc<SplitRow>>>;
type SplitsMap = Arc<HashMap<String, Vec<Arc<SplitRow>>>>;

type TransactionMap = Arc<HashMap<String, Arc<TransactionRow>>>;
type TransactionsMap = Arc<HashMap<String, Vec<Arc<TransactionRow>>>>;

/// Everything read from the `<gnc:transaction>` elements.
#[derive(Default)]
struct Ledger {
    splits: HashMap<String, Arc<SplitRow>>,
    account_splits: HashMap<String, Vec<Arc<SplitRow>>>,
    transaction_splits: HashMap<String, Vec<Arc<SplitRow>>>,
    transactions: HashMap<String, Arc<TransactionRow>>,
    currency_transactions: HashMap<String, Vec<Arc<TransactionRow>>>,
}

/// The newest price of each (commodity, currency) pair; ties are all kept.
fn latest_prices(prices: &HashMap<String, Arc<PriceRow>>) -> Vec<Arc<PriceRow>> {
    let mut latest: HashMap<(&str, &str), Vec<&Arc<PriceRow>>> = HashMap::new();
    for price in prices.values() {
        let group = latest
            .entry((&price.commodity_guid, &price.currency_guid))
            .or_default();
        match group.first().map(|p| p.date) {
            Some(date) if price.date < date => {}
            Some(date) if price.date == date => group.push(price),
            _ => *group = vec![price],
        }
    }
    latest.into_values().flatten().map(Arc::clone).collect()
}

/// Appends `item` to the group under `key`, allocating the key only for a new
/// group (`entry(key.to_string())` would allocate it every time).
fn push_group<T>(map: &mut HashMap<String, Vec<Arc<T>>>, key: &str, item: &Arc<T>) {
    if let Some(group) = map.get_mut(key) {
        group.push(Arc::clone(item));
    } else {
        map.insert(key.to_string(), vec![Arc::clone(item)]);
    }
}

#[derive(Debug, Clone)]
struct XMLCache {
    file_modified_time: SystemTime,

    accounts: AccountMap,
    commodity_accounts: AccountsMap,
    same_parent_accounts: AccountsMap,
    name_accounts: AccountsMap,
    commodities: CommodityMap,
    namespace_commodities: CommoditiesMap,
    prices: PriceMap,
    commodity_prices: PricesMap,
    currency_prices: PricesMap,
    /// The newest price of each (commodity, currency) pair; see [`PriceQ::latest`].
    latest_prices: Arc<Vec<Arc<PriceRow>>>,
    splits: SplitMap,
    account_splits: SplitsMap,
    transaction_splits: SplitsMap,
    transactions: TransactionMap,
    currency_transactions: TransactionsMap,
}

#[derive(Debug, Clone)]
pub struct XMLQuery {
    file_path: Arc<PathBuf>,

    cache: Arc<RwLock<XMLCache>>,
}

impl XMLQuery {
    /// Opens a `GnuCash` XML file, gzip-compressed or not.
    #[instrument]
    pub fn new(path: &str) -> Result<Self, Error> {
        tracing::debug!("opening gnucash xml file");
        let path_buf = PathBuf::from(path);

        let cache = Self::load_cache_from_disk(&path_buf)?;

        Ok(Self {
            file_path: Arc::new(path_buf),
            cache: Arc::new(RwLock::new(cache)),
        })
    }

    fn load_cache_from_disk(path: &Path) -> Result<XMLCache, Error> {
        let mtime = path.metadata()?.modified()?;
        let data = Self::gnucash_data(path)?;
        let doc = Document::parse(&data)?;

        let book = doc
            .root_element()
            .children()
            .find(|n| n.has_tag_name("book"))
            .ok_or_else(|| Error::NoBook(path.display().to_string()))?;

        let (acc, acc_c, acc_p, acc_n) = Self::parse_accounts_map(book)?;
        let (comm, comm_n) = Self::parse_commodity_map(book)?;
        let (prc, prc_c, prc_cur) = Self::parse_price_map(book)?;
        let txn = Self::parse_transactions(book)?;
        let latest = latest_prices(&prc);

        Ok(XMLCache {
            file_modified_time: mtime,
            accounts: acc,
            commodity_accounts: acc_c,
            same_parent_accounts: acc_p,
            name_accounts: acc_n,
            commodities: comm,
            namespace_commodities: comm_n,
            prices: prc,
            commodity_prices: prc_c,
            currency_prices: prc_cur,
            latest_prices: Arc::new(latest),
            splits: Arc::new(txn.splits),
            account_splits: Arc::new(txn.account_splits),
            transaction_splits: Arc::new(txn.transaction_splits),
            transactions: Arc::new(txn.transactions),
            currency_transactions: Arc::new(txn.currency_transactions),
        })
    }

    /// Reads the file, transparently decompressing it if it is gzipped
    /// (`GnuCash` compresses by default, but it can be turned off).
    #[instrument(skip(file_path), fields(path = %file_path.display()))]
    fn gnucash_data(file_path: &Path) -> Result<String, Error> {
        const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

        let raw =
            fs::read(file_path).inspect_err(|e| tracing::error!("failed to read file: {e}"))?;
        if !raw.starts_with(&GZIP_MAGIC) {
            return String::from_utf8(raw).map_err(|e| {
                tracing::error!("file is neither gzip nor UTF-8 text: {e}");
                Error::IO(io::Error::new(io::ErrorKind::InvalidData, e))
            });
        }

        let mut data = String::new();
        GzDecoder::new(raw.as_slice())
            .read_to_string(&mut data)
            .inspect_err(|e| tracing::error!("failed to decompress data: {e}"))?;
        Ok(data)
    }

    fn parse_accounts_map(
        book: Node,
    ) -> Result<(AccountMap, AccountsMap, AccountsMap, AccountsMap), Error> {
        let mut accounts_map = HashMap::new();
        let mut commodity_accounts_map: HashMap<String, Vec<Arc<AccountRow>>> = HashMap::new();
        let mut same_parent_accounts_map: HashMap<String, Vec<Arc<AccountRow>>> = HashMap::new();
        let mut name_accounts_map: HashMap<String, Vec<Arc<AccountRow>>> = HashMap::new();

        for n in book.children().filter(|n| n.has_tag_name("account")) {
            let account = Arc::new(AccountRow::try_from(n)?);

            accounts_map.insert(account.guid.clone(), account.clone());

            push_group(
                &mut commodity_accounts_map,
                &account.commodity_guid,
                &account,
            );

            push_group(
                &mut same_parent_accounts_map,
                &account.parent_guid,
                &account,
            );

            push_group(&mut name_accounts_map, &account.name, &account);
        }

        Ok((
            Arc::new(accounts_map),
            Arc::new(commodity_accounts_map),
            Arc::new(same_parent_accounts_map),
            Arc::new(name_accounts_map),
        ))
    }

    fn parse_commodity_map(book: Node) -> Result<(CommodityMap, CommoditiesMap), Error> {
        let mut commodity_map = HashMap::new();
        let mut namespace_commodities: HashMap<String, Vec<Arc<CommodityRow>>> = HashMap::new();

        for n in book.children().filter(|n| n.has_tag_name("commodity")) {
            let commodity = Arc::new(CommodityRow::try_from(n)?);

            commodity_map.insert(commodity.guid.clone(), commodity.clone());
        }

        if let Some(pricedb) = book.children().find(|n| n.has_tag_name("pricedb")) {
            for price in pricedb.children().filter(|n| n.has_tag_name("price")) {
                for child in price
                    .children()
                    .filter(|n| matches!(n.tag_name().name(), "commodity" | "currency"))
                {
                    let commodity = Arc::new(CommodityRow::try_from(child)?);

                    commodity_map
                        .entry(commodity.guid.clone())
                        .or_insert(commodity.clone());
                }
            }
        }

        for c in commodity_map.values() {
            push_group(&mut namespace_commodities, &c.namespace, c);
        }

        Ok((Arc::new(commodity_map), Arc::new(namespace_commodities)))
    }

    fn parse_price_map(book: Node) -> Result<(PriceMap, PricesMap, PricesMap), Error> {
        let mut price_map = HashMap::new();
        let mut commodity_prices: HashMap<String, Vec<Arc<PriceRow>>> = HashMap::new();
        let mut currency_prices: HashMap<String, Vec<Arc<PriceRow>>> = HashMap::new();

        if let Some(n) = book.children().find(|n| n.has_tag_name("pricedb")) {
            for price in n.children().filter(|n| n.has_tag_name("price")) {
                let price = Arc::new(PriceRow::try_from(price)?);

                price_map.entry(price.guid.clone()).or_insert(price.clone());

                push_group(&mut commodity_prices, &price.commodity_guid, &price);

                push_group(&mut currency_prices, &price.currency_guid, &price);
            }
        }

        Ok((
            Arc::new(price_map),
            Arc::new(commodity_prices),
            Arc::new(currency_prices),
        ))
    }

    /// Reads every transaction and its splits in one walk over the DOM.
    fn parse_transactions(book: Node) -> Result<Ledger, Error> {
        let mut t = Ledger::default();

        for node in book.children().filter(|n| n.has_tag_name("transaction")) {
            let transaction = Arc::new(TransactionRow::try_from(node)?);

            let splits = node
                .children()
                .find(|n| n.has_tag_name("splits"))
                .ok_or_else(|| Error::XMLMissingField {
                    model: "Transaction".to_string(),
                    field: "splits".to_string(),
                })?;
            for n in splits.children().filter(|n| n.has_tag_name("split")) {
                let split = Arc::new(SplitRow::try_from(transaction.guid.clone(), n)?);

                push_group(&mut t.account_splits, &split.account_guid, &split);
                push_group(&mut t.transaction_splits, &transaction.guid, &split);
                t.splits.insert(split.guid.clone(), split);
            }

            push_group(
                &mut t.currency_transactions,
                &transaction.currency_guid,
                &transaction,
            );
            t.transactions.insert(transaction.guid.clone(), transaction);
        }

        Ok(t)
    }

    fn update_cache(&self) -> Result<(), Error> {
        let current_mtime = self.file_path.metadata()?.modified()?;

        {
            let cache_lock = self
                .cache
                .read()
                .map_err(|e| Error::Internal(format!("Cache read lock poisoned: {e}")))?;

            if current_mtime == cache_lock.file_modified_time {
                return Ok(());
            }
        }

        let new_cache = Self::load_cache_from_disk(&self.file_path)?;

        {
            let mut cache_lock = self
                .cache
                .write()
                .map_err(|e| Error::Internal(format!("Cache write lock poisoned: {e}")))?;

            // Another thread may have loaded the same version meanwhile. Compare
            // with `==` rather than `<=`: a file restored from a backup has an
            // older mtime and must still replace the cache.
            if new_cache.file_modified_time == cache_lock.file_modified_time {
                return Ok(());
            }

            *cache_lock = new_cache;
        }

        tracing::info!("XML cache updated successfully");
        Ok(())
    }
}

impl XMLQuery {
    /// A snapshot of the parsed file, reloaded first if the file changed.
    ///
    /// Cheap to clone: every map is behind an `Arc`.
    fn cache(&self) -> Result<XMLCache, Error> {
        self.update_cache()
            .and_then(|()| {
                self.cache
                    .read()
                    .map(|cache| cache.clone())
                    .map_err(|e| Error::Internal(format!("Cache read lock poisoned: {e}")))
            })
            .inspect_err(|e| tracing::error!("failed to read xml cache: {e}"))
    }
}

impl Query for XMLQuery {}

/// Every item in `map`.
fn values<T: Clone>(map: &HashMap<String, Arc<T>>) -> Vec<T> {
    map.values().map(|x| T::clone(x)).collect()
}

/// The item stored under `key`, if any.
fn get<T: Clone>(map: &HashMap<String, Arc<T>>, key: &str) -> Option<T> {
    map.get(key).map(|x| T::clone(x))
}

/// The items grouped under `key`; empty if there are none.
fn group<T: Clone>(map: &HashMap<String, Vec<Arc<T>>>, key: &str) -> Vec<T> {
    map.get(key)
        .map_or_default(|v| v.iter().map(|x| T::clone(x)).collect())
}

/// The identifier used for a commodity in the XML backend: `GnuCash`'s official
/// unique name `namespace::mnemonic` (see `gnc_commodity_get_unique_name`).
///
/// XML files have no commodity GUIDs; `GnuCash` identifies a commodity by the
/// (namespace, mnemonic) pair, and the mnemonic alone is ambiguous across
/// namespaces (e.g. the same ticker on two exchanges).
pub(super) fn commodity_unique_name(namespace: &str, mnemonic: &str) -> String {
    format!("{namespace}::{mnemonic}")
}

/// Reads a commodity reference (`<cmdty:space>` + `<cmdty:id>`) such as an
/// account's `<act:commodity>`, returning its [`commodity_unique_name`].
pub(super) fn commodity_ref(node: Node, model: &str, field: &str) -> Result<String, Error> {
    let part = |tag: &str| {
        node.children()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
            .ok_or_else(|| Error::XMLMissingField {
                model: model.to_string(),
                field: format!("{field}.{tag}"),
            })
    };
    Ok(commodity_unique_name(part("space")?, part("id")?))
}

/// Parse a `GnuCash` `ts:date` such as `"2014-12-24 10:59:00 +0800"` into UTC.
///
/// The SQL backends store UTC, so the offset must be applied rather than
/// dropped (`NaiveDateTime::parse_from_str` silently ignores `%z`).
pub(super) fn parse_timestamp(text: &str) -> Result<NaiveDateTime, Error> {
    Ok(DateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S %z")?.naive_utc())
}

/// Parse a `GnuCash` `num/denom` fraction such as `"1000/10"`.
///
/// Returns `XMLMissingField` (`{field}`, `{field}_num`, `{field}_denom`) when a
/// part is absent, and a `ParseInt` error when a part is not an integer or the
/// denominator is zero.
pub(super) fn parse_fraction(
    text: Option<&str>,
    model: &str,
    field: &str,
) -> Result<(i64, NonZeroI64), Error> {
    let missing = |name: String| Error::XMLMissingField {
        model: model.to_string(),
        field: name,
    };
    let mut parts = text.ok_or_else(|| missing(field.to_string()))?.split('/');
    let num = parts
        .next()
        .ok_or_else(|| missing(format!("{field}_num")))?
        .parse()?;
    let denom = parts
        .next()
        .ok_or_else(|| missing(format!("{field}_denom")))?
        .parse()?;
    Ok((num, denom))
}

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;
    use std::fs::File;
    use std::time::Duration;
    use std::{env, process};
    use test_log::test;

    use crate::query::{PriceQ, row};

    use super::*;

    /// Copies the sample book to a fresh temp file, optionally decompressed.
    fn temp_sample(name: &str, decompress: bool) -> PathBuf {
        let src = PathBuf::from(format!(
            "{}/tests/db/xml/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        ));
        let dir = env::temp_dir().join(format!("rucash-{}-{name}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dst = dir.join("book.gnucash");
        if decompress {
            fs::write(&dst, XMLQuery::gnucash_data(&src).unwrap()).unwrap();
        } else {
            fs::copy(&src, &dst).unwrap();
        }
        dst
    }

    #[test]
    fn test_uncompressed_file() {
        let path = temp_sample("plain", true);
        let plain = XMLQuery::new(path.to_str().unwrap()).unwrap();
        let gz = XMLQuery::new(&format!(
            "{}/tests/db/xml/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let count = |q: &XMLQuery| q.cache.read().unwrap().accounts.len();
        assert_eq!(count(&plain), count(&gz));
        assert!(count(&plain) > 0);
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_cache_reloads_when_mtime_goes_backwards() {
        let path = temp_sample("mtime", false);
        let query = XMLQuery::new(path.to_str().unwrap()).unwrap();
        let mtime = |q: &XMLQuery| q.cache.read().unwrap().file_modified_time;
        let original = mtime(&query);

        // e.g. the file was restored from a backup
        let older = original - Duration::from_hours(1);
        File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(older)
            .unwrap();
        query.update_cache().unwrap();
        assert_eq!(mtime(&query), older);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    fn price(guid: &str, commodity: &str, currency: &str, date: &str, num: i64) -> Arc<PriceRow> {
        Arc::new(PriceRow {
            guid: guid.to_string(),
            commodity_guid: commodity.to_string(),
            currency_guid: currency.to_string(),
            date: NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S").unwrap(),
            source: String::new(),
            r#type: String::new(),
            value_num: num,
            value_denom: NonZeroI64::MIN,
        })
    }

    #[test]
    fn test_latest_prices_keeps_the_newest_per_pair_and_all_ties() {
        let prices: HashMap<String, Arc<PriceRow>> = [
            price("old", "a", "b", "2020-01-01 00:00:00", 1),
            price("new", "a", "b", "2021-01-01 00:00:00", 2),
            price("tie1", "c", "b", "2021-01-01 00:00:00", 3),
            price("tie2", "c", "b", "2021-01-01 00:00:00", 4),
            price("rev", "b", "a", "2019-01-01 00:00:00", 5),
        ]
        .into_iter()
        .map(|p| (p.guid.clone(), p))
        .collect();

        let mut guids: Vec<_> = latest_prices(&prices)
            .iter()
            .map(|p| p.guid.clone())
            .collect();
        guids.sort_unstable();
        assert_eq!(guids, ["new", "rev", "tie1", "tie2"]);
        assert_eq!(
            latest_prices(&HashMap::new()),
            [] as [std::sync::Arc<row::PriceRow>; 0]
        );
    }

    /// Rewrites the book's file and moves its mtime forward, as a save from
    /// `GnuCash` would.
    fn rewrite(path: &Path, edit: impl FnOnce(String) -> String) {
        let text = fs::read_to_string(path).unwrap();
        let edited = edit(text.clone());
        assert_ne!(text, edited, "the edit changed nothing");
        let before = fs::metadata(path).unwrap().modified().unwrap();
        fs::write(path, edited).unwrap();
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(before + Duration::from_hours(1))
            .unwrap();
    }

    #[tokio::test]
    async fn test_queries_see_a_file_changed_after_opening() {
        let path = temp_sample("reload", true);
        let query = XMLQuery::new(path.to_str().unwrap()).unwrap();
        let count = |q: &XMLQuery| {
            let q = q.clone();
            async move { PriceQ::all(&q).await.unwrap().len() }
        };
        let before = count(&query).await;

        rewrite(&path, |text| {
            let start = text.find("  <price>\n").unwrap();
            let end = start + text[start..].find("</price>\n").unwrap() + "</price>\n".len();
            format!("{}{}", &text[..start], &text[end..])
        });
        assert_eq!(count(&query).await, before - 1);

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[tokio::test]
    async fn test_book_keeps_old_rates_until_the_graph_is_updated() {
        let path = temp_sample("graph", true);
        let book = crate::Book::new(XMLQuery::new(path.to_str().unwrap()).unwrap())
            .await
            .unwrap();
        let commodity = |mnemonic: &'static str| {
            let book = &book;
            async move {
                let all = book.commodities().await.unwrap();
                all.into_iter().find(|c| c.mnemonic == mnemonic).unwrap()
            }
        };
        let (adf, aed) = (commodity("ADF").await, commodity("AED").await);
        assert_eq!(book.exchange(&adf, &aed).await, Some(Decimal::new(15, 1)));
        assert!(!book.exchange_graph_is_stale().await.unwrap());

        // ADF -> AED is quoted 3/2 in the file; change it to 5/2.
        rewrite(&path, |text| {
            text.replacen("<price:value>3/2<", "<price:value>5/2<", 1)
        });
        assert_eq!(book.exchange(&adf, &aed).await, Some(Decimal::new(15, 1)));
        assert!(book.exchange_graph_is_stale().await.unwrap());

        book.update_exchange_graph().await.unwrap();
        assert_eq!(book.exchange(&adf, &aed).await, Some(Decimal::new(25, 1)));
        assert!(!book.exchange_graph_is_stale().await.unwrap());

        // Changes outside the price table do not make the rates stale.
        rewrite(&path, |text| {
            text.replacen("<act:name>Asset<", "<act:name>Assets<", 1)
        });
        assert!(!book.exchange_graph_is_stale().await.unwrap());

        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_parse_timestamp_applies_offset() {
        let utc =
            NaiveDateTime::parse_from_str("2014-12-24 02:59:00", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(parse_timestamp("2014-12-24 02:59:00 +0000").unwrap(), utc);
        assert_eq!(parse_timestamp("2014-12-24 10:59:00 +0800").unwrap(), utc);
        assert_eq!(parse_timestamp("2014-12-23 21:59:00 -0500").unwrap(), utc);
        assert!(parse_timestamp("2014-12-24 10:59:00").is_err());
    }

    #[test]
    fn test_parse_fraction() {
        let (num, denom) = parse_fraction(Some("1000/10"), "Price", "value").unwrap();
        assert_eq!((num, denom.get()), (1000, 10));

        // a zero denominator is rejected instead of panicking in the division
        assert!(matches!(
            parse_fraction(Some("1/0"), "Price", "value"),
            Err(Error::ParseInt(_))
        ));
        assert!(matches!(
            parse_fraction(Some("1/x"), "Price", "value"),
            Err(Error::ParseInt(_))
        ));
        assert!(matches!(
            parse_fraction(None, "Price", "value"),
            Err(Error::XMLMissingField { field, .. }) if field == "value"
        ));
        assert!(matches!(
            parse_fraction(Some("1"), "Price", "value"),
            Err(Error::XMLMissingField { field, .. }) if field == "value_denom"
        ));
    }

    #[test(tokio::test)]
    async fn test_new() {
        let path: &str = &format!(
            "{}/tests/db/xml/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        );

        tracing::debug!("work_dir: {:?}", env::current_dir());
        XMLQuery::new(path).unwrap();
    }
}
