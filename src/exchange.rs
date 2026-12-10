use chrono::NaiveDateTime;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use tracing::instrument;

use crate::error::Error;
use crate::model::{Commodity, Price};
use crate::query::{CommodityQ, PriceQ, Query};

/// Adjacency list representing the exchange graph, keyed by commodity GUID.
/// The structure is: Map<From, Map<To, (Rate, Timestamp)>>
///
/// GUIDs are used instead of mnemonics because a mnemonic is only unique
/// within its namespace (e.g. the same ticker can exist on two exchanges).
/// The inner map is a `BTreeMap` so that neighbor iteration order, and thus
/// the chosen path among equally good candidates, is deterministic.
type Graph = HashMap<String, BTreeMap<String, (crate::Num, NaiveDateTime)>>;

/// The `Exchange` struct manages currency conversions by maintaining a
/// directed graph of commodity prices and their historical timestamps.
#[derive(Debug, Clone)]
pub(crate) struct Exchange {
    graph: Graph,
}

/// Update or insert an edge in the graph.
/// It only updates the edge if the new price entry has a more recent timestamp.
fn upsert_edge(graph: &mut Graph, from: &str, to: &str, rate: crate::Num, date: NaiveDateTime) {
    graph
        .entry(from.to_string())
        .or_default()
        .entry(to.to_string())
        .and_modify(|e| {
            if e.1 < date {
                tracing::debug!(
                    from = from,
                    to = to,
                    old_date = %e.1,
                    new_date = %date,
                    old_rate = ?e.0,
                    new_rate = ?rate,
                    "updating edge to newer entry"
                );
                *e = (rate, date);
            }
        })
        .or_insert((rate, date));
}

/// A price is usable as an exchange rate only if it is strictly positive
/// (and finite, for the floating point representation).
fn is_valid_rate(value: crate::Num) -> bool {
    #[cfg(not(feature = "decimal"))]
    if !value.is_finite() {
        return false;
    }
    value > num_traits::zero()
}

impl Exchange {
    /// Creates a new `Exchange` instance by fetching data from the provided query provider.
    #[instrument(skip(query))]
    pub(crate) async fn new<Q>(query: Arc<Q>) -> Result<Self, Error>
    where
        Q: Query,
    {
        tracing::debug!("creating new exchange instance");
        let graph = Self::new_graph(query)
            .await
            .inspect_err(|e| tracing::error!("failed to create exchange graph: {e}"))?;
        tracing::info!(nodes = graph.len(), "exchange graph created successfully");
        Ok(Self { graph })
    }

    /// Internal logic to build the exchange graph from scratch.
    /// It fetches all prices and commodities to establish conversion edges.
    #[instrument(skip(query))]
    async fn new_graph<Q>(query: Arc<Q>) -> Result<Graph, Error>
    where
        Q: Query,
    {
        tracing::debug!("building exchange graph from prices and commodities");

        // Fetch all prices and convert them into the internal model
        let mut prices: Vec<Price<Q>> = PriceQ::all(&*query)
            .await
            .inspect_err(|e| tracing::error!("failed to fetch prices: {e}"))?
            .into_iter()
            .map(|x| Price::from_with_query(&x, query.clone()))
            .collect();
        // Sort so that, among prices sharing the same timestamp, the edge kept by
        // `upsert_edge` does not depend on the order the backend returned rows in.
        prices.sort_by(|a, b| {
            a.datetime
                .cmp(&b.datetime)
                .then_with(|| a.guid.cmp(&b.guid))
        });
        tracing::debug!(price_count = prices.len(), "prices loaded");

        // Commodity GUID -> mnemonic, used to validate references and for logging
        let commodities_map: HashMap<String, String> = CommodityQ::all(&*query)
            .await
            .inspect_err(|e| tracing::error!("failed to fetch commodities: {e}"))?
            .into_iter()
            .map(|x| {
                let c = Commodity::from_with_query(&x, query.clone());
                (c.guid.clone(), c.mnemonic.clone())
            })
            .collect();
        tracing::debug!(
            commodity_count = commodities_map.len(),
            "commodities loaded"
        );

        let mut graph: Graph = HashMap::new();

        for p in prices {
            let commodity =
                commodities_map
                    .get(&p.commodity_guid)
                    .ok_or_else(|| Error::GuidNotFound {
                        model: "Commodity".to_string(),
                        guid: p.commodity_guid.clone(),
                    })?;
            let currency =
                commodities_map
                    .get(&p.currency_guid)
                    .ok_or_else(|| Error::GuidNotFound {
                        model: "Commodity".to_string(),
                        guid: p.currency_guid.clone(),
                    })?;

            // Zero, negative or non-finite prices are invalid for exchange calculations
            if !is_valid_rate(p.value) {
                tracing::warn!(
                    datetime = %p.datetime,
                    commodity = commodity,
                    currency = currency,
                    value = ?p.value,
                    "ignoring price with invalid value in exchange graph"
                );
                continue;
            }

            // Insert forward edge: commodity -> currency
            upsert_edge(
                &mut graph,
                &p.commodity_guid,
                &p.currency_guid,
                p.value,
                p.datetime,
            );

            // Insert reverse edge: currency -> commodity (reciprocal rate)
            upsert_edge(
                &mut graph,
                &p.currency_guid,
                &p.commodity_guid,
                num_traits::one::<crate::Num>() / p.value,
                p.datetime,
            );
        }

        tracing::info!(
            graph_nodes = graph.len(),
            total_edges = graph.values().map(BTreeMap::len).sum::<usize>(),
            "exchange graph built successfully"
        );
        Ok(graph)
    }

