//! Domain events emitted by the engine (CQRS write-side notifications).

use intentbook_types::{Address, OrderUid, TokenPair, U256};
use serde::{Deserialize, Serialize};

/// An event describing a state change in the order book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderEvent {
    /// A new order was accepted into the book.
    OrderPlaced {
        /// The order id.
        uid: OrderUid,
        /// The owning address.
        owner: Address,
        /// The traded pair.
        pair: TokenPair,
    },
    /// An order was cancelled by its owner.
    OrderCancelled {
        /// The order id.
        uid: OrderUid,
    },
    /// An order passed its deadline and was expired by the reaper.
    OrderExpired {
        /// The order id.
        uid: OrderUid,
    },
    /// An order was (fully) filled by settlement.
    OrderFilled {
        /// The order id.
        uid: OrderUid,
        /// Executed sell amount.
        executed_sell: U256,
        /// Executed buy amount.
        executed_buy: U256,
    },
}
