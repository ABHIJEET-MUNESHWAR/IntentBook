//! # intentbook-api — the GraphQL surface over the book engine
//!
//! A typed `async-graphql` schema exposing order placement, cancellation, and
//! rich read queries (order lookup, per-owner listing, aggregated book depth,
//! and book statistics), plus a live subscription over the domain event stream.
//! More than five operations, so GraphQL is the right transport (per house
//! guidelines) over a spray of REST endpoints.
#![forbid(unsafe_code)]

use std::sync::Arc;

use async_graphql::{Context, Enum, InputObject, Object, Schema, SimpleObject, Subscription};
use futures::Stream;
use intentbook_core::events::OrderEvent;
use intentbook_core::ports::EventStream;
use intentbook_core::{DynEngine, EngineError};
use intentbook_types::{
    Address, Order, OrderKind, OrderStatus, OrderUid, TokenPair, TypeError, U256,
};

/// Shared application state injected into every resolver.
#[derive(Clone)]
pub struct AppState {
    /// The domain engine.
    pub engine: Arc<DynEngine>,
    /// The live event stream adapter.
    pub events: Arc<dyn EventStream>,
}

/// The fully assembled schema type.
pub type ApiSchema = Schema<QueryRoot, MutationRoot, SubscriptionRoot>;

/// Build the GraphQL schema with the application state in context.
#[must_use]
pub fn build_schema(state: AppState) -> ApiSchema {
    Schema::build(QueryRoot, MutationRoot, SubscriptionRoot)
        .data(state)
        .finish()
}

fn map_err(e: EngineError) -> async_graphql::Error {
    async_graphql::Error::new(e.to_string())
}

fn addr(s: &str) -> Result<Address, async_graphql::Error> {
    Address::from_hex(s).map_err(|_: TypeError| async_graphql::Error::new("invalid address hex"))
}

/// GraphQL mirror of [`OrderKind`].
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
pub enum GqlOrderKind {
    /// Fixed sell amount.
    Sell,
    /// Fixed buy amount.
    Buy,
}

impl From<GqlOrderKind> for OrderKind {
    fn from(k: GqlOrderKind) -> Self {
        match k {
            GqlOrderKind::Sell => OrderKind::Sell,
            GqlOrderKind::Buy => OrderKind::Buy,
        }
    }
}

/// GraphQL mirror of [`OrderStatus`].
#[derive(Enum, Copy, Clone, Eq, PartialEq)]
pub enum GqlOrderStatus {
    /// Open and fillable.
    Open,
    /// Fully filled.
    Filled,
    /// Cancelled.
    Cancelled,
    /// Expired.
    Expired,
}

impl From<OrderStatus> for GqlOrderStatus {
    fn from(s: OrderStatus) -> Self {
        match s {
            OrderStatus::Open => GqlOrderStatus::Open,
            OrderStatus::Filled => GqlOrderStatus::Filled,
            OrderStatus::Cancelled => GqlOrderStatus::Cancelled,
            OrderStatus::Expired => GqlOrderStatus::Expired,
        }
    }
}

/// Input for placing a new order.
#[derive(InputObject)]
pub struct PlaceOrderInput {
    /// Owner address (0x-hex).
    pub owner: String,
    /// Sell token address (0x-hex).
    pub sell_token: String,
    /// Buy token address (0x-hex).
    pub buy_token: String,
    /// Sell amount (decimal string).
    pub sell_amount: String,
    /// Buy amount (decimal string).
    pub buy_amount: String,
    /// Fee amount in sell token (decimal string).
    pub fee_amount: String,
    /// Unix deadline.
    pub valid_to: u64,
    /// Replay nonce.
    pub nonce: u64,
    /// Order kind.
    pub kind: GqlOrderKind,
    /// Whether partial fills are allowed.
    pub partially_fillable: bool,
}

impl PlaceOrderInput {
    fn into_order(self) -> Result<Order, async_graphql::Error> {
        let parse = |s: &str| -> Result<U256, async_graphql::Error> {
            s.parse::<u128>()
                .map(U256::new)
                .map_err(|_| async_graphql::Error::new("invalid amount"))
        };
        Ok(Order {
            owner: addr(&self.owner)?,
            sell_token: addr(&self.sell_token)?,
            buy_token: addr(&self.buy_token)?,
            sell_amount: parse(&self.sell_amount)?,
            buy_amount: parse(&self.buy_amount)?,
            fee_amount: parse(&self.fee_amount)?,
            valid_to: self.valid_to,
            nonce: self.nonce,
            kind: self.kind.into(),
            partially_fillable: self.partially_fillable,
        })
    }
}

/// A GraphQL view of a stored order.
#[derive(SimpleObject)]
pub struct OrderView {
    /// Order uid (0x-hex).
    pub uid: String,
    /// Owner (0x-hex).
    pub owner: String,
    /// Sell token (0x-hex).
    pub sell_token: String,
    /// Buy token (0x-hex).
    pub buy_token: String,
    /// Sell amount (decimal string).
    pub sell_amount: String,
    /// Buy amount (decimal string).
    pub buy_amount: String,
    /// Deadline.
    pub valid_to: u64,
    /// Status.
    pub status: GqlOrderStatus,
}

