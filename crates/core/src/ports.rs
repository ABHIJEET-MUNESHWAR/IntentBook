//! Ports (hexagonal boundaries) the engine depends on. Adapters live in `infra`.

use async_trait::async_trait;
use futures::stream::BoxStream;
use intentbook_types::{Address, Order, OrderStatus, OrderUid, TokenPair};
use thiserror::Error;

use crate::events::OrderEvent;

/// A stored order together with its current lifecycle status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredOrder {
    /// The signed order.
    pub order: Order,
    /// Current status.
    pub status: OrderStatus,
}

/// Errors crossing a storage port.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PortError {
    /// The underlying adapter failed.
    #[error("port failure: {0}")]
    Backend(String),
    /// A requested entity was not found.
    #[error("not found")]
    NotFound,
    /// A uniqueness constraint was violated (duplicate order).
    #[error("duplicate order")]
    Duplicate,
}

/// Read/write access to the persisted order book.
#[async_trait]
pub trait OrderStore: Send + Sync {
    /// Insert a new order. Fails with [`PortError::Duplicate`] if the uid exists.
    async fn insert(&self, order: Order) -> Result<(), PortError>;
    /// Fetch a single stored order by uid.
    async fn get(&self, uid: &OrderUid) -> Result<StoredOrder, PortError>;
    /// Update the status of an existing order.
    async fn set_status(&self, uid: &OrderUid, status: OrderStatus) -> Result<(), PortError>;
    /// All open orders for a given pair, unsorted.
    async fn open_by_pair(&self, pair: &TokenPair) -> Result<Vec<Order>, PortError>;
    /// All orders owned by an address.
    async fn by_owner(&self, owner: &Address) -> Result<Vec<StoredOrder>, PortError>;
    /// Every stored order (used for stats and the expiry reaper).
    async fn all(&self) -> Result<Vec<StoredOrder>, PortError>;
}

/// Publish side of the event bus.
#[async_trait]
pub trait EventSink: Send + Sync {
    /// Broadcast an event to all subscribers.
    async fn publish(&self, event: OrderEvent);
}

/// Subscribe side of the event bus.
pub trait EventStream: Send + Sync {
    /// Subscribe to the live event stream.
    fn subscribe(&self) -> BoxStream<'static, OrderEvent>;
}
