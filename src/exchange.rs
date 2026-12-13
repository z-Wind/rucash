//! Exchange rates between commodities, derived from the book's price table.
//!
//! Every price `1 commodity = value currency` becomes two directed edges
//! (`commodity -> currency` with `value`, and the reverse with `1 / value`).
//! Converting between two commodities means picking a path through that graph:
//!
//! 1. prefer the path whose *oldest* price is the most recent (freshest data);
//! 2. among those, prefer the path with the fewest conversions;
//! 3. multiply the rates along the chosen path, giving up (`None`) on overflow.

use chrono::NaiveDateTime;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use tracing::instrument;

use crate::Num;
use crate::error::Error;
use crate::model::Commodity;
use crate::query::{CommodityQ, PriceQ, Query, fraction};

/// Arithmetic on rates. `f64` and `Decimal` fail differently (inf/NaN vs. panic),
/// so every operation that can go wrong is funnelled through here.
mod arith {
    use crate::Num;

    /// A usable rate is strictly positive (and finite, for `f64`).
    #[cfg(not(feature = "decimal"))]
    pub(super) fn is_valid_rate(value: Num) -> bool {
        value.is_finite() && value > 0.0
    }

    #[cfg(feature = "decimal")]
    pub(super) fn is_valid_rate(value: Num) -> bool {
        value > Num::ZERO
    }

    /// `a * b`, or `None` if the result overflows or underflows to zero.
    pub(super) fn mul(a: Num, b: Num) -> Option<Num> {
        #[cfg(not(feature = "decimal"))]
        let product = Some(a * b);
        #[cfg(feature = "decimal")]
        let product = a.checked_mul(b);
        product.filter(|&x| is_valid_rate(x))
    }

    /// `1 / a`, or `None` if the result is not a usable rate.
    pub(super) fn recip(a: Num) -> Option<Num> {
        #[cfg(not(feature = "decimal"))]
        let inverse = Some(a.recip());
        #[cfg(feature = "decimal")]
        let inverse = Num::ONE.checked_div(a);
        inverse.filter(|&x| is_valid_rate(x))
    }
}

/// The parts of a price that the exchange graph needs.
#[derive(Debug, Clone)]
struct PriceRecord {
    guid: String,
    commodity_guid: String,
    currency_guid: String,
    value: Num,
    date: NaiveDateTime,
}

/// One directed edge: `1 from = rate to`, as quoted on `date`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Quote {
    rate: Num,
    date: NaiveDateTime,
}

/// `from GUID -> (to GUID -> latest quote)`.
///
/// Keyed by GUID because a mnemonic is only unique within its namespace.
/// The inner `BTreeMap` makes neighbour order, and therefore the chosen path
/// among equally good ones, deterministic.
type Graph = HashMap<String, BTreeMap<String, Quote>>;

/// A snapshot of the exchange rates in a book, taken by [`crate::Book::exchange_rates`].
///
/// Building one reads the latest price of every pair, so take it once and reuse
/// it when converting many amounts; it does not see prices added later.
#[derive(Debug, Clone)]
pub struct Exchange {
    graph: Graph,
}

impl Exchange {
    /// Loads the latest price of every commodity pair and builds the exchange graph.
    ///
    /// Fails with [`Error::GuidNotFound`] if a price refers to a commodity
    /// that does not exist.
    #[instrument(skip(query))]
    pub(crate) async fn new<Q>(query: &Q) -> Result<Self, Error>
    where
        Q: Query,
    {
        let commodities: HashSet<String> = CommodityQ::all(query)
            .await
            .inspect_err(|e| tracing::error!("failed to fetch commodities: {e}"))?
            .into_iter()
            .map(|c| c.guid)
            .collect();

        let prices = PriceQ::latest(query)
            .await
            .inspect_err(|e| tracing::error!("failed to fetch latest prices: {e}"))?
            .into_iter()
            .map(|p| {
                for guid in [&p.commodity_guid, &p.currency_guid] {
                    if !commodities.contains(guid) {
                        return Err(Error::GuidNotFound {
                            model: "Commodity".to_string(),
                            guid: guid.clone(),
                        });
                    }
                }
                Ok(PriceRecord {
                    value: fraction(p.value_num, p.value_denom),
                    guid: p.guid,
                    commodity_guid: p.commodity_guid,
                    currency_guid: p.currency_guid,
                    date: p.date,
                })
            })
            .collect::<Result<Vec<_>, _>>()
            .inspect_err(|e| tracing::error!("invalid price: {e}"))?;

        let exchange = Self::from_prices(prices);
        tracing::info!(
            commodities = commodities.len(),
            nodes = exchange.graph.len(),
            "exchange graph built"
        );
        Ok(exchange)
    }

