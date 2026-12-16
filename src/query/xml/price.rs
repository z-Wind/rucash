// ref: https://wiki.gnucash.org/wiki/GnuCash_XML_format

use roxmltree::Node;
use tracing::instrument;

use super::XMLQuery;
use crate::error::Error;
use crate::query::PriceQ;
use crate::query::row::{PriceFingerprint, PriceRow};

impl TryFrom<Node<'_, '_>> for PriceRow {
    type Error = Error;
    fn try_from(n: Node) -> Result<Self, Error> {
        let mut price = Self::default();
        let mut has_value = false;
        for child in n.children() {
            match child.tag_name().name() {
                "id" => {
                    price.guid = child
                        .text()
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Price".to_string(),
                            field: "guid".to_string(),
                        })?
                        .to_string();
                }
                "commodity" => {
                    price.commodity_guid = super::commodity_ref(child, "Price", "commodity")?;
                }
                "currency" => {
                    price.currency_guid = super::commodity_ref(child, "Price", "currency")?;
                }
                "time" => {
                    price.date = child
                        .children()
                        .find(|n| n.has_tag_name("date"))
                        .and_then(|n| n.text())
                        .map(super::parse_timestamp)
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Price".to_string(),
                            field: "time".to_string(),
                        })??;
                }
                "source" => {
                    price.source = child.text().unwrap_or_default().to_string();
                }
                "type" => {
                    price.r#type = child.text().unwrap_or_default().to_string();
                }
                "value" => {
                    (price.value_num, price.value_denom) =
                        super::parse_fraction(child.text(), "Price", "value")?;
                    has_value = true;
                }
                _ => {}
            }
        }

        if !has_value {
            return Err(Error::XMLMissingField {
                model: "Price".to_string(),
                field: "value".to_string(),
            });
        }

        Ok(price)
    }
}

impl PriceQ for XMLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<PriceRow>, Error> {
        Ok(super::values(&self.cache()?.prices))
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<PriceRow>, Error> {
        Ok(super::get(&self.cache()?.prices, guid))
    }

    #[instrument(skip(self))]
    async fn commodity(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        Ok(super::group(&self.cache()?.commodity_prices, guid))
    }

    #[instrument(skip(self))]
    async fn currency(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        Ok(super::group(&self.cache()?.currency_prices, guid))
    }

    #[instrument(skip(self))]
    async fn commodity_or_currency(&self, guid: &str) -> Result<Vec<PriceRow>, Error> {
        // One snapshot for both lookups, so they see the same file version.
        let cache = self.cache()?;
        let mut prices = super::group(&cache.commodity_prices, guid);
        // Like SQL's `OR`, a price whose commodity and currency are both `guid`
        // is returned once.
        prices.extend(
            super::group(&cache.currency_prices, guid)
                .into_iter()
                .filter(|p| p.commodity_guid != guid),
        );
        Ok(prices)
    }

    #[instrument(skip(self))]
    async fn latest(&self) -> Result<Vec<PriceRow>, Error> {
        Ok(self
            .cache()?
            .latest_prices
            .iter()
            .map(|p| PriceRow::clone(p))
            .collect())
    }

    #[instrument(skip(self))]
    async fn fingerprint(&self) -> Result<PriceFingerprint, Error> {
        Ok(PriceFingerprint::of(
            self.cache()?.prices.values().map(|p| &**p),
        ))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use roxmltree::Document;
    use test_log::test;

    use super::*;

    fn parse_price_value(value: &str) -> Result<PriceRow, Error> {
        let data = format!(
            r#"<price xmlns:price="http://www.gnucash.org/XML/price">
                <price:id type="guid">0d6684f44fb018e882de76094ed9c433</price:id>
                {value}
            </price>"#
        );
        let doc = Document::parse(&data).unwrap();
        PriceRow::try_from(doc.root_element())
    }

    #[test]
    fn test_try_from_element_invalid_value() {
        assert!(parse_price_value("<price:value>3/2</price:value>").is_ok());
        assert!(matches!(
            parse_price_value("<price:value>3/0</price:value>"),
            Err(Error::ParseInt(_))
        ));
        assert!(matches!(
            parse_price_value(""),
            Err(Error::XMLMissingField { field, .. }) if field == "value"
        ));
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
            <price>
                <price:id type="guid">0d6684f44fb018e882de76094ed9c433</price:id>
                <price:commodity>
                    <cmdty:space>CURRENCY</cmdty:space>
                    <cmdty:id>ADF</cmdty:id>
                </price:commodity>
                <price:currency>
                    <cmdty:space>CURRENCY</cmdty:space>
                    <cmdty:id>AED</cmdty:id>
                </price:currency>
                <price:time>
                    <ts:date>2018-02-20 23:00:00 +0000</ts:date>
                </price:time>
                <price:source>user:price-editor</price:source>
                <price:type>unknown</price:type>
                <price:value>3/2</price:value>
            </price>
            </gnc-v2>
            "#;

        let doc = Document::parse(data).unwrap();
        let n = doc.descendants().find(|n| n.has_tag_name("price")).unwrap();

        let price = PriceRow::try_from(n).unwrap();

        assert_eq!(price.guid, "0d6684f44fb018e882de76094ed9c433");
        assert_eq!(price.commodity_guid, "CURRENCY::ADF");
        assert_eq!(price.currency_guid, "CURRENCY::AED");
        assert_eq!(
            price.date.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2018-02-20 23:00:00"
        );
        assert_eq!(price.source, "user:price-editor");
        assert_eq!(price.r#type, "unknown");
        assert_eq!(price.value_num, 3);
        assert_eq!(price.value_denom.get(), 2);
    }
}
