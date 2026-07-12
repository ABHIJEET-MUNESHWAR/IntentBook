//! # intentbook-types — the off-chain intent (signed-order) domain model
//!
//! Pure, dependency-light types describing an Ethereum limit order expressed as
//! a signed *intent* (à la CoW Protocol). An [`Order`] is what the user signs;
//! its EIP-712-style struct hash yields a deterministic [`OrderUid`] used as the
//! book's primary key. Amounts use a 20-byte [`Address`] and a [`U256`] newtype
//! (backed by `u128` here) so token math stays explicit and integer-only.
//!
//! Nothing in this crate performs I/O; the semantics reconcile with the
//! on-chain settlement contract that would ultimately execute the fills.
#![forbid(unsafe_code)]

use std::fmt;

use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};
use thiserror::Error;

/// A 20-byte Ethereum address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Address(pub [u8; 20]);

impl Address {
    /// The zero address.
    pub const ZERO: Address = Address([0u8; 20]);

    /// Construct from raw bytes.
    #[must_use]
    pub const fn new(bytes: [u8; 20]) -> Self {
        Self(bytes)
    }

    /// Lower-case hex encoding with `0x` prefix.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut s = String::with_capacity(42);
        s.push_str("0x");
        for b in self.0 {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    /// Parse a `0x`-prefixed (or bare) 40-char hex address.
    ///
    /// # Errors
    /// Returns [`TypeError::BadHex`] if the input is not exactly 20 bytes of hex.
    pub fn from_hex(s: &str) -> Result<Self, TypeError> {
        let raw = s.strip_prefix("0x").unwrap_or(s);
        if raw.len() != 40 {
            return Err(TypeError::BadHex);
        }
        let mut out = [0u8; 20];
        for (i, chunk) in raw.as_bytes().chunks(2).enumerate() {
            let hi = hex_val(chunk[0])?;
            let lo = hex_val(chunk[1])?;
            out[i] = (hi << 4) | lo;
        }
        Ok(Self(out))
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

fn hex_val(c: u8) -> Result<u8, TypeError> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(TypeError::BadHex),
    }
}

/// A 256-bit unsigned token amount.
///
/// Backed by `u128` here to stay dependency-free; the public surface is a
/// newtype so a production build can swap in a full 256-bit backing without
/// touching call sites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub struct U256(pub u128);

impl U256 {
    /// Zero.
    pub const ZERO: U256 = U256(0);

    /// Construct from a raw `u128`.
    #[must_use]
    pub const fn new(v: u128) -> Self {
        Self(v)
    }

    /// Saturating addition.
    #[must_use]
    pub fn saturating_add(self, other: U256) -> U256 {
        U256(self.0.saturating_add(other.0))
    }

    /// Saturating subtraction.
    #[must_use]
    pub fn saturating_sub(self, other: U256) -> U256 {
        U256(self.0.saturating_sub(other.0))
    }

    /// Checked multiplication.
    #[must_use]
    pub fn checked_mul(self, other: U256) -> Option<U256> {
        self.0.checked_mul(other.0).map(U256)
    }

    /// True if zero.
    #[must_use]
    pub fn is_zero(self) -> bool {
        self.0 == 0
    }
}

impl fmt::Display for U256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Whether the signed amount is the exact sell amount or the exact buy amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderKind {
    /// The user fixes the sell amount and receives at least `buy_amount`.
    Sell,
    /// The user fixes the buy amount and pays at most `sell_amount`.
    Buy,
}

/// Lifecycle status of an order in the book.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderStatus {
    /// Open and fillable.
    Open,
    /// Fully filled.
    Filled,
    /// Cancelled by the maker.
    Cancelled,
    /// Past its `valid_to` deadline.
    Expired,
}

/// The signature scheme backing an order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SigningScheme {
    /// EIP-712 typed-data signature.
    Eip712,
    /// `eth_sign` personal message.
    EthSign,
    /// EIP-1271 smart-contract signature.
    Eip1271,
}

/// A 65-byte ECDSA signature (`r ‖ s ‖ v`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    /// Signature bytes.
    pub bytes: [u8; 65],
    /// The scheme used to produce it.
    pub scheme: SigningScheme,
}

impl Signature {
    /// Construct from raw bytes and a scheme.
    #[must_use]
    pub const fn new(bytes: [u8; 65], scheme: SigningScheme) -> Self {
        Self { bytes, scheme }
    }
}

/// A deterministic 32-byte order identifier (the EIP-712 struct hash).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct OrderUid(pub [u8; 32]);

impl OrderUid {
    /// Lower-case hex encoding with `0x` prefix.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut s = String::with_capacity(66);
        s.push_str("0x");
        for b in self.0 {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }
}

impl fmt::Display for OrderUid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

