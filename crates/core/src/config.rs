//! Engine configuration.

use serde::{Deserialize, Serialize};

/// Tunables for the order-book engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookConfig {
    /// Reject orders whose lifetime exceeds this many seconds from `now`.
    pub max_validity_secs: u64,
    /// Minimum non-zero sell amount accepted (dust guard).
    pub min_sell_amount: u128,
    /// Maximum number of open orders a single owner may hold.
    pub max_orders_per_owner: usize,
}

impl Default for BookConfig {
    fn default() -> Self {
        Self {
            max_validity_secs: 60 * 60 * 24 * 7, // one week
            min_sell_amount: 1,
            max_orders_per_owner: 1_000,
        }
    }
}
