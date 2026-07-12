//! # intentbook-infra — adapters implementing the core ports
//!
//! A concurrent in-memory [`InMemoryOrderStore`] (`dashmap`) with a secondary
//! index by token pair, and a Tokio broadcast [`BroadcastBus`] serving as both
//! [`EventSink`] and [`EventStream`]. A real deployment swaps the store for a
//! sharded Postgres adapter without touching the domain core.
#![forbid(unsafe_code)]

use async_trait::async_trait;
use dashmap::DashMap;
use futures::stream::{BoxStream, StreamExt};
use intentbook_core::events::OrderEvent;
use intentbook_core::ports::{EventSink, EventStream, OrderStore, PortError, StoredOrder};
use intentbook_types::{Address, Order, OrderStatus, OrderUid, TokenPair};
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;

/// Concurrent in-memory order store keyed by [`OrderUid`], with a secondary
/// index from [`TokenPair`] to the set of uids trading that pair.
#[derive(Default)]
pub struct InMemoryOrderStore {
    orders: DashMap<[u8; 32], StoredOrder>,
    by_pair: DashMap<TokenPair, Vec<OrderUid>>,
}

impl InMemoryOrderStore {
    /// An empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait]
impl OrderStore for InMemoryOrderStore {
    async fn insert(&self, order: Order) -> Result<(), PortError> {
        let uid = order.uid();
        if self.orders.contains_key(&uid.0) {
            return Err(PortError::Duplicate);
        }
        let pair = order.pair();
        self.orders.insert(
            uid.0,
            StoredOrder {
                order,
                status: OrderStatus::Open,
            },
        );
        self.by_pair.entry(pair).or_default().push(uid);
        Ok(())
    }

    async fn get(&self, uid: &OrderUid) -> Result<StoredOrder, PortError> {
        self.orders
            .get(&uid.0)
            .map(|e| e.value().clone())
            .ok_or(PortError::NotFound)
    }

    async fn set_status(&self, uid: &OrderUid, status: OrderStatus) -> Result<(), PortError> {
        let mut e = self.orders.get_mut(&uid.0).ok_or(PortError::NotFound)?;
        e.status = status;
        Ok(())
    }

    async fn open_by_pair(&self, pair: &TokenPair) -> Result<Vec<Order>, PortError> {
        let Some(uids) = self.by_pair.get(pair) else {
            return Ok(Vec::new());
        };
        Ok(uids
            .iter()
            .filter_map(|u| self.orders.get(&u.0))
            .filter(|s| s.status == OrderStatus::Open)
            .map(|s| s.order.clone())
            .collect())
    }

    async fn by_owner(&self, owner: &Address) -> Result<Vec<StoredOrder>, PortError> {
        Ok(self
            .orders
            .iter()
            .filter(|e| &e.value().order.owner == owner)
            .map(|e| e.value().clone())
            .collect())
    }

    async fn all(&self) -> Result<Vec<StoredOrder>, PortError> {
        Ok(self.orders.iter().map(|e| e.value().clone()).collect())
    }
}

/// A Tokio broadcast bus used as both event sink and event stream.
#[derive(Clone)]
pub struct BroadcastBus {
    tx: broadcast::Sender<OrderEvent>,
}

impl BroadcastBus {
    /// Create a bus with the given ring-buffer capacity.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let (tx, _rx) = broadcast::channel(capacity);
        Self { tx }
    }

    /// Current number of active subscribers.
    #[must_use]
    pub fn subscriber_count(&self) -> usize {
        self.tx.receiver_count()
    }
}

impl Default for BroadcastBus {
    fn default() -> Self {
        Self::new(1_024)
    }
}

#[async_trait]
impl EventSink for BroadcastBus {
    async fn publish(&self, event: OrderEvent) {
        // A send error only means there are no live receivers — that is fine.
        let _ = self.tx.send(event);
    }
}

impl EventStream for BroadcastBus {
    fn subscribe(&self) -> BoxStream<'static, OrderEvent> {
        BroadcastStream::new(self.tx.subscribe())
            .filter_map(|r| async move { r.ok() })
            .boxed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intentbook_types::{OrderKind, U256};

    fn order(nonce: u64) -> Order {
        Order {
            owner: Address::new([1; 20]),
            sell_token: Address::new([2; 20]),
            buy_token: Address::new([3; 20]),
            sell_amount: U256::new(1_000),
            buy_amount: U256::new(2_000),
            fee_amount: U256::new(1),
            valid_to: 1_000,
            nonce,
            kind: OrderKind::Sell,
            partially_fillable: true,
        }
    }

    #[tokio::test]
    async fn store_insert_index_and_status() {
        let s = InMemoryOrderStore::new();
        let o = order(1);
        let uid = o.uid();
        s.insert(o.clone()).await.unwrap();
        assert_eq!(s.insert(o.clone()).await, Err(PortError::Duplicate));

        assert_eq!(s.open_by_pair(&o.pair()).await.unwrap().len(), 1);
        s.set_status(&uid, OrderStatus::Cancelled).await.unwrap();
        assert_eq!(s.open_by_pair(&o.pair()).await.unwrap().len(), 0);
        assert_eq!(s.get(&uid).await.unwrap().status, OrderStatus::Cancelled);
        assert_eq!(s.by_owner(&o.owner).await.unwrap().len(), 1);
        assert_eq!(s.all().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn missing_lookups() {
        let s = InMemoryOrderStore::new();
        let uid = order(9).uid();
        assert_eq!(s.get(&uid).await, Err(PortError::NotFound));
        assert_eq!(
            s.set_status(&uid, OrderStatus::Filled).await,
            Err(PortError::NotFound)
        );
        assert!(s.open_by_pair(&order(9).pair()).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn bus_publishes_to_subscribers() {
        let bus = BroadcastBus::new(16);
        let mut stream = bus.subscribe();
        assert_eq!(bus.subscriber_count(), 1);
        bus.publish(OrderEvent::OrderCancelled {
            uid: order(1).uid(),
        })
        .await;
        let ev = stream.next().await.unwrap();
        assert!(matches!(ev, OrderEvent::OrderCancelled { .. }));
    }

    #[tokio::test]
    async fn bus_publish_without_subscribers_is_ok() {
        let bus = BroadcastBus::default();
        bus.publish(OrderEvent::OrderExpired {
            uid: order(1).uid(),
        })
        .await;
        assert_eq!(bus.subscriber_count(), 0);
    }
}
