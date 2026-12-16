//! Rows as stored in a `GnuCash` book, shared by every backend.
//!
//! A backend only has to fill these in: `NULL` becomes an empty string or
//! `false`, flags become `bool`, and a zero denominator is rejected, so nothing
//! above this layer deals with the quirks of a particular storage format.
//! Fractions stay as `num` / `denom`; methods such as [`PriceRow::value`] turn
//! them into a [`rust_decimal::Decimal`].
//!
//! With the `mysql` / `postgresql` features these derive [`sqlx::FromRow`], so
//! those backends' queries must return exactly these column names and types.

use chrono::NaiveDateTime;
use rust_decimal::Decimal;
use std::num::NonZeroI64;

use crate::model::ReconcileState;

#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "mysql", feature = "postgresql"), derive(sqlx::FromRow))]
pub struct AccountRow {
    pub guid: String,
    pub name: String,
    pub account_type: String,
    pub commodity_guid: String,
    pub commodity_scu: i64,
    pub non_std_scu: bool,
    pub parent_guid: String,
    pub code: String,
    pub description: String,
    pub hidden: bool,
    pub placeholder: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "mysql", feature = "postgresql"), derive(sqlx::FromRow))]
pub struct CommodityRow {
    pub guid: String,
    pub namespace: String,
    pub mnemonic: String,
    pub fullname: String,
    pub cusip: String,
    pub fraction: i64,
    pub quote_flag: bool,
    pub quote_source: String,
    pub quote_tz: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "mysql", feature = "postgresql"), derive(sqlx::FromRow))]
pub struct PriceRow {
    pub guid: String,
    pub commodity_guid: String,
    pub currency_guid: String,
    pub date: NaiveDateTime,
    pub source: String,
    pub r#type: String,
    pub value_num: i64,
    #[cfg_attr(any(feature = "mysql", feature = "postgresql"), sqlx(try_from = "i64"))]
    pub value_denom: NonZeroI64,
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "mysql", feature = "postgresql"), derive(sqlx::FromRow))]
pub struct SplitRow {
    pub guid: String,
    pub tx_guid: String,
    pub account_guid: String,
    pub memo: String,
    pub action: String,
    #[cfg_attr(
        any(feature = "mysql", feature = "postgresql"),
        sqlx(try_from = "String")
    )]
    pub reconcile_state: ReconcileState,
    /// `NULL`, or the Unix epoch some `GnuCash` versions write for "never".
    pub reconcile_date: Option<NaiveDateTime>,
    pub value_num: i64,
    #[cfg_attr(any(feature = "mysql", feature = "postgresql"), sqlx(try_from = "i64"))]
    pub value_denom: NonZeroI64,
    pub quantity_num: i64,
    #[cfg_attr(any(feature = "mysql", feature = "postgresql"), sqlx(try_from = "i64"))]
    pub quantity_denom: NonZeroI64,
    pub lot_guid: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "mysql", feature = "postgresql"), derive(sqlx::FromRow))]
pub struct TransactionRow {
    pub guid: String,
    pub currency_guid: String,
    pub num: String,
    pub post_date: NaiveDateTime,
    pub enter_date: NaiveDateTime,
    pub description: String,
}

/// Denominator of the `Default` rows; parsers reject records without a fraction,
/// so it never reaches a value computation.
const ONE: NonZeroI64 = NonZeroI64::new(1).unwrap();

impl Default for PriceRow {
    fn default() -> Self {
        Self {
            guid: String::new(),
            commodity_guid: String::new(),
            currency_guid: String::new(),
            date: NaiveDateTime::default(),
            source: String::new(),
            r#type: String::new(),
            value_num: 0,
            value_denom: ONE,
        }
    }
}

impl Default for SplitRow {
    fn default() -> Self {
        Self {
            guid: String::new(),
            tx_guid: String::new(),
            account_guid: String::new(),
            memo: String::new(),
            action: String::new(),
            reconcile_state: ReconcileState::default(),
            reconcile_date: None,
            value_num: 0,
            value_denom: ONE,
            quantity_num: 0,
            quantity_denom: ONE,
            lot_guid: String::new(),
        }
    }
}

/// The total `quantity_num` of an account's splits that share one
/// `quantity_denom`. Summing the numerators exactly (in integers) and dividing
/// once keeps the result free of per-split rounding.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "mysql", feature = "postgresql"), derive(sqlx::FromRow))]
pub struct QuantitySumRow {
    pub num: i64,
    #[cfg_attr(any(feature = "mysql", feature = "postgresql"), sqlx(try_from = "i64"))]
    pub denom: NonZeroI64,
}

/// A cheap summary of the price table that changes whenever prices are added,
/// removed or edited (apart from coincidences that cancel out exactly), so two
/// equal fingerprints mean the prices are, in practice, the same.
///
/// The checksum is the sum of `value_num % 1000003 + value_denom % 1000003`
/// over all prices; every backend must compute it exactly this way.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
#[cfg_attr(any(feature = "mysql", feature = "postgresql"), derive(sqlx::FromRow))]
pub struct PriceFingerprint {
    pub count: i64,
    pub newest: Option<NaiveDateTime>,
    pub checksum: i64,
}

impl PriceFingerprint {
    /// Modulus applied to each fraction part before summing, so the sum cannot overflow.
    pub const CHECKSUM_MODULUS: i64 = 1_000_003;

    /// What the fingerprint of `prices` is; the SQL backends compute the same in the database.
    pub fn of<'a>(prices: impl IntoIterator<Item = &'a PriceRow>) -> Self {
        let mut fingerprint = Self {
            count: 0,
            newest: None,
            checksum: 0,
        };
        for price in prices {
            fingerprint.count += 1;
            fingerprint.newest = fingerprint.newest.max(Some(price.date));
            fingerprint.checksum += price.value_num % Self::CHECKSUM_MODULUS
                + price.value_denom.get() % Self::CHECKSUM_MODULUS;
        }
        fingerprint
    }
}

