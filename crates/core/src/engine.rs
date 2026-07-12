//! The book engine: orchestrates the order store, the pluggable [`Validator`],
//! and the event sink to accept, cancel, expire, and query signed orders while
//! keeping the write-side event stream in sync.

use std::sync::Arc;

use intentbook_types::{Address, BookStats, Order, OrderStatus, OrderUid, TokenPair, U256};

use crate::config::BookConfig;
use crate::events::OrderEvent;
use crate::ports::{EventSink, OrderStore, PortError, StoredOrder};
use crate::validate::{validate_order, ValidationError, Validator};

/// Errors surfaced by the engine.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// A storage port failed.
    #[error(transparent)]
    Port(#[from] PortError),
    /// The order failed validation.
    #[error(transparent)]
    Validation(#[from] ValidationError),
    /// The owner already holds the maximum number of open orders.
    #[error("owner order limit reached")]
    OwnerLimit,
    /// The order cannot transition (e.g. cancel a filled order).
    #[error("illegal state transition")]
    IllegalTransition,
}

/// One price level in the aggregated book depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DepthLevel {
    /// Limit price of `buy_amount / sell_amount` scaled by 1e18.
    pub price_x18: u128,
    /// Total sell-side liquidity at this price.
    pub sell_amount: U256,
    /// Number of orders aggregated at this level.
    pub orders: u32,
}

/// The composition of ports that drive order-book operations. Generic over the
/// signature [`Validator`] so the strategy is chosen at the composition root.
pub struct BookEngine<V: Validator> {
    store: Arc<dyn OrderStore>,
    events: Arc<dyn EventSink>,
    validator: V,
    config: BookConfig,
}

impl<V: Validator> BookEngine<V> {
    /// Assemble an engine from its ports, validator, and configuration.
    #[must_use]
    pub fn new(
        store: Arc<dyn OrderStore>,
        events: Arc<dyn EventSink>,
        validator: V,
        config: BookConfig,
    ) -> Self {
        Self {
            store,
            events,
            validator,
            config,
        }
    }

    /// The active configuration.
    #[must_use]
    pub fn config(&self) -> BookConfig {
        self.config
    }

    /// Validate and accept a new signed order, returning its uid.
    ///
    /// # Errors
    /// Returns [`EngineError`] on validation failure, owner-limit breach, or a
    /// storage fault (including a duplicate uid).
    pub async fn place_order(&self, order: Order, now: u64) -> Result<OrderUid, EngineError> {
        validate_order(&order, &self.config, &self.validator, now)?;

        let open = self.store.by_owner(&order.owner).await?;
        let open_count = open
            .iter()
            .filter(|o| o.status == OrderStatus::Open)
            .count();
        if open_count >= self.config.max_orders_per_owner {
            return Err(EngineError::OwnerLimit);
        }

        let uid = order.uid();
        let owner = order.owner;
        let pair = order.pair();
        self.store.insert(order).await?;
        self.events
            .publish(OrderEvent::OrderPlaced { uid, owner, pair })
            .await;
        Ok(uid)
    }

    /// Fetch a stored order by uid.
    ///
    /// # Errors
    /// Returns [`EngineError`] if the order is missing or the port fails.
    pub async fn get_order(&self, uid: &OrderUid) -> Result<StoredOrder, EngineError> {
        Ok(self.store.get(uid).await?)
    }

    /// All orders owned by an address.
    ///
    /// # Errors
    /// Returns [`EngineError`] on port failure.
    pub async fn orders_by_owner(&self, owner: &Address) -> Result<Vec<StoredOrder>, EngineError> {
        Ok(self.store.by_owner(owner).await?)
    }

    /// Cancel an open order owned by `owner`.
    ///
    /// # Errors
    /// Returns [`EngineError`] if the order is missing, not owned by `owner`, or
    /// not currently open.
    pub async fn cancel_order(&self, uid: &OrderUid, owner: &Address) -> Result<(), EngineError> {
        let stored = self.store.get(uid).await?;
        if &stored.order.owner != owner {
            return Err(EngineError::Port(PortError::NotFound));
        }
        if stored.status != OrderStatus::Open {
            return Err(EngineError::IllegalTransition);
        }
        self.store.set_status(uid, OrderStatus::Cancelled).await?;
        self.events
            .publish(OrderEvent::OrderCancelled { uid: *uid })
            .await;
        Ok(())
    }