/// The signed order intent — exactly the fields the user commits to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    /// Address that owns and signs the order.
    pub owner: Address,
    /// Token being sold.
    pub sell_token: Address,
    /// Token being bought.
    pub buy_token: Address,
    /// Amount of `sell_token` offered (limit).
    pub sell_amount: U256,
    /// Amount of `buy_token` requested (limit).
    pub buy_amount: U256,
    /// Fee amount, denominated in `sell_token`.
    pub fee_amount: U256,
    /// Unix timestamp after which the order is invalid.
    pub valid_to: u64,
    /// Replay-protection nonce.
    pub nonce: u64,
    /// Sell- or buy-fixed semantics.
    pub kind: OrderKind,
    /// Whether the order may be partially filled.
    pub partially_fillable: bool,
}

impl Order {
    /// The deterministic order id: `keccak256` over the canonically encoded
    /// fields (an EIP-712-style struct hash).
    #[must_use]
    pub fn uid(&self) -> OrderUid {
        let mut h = Keccak256::new();
        h.update(self.owner.0);
        h.update(self.sell_token.0);
        h.update(self.buy_token.0);
        h.update(self.sell_amount.0.to_be_bytes());
        h.update(self.buy_amount.0.to_be_bytes());
        h.update(self.fee_amount.0.to_be_bytes());
        h.update(self.valid_to.to_be_bytes());
        h.update(self.nonce.to_be_bytes());
        h.update([matches!(self.kind, OrderKind::Buy) as u8]);
        h.update([self.partially_fillable as u8]);
        let digest = h.finalize();
        let mut out = [0u8; 32];
        out.copy_from_slice(&digest);
        OrderUid(out)
    }

    /// The limit price expressed as `buy_amount / sell_amount` scaled by 1e18,
    /// used for price-time priority ranking. Returns 0 if `sell_amount` is 0.
    #[must_use]
    pub fn limit_price_x18(&self) -> u128 {
        if self.sell_amount.0 == 0 {
            return 0;
        }
        self.buy_amount.0.saturating_mul(1_000_000_000_000_000_000) / self.sell_amount.0
    }

    /// True if the order has passed its deadline at `now`.
    #[must_use]
    pub fn is_expired(&self, now: u64) -> bool {
        now >= self.valid_to
    }

    /// The unordered token pair this order trades.
    #[must_use]
    pub fn pair(&self) -> TokenPair {
        TokenPair::new(self.sell_token, self.buy_token)
    }
}

/// An unordered pair of tokens (canonicalised by address ordering) used to
/// bucket the book.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TokenPair {
    /// The numerically smaller token address.
    pub low: Address,
    /// The numerically larger token address.
    pub high: Address,
}

impl TokenPair {
    /// Build a canonical pair from two tokens (order-independent).
    #[must_use]
    pub fn new(a: Address, b: Address) -> Self {
        if a <= b {
            Self { low: a, high: b }
        } else {
            Self { low: b, high: a }
        }
    }
}

/// Aggregate statistics across the whole order book.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BookStats {
    /// Total orders ever accepted.
    pub total: u64,
    /// Currently open orders.
    pub open: u64,
    /// Filled orders.
    pub filled: u64,
    /// Cancelled orders.
    pub cancelled: u64,
    /// Expired orders.
    pub expired: u64,
}

/// Domain-level errors for this crate.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum TypeError {
    /// Malformed hex input.
    #[error("invalid hex encoding")]
    BadHex,
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn address_hex_roundtrip() {
        let a = Address::new([0xab; 20]);
        let hex = a.to_hex();
        assert_eq!(hex.len(), 42);
        assert_eq!(Address::from_hex(&hex).unwrap(), a);
        assert_eq!(Address::from_hex("0x1234").err(), Some(TypeError::BadHex));
        assert_eq!(
            Address::from_hex(&"zz".repeat(20)).err(),
            Some(TypeError::BadHex)
        );
    }

    #[test]
    fn uid_is_deterministic_and_sensitive() {
        let o = order();
        assert_eq!(o.uid(), o.uid());
        let mut o2 = o.clone();
        o2.nonce = 2;
        assert_ne!(o.uid(), o2.uid());
        assert_eq!(o.uid().to_hex().len(), 66);
    }

    #[test]
    fn price_and_expiry() {
        let o = order();
        assert_eq!(o.limit_price_x18(), 2 * 1_000_000_000_000_000_000);
        assert!(!o.is_expired(999));
        assert!(o.is_expired(1_000));
        let mut z = o.clone();
        z.sell_amount = U256::ZERO;
        assert_eq!(z.limit_price_x18(), 0);
    }

    #[test]
    fn token_pair_is_canonical() {
        let a = Address::new([1; 20]);
        let b = Address::new([2; 20]);
        assert_eq!(TokenPair::new(a, b), TokenPair::new(b, a));
        assert_eq!(
            order().pair(),
            TokenPair::new(order().sell_token, order().buy_token)
        );
    }

    #[test]
    fn u256_arithmetic() {
        assert_eq!(U256::new(5).saturating_sub(U256::new(9)), U256::ZERO);
        assert_eq!(
            U256::new(u128::MAX).saturating_add(U256::new(1)).0,
            u128::MAX
        );
        assert_eq!(U256::new(3).checked_mul(U256::new(4)), Some(U256::new(12)));
        assert!(U256::ZERO.is_zero());
    }
}
