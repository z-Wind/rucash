//! Shared helpers for unit tests against `tests/db/*/complex_sample.gnucash`.
//!
//! A test is written once as a generic `async fn check<Q: Query>(query: Q, f: &Fixture)`
//! and [`backend_tests!`] runs it against every enabled backend.

#[cfg(feature = "mysql")]
use crate::MySQLQuery;
#[cfg(feature = "postgresql")]
use crate::PostgreSQLQuery;
#[cfg(feature = "sqlite")]
use crate::SQLiteQuery;
#[cfg(feature = "xml")]
use crate::XMLQuery;
use chrono::NaiveDateTime;

/// Values in `complex_sample.gnucash` that differ between backends.
///
/// The SQL backends share GUIDs. XML has no commodity GUIDs (it uses
/// `namespace::mnemonic`), has no "Template Root" account, lists the
/// `template` commodity and stores no fullname/cusip for currencies.
pub(crate) struct Fixture {
    pub accounts: usize,
    pub commodities: usize,
    pub eur: &'static str,
    pub aed: &'static str,
    pub adf: &'static str,
    pub foo: &'static str,
    pub usd: &'static str,
    pub eur_fullname: &'static str,
    pub eur_cusip: &'static str,
}

#[cfg(any(feature = "sqlite", feature = "mysql", feature = "postgresql"))]
pub(crate) const SQL: Fixture = Fixture {
    accounts: 21,
    commodities: 5,
    eur: "346629655191dcf59a7e2c2a85b70f69",
    aed: "5f586908098232e67edb1371408bfaa8",
    adf: "d821d6776fde9f7c2d01b67876406fd3",
    foo: "069410ffec45a41a218bba474093d466",
    usd: "1e5d65e2726a5d4595741cb204992991",
    eur_fullname: "Euro",
    eur_cusip: "978",
};

#[cfg(feature = "xml")]
pub(crate) const XML: Fixture = Fixture {
    accounts: 20,
    commodities: 6,
    eur: "CURRENCY::EUR",
    aed: "CURRENCY::AED",
    adf: "CURRENCY::ADF",
    foo: "NASDAQ::FOO",
    usd: "CURRENCY::USD",
    eur_fullname: "",
    eur_cusip: "",
};

// Records whose GUIDs are the same in every backend.
pub(crate) const ASSET: &str = "fcd795021c976ba75621ec39e75f6214";
pub(crate) const CURRENT: &str = "3bc319753945b6dba3e1928abed49e35";
pub(crate) const ROOT: &str = "00622dda21937b29e494179de5013f82";
pub(crate) const CASH: &str = "93fc043c3062aaa1297b30e543d2cd0d";
pub(crate) const PRICE: &str = "0d6684f44fb018e882de76094ed9c433";
pub(crate) const SPLIT: &str = "de832fe97e37811a7fff7e28b3a43425";
pub(crate) const TRANSACTION: &str = "6c8876003c4a6026e38e3afb67d6f2b1";

/// Asserts `actual == expected`, where `expected` is a decimal literal.
#[track_caller]
pub(crate) fn assert_num(actual: Decimal, expected: &str) {
    assert_eq!(actual, expected.parse::<Decimal>().unwrap());
}

/// Parses `YYYY-mm-dd HH:MM:SS`.
pub(crate) fn datetime(s: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap()
}

#[cfg(feature = "sqlite")]
pub(crate) fn sqlite_uri() -> String {
    format!(
        "{}/tests/db/sqlite/complex_sample.gnucash",
        env!("CARGO_MANIFEST_DIR")
    )
}

#[cfg(feature = "mysql")]
pub(crate) const MYSQL_URI: &str = "mysql://user:secret@localhost/complex_sample.gnucash";

#[cfg(feature = "postgresql")]
pub(crate) const POSTGRESQL_URI: &str =
    "postgresql://user:secret@localhost:5432/complex_sample.gnucash";

#[cfg(feature = "xml")]
pub(crate) fn xml_path() -> String {
    format!(
        "{}/tests/db/xml/complex_sample.gnucash",
        env!("CARGO_MANIFEST_DIR")
    )
}

// A fresh handle per test: sqlx pools are tied to the runtime that created
// them, and every `#[tokio::test]` has its own runtime.

#[cfg(feature = "sqlite")]
#[allow(clippy::unused_async)]
pub(crate) async fn sqlite() -> SQLiteQuery {
    SQLiteQuery::new(&sqlite_uri()).unwrap()
}

#[cfg(feature = "mysql")]
pub(crate) async fn mysql() -> MySQLQuery {
    MySQLQuery::new(MYSQL_URI).await.unwrap()
}

#[cfg(feature = "postgresql")]
pub(crate) async fn postgresql() -> PostgreSQLQuery {
    PostgreSQLQuery::new(POSTGRESQL_URI).await.unwrap()
}

#[cfg(feature = "xml")]
#[allow(clippy::unused_async)]
pub(crate) async fn xml() -> XMLQuery {
    XMLQuery::new(&xml_path()).unwrap()
}

/// Generates, for each enabled backend, a module `sqlite`/`mysql`/
/// `postgresql`/`xml` with one test per listed check. Each test calls
/// `super::check(query, &fixture)` with a fresh query handle.
macro_rules! backend_tests {
    ($($check:ident),* $(,)?) => {
        $crate::test_support::backend_tests!(@backend "sqlite", sqlite, SQL; $($check),*);
        $crate::test_support::backend_tests!(@backend "mysql", mysql, SQL; $($check),*);
        $crate::test_support::backend_tests!(@backend "postgresql", postgresql, SQL; $($check),*);
        $crate::test_support::backend_tests!(@backend "xml", xml, XML; $($check),*);
    };
    (@backend $feature:literal, $backend:ident, $fixture:ident; $($check:ident),*) => {
        #[cfg(feature = $feature)]
        mod $backend {
            $(
                #[test_log::test(tokio::test)]
                async fn $check() {
                    let query = $crate::test_support::$backend().await;
                    super::$check(query, &$crate::test_support::$fixture).await;
                }
            )*
        }
    };
}
pub(crate) use backend_tests;
use rust_decimal::Decimal;
