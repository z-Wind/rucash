use chrono::{DateTime, NaiveDateTime};
use std::sync::Arc;
use tracing::instrument;

use super::required;
use crate::error::Error;
use crate::model::{Account, Transaction};
use crate::query::row::SplitRow;
use crate::query::{AccountQ, Query, TransactionQ, fraction};

/// Reconciliation state of a split, as stored by `GnuCash` (`n`/`c`/`y`/`f`/`v`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ReconcileState {
    /// `n`: not reconciled.
    #[default]
    NotReconciled,
    /// `c`: cleared.
    Cleared,
    /// `y`: reconciled.
    Reconciled,
    /// `f`: frozen.
    Frozen,
    /// `v`: voided.
    Voided,
}

impl ReconcileState {
    /// The single-letter code `GnuCash` stores.
    #[must_use]
    pub const fn code(self) -> char {
        match self {
            Self::NotReconciled => 'n',
            Self::Cleared => 'c',
            Self::Reconciled => 'y',
            Self::Frozen => 'f',
            Self::Voided => 'v',
        }
    }
}

impl std::str::FromStr for ReconcileState {
    type Err = Error;

    /// Parses a `GnuCash` reconcile code, accepting either case.
    fn from_str(s: &str) -> Result<Self, Error> {
        match s {
            "n" | "N" => Ok(Self::NotReconciled),
            "c" | "C" => Ok(Self::Cleared),
            "y" | "Y" => Ok(Self::Reconciled),
            "f" | "F" => Ok(Self::Frozen),
            "v" | "V" => Ok(Self::Voided),
            _ => Err(Error::InvalidReconcileState(s.to_string())),
        }
    }
}

impl TryFrom<String> for ReconcileState {
    type Error = Error;

    fn try_from(s: String) -> Result<Self, Error> {
        s.parse()
    }
}

#[derive(Clone, Debug)]
pub struct Split<Q>
where
    Q: Query,
{
    query: Arc<Q>,

    pub guid: String,
    pub tx_guid: String,
    pub account_guid: String,
    pub memo: String,
    pub action: String,
    pub reconcile_state: ReconcileState,
    pub reconcile_datetime: Option<NaiveDateTime>,
    pub value: crate::Decimal,
    pub quantity: crate::Decimal,
    pub lot_guid: String,
}

impl<Q> Split<Q>
where
    Q: Query,
{
    pub(crate) fn from_row(row: SplitRow, query: Arc<Q>) -> Self {
        // `GnuCash` writes the Unix epoch for "never reconciled" in SQL books.
        let reconcile_datetime = row
            .reconcile_date
            .filter(|d| d.and_utc() != DateTime::UNIX_EPOCH);
        Self {
            query,

            guid: row.guid,
            tx_guid: row.tx_guid,
            account_guid: row.account_guid,
            memo: row.memo,
            action: row.action,
            reconcile_state: row.reconcile_state,
            reconcile_datetime,
            lot_guid: row.lot_guid,
            value: fraction(row.value_num, row.value_denom),
            quantity: fraction(row.quantity_num, row.quantity_denom),
        }
    }

    #[instrument(skip(self), fields(split_guid = %self.guid, tx_guid = %self.tx_guid))]
    pub async fn transaction(&self) -> Result<Transaction<Q>, Error> {
        let guid = &self.tx_guid;
        let item = required("Transaction", guid, TransactionQ::guid(&*self.query, guid)).await?;
        Ok(Transaction::from_row(item, self.query.clone()))
    }

    #[instrument(skip(self), fields(split_guid = %self.guid, account_guid = %self.account_guid))]
    pub async fn account(&self) -> Result<Account<Q>, Error> {
        let guid = &self.account_guid;
        let item = required("Account", guid, AccountQ::guid(&*self.query, guid)).await?;
        Ok(Account::from_row(item, self.query.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Book;
    use crate::query::SplitQ;
    use crate::test_support::{CASH, Fixture, SPLIT, TRANSACTION, assert_num, backend_tests};

    #[test]
    fn test_reconcile_state_codes() {
        for (code, state) in [
            ("n", ReconcileState::NotReconciled),
            ("c", ReconcileState::Cleared),
            ("y", ReconcileState::Reconciled),
            ("f", ReconcileState::Frozen),
            ("v", ReconcileState::Voided),
        ] {
            assert_eq!(code.parse::<ReconcileState>().unwrap(), state);
            assert_eq!(
                code.to_uppercase().parse::<ReconcileState>().unwrap(),
                state
            );
            assert_eq!(state.code().to_string(), code);
        }
        assert!(matches!(
            "x".parse::<ReconcileState>(),
            Err(Error::InvalidReconcileState(s)) if s == "x"
        ));
        assert!("".parse::<ReconcileState>().is_err());
    }
    async fn from_with_query<Q: Query>(q: Q, _: &Fixture) {
        let item = SplitQ::guid(&q, SPLIT).await.unwrap().unwrap();
        let s = Split::from_row(item.clone(), Arc::new(q));

        assert_eq!(s.guid, item.guid);
        assert_eq!(s.tx_guid, item.tx_guid);
        assert_eq!(s.account_guid, item.account_guid);
        assert_eq!(s.memo, item.memo);
        assert_eq!(s.action, item.action);
        assert_eq!(s.reconcile_state, item.reconcile_state);
        // The row may hold the Unix epoch for "never"; the model hides it.
        assert_eq!(s.reconcile_datetime, None);
        assert_eq!(s.lot_guid, item.lot_guid);
        assert_num(s.value, "150");
        assert_num(s.quantity, "150");
    }

    async fn relations<Q: Query>(q: Q, _: &Fixture) {
        let book = Book::new(q).await.unwrap();
        let splits = book.splits().await.unwrap();
        let split = splits.iter().find(|s| s.guid == SPLIT).unwrap();

        let transaction = split.transaction().await.unwrap();
        assert_eq!(transaction.guid, TRANSACTION);
        assert_eq!(transaction.description, "income 1");

        let account = split.account().await.unwrap();
        assert_eq!(account.guid, CASH);
        assert_eq!(account.name, "Cash");
    }

    backend_tests!(from_with_query, relations);
}
