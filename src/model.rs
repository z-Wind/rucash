mod account;
mod commodity;
mod price;
mod split;
mod transaction;

pub use account::Account;
pub use commodity::Commodity;
pub use price::Price;
pub use split::{ReconcileState, Split};
pub use transaction::Transaction;

use std::future::Future;
use std::sync::Arc;

use crate::error::Error;

/// Turns rows into models that share the same query handle.
pub(crate) fn wrap_all<Q, R, M>(
    rows: Vec<R>,
    query: &Arc<Q>,
    wrap: impl Fn(R, Arc<Q>) -> M,
) -> Vec<M> {
    rows.into_iter()
        .map(|row| wrap(row, query.clone()))
        .collect()
}

/// Resolves a reference that must exist, e.g. a split's account.
///
/// An empty `guid` or a missing row is reported as [`Error::GuidNotFound`].
/// `lookup` is not polled when `guid` is empty.
async fn required<T>(
    model: &str,
    guid: &str,
    lookup: impl Future<Output = Result<Option<T>, Error>>,
) -> Result<T, Error> {
    let not_found = || Error::GuidNotFound {
        model: model.to_string(),
        guid: guid.to_string(),
    };
    if guid.is_empty() {
        tracing::error!(model, "reference has an empty guid");
        return Err(not_found());
    }
    lookup.await?.ok_or_else(|| {
        tracing::error!(model, guid, "referenced record not found");
        not_found()
    })
}
