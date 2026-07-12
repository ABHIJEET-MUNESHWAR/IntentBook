//! Pure order validation — the Strategy pattern for signature verification plus
//! deterministic economic checks. No I/O, fully unit-testable.

use intentbook_types::{Order, U256};
use thiserror::Error;

use crate::config::BookConfig;

/// Why an order was rejected.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ValidationError {
    /// The order deadline is already in the past.
    #[error("order already expired")]
    Expired,
    /// The order lifetime exceeds the configured maximum.
    #[error("validity window too long")]
    ValidityTooLong,
    /// Sell or buy amount is zero.
    #[error("zero amount")]
    ZeroAmount,
    /// Sell amount below the dust threshold.
    #[error("sell amount below minimum")]
    BelowMinimum,
    /// Sell and buy token are identical.
    #[error("sell and buy token are identical")]
    SameToken,
    /// The fee exceeds the sell amount.
    #[error("fee exceeds sell amount")]
    FeeTooHigh,
    /// The signature failed verification.
    #[error("invalid signature")]
    BadSignature,
}

/// Signature-verification strategy. Swappable so tests use a permissive stub
/// while production plugs in real ECDSA/EIP-1271 recovery.
pub trait Validator: Send + Sync {
    /// Return `true` if `order` carries a valid signature from its owner.
    fn verify_signature(&self, order: &Order) -> bool;
}

/// A validator that accepts every signature — for local runs and tests only.
#[derive(Debug, Clone, Copy, Default)]
pub struct AlwaysValid;

impl Validator for AlwaysValid {
    fn verify_signature(&self, _order: &Order) -> bool {
        true
    }
}

/// Type-erasure bridge: an `Arc<dyn Validator>` is itself a [`Validator`]. This
/// lets the composition root pick a strategy at runtime while the generic
/// [`crate::engine::BookEngine`] is instantiated with a single concrete type.
impl Validator for std::sync::Arc<dyn Validator> {
    fn verify_signature(&self, order: &Order) -> bool {
        (**self).verify_signature(order)
    }
}

/// Run all deterministic economic checks plus the pluggable signature check.
///
/// # Errors
/// Returns the first [`ValidationError`] encountered.
pub fn validate_order<V: Validator + ?Sized>(
    order: &Order,
    cfg: &BookConfig,
    validator: &V,
    now: u64,
) -> Result<(), ValidationError> {
    if order.is_expired(now) {
        return Err(ValidationError::Expired);
    }
    if order.valid_to.saturating_sub(now) > cfg.max_validity_secs {
        return Err(ValidationError::ValidityTooLong);
    }
    if order.sell_amount.is_zero() || order.buy_amount.is_zero() {
        return Err(ValidationError::ZeroAmount);
    }
    if order.sell_amount.0 < cfg.min_sell_amount {
        return Err(ValidationError::BelowMinimum);
    }
    if order.sell_token == order.buy_token {
        return Err(ValidationError::SameToken);
    }
    if order.fee_amount > order.sell_amount {
        return Err(ValidationError::FeeTooHigh);
    }
    if !validator.verify_signature(order) {
        return Err(ValidationError::BadSignature);
    }
    let _ = U256::ZERO; // keep the import meaningful across refactors
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use intentbook_types::{Address, OrderKind};

    struct RejectAll;
    impl Validator for RejectAll {
        fn verify_signature(&self, _order: &Order) -> bool {
            false
        }
    }

    fn order() -> Order {
        Order {
            owner: Address::new([1; 20]),
            sell_token: Address::new([2; 20]),
            buy_token: Address::new([3; 20]),
            sell_amount: U256::new(1_000),
            buy_amount: U256::new(2_000),
            fee_amount: U256::new(10),
            valid_to: 1_000,
            nonce: 1,
            kind: OrderKind::Sell,
            partially_fillable: true,
        }
    }

    #[test]
    fn accepts_valid_order() {
        assert!(validate_order(&order(), &BookConfig::default(), &AlwaysValid, 0).is_ok());
    }

    #[test]
    fn rejects_each_failure_mode() {
        let cfg = BookConfig::default();
        let mut o = order();
        assert_eq!(
            validate_order(&o, &cfg, &AlwaysValid, 1_000).unwrap_err(),
            ValidationError::Expired
        );

        o.valid_to = u64::MAX;
        assert_eq!(
            validate_order(&o, &cfg, &AlwaysValid, 0).unwrap_err(),
            ValidationError::ValidityTooLong
        );

        o = order();
        o.buy_amount = U256::ZERO;
        assert_eq!(
            validate_order(&o, &cfg, &AlwaysValid, 0).unwrap_err(),
            ValidationError::ZeroAmount
        );

        o = order();
        o.sell_amount = U256::new(1);
        let strict = BookConfig {
            min_sell_amount: 10,
            ..cfg
        };
        assert_eq!(
            validate_order(&o, &strict, &AlwaysValid, 0).unwrap_err(),
            ValidationError::BelowMinimum
        );

        o = order();
        o.buy_token = o.sell_token;
        assert_eq!(
            validate_order(&o, &cfg, &AlwaysValid, 0).unwrap_err(),
            ValidationError::SameToken
        );

        o = order();
        o.fee_amount = U256::new(5_000);
        assert_eq!(
            validate_order(&o, &cfg, &AlwaysValid, 0).unwrap_err(),
            ValidationError::FeeTooHigh
        );

        assert_eq!(
            validate_order(&order(), &cfg, &RejectAll, 0).unwrap_err(),
            ValidationError::BadSignature
        );
    }
}