    /// Builds the graph, keeping only the latest quote for each direction.
    ///
    /// Prices are applied oldest first, so later ones overwrite earlier ones;
    /// prices with the same timestamp are ordered by GUID, so the result does
    /// not depend on the order rows were returned in.
    fn from_prices(mut prices: Vec<PriceRecord>) -> Self {
        prices.sort_by(|a, b| a.date.cmp(&b.date).then_with(|| a.guid.cmp(&b.guid)));

        let mut graph = Graph::new();
        let mut add = |from: &str, to: &str, rate: Num, date: NaiveDateTime| {
            graph
                .entry(from.to_string())
                .or_default()
                .insert(to.to_string(), Quote { rate, date });
        };

        for p in prices {
            let Some(inverse) = arith::recip(p.value) else {
                tracing::warn!(
                    price = p.guid,
                    value = ?p.value,
                    "ignoring price that is not a usable exchange rate"
                );
                continue;
            };
            add(&p.commodity_guid, &p.currency_guid, p.value, p.date);
            add(&p.currency_guid, &p.commodity_guid, inverse, p.date);
        }

        Self { graph }
    }

    /// Exchange rate from `commodity` to `currency`: `1 commodity = rate currency`.
    ///
    /// Returns `None` if no conversion path exists or the rate overflows.
    #[must_use]
    pub fn rate<Q: Query>(&self, commodity: &Commodity<Q>, currency: &Commodity<Q>) -> Option<Num> {
        self.rate_by_guid(&commodity.guid, &currency.guid)
    }

    /// Exchange rate from commodity `from` to commodity `to` (by guid):
    /// `1 from = rate to`.
    ///
    /// Returns `None` if no conversion path exists or the rate overflows.
    #[instrument(skip(self))]
    pub(crate) fn rate_by_guid(&self, from: &str, to: &str) -> Option<Num> {
        if from == to {
            return Some(num_traits::one());
        }

        let Some(oldest) = self.freshest_bottleneck(from, to) else {
            tracing::warn!("no exchange path found");
            return None;
        };
        let path = self.shortest_path(from, to, oldest)?;

        let rate = path.windows(2).try_fold(num_traits::one(), |acc, step| {
            arith::mul(acc, self.graph[step[0]][step[1]].rate)
        });
        if let Some(rate) = rate {
            tracing::debug!(?rate, %oldest, hops = path.len() - 1, "exchange rate found");
        } else {
            tracing::warn!(hops = path.len() - 1, "exchange rate overflowed");
        }
        rate
    }

    fn quotes(&self, node: &str) -> impl Iterator<Item = (&String, &Quote)> {
        self.graph.get(node).into_iter().flatten()
    }

    /// Step 1: over all paths `from -> to`, the latest possible date of the
    /// oldest quote on the path (a widest-path / max-min Dijkstra).
    fn freshest_bottleneck<'a>(&'a self, from: &'a str, to: &str) -> Option<NaiveDateTime> {
        let mut best: HashMap<&str, NaiveDateTime> = HashMap::from([(from, NaiveDateTime::MAX)]);
        let mut heap = BinaryHeap::from([(NaiveDateTime::MAX, from)]);

