// ref: https://wiki.gnucash.org/wiki/GnuCash_XML_format

use roxmltree::Node;
use std::collections::BTreeMap;
use std::num::NonZeroI64;
use std::sync::Arc;
use tracing::instrument;

use super::XMLQuery;
use crate::error::Error;
use crate::query::SplitQ;
use crate::query::row::{QuantitySumRow, SplitRow};

impl SplitRow {
    pub(super) fn try_from(tx_guid: String, n: Node) -> Result<Self, Error> {
        let mut split = Self {
            tx_guid,
            ..Self::default()
        };
        let mut has_value = false;
        let mut has_quantity = false;

        for child in n.children() {
            match child.tag_name().name() {
                "id" => {
                    split.guid = child
                        .text()
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Split".to_string(),
                            field: "guid".to_string(),
                        })?
                        .to_string();
                }
                "account" => {
                    split.account_guid = child
                        .text()
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Split".to_string(),
                            field: "account_guid".to_string(),
                        })?
                        .to_string();
                }
                "memo" => {
                    split.memo = child.text().map_or_default(ToString::to_string);
                }
                "action" => {
                    split.action = child.text().map_or_default(ToString::to_string);
                }
                "reconciled-state" => {
                    split.reconcile_state = child
                        .text()
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Split".to_string(),
                            field: "reconciled-state".to_string(),
                        })?
                        .parse()?;
                }
                "reconcile-date" => {
                    split.reconcile_date = child
                        .first_element_child()
                        .and_then(|ts| ts.text())
                        .map(super::parse_timestamp)
                        .transpose()?;
                }
                "value" => {
                    (split.value_num, split.value_denom) =
                        super::parse_fraction(child.text(), "Split", "value")?;
                    has_value = true;
                }
                "quantity" => {
                    (split.quantity_num, split.quantity_denom) =
                        super::parse_fraction(child.text(), "Split", "quantity")?;
                    has_quantity = true;
                }
                _ => {}
            }
        }

        for (seen, field) in [(has_value, "value"), (has_quantity, "quantity")] {
            if !seen {
                return Err(Error::XMLMissingField {
                    model: "Split".to_string(),
                    field: field.to_string(),
                });
            }
        }

        Ok(split)
    }
}

impl SplitQ for XMLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<SplitRow>, Error> {
        Ok(super::values(&self.cache()?.splits))
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<SplitRow>, Error> {
        Ok(super::get(&self.cache()?.splits, guid))
    }

    #[instrument(skip(self))]
    async fn account(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        Ok(super::group(&self.cache()?.account_splits, guid))
    }

    #[instrument(skip(self))]
    async fn transaction(&self, guid: &str) -> Result<Vec<SplitRow>, Error> {
        Ok(super::group(&self.cache()?.transaction_splits, guid))
    }

    #[instrument(skip(self))]
    async fn quantity_sums(&self, account_guid: &str) -> Result<Vec<QuantitySumRow>, Error> {
        let cache = self.cache()?;
        sum_quantities(cache.account_splits.get(account_guid).into_iter().flatten())
    }
}

