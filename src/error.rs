#[derive(thiserror::Error, Debug)]
#[non_exhaustive]
pub enum Error {
    #[error("No book found: {0}")]
    NoBook(String),
    #[error("No {model} found for GUID: {guid}")]
    GuidNotFound { model: String, guid: String },
    #[error("Multiple {model} found for name: {name}")]
    NameMultipleFound { model: String, name: String },
    #[error("Exchange graph not available")]
    NoExchangeGraph,
    #[error("No exchange rate from {from} to {to}")]
    NoExchangeRate { from: String, to: String },
    #[error("Account {guid} has no commodity; choose the target commodity with `balance_in`")]
    AccountWithoutCommodity { guid: String },
    #[error("Invalid reconcile state: {0:?}")]
    InvalidReconcileState(String),
    #[error("Internal system error: {0}")]
    Internal(String),

    #[error("I/O error: {0}")]
    IO(#[from] std::io::Error),

    #[cfg(any(feature = "postgresql", feature = "mysql"))]
    #[error("SQLx error: {0}")]
    Sql(#[from] sqlx::Error),

    #[cfg(feature = "sqlite")]
    #[error("rusqlite error: {0}")]
    Rusqlite(#[from] rusqlite::Error),
    #[cfg(feature = "sqlite")]
    #[error("r2d2 error: {0}")]
    R2d2(#[from] r2d2::Error),

    #[cfg(feature = "xml")]
    #[error("roxmltree error: {0}")]
    XML(#[from] roxmltree::Error),
    #[cfg(feature = "xml")]
    #[error("XML Missing required field '{field}' for {model}")]
    XMLMissingField { model: String, field: String },
    #[cfg(feature = "xml")]
    #[error("Parse int error: {0}")]
    ParseInt(#[from] std::num::ParseIntError),
    #[cfg(feature = "xml")]
    #[error("Chrono parse error: {0}")]
    ChronoParse(#[from] chrono::ParseError),
}
