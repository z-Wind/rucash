//! ```rust
//! #[cfg(feature = "sqlite")]
//! {
//!     use rucash::{Book, SQLiteQuery};
//!
//!     #[tokio::main]
//!     async fn main() {
//!         let query = SQLiteQuery::new("tests/db/sqlite/complex_sample.gnucash").unwrap();
//!         let book = Book::new(query).await.unwrap();
//!         let accounts = book.accounts();
//!     }
//! }
//! ```

#![forbid(unsafe_code)]
#![warn(
    clippy::pedantic,
    missing_copy_implementations,
    missing_debug_implementations,
    //missing_docs,
    rustdoc::broken_intra_doc_links,
    trivial_numeric_casts,
    unused_allocation
)]
#![allow(clippy::missing_errors_doc)]

mod book;
mod error;
mod exchange;
mod query;
#[cfg(test)]
mod test_support;

pub mod model;

/// The number type of every amount, price and rate: exact, unlike `f64`.
pub type Num = rust_decimal::Decimal;

pub use book::Book;
pub use error::Error;
pub use query::Query;
#[cfg(feature = "mysql")]
pub use query::mysql::MySQLQuery;
#[cfg(feature = "postgresql")]
pub use query::postgresql::PostgreSQLQuery;
#[cfg(feature = "sqlite")]
pub use query::sqlite::SQLiteQuery;
#[cfg(feature = "xml")]
pub use query::xml::XMLQuery;
pub use rust_decimal::Decimal;