impl OrderView {
    fn from_stored(order: &Order, status: OrderStatus) -> Self {
        Self {
            uid: order.uid().to_hex(),
            owner: order.owner.to_hex(),
            sell_token: order.sell_token.to_hex(),
            buy_token: order.buy_token.to_hex(),
            sell_amount: order.sell_amount.to_string(),
            buy_amount: order.buy_amount.to_string(),
            valid_to: order.valid_to,
            status: status.into(),
        }
    }
}

/// A GraphQL depth level.
#[derive(SimpleObject)]
pub struct DepthLevelView {
    /// Price scaled by 1e18 (decimal string).
    pub price_x18: String,
    /// Total sell liquidity (decimal string).
    pub sell_amount: String,
    /// Number of orders at the level.
    pub orders: u32,
}

/// A GraphQL book-statistics view.
#[derive(SimpleObject)]
pub struct StatsView {
    /// Total orders.
    pub total: u64,
    /// Open orders.
    pub open: u64,
    /// Filled orders.
    pub filled: u64,
    /// Cancelled orders.
    pub cancelled: u64,
    /// Expired orders.
    pub expired: u64,
}

fn now_secs() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Root query type.
pub struct QueryRoot;

#[Object]
impl QueryRoot {
    /// Liveness probe.
    async fn health(&self) -> &'static str {
        "ok"
    }

    /// Fetch a single order by uid (0x-hex).
    async fn order(&self, ctx: &Context<'_>, uid: String) -> async_graphql::Result<OrderView> {
        let state = ctx.data::<AppState>()?;
        let uid = parse_uid(&uid)?;
        let s = state.engine.get_order(&uid).await.map_err(map_err)?;
        Ok(OrderView::from_stored(&s.order, s.status))
    }

    /// All orders owned by an address.
    async fn orders_by_owner(
        &self,
        ctx: &Context<'_>,
        owner: String,
    ) -> async_graphql::Result<Vec<OrderView>> {
        let state = ctx.data::<AppState>()?;
        let owner = addr(&owner)?;
        let orders = state
            .engine
            .orders_by_owner(&owner)
            .await
            .map_err(map_err)?;
        Ok(orders
            .iter()
            .map(|s| OrderView::from_stored(&s.order, s.status))
            .collect())
    }

    /// Aggregated book depth for a token pair (descending price).
    async fn book_depth(
        &self,
        ctx: &Context<'_>,
        token_a: String,
        token_b: String,
    ) -> async_graphql::Result<Vec<DepthLevelView>> {
        let state = ctx.data::<AppState>()?;
        let pair = TokenPair::new(addr(&token_a)?, addr(&token_b)?);
        let depth = state.engine.book_depth(&pair).await.map_err(map_err)?;
        Ok(depth
            .into_iter()
            .map(|l| DepthLevelView {
                price_x18: l.price_x18.to_string(),
                sell_amount: l.sell_amount.to_string(),
                orders: l.orders,
            })
            .collect())
    }

    /// Aggregate book statistics.
    async fn stats(&self, ctx: &Context<'_>) -> async_graphql::Result<StatsView> {
        let state = ctx.data::<AppState>()?;
        let s = state.engine.stats().await.map_err(map_err)?;
        Ok(StatsView {
            total: s.total,
            open: s.open,
            filled: s.filled,
            cancelled: s.cancelled,
            expired: s.expired,
        })
    }
}

fn parse_uid(s: &str) -> Result<OrderUid, async_graphql::Error> {
    let raw = s.strip_prefix("0x").unwrap_or(s);
    if raw.len() != 64 {
        return Err(async_graphql::Error::new("invalid uid hex"));
    }
    let mut out = [0u8; 32];
    for (i, chunk) in raw.as_bytes().chunks(2).enumerate() {
        let hv = |c: u8| -> Result<u8, async_graphql::Error> {
            match c {
                b'0'..=b'9' => Ok(c - b'0'),
                b'a'..=b'f' => Ok(c - b'a' + 10),
                b'A'..=b'F' => Ok(c - b'A' + 10),
                _ => Err(async_graphql::Error::new("invalid uid hex")),
            }
        };
        out[i] = (hv(chunk[0])? << 4) | hv(chunk[1])?;
    }
    Ok(OrderUid(out))
}

/// Root mutation type.
pub struct MutationRoot;

#[Object]
impl MutationRoot {
    /// Validate and place a new signed order; returns the order uid.
    async fn place_order(
        &self,
        ctx: &Context<'_>,
        input: PlaceOrderInput,
    ) -> async_graphql::Result<String> {
        let state = ctx.data::<AppState>()?;
        let order = input.into_order()?;
        let uid = state
            .engine
            .place_order(order, now_secs())
            .await
            .map_err(map_err)?;
        Ok(uid.to_hex())
    }

