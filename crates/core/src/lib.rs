//! # intentbook-core — hexagonal domain core for the intent order book
//!
//! Pure order-lifecycle logic and ports, independent of any web/DB framework.
//! Adapters live in `intentbook-infra`; the GraphQL surface in `intentbook-api`.
#![forbid(unsafe_code)]

pub mod config;
pub mod engine;
pub mod events;
pub mod ports;
pub mod validate;

pub use config::BookConfig;
pub use engine::{BookEngine, EngineError};
pub use events::OrderEvent;
pub use ports::{EventSink, EventStream, OrderStore, PortError};
pub use validate::{validate_order, ValidationError, Validator};

/// The engine instantiated with a runtime-chosen, type-erased validator — the
/// concrete type the API and node layers depend on.
pub type DynEngine = BookEngine<std::sync::Arc<dyn Validator>>;
