// ref: https://wiki.gnucash.org/wiki/GnuCash_XML_format

use chrono::NaiveDateTime;
use roxmltree::Node;
#[cfg(feature = "decimal")]
use rust_decimal::Decimal;
use std::num::NonZeroI64;
use std::sync::Arc;
use tracing::instrument;

use super::XMLQuery;
use crate::error::Error;
use crate::query::{PriceQ, PriceT};

#[derive(Clone, Debug, Eq, PartialEq, PartialOrd, Hash)]
pub struct Price {
    pub guid: String,
    pub commodity_guid: String,
    pub currency_guid: String,
    pub date: NaiveDateTime,
    pub source: Option<String>,
    pub r#type: Option<String>,
    pub value_num: i64,
    pub value_denom: NonZeroI64,
}

impl Default for Price {
    fn default() -> Self {
        Self {
            guid: String::default(),
            commodity_guid: String::default(),
            currency_guid: String::default(),
            date: NaiveDateTime::default(),
            source: None,
            r#type: None,
            value_num: 0,
            value_denom: super::DENOM_ONE,
        }
    }
}

impl XMLQuery {
    fn price_map(&self) -> Result<super::PriceMap, Error> {
        self.update_cache()?;

        let cache = self
            .cache
            .read()
            .map_err(|e| Error::Internal(format!("Cache lock poisoned: {e}")))?;

        Ok(Arc::clone(&cache.prices))
    }

    fn commodity_prices_map(&self) -> Result<super::PricesMap, Error> {
        self.update_cache()?;

        let cache = self
            .cache
            .read()
            .map_err(|e| Error::Internal(format!("Cache lock poisoned: {e}")))?;

        Ok(Arc::clone(&cache.commodity_prices))
    }

    fn currency_prices_map(&self) -> Result<super::PricesMap, Error> {
        self.update_cache()?;

        let cache = self
            .cache
            .read()
            .map_err(|e| Error::Internal(format!("Cache lock poisoned: {e}")))?;

        Ok(Arc::clone(&cache.currency_prices))
    }
}

impl TryFrom<Node<'_, '_>> for Price {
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
                    price.commodity_guid = child
                        .children()
                        .find(|n| n.has_tag_name("id"))
                        .and_then(|n| n.text())
                        .map(std::string::ToString::to_string)
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Price".to_string(),
                            field: "commodity_guid".to_string(),
                        })?;
                }
                "currency" => {
                    price.currency_guid = child
                        .children()
                        .find(|n| n.has_tag_name("id"))
                        .and_then(|n| n.text())
                        .map(std::string::ToString::to_string)
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Price".to_string(),
                            field: "currency_guid".to_string(),
                        })?;
                }
                "time" => {
                    price.date = child
                        .children()
                        .find(|n| n.has_tag_name("date"))
                        .and_then(|n| n.text())
                        .map(|x| chrono::NaiveDateTime::parse_from_str(x, "%Y-%m-%d %H:%M:%S%z"))
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Price".to_string(),
                            field: "time".to_string(),
                        })??;
                }
                "source" => {
                    price.source = child.text().map(std::string::ToString::to_string);
                }
                "type" => {
                    price.r#type = child.text().map(std::string::ToString::to_string);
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

impl PriceT for Price {
    fn guid(&self) -> &str {
        &self.guid
    }
    fn commodity_guid(&self) -> &str {
        &self.commodity_guid
    }
    fn currency_guid(&self) -> &str {
        &self.currency_guid
    }
    fn datetime(&self) -> NaiveDateTime {
        self.date
    }
    fn source(&self) -> &str {
        self.source.as_deref().unwrap_or_default()
    }
    fn r#type(&self) -> &str {
        self.r#type.as_deref().unwrap_or_default()
    }

    #[cfg(not(feature = "decimal"))]
    #[allow(clippy::cast_precision_loss)]
    fn value(&self) -> f64 {
        self.value_num as f64 / self.value_denom.get() as f64
    }

    #[cfg(feature = "decimal")]
    fn value(&self) -> Decimal {
        Decimal::new(self.value_num, 0) / Decimal::new(self.value_denom.get(), 0)
    }
}