    /// Mark an open order as filled with the executed amounts.
    ///
    /// # Errors
    /// Returns [`EngineError`] if the order is missing or not open.
    pub async fn mark_filled(
        &self,
        uid: &OrderUid,
        executed_sell: U256,
        executed_buy: U256,
    ) -> Result<(), EngineError> {
        let stored = self.store.get(uid).await?;
        if stored.status != OrderStatus::Open {
            return Err(EngineError::IllegalTransition);
        }
        self.store.set_status(uid, OrderStatus::Filled).await?;
        self.events
            .publish(OrderEvent::OrderFilled {
                uid: *uid,
                executed_sell,
                executed_buy,
            })
            .await;
        Ok(())
    }

    /// Expire every open order whose deadline has passed at `now`, emitting an
    /// event per expiry, and return the count. This is the reaper's unit of work.
    ///
    /// # Errors
    /// Returns [`EngineError`] on port failure.
    pub async fn reap_expired(&self, now: u64) -> Result<u64, EngineError> {
        let mut count = 0u64;
        for stored in self.store.all().await? {
            if stored.status == OrderStatus::Open && stored.order.is_expired(now) {
                let uid = stored.order.uid();
                self.store.set_status(&uid, OrderStatus::Expired).await?;
                self.events.publish(OrderEvent::OrderExpired { uid }).await;
                count += 1;
            }
        }
        Ok(count)
    }

    /// Aggregate the open orders for `pair` into descending-price depth levels.
    ///
    /// Time complexity: `O(n log n)` in the number of open orders for the pair
    /// (a sort plus a linear group-by).
    ///
    /// # Errors
    /// Returns [`EngineError`] on port failure.
    pub async fn book_depth(&self, pair: &TokenPair) -> Result<Vec<DepthLevel>, EngineError> {
        let mut orders = self.store.open_by_pair(pair).await?;
        orders.sort_by_key(|o| std::cmp::Reverse(o.limit_price_x18()));

        let mut levels: Vec<DepthLevel> = Vec::new();
        for o in orders {
            let price = o.limit_price_x18();
            match levels.last_mut() {
                Some(l) if l.price_x18 == price => {
                    l.sell_amount = l.sell_amount.saturating_add(o.sell_amount);
                    l.orders += 1;
                }
                _ => levels.push(DepthLevel {
                    price_x18: price,
                    sell_amount: o.sell_amount,
                    orders: 1,
                }),
            }
        }
        Ok(levels)
    }