    /// Calculates the exchange rate from one commodity to another.
    ///
    /// Among all conversion paths it picks the one whose oldest price is the most
    /// recent (the "freshest" path); if several paths tie on that date, the one
    /// with the fewest conversions wins.
    #[instrument(skip(self, commodity, currency), fields(
        commodity = %commodity.mnemonic,
        currency = %currency.mnemonic
    ))]
    pub(crate) fn calculate<Q>(
        &self,
        commodity: &Commodity<Q>,
        currency: &Commodity<Q>,
    ) -> Option<crate::Num>
    where
        Q: Query,
    {
        self.rate(&commodity.guid, &currency.guid)
    }

    /// Exchange rate between two commodity GUIDs. See [`Exchange::calculate`].
    ///
    /// Done in two phases, each of which is exact:
    /// 1. a widest-path (max-min) search finds the best achievable bottleneck date;
    /// 2. a BFS restricted to edges not older than that date finds the shortest path.
    ///
    /// A single Dijkstra over the lexicographic key (bottleneck, hops) is *not*
    /// correct, because that key is not preserved when paths are extended.
    fn rate(&self, from: &str, to: &str) -> Option<crate::Num> {
        // Identity case: converting a commodity to itself
        if from == to {
            tracing::debug!("same commodity and currency, returning 1.0");
            return Some(num_traits::one());
        }

        tracing::debug!("searching for most reliable exchange path");

        let Some(bottleneck) = self.widest_bottleneck(from, to) else {
            tracing::warn!("no exchange path found between commodities");
            return None;
        };

        let (rate, hop_count) = self.shortest_path_rate(from, to, bottleneck)?;
        tracing::debug!(
            ?rate,
            oldest_edge_date = %bottleneck,
            hop_count = hop_count,
            "found most reliable exchange path"
        );
        Some(rate)
    }

    /// Phase 1: the most recent "oldest edge date" over all paths `from` -> `to`.
    fn widest_bottleneck<'a>(&'a self, from: &'a str, to: &str) -> Option<NaiveDateTime> {
        let mut best: HashMap<&str, NaiveDateTime> = HashMap::from([(from, NaiveDateTime::MAX)]);
        let mut heap = BinaryHeap::from([(NaiveDateTime::MAX, from)]);

        while let Some((date, node)) = heap.pop() {
            if node == to {
                return Some(date);
            }
            // Stale heap entry: a better bottleneck to this node was already found
            if best.get(node).is_some_and(|&b| b > date) {
                continue;
            }
            for (next, &(_, edge_date)) in self.graph.get(node).into_iter().flatten() {
                let candidate = date.min(edge_date);
                if best.get(next.as_str()).is_none_or(|&b| candidate > b) {
                    best.insert(next, candidate);
                    heap.push((candidate, next));
                }
            }
        }
        None
    }

    /// Phase 2: rate along the fewest-hop path using only edges dated `>= min_date`.
    fn shortest_path_rate(
        &self,
        from: &str,
        to: &str,
        min_date: NaiveDateTime,
    ) -> Option<(crate::Num, usize)> {
        let mut visited: HashSet<&str> = HashSet::from([from]);
        let mut queue: VecDeque<(&str, crate::Num, usize)> =
            VecDeque::from([(from, num_traits::one(), 0)]);

        while let Some((node, rate, hop_count)) = queue.pop_front() {
            if node == to {
                return Some((rate, hop_count));
            }
            for (next, &(edge_rate, edge_date)) in self.graph.get(node).into_iter().flatten() {
                if edge_date >= min_date && visited.insert(next.as_str()) {
                    queue.push_back((next, rate * edge_rate, hop_count + 1));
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

        fn n(x: i32) -> crate::Num {
            #[cfg(not(feature = "decimal"))]
            return f64::from(x);
            #[cfg(feature = "decimal")]
            return Decimal::from(x);
        }

        fn day(d: u32) -> NaiveDateTime {
            NaiveDate::from_ymd_opt(2024, 1, d)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        }

        fn exchange(prices: &[(&str, &str, i32, u32)]) -> Exchange {
            let mut graph = Graph::new();
            for &(from, to, rate, d) in prices {
                upsert_edge(&mut graph, from, to, n(rate), day(d));
                upsert_edge(&mut graph, to, from, n(1) / n(rate), day(d));
            }
            Exchange { graph }
        }

        #[test]
        fn freshest_bottleneck_wins() {
            // S-X directly is stale (day 5); S-A-B-C-X is fresh (day 10)
            let ex = exchange(&[
                ("S", "A", 2, 10),
                ("A", "B", 1, 10),
                ("B", "C", 1, 10),
                ("C", "X", 1, 10),
                ("S", "X", 1, 5),
            ]);
            assert_eq!(ex.rate("S", "X"), Some(n(2)));
        }

        #[test]
        fn equal_bottleneck_prefers_fewer_hops() {
            // Both S->T paths are bottlenecked by X-T (day 1), so the 2-hop
            // path S-X-T must win over the 5-hop path through A, B, C.
            // A single lexicographic Dijkstra returned 6 here.
            let ex = exchange(&[
                ("S", "A", 2, 10),
                ("A", "B", 1, 10),
                ("B", "C", 1, 10),
                ("C", "X", 1, 10),
                ("S", "X", 1, 5),
                ("X", "T", 3, 1),
            ]);
            assert_eq!(ex.rate("S", "T"), Some(n(3)));
        }

        #[test]
        fn identity_and_unreachable() {
            let ex = exchange(&[("S", "A", 2, 1), ("B", "C", 2, 1)]);
            assert_eq!(ex.rate("S", "S"), Some(n(1)));
            assert_eq!(ex.rate("Z", "Z"), Some(n(1)));
            assert_eq!(ex.rate("S", "C"), None);
            assert_eq!(ex.rate("S", "Z"), None);
        }

        #[test]
        fn newer_price_replaces_older_edge() {
            let ex = exchange(&[("S", "A", 2, 1), ("S", "A", 4, 3), ("S", "A", 8, 2)]);
            assert_eq!(ex.rate("S", "A"), Some(n(4)));
        }

        #[test]
        fn invalid_rates() {
            assert!(is_valid_rate(n(1)));
            assert!(!is_valid_rate(n(0)));
            assert!(!is_valid_rate(n(-1)));
            #[cfg(not(feature = "decimal"))]
            {
                assert!(!is_valid_rate(f64::NAN));
                assert!(!is_valid_rate(f64::INFINITY));
            }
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

    async fn check_exchange<Q: Query>(query: Q) {
        let book = Book::new(query.clone()).await.unwrap();
        let exchange = Exchange::new(Arc::new(query)).await.unwrap();
        let commodities = book.commodities().await.unwrap();
        let find = |mnemonic: &str| {
            commodities
                .iter()
                .find(|c| c.mnemonic == mnemonic)
                .unwrap_or_else(|| panic!("commodity {mnemonic} not found"))
        };

        for (from, to, expected) in expected_rates() {
            let rate = exchange
                .calculate(find(from), find(to))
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

    #[cfg(feature = "sqlite")]
    mod sqlite {
        use test_log::test;

        use crate::SQLiteQuery;

        use super::*;

        #[allow(clippy::unused_async)]
        async fn setup() -> SQLiteQuery {
            let uri: &str = &format!(
                "{}/tests/db/sqlite/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            );

            tracing::info!("work_dir: {:?}", std::env::current_dir());
            SQLiteQuery::new(uri).unwrap()
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            check_exchange(setup().await).await;
        }
    }

    #[cfg(feature = "mysql")]
    mod mysql {
        use test_log::test;

        use crate::MySQLQuery;

        use super::*;

        async fn setup() -> MySQLQuery {
            let uri: &str = "mysql://user:secret@localhost/complex_sample.gnucash";
            MySQLQuery::new(uri)
                .await
                .unwrap_or_else(|e| panic!("{e} uri:{uri:?}"))
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            check_exchange(setup().await).await;
        }
    }

    #[cfg(feature = "postgresql")]
    mod postgresql {
        use test_log::test;

        use crate::PostgreSQLQuery;

        use super::*;

        async fn setup() -> PostgreSQLQuery {
            let uri = "postgresql://user:secret@localhost:5432/complex_sample.gnucash";
            PostgreSQLQuery::new(uri)
                .await
                .unwrap_or_else(|e| panic!("{e} uri:{uri:?}"))
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            check_exchange(setup().await).await;
        }
    }

    #[cfg(feature = "xml")]
    mod xml {
        use test_log::test;

        use crate::XMLQuery;

        use super::*;

        fn setup() -> XMLQuery {
            let path: &str = &format!(
                "{}/tests/db/xml/complex_sample.gnucash",
                env!("CARGO_MANIFEST_DIR")
            );

            tracing::info!("work_dir: {:?}", std::env::current_dir());
            XMLQuery::new(path).unwrap()
        }

        #[test(tokio::test)]
        async fn test_exchange() {
            check_exchange(setup()).await;
        }
    }
}
