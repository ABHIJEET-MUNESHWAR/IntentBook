//! The expiry reaper: a background task that periodically expires open orders
//! whose deadline has passed, guarded by resilient timing.

use std::sync::Arc;
use std::time::Duration;

use intentbook_core::DynEngine;
use intentbook_resilience::{with_timeout, RetryPolicy};

/// Run one reaper sweep with a timeout + retry guard, returning the number of
/// orders expired.
///
/// # Errors
/// Returns an error if the sweep repeatedly fails or times out.
pub async fn reap_once(engine: &DynEngine, now: u64) -> anyhow::Result<u64> {
    let policy = RetryPolicy::default();
    let count = policy
        .retry(|| async {
            with_timeout(Duration::from_secs(5), engine.reap_expired(now))
                .await
                .map_err(|e| anyhow::anyhow!(e))?
                .map_err(|e| anyhow::anyhow!(e))
        })
        .await?;
    Ok(count)
}

/// Spawn the periodic reaper loop. Cancels cleanly when the returned handle is
/// dropped/aborted.
#[must_use]
pub fn spawn_reaper(engine: Arc<DynEngine>, period: Duration) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticker.tick().await;
            let now = now_secs();
            match reap_once(&engine, now).await {
                Ok(n) if n > 0 => {
                    metrics::counter!("intentbook_orders_expired_total").increment(n);
                    tracing::info!(expired = n, "reaper sweep");
                }
                Ok(_) => {}
                Err(e) => tracing::warn!(error = %e, "reaper sweep failed"),
            }
        }
    })
}

fn now_secs() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use intentbook_core::validate::AlwaysValid;
    use intentbook_core::{BookConfig, BookEngine, Validator};
    use intentbook_infra::{BroadcastBus, InMemoryOrderStore};
    use intentbook_types::{Address, Order, OrderKind, U256};

    fn engine() -> Arc<DynEngine> {
        let validator: Arc<dyn Validator> = Arc::new(AlwaysValid);
        Arc::new(BookEngine::new(
            Arc::new(InMemoryOrderStore::new()),
            Arc::new(BroadcastBus::new(16)),
            validator,
            BookConfig::default(),
        ))
    }

    fn order() -> Order {
        Order {
            owner: Address::new([1; 20]),
            sell_token: Address::new([2; 20]),
            buy_token: Address::new([3; 20]),
            sell_amount: U256::new(1_000),
            buy_amount: U256::new(2_000),
            fee_amount: U256::new(1),
            valid_to: 100,
            nonce: 1,
            kind: OrderKind::Sell,
            partially_fillable: true,
        }
    }

    #[tokio::test]
    async fn reap_once_expires() {
        let e = engine();
        e.place_order(order(), 0).await.unwrap();
        assert_eq!(reap_once(&e, 200).await.unwrap(), 1);
        assert_eq!(reap_once(&e, 200).await.unwrap(), 0);
    }
}