        while let Some((date, node)) = heap.pop() {
            if node == to {
                return Some(date);
            }
            if best[node] > date {
                continue; // stale entry, a fresher path to `node` was found later
            }
            for (next, quote) in self.quotes(node) {
                let candidate = date.min(quote.date);
                if best.get(next.as_str()).is_none_or(|&b| candidate > b) {
                    best.insert(next, candidate);
                    heap.push((candidate, next));
                }
            }
        }
        None
    }

    /// Step 2: fewest-hop path `from -> to` using only quotes dated `>= oldest`,
    /// returned as the list of nodes including both ends.
    ///
    /// Any such path has the same bottleneck as step 1 found, so together the
    /// two steps pick freshest first, then shortest.
    fn shortest_path<'a>(
        &'a self,
        from: &'a str,
        to: &str,
        oldest: NaiveDateTime,
    ) -> Option<Vec<&'a str>> {
        let mut parent: HashMap<&str, &str> = HashMap::new();
        let mut queue = VecDeque::from([from]);

        while let Some(node) = queue.pop_front() {
            if node == to {
                let mut path = vec![node];
                while let Some(&prev) = parent.get(path[path.len() - 1]) {
                    path.push(prev);
                }
                path.reverse();
                return Some(path);
            }
            for (next, quote) in self.quotes(node) {
                if quote.date >= oldest && next != from && !parent.contains_key(next.as_str()) {
                    parent.insert(next, node);
                    queue.push_back(next);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(feature = "decimal"))]
    use float_cmp::approx_eq;
    #[cfg(feature = "decimal")]
    use rust_decimal::Decimal;

    use crate::Book;

    use super::*;

    mod graph {
        use chrono::NaiveDate;

        use super::*;

        fn n(x: i32) -> Num {
            #[cfg(not(feature = "decimal"))]
            return f64::from(x);
            #[cfg(feature = "decimal")]
            return Decimal::from(x);
        }

        fn day(d: u32) -> NaiveDateTime {
            NaiveDate::from_ymd_opt(2024, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
                + chrono::Days::new(u64::from(d))
        }

        /// `(commodity, currency, value, day)`; GUIDs are assigned in order.
        fn exchange(prices: &[(&str, &str, Num, u32)]) -> Exchange {
            Exchange::from_prices(
                prices
                    .iter()
                    .enumerate()
                    .map(|(i, &(from, to, value, d))| PriceRecord {
                        guid: format!("{i:04}"),
                        commodity_guid: from.to_string(),
                        currency_guid: to.to_string(),
                        value,
                        date: day(d),
                    })
                    .collect(),
            )
        }

        #[test]
        fn freshest_bottleneck_wins() {
            // S-X directly is stale (day 5); S-A-B-C-X is fresh (day 10)
            let ex = exchange(&[
                ("S", "A", n(2), 10),
                ("A", "B", n(1), 10),
                ("B", "C", n(1), 10),
                ("C", "X", n(1), 10),
                ("S", "X", n(1), 5),
            ]);
            assert_eq!(ex.rate_by_guid("S", "X"), Some(n(2)));
        }

        #[test]
        fn equal_bottleneck_prefers_fewer_hops() {
            // Both S->T paths are bottlenecked by X-T (day 1), so the 2-hop
            // path S-X-T must win over the 5-hop path through A, B, C.
            let ex = exchange(&[
                ("S", "A", n(2), 10),
                ("A", "B", n(1), 10),
                ("B", "C", n(1), 10),
                ("C", "X", n(1), 10),
                ("S", "X", n(1), 5),
                ("X", "T", n(3), 1),
            ]);
            assert_eq!(ex.rate_by_guid("S", "T"), Some(n(3)));
        }

        #[test]
        fn reverse_edge_uses_reciprocal() {
            let ex = exchange(&[("S", "A", n(4), 1)]);
            assert_eq!(ex.rate_by_guid("A", "S"), Some(n(1) / n(4)));
        }

        #[test]
        fn identity_and_unreachable() {
            let ex = exchange(&[("S", "A", n(2), 1), ("B", "C", n(2), 1)]);
            assert_eq!(ex.rate_by_guid("S", "S"), Some(n(1)));
            assert_eq!(ex.rate_by_guid("Z", "Z"), Some(n(1)));
            assert_eq!(ex.rate_by_guid("S", "C"), None);
            assert_eq!(ex.rate_by_guid("S", "Z"), None);
        }

        #[test]
        fn newest_price_wins_regardless_of_input_order() {
            let ex = exchange(&[
                ("S", "A", n(2), 1),
                ("S", "A", n(4), 3),
                ("S", "A", n(8), 2),
            ]);
            assert_eq!(ex.rate_by_guid("S", "A"), Some(n(4)));

            // A newer quote in the opposite direction replaces the old one too
            let ex = exchange(&[("S", "A", n(2), 1), ("A", "S", n(8), 2)]);
            assert_eq!(ex.rate_by_guid("S", "A"), Some(n(1) / n(8)));
        }

        #[test]
        fn same_timestamp_is_deterministic() {
            // Same day: the price with the greater GUID ("0001") wins,
            // whichever order the rows arrive in.
            let a = exchange(&[("S", "A", n(2), 1), ("S", "A", n(3), 1)]);
            assert_eq!(a.rate_by_guid("S", "A"), Some(n(3)));
            let b = exchange(&[("S", "A", n(3), 1), ("S", "A", n(2), 1)]);
            assert_eq!(b.rate_by_guid("S", "A"), Some(n(2)));
        }

        #[test]
        fn invalid_prices_are_ignored() {
            let ex = exchange(&[("S", "A", n(0), 1), ("S", "B", n(-2), 1)]);
            assert_eq!(ex.rate_by_guid("S", "A"), None);
            assert_eq!(ex.rate_by_guid("B", "S"), None);

            #[cfg(not(feature = "decimal"))]
            {
                let ex = exchange(&[
                    ("S", "A", f64::NAN, 1),
                    ("S", "B", f64::INFINITY, 1),
                    ("S", "C", f64::MIN_POSITIVE / 4.0, 1), // 1/x overflows
                ]);
                assert_eq!(ex.rate_by_guid("S", "A"), None);
                assert_eq!(ex.rate_by_guid("S", "B"), None);
                assert_eq!(ex.rate_by_guid("C", "S"), None);
            }
        }

        /// A chain `N0 -> N1 -> ... -> N{len}` where every step multiplies by 1e9,
        /// enough to overflow both `Decimal` (~7.9e28) and `f64` (~1.8e308).
        fn overflowing_chain(len: u32) -> Vec<(String, String, Num, u32)> {
            (0..len)
                .map(|i| (format!("N{i}"), format!("N{}", i + 1), n(1_000_000_000), 1))
                .collect()
        }

        #[test]
        fn overflow_returns_none() {
            let chain = overflowing_chain(40);
            let prices: Vec<_> = chain
                .iter()
                .map(|(a, b, v, d)| (a.as_str(), b.as_str(), *v, *d))
                .collect();
            let ex = exchange(&prices);

            assert_eq!(ex.rate_by_guid("N0", "N1"), Some(n(1_000_000_000)));
            assert_eq!(ex.rate_by_guid("N0", "N40"), None);
            assert_eq!(ex.rate_by_guid("N40", "N0"), None); // underflow to zero
        }

        #[test]
        fn overflow_on_unused_branch_is_harmless() {
            // N0 also has a huge branch; only the chosen path is multiplied.
            let chain = overflowing_chain(40);
            let mut prices: Vec<_> = chain
                .iter()
                .map(|(a, b, v, d)| (a.as_str(), b.as_str(), *v, *d))
                .collect();
            prices.push(("N0", "T", n(2), 1));
            let ex = exchange(&prices);

            assert_eq!(ex.rate_by_guid("N0", "T"), Some(n(2)));
        }
    }

    /// Expected rates in `complex_sample.gnucash`, shared by every backend.
    #[cfg(not(feature = "decimal"))]
    fn expected_rates() -> Vec<(&'static str, &'static str, crate::Num)> {
        vec![
            ("ADF", "AED", 1.5),
            ("FOO", "FOO", 1.0),
            ("FOO", "AED", 0.9),
            ("EUR", "USD", 1.0 / 1.4),
            ("AED", "EUR", 0.9),
            ("USD", "AED", 7.0 / 5.0 * 10.0 / 9.0),
            ("FOO", "EUR", 0.81),
            ("EUR", "FOO", 1.0 / 0.81),
        ]
    }

    /// Expected rates in `complex_sample.gnucash`, shared by every backend.
    #[cfg(feature = "decimal")]
    fn expected_rates() -> Vec<(&'static str, &'static str, crate::Num)> {
        vec![
            ("ADF", "AED", Decimal::new(15, 1)),
            ("FOO", "FOO", Decimal::new(10, 1)),
            ("FOO", "AED", Decimal::new(9, 1)),
            ("EUR", "USD", Decimal::new(10, 1) / Decimal::new(14, 1)),
            ("AED", "EUR", Decimal::new(9, 1)),
            (
                "USD",
                "AED",
                (Decimal::new(7, 0) / Decimal::new(5, 0))
                    * (Decimal::new(10, 0) / Decimal::new(9, 0)),
            ),
            ("FOO", "EUR", Decimal::new(81, 2)),
            ("EUR", "FOO", Decimal::new(10, 1) / Decimal::new(81, 2)),
        ]
    }

    async fn complex_sample<Q: Query>(query: Q, _: &crate::test_support::Fixture) {
        let book = Book::new(query.clone()).await.unwrap();
        let exchange = Exchange::new(&query).await.unwrap();
        let commodities = book.commodities().await.unwrap();
        let find = |mnemonic: &str| {
            commodities
                .iter()
                .find(|c| c.mnemonic == mnemonic)
                .unwrap_or_else(|| panic!("commodity {mnemonic} not found"))
        };

        for (from, to, expected) in expected_rates() {
            let rate = exchange
                .rate_by_guid(&find(from).guid, &find(to).guid)
                .unwrap_or_else(|| panic!("no exchange rate {from} -> {to}"));
            #[cfg(not(feature = "decimal"))]
            assert!(
                approx_eq!(f64, expected, rate),
                "{from} -> {to}: expected {expected}, got {rate}"
            );
            #[cfg(feature = "decimal")]
            assert_eq!(expected, rate, "{from} -> {to}");
        }
    }

    crate::test_support::backend_tests!(complex_sample);
}
