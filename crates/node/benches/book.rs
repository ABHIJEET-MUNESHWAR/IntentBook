//! Criterion benchmarks for the hot book operations: order placement and depth
//! aggregation.

use std::sync::Arc;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use intentbook_core::validate::AlwaysValid;
use intentbook_core::{BookConfig, BookEngine, Validator};
use intentbook_infra::{BroadcastBus, InMemoryOrderStore};
use intentbook_types::{Address, Order, OrderKind, U256};

fn engine() -> Arc<intentbook_core::DynEngine> {
    let validator: Arc<dyn Validator> = Arc::new(AlwaysValid);
    Arc::new(BookEngine::new(
        Arc::new(InMemoryOrderStore::new()),
        Arc::new(BroadcastBus::new(1_024)),
        validator,
        BookConfig::default(),
    ))
}

fn order(nonce: u64) -> Order {
    Order {
        owner: Address::new([1; 20]),
        sell_token: Address::new([2; 20]),
        buy_token: Address::new([3; 20]),
        sell_amount: U256::new(1_000 + u128::from(nonce % 7)),
        buy_amount: U256::new(2_000),
        fee_amount: U256::new(1),
        valid_to: u64::MAX,
        nonce,
        kind: OrderKind::Sell,
        partially_fillable: true,
    }
}

fn bench_place(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    c.bench_function("place_order", |b| {
        let mut nonce = 0u64;
        b.iter(|| {
            let e = engine();
            nonce += 1;
            rt.block_on(async { e.place_order(order(nonce), 0).await.unwrap() })
        });
    });
}

fn bench_depth(c: &mut Criterion) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let mut group = c.benchmark_group("book_depth");
    for n in [64u64, 256, 1_024] {
        let e = engine();
        rt.block_on(async {
            for i in 0..n {
                e.place_order(order(i), 0).await.unwrap();
            }
        });
        let pair = order(0).pair();
        group.bench_with_input(BenchmarkId::from_parameter(n), &n, |b, _| {
            b.iter(|| rt.block_on(async { e.book_depth(&pair).await.unwrap() }));
        });
    }
    group.finish();
}

criterion_group!(benches, bench_place, bench_depth);
criterion_main!(benches);
