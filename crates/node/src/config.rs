//! Runtime configuration parsed from CLI flags / environment.

use clap::Parser;

/// IntentBook node configuration.
#[derive(Debug, Clone, Parser)]
#[command(name = "intentbook-node", about = "EIP-712 intent order-book service")]
pub struct Config {
    /// Address the HTTP/GraphQL server binds to.
    #[arg(long, env = "INTENTBOOK_BIND", default_value = "0.0.0.0:8080")]
    pub bind: String,

    /// Address the Prometheus metrics endpoint binds to.
    #[arg(long, env = "INTENTBOOK_METRICS_BIND", default_value = "0.0.0.0:9090")]
    pub metrics_bind: String,

    /// Interval in seconds between expiry-reaper sweeps.
    #[arg(long, env = "INTENTBOOK_REAP_SECS", default_value_t = 5)]
    pub reap_secs: u64,

    /// Maximum open orders a single owner may hold.
    #[arg(long, env = "INTENTBOOK_MAX_ORDERS_PER_OWNER", default_value_t = 1_000)]
    pub max_orders_per_owner: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0:8080".to_string(),
            metrics_bind: "0.0.0.0:9090".to_string(),
            reap_secs: 5,
            max_orders_per_owner: 1_000,
        }
    }
}