    /// Aggregate statistics across the whole book.
    ///
    /// # Errors
    /// Returns [`EngineError`] on port failure.
    pub async fn stats(&self) -> Result<BookStats, EngineError> {
        let all = self.store.all().await?;
        let mut s = BookStats {
            total: all.len() as u64,
            ..BookStats::default()
        };
        for o in &all {
            match o.status {
                OrderStatus::Open => s.open += 1,
                OrderStatus::Filled => s.filled += 1,
                OrderStatus::Cancelled => s.cancelled += 1,
                OrderStatus::Expired => s.expired += 1,
            }
        }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::AlwaysValid;
    use async_trait::async_trait;
    use intentbook_types::OrderKind;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MemStore(Mutex<Vec<StoredOrder>>);

    #[async_trait]
    impl OrderStore for MemStore {
        async fn insert(&self, order: Order) -> Result<(), PortError> {
            let mut g = self.0.lock().unwrap();
            if g.iter().any(|s| s.order.uid() == order.uid()) {
                return Err(PortError::Duplicate);
            }
            g.push(StoredOrder {
                order,
                status: OrderStatus::Open,
            });
            Ok(())
        }
        async fn get(&self, uid: &OrderUid) -> Result<StoredOrder, PortError> {
            self.0
                .lock()
                .unwrap()
                .iter()
                .find(|s| &s.order.uid() == uid)
                .cloned()
                .ok_or(PortError::NotFound)
        }
        async fn set_status(&self, uid: &OrderUid, status: OrderStatus) -> Result<(), PortError> {
            let mut g = self.0.lock().unwrap();
            let s = g
                .iter_mut()
                .find(|s| &s.order.uid() == uid)
                .ok_or(PortError::NotFound)?;
            s.status = status;
            Ok(())
        }
        async fn open_by_pair(&self, pair: &TokenPair) -> Result<Vec<Order>, PortError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .iter()
                .filter(|s| s.status == OrderStatus::Open && &s.order.pair() == pair)
                .map(|s| s.order.clone())
                .collect())
        }
        async fn by_owner(&self, owner: &Address) -> Result<Vec<StoredOrder>, PortError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .iter()
                .filter(|s| &s.order.owner == owner)
                .cloned()
                .collect())
        }
        async fn all(&self) -> Result<Vec<StoredOrder>, PortError> {
            Ok(self.0.lock().unwrap().clone())
        }
    }

    #[derive(Default)]
    struct NullSink;
    #[async_trait]
    impl EventSink for NullSink {
        async fn publish(&self, _event: OrderEvent) {}
    }

    fn engine() -> BookEngine<AlwaysValid> {
        BookEngine::new(
            Arc::new(MemStore::default()),
            Arc::new(NullSink),
            AlwaysValid,
            BookConfig::default(),
        )
    }

    fn order(nonce: u64, sell: u128, buy: u128) -> Order {
        Order {
            owner: Address::new([1; 20]),
            sell_token: Address::new([2; 20]),
            buy_token: Address::new([3; 20]),
            sell_amount: U256::new(sell),
            buy_amount: U256::new(buy),
            fee_amount: U256::new(1),
            valid_to: 1_000,
            nonce,
            kind: OrderKind::Sell,
            partially_fillable: true,
        }
    }

    #[tokio::test]
    async fn place_get_cancel_flow() {
        let e = engine();
        let uid = e.place_order(order(1, 1_000, 2_000), 0).await.unwrap();
        assert_eq!(e.get_order(&uid).await.unwrap().status, OrderStatus::Open);

        let owner = Address::new([1; 20]);
        e.cancel_order(&uid, &owner).await.unwrap();
        assert_eq!(
            e.get_order(&uid).await.unwrap().status,
            OrderStatus::Cancelled
        );
        // second cancel is an illegal transition
        assert!(matches!(
            e.cancel_order(&uid, &owner).await,
            Err(EngineError::IllegalTransition)
        ));
    }

    #[tokio::test]
    async fn cancel_requires_ownership() {
        let e = engine();
        let uid = e.place_order(order(1, 1_000, 2_000), 0).await.unwrap();
        let stranger = Address::new([9; 20]);
        assert!(matches!(
            e.cancel_order(&uid, &stranger).await,
            Err(EngineError::Port(PortError::NotFound))
        ));
    }

    #[tokio::test]
    async fn duplicate_is_rejected() {
        let e = engine();
        e.place_order(order(1, 1_000, 2_000), 0).await.unwrap();
        assert!(matches!(
            e.place_order(order(1, 1_000, 2_000), 0).await,
            Err(EngineError::Port(PortError::Duplicate))
        ));
    }

    #[tokio::test]
    async fn owner_limit_enforced() {
        let store = Arc::new(MemStore::default());
        let e = BookEngine::new(
            store,
            Arc::new(NullSink),
            AlwaysValid,
            BookConfig {
                max_orders_per_owner: 1,
                ..BookConfig::default()
            },
        );
        e.place_order(order(1, 1_000, 2_000), 0).await.unwrap();
        assert!(matches!(
            e.place_order(order(2, 1_000, 2_000), 0).await,
            Err(EngineError::OwnerLimit)
        ));
    }

    #[tokio::test]
    async fn reaper_expires_open_orders() {
        let e = engine();
        e.place_order(order(1, 1_000, 2_000), 0).await.unwrap();
        assert_eq!(e.reap_expired(2_000).await.unwrap(), 1);
        assert_eq!(e.reap_expired(2_000).await.unwrap(), 0);
        let s = e.stats().await.unwrap();
        assert_eq!(s.expired, 1);
        assert_eq!(s.open, 0);
    }

    #[tokio::test]
    async fn depth_aggregates_by_price() {
        let e = engine();
        // same price (2.0): sell 1000 buy 2000  and  sell 500 buy 1000
        e.place_order(order(1, 1_000, 2_000), 0).await.unwrap();
        e.place_order(order(2, 500, 1_000), 0).await.unwrap();
        // higher price (3.0)
        e.place_order(order(3, 1_000, 3_000), 0).await.unwrap();
        let pair = order(1, 1, 1).pair();
        let depth = e.book_depth(&pair).await.unwrap();
        assert_eq!(depth.len(), 2);
        // highest price first
        assert!(depth[0].price_x18 > depth[1].price_x18);
        assert_eq!(depth[1].orders, 2);
        assert_eq!(depth[1].sell_amount, U256::new(1_500));
    }

    #[tokio::test]
    async fn fill_flow() {
        let e = engine();
        let uid = e.place_order(order(1, 1_000, 2_000), 0).await.unwrap();
        e.mark_filled(&uid, U256::new(1_000), U256::new(2_000))
            .await
            .unwrap();
        assert_eq!(e.get_order(&uid).await.unwrap().status, OrderStatus::Filled);
        assert!(matches!(
            e.mark_filled(&uid, U256::ZERO, U256::ZERO).await,
            Err(EngineError::IllegalTransition)
        ));
    }

    #[tokio::test]
    async fn rejects_invalid_order() {
        let e = engine();
        let mut o = order(1, 1_000, 2_000);
        o.buy_amount = U256::ZERO;
        assert!(matches!(
            e.place_order(o, 0).await,
            Err(EngineError::Validation(ValidationError::ZeroAmount))
        ));
    }
}
