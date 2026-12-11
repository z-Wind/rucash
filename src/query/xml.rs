pub(crate) mod account;
pub(crate) mod commodity;
pub(crate) mod price;
pub(crate) mod split;
pub(crate) mod transaction;

use flate2::read::GzDecoder;
use roxmltree::Document;
use std::collections::HashMap;
use std::io::Read;
use std::num::NonZeroI64;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::SystemTime;
use tracing::instrument;

use super::Query;
use crate::error::Error;
use account::Account;
use commodity::Commodity;
use price::Price;
use split::Split;
use transaction::Transaction;

type AccountMap = Arc<HashMap<String, Arc<Account>>>;
type AccountsMap = Arc<HashMap<String, Vec<Arc<Account>>>>;

type CommodityMap = Arc<HashMap<String, Arc<Commodity>>>;
type CommoditiesMap = Arc<HashMap<String, Vec<Arc<Commodity>>>>;

type PriceMap = Arc<HashMap<String, Arc<Price>>>;
type PricesMap = Arc<HashMap<String, Vec<Arc<Price>>>>;

type SplitMap = Arc<HashMap<String, Arc<Split>>>;
type SplitsMap = Arc<HashMap<String, Vec<Arc<Split>>>>;

type TransactionMap = Arc<HashMap<String, Arc<Transaction>>>;
type TransactionsMap = Arc<HashMap<String, Vec<Arc<Transaction>>>>;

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
        let (spl, spl_a, spl_t) = Self::parse_split_map(book)?;
        let (txn, txn_c) = Self::parse_transaction_map(book)?;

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
            splits: spl,
            account_splits: spl_a,
            transaction_splits: spl_t,
            transactions: txn,
            currency_transactions: txn_c,
        })
    }

    /// Reads the file, transparently decompressing it if it is gzipped
    /// (`GnuCash` compresses by default, but it can be turned off).
    #[instrument(skip(file_path), fields(path = %file_path.display()))]
    fn gnucash_data(file_path: &Path) -> Result<String, Error> {
        const GZIP_MAGIC: [u8; 2] = [0x1f, 0x8b];

        let raw = std::fs::read(file_path)
            .inspect_err(|e| tracing::error!("failed to read file: {e}"))?;
        if !raw.starts_with(&GZIP_MAGIC) {
            return String::from_utf8(raw).map_err(|e| {
                tracing::error!("file is neither gzip nor UTF-8 text: {e}");
                Error::IO(std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            });
        }

        let mut data = String::new();
        GzDecoder::new(raw.as_slice())
            .read_to_string(&mut data)
            .inspect_err(|e| tracing::error!("failed to decompress data: {e}"))?;
        Ok(data)
    }

    fn parse_accounts_map(
        book: roxmltree::Node,
    ) -> Result<(AccountMap, AccountsMap, AccountsMap, AccountsMap), Error> {
        let mut accounts_map = HashMap::new();
        let mut commodity_accounts_map: HashMap<String, Vec<Arc<Account>>> = HashMap::new();
        let mut same_parent_accounts_map: HashMap<String, Vec<Arc<Account>>> = HashMap::new();
        let mut name_accounts_map: HashMap<String, Vec<Arc<Account>>> = HashMap::new();

        for n in book.children().filter(|n| n.has_tag_name("account")) {
            let account = Arc::new(Account::try_from(n)?);

            accounts_map.insert(account.guid.clone(), account.clone());

            commodity_accounts_map
                .entry(account.commodity_guid.clone().unwrap_or_default())
                .or_default()
                .push(account.clone());

            same_parent_accounts_map
                .entry(account.parent_guid.clone().unwrap_or_default())
                .or_default()
                .push(account.clone());

            name_accounts_map
                .entry(account.name.clone())
                .or_default()
                .push(account);
        }

        Ok((
            Arc::new(accounts_map),
            Arc::new(commodity_accounts_map),
            Arc::new(same_parent_accounts_map),
            Arc::new(name_accounts_map),
        ))
    }

    fn parse_commodity_map(book: roxmltree::Node) -> Result<(CommodityMap, CommoditiesMap), Error> {
        let mut commodity_map = HashMap::new();
        let mut namespace_commodities: HashMap<String, Vec<Arc<Commodity>>> = HashMap::new();

        for n in book.children().filter(|n| n.has_tag_name("commodity")) {
            let commodity = Arc::new(Commodity::try_from(n)?);

            commodity_map.insert(commodity.guid.clone(), commodity.clone());
        }

        if let Some(pricedb) = book.children().find(|n| n.has_tag_name("pricedb")) {
            for price in pricedb.children().filter(|n| n.has_tag_name("price")) {
                for child in price
                    .children()
                    .filter(|n| matches!(n.tag_name().name(), "commodity" | "currency"))
                {
                    let commodity = Arc::new(Commodity::try_from(child)?);

                    commodity_map
                        .entry(commodity.guid.clone())
                        .or_insert(commodity.clone());
                }
            }
        }

        for c in commodity_map.values() {
            namespace_commodities
                .entry(c.namespace.clone())
                .or_default()
                .push(c.clone());
        }

        Ok((Arc::new(commodity_map), Arc::new(namespace_commodities)))
    }

    fn parse_price_map(book: roxmltree::Node) -> Result<(PriceMap, PricesMap, PricesMap), Error> {
        let mut price_map = HashMap::new();
        let mut commodity_prices: HashMap<String, Vec<Arc<Price>>> = HashMap::new();
        let mut currency_prices: HashMap<String, Vec<Arc<Price>>> = HashMap::new();

        if let Some(n) = book.children().find(|n| n.has_tag_name("pricedb")) {
            for price in n.children().filter(|n| n.has_tag_name("price")) {
                let price = Arc::new(Price::try_from(price)?);

                price_map.entry(price.guid.clone()).or_insert(price.clone());

                commodity_prices
                    .entry(price.commodity_guid.clone())
                    .or_default()
                    .push(price.clone());

                currency_prices
                    .entry(price.currency_guid.clone())
                    .or_default()
                    .push(price);
            }
        }

        Ok((
            Arc::new(price_map),
            Arc::new(commodity_prices),
            Arc::new(currency_prices),
        ))
    }

    fn parse_split_map(book: roxmltree::Node) -> Result<(SplitMap, SplitsMap, SplitsMap), Error> {
        let mut split_map = HashMap::new();
        let mut account_splits_map: HashMap<String, Vec<Arc<Split>>> = HashMap::new();
        let mut transaction_splits_map: HashMap<String, Vec<Arc<Split>>> = HashMap::new();

        for transaction in book.children().filter(|n| n.has_tag_name("transaction")) {
            let tx_guid = transaction
                .children()
                .find(|n| n.has_tag_name("id"))
                .and_then(|n| n.text())
                .map(std::string::ToString::to_string)
                .ok_or_else(|| Error::XMLMissingField {
                    model: "Transaction".to_string(),
                    field: "tx_guid".to_string(),
                })?;

            for split in transaction
                .children()
                .find(|n| n.has_tag_name("splits"))
                .ok_or_else(|| Error::XMLMissingField {
                    model: "Transaction".to_string(),
                    field: "splits".to_string(),
                })?
                .children()
                .filter(|n| n.has_tag_name("split"))
            {
                let split = Arc::new(Split::try_from(tx_guid.clone(), split)?);
                split_map.insert(split.guid.clone(), split.clone());

                account_splits_map
                    .entry(split.account_guid.clone())
                    .or_default()
                    .push(split.clone());

                transaction_splits_map
                    .entry(tx_guid.clone())
                    .or_default()
                    .push(split);
            }
        }

        Ok((
            Arc::new(split_map),
            Arc::new(account_splits_map),
            Arc::new(transaction_splits_map),
        ))
    }

    fn parse_transaction_map(
        book: roxmltree::Node,
    ) -> Result<(TransactionMap, TransactionsMap), Error> {
        let mut transaction_map = HashMap::new();
        let mut currency_transactions_map: HashMap<String, Vec<Arc<Transaction>>> = HashMap::new();

        for n in book.children().filter(|n| n.has_tag_name("transaction")) {
            let transaction = Arc::new(Transaction::try_from(n)?);

            transaction_map.insert(transaction.guid.clone(), transaction.clone());

            currency_transactions_map
                .entry(transaction.currency_guid.clone())
                .or_default()
                .push(transaction);
        }

        Ok((
            Arc::new(transaction_map),
            Arc::new(currency_transactions_map),
        ))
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
pub(super) fn commodity_ref(
    node: roxmltree::Node,
    model: &str,
    field: &str,
) -> Result<String, Error> {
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
pub(super) fn parse_timestamp(text: &str) -> Result<chrono::NaiveDateTime, Error> {
    Ok(chrono::DateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S %z")?.naive_utc())
}

/// Placeholder denominator for `Default` impls; the parsers reject records
/// whose fraction element is missing, so it never reaches a value computation.
pub(super) const DENOM_ONE: NonZeroI64 = NonZeroI64::new(1).unwrap();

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
    use test_log::test;

    use super::*;

    /// Copies the sample book to a fresh temp file, optionally decompressed.
    fn temp_sample(name: &str, decompress: bool) -> PathBuf {
        let src = PathBuf::from(format!(
            "{}/tests/db/xml/complex_sample.gnucash",
            env!("CARGO_MANIFEST_DIR")
        ));
        let dir = std::env::temp_dir().join(format!("rucash-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dst = dir.join("book.gnucash");
        if decompress {
            std::fs::write(&dst, XMLQuery::gnucash_data(&src).unwrap()).unwrap();
        } else {
            std::fs::copy(&src, &dst).unwrap();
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
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_cache_reloads_when_mtime_goes_backwards() {
        let path = temp_sample("mtime", false);
        let query = XMLQuery::new(path.to_str().unwrap()).unwrap();
        let mtime = |q: &XMLQuery| q.cache.read().unwrap().file_modified_time;
        let original = mtime(&query);

        // e.g. the file was restored from a backup
        let older = original - std::time::Duration::from_hours(1);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(older)
            .unwrap();
        query.update_cache().unwrap();
        assert_eq!(mtime(&query), older);

        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn test_parse_timestamp_applies_offset() {
        let utc = chrono::NaiveDateTime::parse_from_str("2014-12-24 02:59:00", "%Y-%m-%d %H:%M:%S")
            .unwrap();
        assert_eq!(parse_timestamp("2014-12-24 02:59:00 +0000").unwrap(), utc);
        assert_eq!(parse_timestamp("2014-12-24 10:59:00 +0800").unwrap(), utc);
        assert_eq!(parse_timestamp("2014-12-23 21:59:00 -0500").unwrap(), utc);
        assert!(parse_timestamp("2014-12-24 10:59:00").is_err());
    }

    #[test]
    fn test_parse_fraction() {
        let (num, denom) = parse_fraction(Some("1000/10"), "Price", "value").unwrap();
        assert_eq!((num, denom.get()), (1000, 10));

        // zero denominator is rejected instead of panicking (decimal) or yielding inf/NaN (f64)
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

        tracing::debug!("work_dir: {:?}", std::env::current_dir());
        XMLQuery::new(path).unwrap();
    }
}