/// `num / denom` as an exact decimal.
fn ratio(num: i64, denom: NonZeroI64) -> Decimal {
    Decimal::new(num, 0) / Decimal::new(denom.get(), 0)
}

impl PriceRow {
    /// The price: how much currency one unit of the commodity is worth.
    #[must_use]
    pub fn value(&self) -> Decimal {
        ratio(self.value_num, self.value_denom)
    }
}

impl SplitRow {
    /// The amount in the transaction's currency.
    #[must_use]
    pub fn value(&self) -> Decimal {
        ratio(self.value_num, self.value_denom)
    }

    /// The amount in the account's commodity.
    #[must_use]
    pub fn quantity(&self) -> Decimal {
        ratio(self.quantity_num, self.quantity_denom)
    }
}

impl QuantitySumRow {
    /// The total quantity.
    #[must_use]
    pub fn total(&self) -> Decimal {
        ratio(self.num, self.denom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nz(n: i64) -> NonZeroI64 {
        NonZeroI64::new(n).unwrap()
    }

    fn price(num: i64, denom: i64) -> PriceRow {
        PriceRow {
            guid: String::new(),
            commodity_guid: String::new(),
            currency_guid: String::new(),
            date: NaiveDateTime::default(),
            source: String::new(),
            r#type: String::new(),
            value_num: num,
            value_denom: nz(denom),
        }
    }

    fn split(value: (i64, i64), quantity: (i64, i64)) -> SplitRow {
        SplitRow {
            guid: String::new(),
            tx_guid: String::new(),
            account_guid: String::new(),
            memo: String::new(),
            action: String::new(),
            reconcile_state: ReconcileState::default(),
            reconcile_date: None,
            value_num: value.0,
            value_denom: nz(value.1),
            quantity_num: quantity.0,
            quantity_denom: nz(quantity.1),
            lot_guid: String::new(),
        }
    }

    #[test]
    fn price_value_is_num_over_denom() {
        assert_eq!(price(3, 2).value(), Decimal::new(15, 1));
    }

    #[test]
    fn split_value_and_quantity_use_their_own_fractions() {
        let split = split((150, 100), (-7, 100));
        assert_eq!(split.value(), Decimal::new(15, 1));
        assert_eq!(split.quantity(), Decimal::new(-7, 2));
    }

    #[test]
    fn quantity_sum_total() {
        let sum = QuantitySumRow {
            num: 220,
            denom: nz(100),
        };
        assert_eq!(sum.total(), Decimal::new(22, 1));
    }

    fn dated(date: &str, num: i64, denom: i64) -> PriceRow {
        PriceRow {
            date: NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S").unwrap(),
            ..price(num, denom)
        }
    }

    #[test]
    fn fingerprint_of_no_prices_is_empty() {
        let fingerprint = PriceFingerprint::of([]);
        assert_eq!(fingerprint.count, 0);
        assert_eq!(fingerprint.newest, None);
        assert_eq!(fingerprint.checksum, 0);
    }

    #[test]
    fn fingerprint_changes_when_a_price_is_added_edited_or_redated() {
        let base = [
            dated("2020-01-01 00:00:00", 3, 2),
            dated("2021-01-01 00:00:00", 7, 1),
        ];
        let original = PriceFingerprint::of(&base);
        assert_eq!(original.count, 2);
        assert_eq!(original.newest, Some(base[1].date));
        assert_eq!(original.checksum, 3 + 2 + 7 + 1);

        let same = [base[1].clone(), base[0].clone()];
        assert_eq!(PriceFingerprint::of(&same), original, "order is irrelevant");

        let added = [base[0].clone(), base[1].clone(), base[0].clone()];
        assert_ne!(PriceFingerprint::of(&added), original);

        let edited = [base[0].clone(), dated("2021-01-01 00:00:00", 8, 1)];
        assert_ne!(PriceFingerprint::of(&edited), original);

        let redated = [base[0].clone(), dated("2022-01-01 00:00:00", 7, 1)];
        assert_ne!(PriceFingerprint::of(&redated), original);

        let removed = [base[0].clone()];
        assert_ne!(PriceFingerprint::of(&removed), original);
    }

    #[test]
    fn fingerprint_checksum_cannot_overflow() {
        let prices = vec![price(i64::MAX, i64::MAX); 1000];
        let fingerprint = PriceFingerprint::of(&prices);
        assert_eq!(fingerprint.count, 1000);
        assert!(fingerprint.checksum > 0);
    }

    #[test]
    fn negative_denominator_flips_the_sign() {
        assert_eq!(ratio(5, nz(-2)), Decimal::new(-25, 1));
    }

    #[test]
    fn ratio_is_exact_for_decimal_fractions_and_close_for_the_rest() {
        assert_eq!(ratio(1, nz(8)), Decimal::new(125, 3));
        assert!((ratio(1, nz(3)) * Decimal::from(3) - Decimal::ONE).abs() < Decimal::new(1, 20));
    }

    #[test]
    fn extreme_values_do_not_panic() {
        assert_eq!(ratio(i64::MAX, nz(i64::MAX)), Decimal::ONE);
        assert_eq!(ratio(i64::MIN, nz(1)), Decimal::from(i64::MIN));
        assert_eq!(ratio(i64::MIN, nz(-1)), -Decimal::from(i64::MIN));
        assert!(ratio(1, nz(i64::MAX)) > Decimal::ZERO);
    }
}