impl PriceQ for XMLQuery {
    type Item = Price;

    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<Self::Item>, Error> {
        tracing::debug!("fetching all prices from xml");
        let map = self
            .price_map()
            .inspect_err(|e| tracing::error!("failed to get map: {e}"))?;

        Ok(map.values().map(|x| (**x).clone()).collect())
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<Self::Item>, Error> {
        tracing::debug!("fetching price by guid from xml");
        let map = self
            .price_map()
            .inspect_err(|e| tracing::error!("failed to get map: {e}"))?;

        Ok(map.get(guid).map(|p| (**p).clone()))
    }

    #[instrument(skip(self))]
    async fn commodity(&self, guid: &str) -> Result<Vec<Self::Item>, Error> {
        tracing::debug!("fetching prices by commodity_guid from xml");
        let map = self
            .commodity_prices_map()
            .inspect_err(|e| tracing::error!("failed to get map: {e}"))?;

        Ok(map
            .get(guid)
            .map_or_default(|v| v.iter().map(|x| (**x).clone()).collect()))
    }

    #[instrument(skip(self))]
    async fn currency(&self, guid: &str) -> Result<Vec<Self::Item>, Error> {
        tracing::debug!("fetching prices by currency_guid from xml");
        let map = self
            .currency_prices_map()
            .inspect_err(|e| tracing::error!("failed to get map: {e}"))?;

        Ok(map
            .get(guid)
            .map_or_default(|v| v.iter().map(|x| (**x).clone()).collect()))
    }

    #[instrument(skip(self))]
    async fn commodity_or_currency(&self, guid: &str) -> Result<Vec<Self::Item>, Error> {
        tracing::debug!("fetching prices by commodity or currency guid from xml");
        let map = self
            .commodity_prices_map()
            .inspect_err(|e| tracing::error!("failed to get map: {e}"))?;

        let mut prices_commodity: Vec<Price> = map
            .get(guid)
            .map_or_default(|v| v.iter().map(|x| (**x).clone()).collect());

        let map = self
            .currency_prices_map()
            .inspect_err(|e| tracing::error!("failed to get map: {e}"))?;

        let mut prices_currency: Vec<Price> = map
            .get(guid)
            .map_or_default(|v| v.iter().map(|x| (**x).clone()).collect());

        prices_commodity.append(&mut prices_currency);

        Ok(prices_commodity)
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "decimal"))]
    use float_cmp::assert_approx_eq;
    use pretty_assertions::assert_eq;
    use roxmltree::Document;
    use test_log::test;
    use tokio::sync::OnceCell;

    use super::*;

    static Q: OnceCell<XMLQuery> = OnceCell::const_new();
    async fn setup() -> &'static XMLQuery {
        Q.get_or_init(|| async {
            let path: &str = &format!(
                "{}/tests/db/xml/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            );

            tracing::debug!("work_dir: {:?}", std::env::current_dir());
            XMLQuery::new(path).unwrap()
        })
        .await
    }

    fn parse_price_value(value: &str) -> Result<Price, Error> {
        let data = format!(
            r#"<price xmlns:price="http://www.gnucash.org/XML/price">
                <price:id type="guid">0d6684f44fb018e882de76094ed9c433</price:id>
                {value}
            </price>"#
        );
        let doc = roxmltree::Document::parse(&data).unwrap();
        Price::try_from(doc.root_element())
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

        let price = Price::try_from(n).unwrap();

        assert_eq!(price.guid, "0d6684f44fb018e882de76094ed9c433");
        assert_eq!(price.commodity_guid, "ADF");
        assert_eq!(price.currency_guid, "AED");
        assert_eq!(
            price.date.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2018-02-20 23:00:00"
        );
        assert_eq!(price.source.as_ref().unwrap(), "user:price-editor");
        assert_eq!(price.r#type.as_ref().unwrap(), "unknown");
        assert_eq!(price.value_num, 3);
        assert_eq!(price.value_denom.get(), 2);
        #[cfg(not(feature = "decimal"))]
        assert_approx_eq!(f64, 1.5, price.value());
        #[cfg(feature = "decimal")]
        assert_eq!(Decimal::new(15, 1), price.value());
    }

    #[test(tokio::test)]
    async fn test_price() {
        let query = setup().await;
        let result = query
            .guid("0d6684f44fb018e882de76094ed9c433")
            .await
            .unwrap()
            .unwrap();

        assert_eq!(result.guid(), "0d6684f44fb018e882de76094ed9c433");
        assert_eq!(result.commodity_guid(), "ADF");
        assert_eq!(result.currency_guid(), "AED");
        assert_eq!(
            result.datetime(),
            NaiveDateTime::parse_from_str("2018-02-20 23:00:00", "%Y-%m-%d %H:%M:%S").unwrap()
        );
        assert_eq!(result.source(), "user:price-editor");
        assert_eq!(result.r#type(), "unknown");
        #[cfg(not(feature = "decimal"))]
        assert_approx_eq!(f64, result.value(), 1.5);
        #[cfg(feature = "decimal")]
        assert_eq!(result.value(), Decimal::new(15, 1));
    }

    #[test(tokio::test)]
    async fn test_all() {
        let query = setup().await;
        let result = query.all().await.unwrap();
        assert_eq!(result.len(), 5);
    }

    #[test(tokio::test)]
    async fn test_guid() {
        let query = setup().await;
        let result = query
            .guid("0d6684f44fb018e882de76094ed9c433")
            .await
            .unwrap()
            .unwrap();

        #[cfg(not(feature = "decimal"))]
        assert_approx_eq!(f64, result.value(), 1.5);
        #[cfg(feature = "decimal")]
        assert_eq!(result.value(), Decimal::new(15, 1));
    }

    #[test(tokio::test)]
    async fn test_commodity_guid() {
        let query = setup().await;
        let result = query.commodity("ADF").await.unwrap();

        #[cfg(not(feature = "decimal"))]
        assert_approx_eq!(f64, result[0].value(), 1.5);
        #[cfg(feature = "decimal")]
        assert_eq!(result[0].value(), Decimal::new(15, 1));
    }

    #[test(tokio::test)]
    async fn test_currency_guid() {
        let query = setup().await;
        let result: Vec<_> = query
            .currency("AED")
            .await
            .unwrap()
            .into_iter()
            .filter(|p| p.commodity_guid == "ADF")
            .collect();

        #[cfg(not(feature = "decimal"))]
        assert_approx_eq!(f64, result[0].value(), 1.5);
        #[cfg(feature = "decimal")]
        assert_eq!(result[0].value(), Decimal::new(15, 1));
    }

    #[test(tokio::test)]
    async fn test_commodity_or_currency_guid() {
        let query = setup().await;
        let result = query.commodity_or_currency("AED").await.unwrap();
        assert_eq!(result.len(), 4);
    }
}
