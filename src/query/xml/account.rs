// ref: https://wiki.gnucash.org/wiki/GnuCash_XML_format

use roxmltree::Node;
use tracing::instrument;

use super::XMLQuery;
use crate::error::Error;
use crate::query::row::AccountRow;
use crate::query::{AccountQ, filter_name_contains_ignore_case};

impl TryFrom<Node<'_, '_>> for AccountRow {
    type Error = Error;
    fn try_from(n: Node) -> Result<Self, Error> {
        let mut account = Self::default();
        for child in n.children() {
            match child.tag_name().name() {
                "name" => {
                    account.name = child
                        .text()
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Account".to_string(),
                            field: "name".to_string(),
                        })?
                        .to_string();
                }
                "id" => {
                    account.guid = child
                        .text()
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Account".to_string(),
                            field: "guid".to_string(),
                        })?
                        .to_string();
                }
                "type" => {
                    account.account_type = child
                        .text()
                        .ok_or_else(|| Error::XMLMissingField {
                            model: "Account".to_string(),
                            field: "type".to_string(),
                        })?
                        .to_string();
                }
                "commodity" => {
                    account.commodity_guid = super::commodity_ref(child, "Account", "commodity")?;
                }
                "commodity-scu" => {
                    account.commodity_scu = child.text().map_or(Ok(0), str::parse::<i64>)?;
                }
                "non-std-scu" => {
                    account.non_std_scu = child.text().map_or(Ok(0), str::parse::<i64>)? != 0;
                }
                "parent" => {
                    account.parent_guid = child.text().unwrap_or_default().to_string();
                }
                "code" => {
                    account.code = child.text().unwrap_or_default().to_string();
                }
                "description" => {
                    account.description = child.text().unwrap_or_default().to_string();
                }
                "hidden" => {
                    account.hidden = child.text().is_some_and(|x| x == "true");
                }
                "slots" => {
                    account.placeholder = child
                        .descendants()
                        .find(|n| n.has_tag_name("key"))
                        .and_then(|n| n.next_sibling_element())
                        .and_then(|n| n.text())
                        .is_some_and(|x| x == "true");
                }
                _ => {}
            }
        }

        Ok(account)
    }
}

impl AccountQ for XMLQuery {
    #[instrument(skip(self))]
    async fn all(&self) -> Result<Vec<AccountRow>, Error> {
        Ok(super::values(&self.cache()?.accounts))
    }

    #[instrument(skip(self))]
    async fn guid(&self, guid: &str) -> Result<Option<AccountRow>, Error> {
        Ok(super::get(&self.cache()?.accounts, guid))
    }

    #[instrument(skip(self))]
    async fn commodity(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        Ok(super::group(&self.cache()?.commodity_accounts, guid))
    }

    #[instrument(skip(self))]
    async fn parent(&self, guid: &str) -> Result<Vec<AccountRow>, Error> {
        Ok(super::group(&self.cache()?.same_parent_accounts, guid))
    }

    #[instrument(skip(self))]
    async fn name(&self, name: &str) -> Result<Vec<AccountRow>, Error> {
        Ok(super::group(&self.cache()?.name_accounts, name))
    }

    #[instrument(skip(self))]
    async fn contains_name_ignore_case(&self, name: &str) -> Result<Vec<AccountRow>, Error> {
        let accounts = AccountQ::all(self).await?;
        Ok(filter_name_contains_ignore_case(accounts, name))
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use roxmltree::Document;
    use test_log::test;

    use super::*;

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
            <gnc:account version="2.0.0">
                <act:name>Asset</act:name>
                <act:id type="guid">fcd795021c976ba75621ec39e75f6214</act:id>
                <act:type>ASSET</act:type>
                <act:commodity>
                    <cmdty:space>CURRENCY</cmdty:space>
                    <cmdty:id>EUR</cmdty:id>
                </act:commodity>
                <act:commodity-scu>100</act:commodity-scu>
                <act:slots>
                    <slot>
                        <slot:key>placeholder</slot:key>
                        <slot:value type="string">true</slot:value>
                    </slot>
                </act:slots>
                <act:parent type="guid">00622dda21937b29e494179de5013f82</act:parent>
            </gnc:account>
            </gnc-v2>
            "#;

        let doc = Document::parse(data).unwrap();
        let n = doc
            .descendants()
            .find(|n| n.has_tag_name("account"))
            .unwrap();

        let account = AccountRow::try_from(n).unwrap();

        assert_eq!(account.guid, "fcd795021c976ba75621ec39e75f6214");
        assert_eq!(account.name, "Asset");
        assert_eq!(account.account_type, "ASSET");
        assert_eq!(account.commodity_guid, "CURRENCY::EUR");
        assert_eq!(account.commodity_scu, 100);
        assert!(!account.non_std_scu);
        assert_eq!(account.parent_guid, "00622dda21937b29e494179de5013f82");
        assert_eq!(account.code, "");
        assert_eq!(account.description, "");
        assert_eq!(account.hidden, false);
        assert_eq!(account.placeholder, true);
    }
}