    /// Cancel an open order owned by `owner`.
    async fn cancel_order(
        &self,
        ctx: &Context<'_>,
        uid: String,
        owner: String,
    ) -> async_graphql::Result<bool> {
        let state = ctx.data::<AppState>()?;
        let uid = parse_uid(&uid)?;
        let owner = addr(&owner)?;
        state
            .engine
            .cancel_order(&uid, &owner)
            .await
            .map_err(map_err)?;
        Ok(true)
    }
}

/// Root subscription type.
pub struct SubscriptionRoot;

/// A GraphQL view of a domain event.
#[derive(SimpleObject)]
pub struct EventView {
    /// Event kind discriminant.
    pub kind: String,
    /// Affected order uid (0x-hex).
    pub uid: String,
}

impl From<OrderEvent> for EventView {
    fn from(e: OrderEvent) -> Self {
        match e {
            OrderEvent::OrderPlaced { uid, .. } => EventView {
                kind: "placed".into(),
                uid: uid.to_hex(),
            },
            OrderEvent::OrderCancelled { uid } => EventView {
                kind: "cancelled".into(),
                uid: uid.to_hex(),
            },
            OrderEvent::OrderExpired { uid } => EventView {
                kind: "expired".into(),
                uid: uid.to_hex(),
            },
            OrderEvent::OrderFilled { uid, .. } => EventView {
                kind: "filled".into(),
                uid: uid.to_hex(),
            },
        }
    }
}

#[Subscription]
impl SubscriptionRoot {
    /// Live stream of order-book events.
    async fn order_events(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<impl Stream<Item = EventView>> {
        use futures::StreamExt;
        let state = ctx.data::<AppState>()?;
        Ok(state.events.subscribe().map(EventView::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_graphql::{Request, Value};
    use intentbook_core::validate::AlwaysValid;
    use intentbook_core::{BookConfig, BookEngine, Validator};
    use intentbook_infra::{BroadcastBus, InMemoryOrderStore};

    fn state() -> AppState {
        let store = Arc::new(InMemoryOrderStore::new());
        let bus = Arc::new(BroadcastBus::new(64));
        let validator: Arc<dyn Validator> = Arc::new(AlwaysValid);
        let engine = Arc::new(BookEngine::new(
            store,
            bus.clone(),
            validator,
            BookConfig {
                max_validity_secs: u64::MAX,
                ..BookConfig::default()
            },
        ));
        AppState {
            engine,
            events: bus,
        }
    }

    fn place_mutation() -> &'static str {
        r#"mutation {
            placeOrder(input: {
                owner: "0x0101010101010101010101010101010101010101",
                sellToken: "0x0202020202020202020202020202020202020202",
                buyToken: "0x0303030303030303030303030303030303030303",
                sellAmount: "1000", buyAmount: "2000", feeAmount: "1",
                validTo: 9999999999, nonce: 1, kind: SELL, partiallyFillable: true
            })
        }"#
    }

    #[tokio::test]
    async fn health_and_place_and_query() {
        let schema = build_schema(state());
        let h = schema.execute(Request::new("{ health }")).await;
        assert!(h.errors.is_empty());

        let res = schema.execute(Request::new(place_mutation())).await;
        assert!(res.errors.is_empty(), "{:?}", res.errors);
        let uid = match res.data {
            Value::Object(ref m) => match m.get("placeOrder").unwrap() {
                Value::String(s) => s.clone(),
                _ => panic!("expected string uid"),
            },
            _ => panic!("expected object"),
        };
        assert!(uid.starts_with("0x"));

        let stats = schema
            .execute(Request::new("{ stats { total open } }"))
            .await;
        assert!(stats.errors.is_empty());

        let depth_q = r#"{ bookDepth(tokenA: "0x0202020202020202020202020202020202020202", tokenB: "0x0303030303030303030303030303030303030303") { orders } }"#;
        let depth = schema.execute(Request::new(depth_q)).await;
        assert!(depth.errors.is_empty(), "{:?}", depth.errors);

        let cancel = format!(
            r#"mutation {{ cancelOrder(uid: "{uid}", owner: "0x0101010101010101010101010101010101010101") }}"#
        );
        let c = schema.execute(Request::new(cancel)).await;
        assert!(c.errors.is_empty(), "{:?}", c.errors);
    }

    #[tokio::test]
    async fn bad_inputs_error() {
        let schema = build_schema(state());
        let bad = schema
            .execute(Request::new(r#"{ order(uid: "0xdead") }"#))
            .await;
        assert!(!bad.errors.is_empty());

        let bad_addr = r#"{ ordersByOwner(owner: "nothex") { uid } }"#;
        let r = schema.execute(Request::new(bad_addr)).await;
        assert!(!r.errors.is_empty());
    }
}