/// Exact totals of the splits' quantities, one entry per `quantity_denom`.
fn sum_quantities<'a>(
    splits: impl IntoIterator<Item = &'a Arc<SplitRow>>,
) -> Result<Vec<QuantitySumRow>, Error> {
    let mut sums: BTreeMap<NonZeroI64, i64> = BTreeMap::new();
    for split in splits {
        let sum = sums.entry(split.quantity_denom).or_default();
        *sum = sum
            .checked_add(split.quantity_num)
            .ok_or_else(|| Error::Internal("split quantity sum overflows i64".to_string()))?;
    }
    Ok(sums
        .into_iter()
        .map(|(denom, num)| QuantitySumRow { num, denom })
        .collect())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use roxmltree::Document;
    use test_log::test;

    use crate::model::ReconcileState;

    use super::*;

    fn split(num: i64, denom: i64) -> Arc<SplitRow> {
        Arc::new(SplitRow {
            guid: String::new(),
            tx_guid: String::new(),
            account_guid: String::new(),
            memo: String::new(),
            action: String::new(),
            reconcile_state: ReconcileState::default(),
            reconcile_date: None,
            value_num: 0,
            value_denom: NonZeroI64::MIN,
            quantity_num: num,
            quantity_denom: NonZeroI64::new(denom).unwrap(),
            lot_guid: String::new(),
        })
    }

    fn sums(splits: &[Arc<SplitRow>]) -> Result<Vec<(i64, i64)>, Error> {
        sum_quantities(splits).map(|rows| rows.iter().map(|r| (r.num, r.denom.get())).collect())
    }

    #[test]
    fn test_sum_quantities_groups_by_denominator() {
        let splits = [split(100, 100), split(-30, 100), split(5, 1), split(7, 1)];
        assert_eq!(sums(&splits).unwrap(), [(12, 1), (70, 100)]);
    }

    #[test]
    fn test_sum_quantities_of_nothing_is_empty() {
        assert_eq!(sums(&[]).unwrap(), [] as [(i64, i64); 0]);
    }

    #[test]
    fn test_sum_quantities_keeps_exact_zero_totals() {
        assert_eq!(sums(&[split(5, 100), split(-5, 100)]).unwrap(), [(0, 100)]);
    }

    #[test]
    fn test_sum_quantities_overflow_is_an_error() {
        let splits = [split(i64::MAX, 100), split(1, 100)];
        assert!(matches!(sums(&splits), Err(Error::Internal(_))));
        // different denominators are separate totals and cannot overflow each other
        let splits = [split(i64::MAX, 100), split(1, 10)];
        assert_eq!(sums(&splits).unwrap(), [(1, 10), (i64::MAX, 100)]);
    }

    #[test]
    fn test_try_from_element() {
        let data = r#"<?xml version="1.0" encoding="utf-8" ?>
                <gnc-v2
                    xmlns:gnc="http://www.gnucash.org/XML/gnc"
                    xmlns:act="http://www.gnucash.org/XML/act"
                    xmlns:book="http://www.gnucash.org/XML/book"
                    xmlns:cd="http://www.gnucash.org/XML/cd"
                    xmlns:cmdty="http://www.gnucash.org/XML/cmdty"
                    xmlns:price="http://www.gnucash.org/XML/price"
                    xmlns:slot="http://www.gnucash.org/XML/slot"
                    xmlns:split="http://www.gnucash.org/XML/split"
                    xmlns:sx="http://www.gnucash.org/XML/sx"
                    xmlns:trn="http://www.gnucash.org/XML/trn"
                    xmlns:ts="http://www.gnucash.org/XML/ts"
                    xmlns:fs="http://www.gnucash.org/XML/fs"
                    xmlns:bgt="http://www.gnucash.org/XML/bgt"
                    xmlns:recurrence="http://www.gnucash.org/XML/recurrence"
                    xmlns:lot="http://www.gnucash.org/XML/lot"
                    xmlns:addr="http://www.gnucash.org/XML/addr"
                    xmlns:billterm="http://www.gnucash.org/XML/billterm"
                    xmlns:bt-days="http://www.gnucash.org/XML/bt-days"
                    xmlns:bt-prox="http://www.gnucash.org/XML/bt-prox"
                    xmlns:cust="http://www.gnucash.org/XML/cust"
                    xmlns:employee="http://www.gnucash.org/XML/employee"
                    xmlns:entry="http://www.gnucash.org/XML/entry"
                    xmlns:invoice="http://www.gnucash.org/XML/invoice"
                    xmlns:job="http://www.gnucash.org/XML/job"
                    xmlns:order="http://www.gnucash.org/XML/order"
                    xmlns:owner="http://www.gnucash.org/XML/owner"
                    xmlns:taxtable="http://www.gnucash.org/XML/taxtable"
                    xmlns:tte="http://www.gnucash.org/XML/tte"
                    xmlns:vendor="http://www.gnucash.org/XML/vendor">
                    <trn:split>
                        <split:id type="guid">de832fe97e37811a7fff7e28b3a43425</split:id>
                        <split:reconciled-state>y</split:reconciled-state>
                        <split:reconcile-date>
                            <ts:date>2013-01-23 15:59:59 +0000</ts:date>
                        </split:reconcile-date>
                        <split:value>15000/100</split:value>
                        <split:quantity>15000/100</split:quantity>
                        <split:account type="guid">93fc043c3062aaa1297b30e543d2cd0d</split:account>
                    </trn:split>
                </gnc-v2>
                "#;

        let doc = Document::parse(data).unwrap();
        let n = doc.descendants().find(|n| n.has_tag_name("split")).unwrap();

        let split =
            SplitRow::try_from(String::from("6c8876003c4a6026e38e3afb67d6f2b1"), n).unwrap();

        assert_eq!(split.guid, "de832fe97e37811a7fff7e28b3a43425");
        assert_eq!(split.tx_guid, "6c8876003c4a6026e38e3afb67d6f2b1");
        assert_eq!(split.account_guid, "93fc043c3062aaa1297b30e543d2cd0d");
        assert_eq!(split.memo, "");
        assert_eq!(split.action, "");
        assert_eq!(split.reconcile_state, ReconcileState::Reconciled);
        assert_eq!(
            split.reconcile_date,
            Some("2013-01-23T15:59:59".parse().unwrap(),)
        );
        assert_eq!(split.value_num, 15000);
        assert_eq!(split.value_denom.get(), 100);
        assert_eq!(split.quantity_num, 15000);
        assert_eq!(split.quantity_denom.get(), 100);
        assert_eq!(split.lot_guid, "");
    }
}
