# IntentBook

[![CI](https://github.com/ABHIJEET-MUNESHWAR/IntentBook/actions/workflows/ci.yml/badge.svg)](https://github.com/ABHIJEET-MUNESHWAR/IntentBook/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/rust-stable-orange.svg)](https://www.rust-lang.org)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Stars](https://img.shields.io/github/stars/ABHIJEET-MUNESHWAR/IntentBook?style=social)
![Issues](https://img.shields.io/github/issues/ABHIJEET-MUNESHWAR/IntentBook)
![Last commit](https://img.shields.io/github/last-commit/ABHIJEET-MUNESHWAR/IntentBook)

An **EIP-712 signed-order (intent) order-book service for Ethereum**, written in
production-grade async Rust. Users submit *intents* — signed limit orders that
say "I'll sell X for at least Y" — and the service validates, stores, indexes,
and streams them. It is the off-chain **orderbook** component of an intent-based
DEX such as CoW Protocol: the piece a settlement layer (see the companion
**CowForge** project) consumes to build batches.

## Table of Contents

- [Features](#features)
- [Architecture](#architecture)
- [Component Reference](#component-reference)
- [Request & Lifecycle Flows](#request--lifecycle-flows)
- [Design Patterns & Principles](#design-patterns--principles)
- [Getting Started](#getting-started)
- [GraphQL API](#graphql-api)
- [Configuration](#configuration)
- [Observability](#observability)
- [Testing](#testing)
- [Benchmarks & Complexity](#benchmarks--complexity)
- [Project Structure](#project-structure)

## Features

- **Signed intents** — 20-byte `Address`, 256-bit `U256` amounts, deterministic
  `keccak256` `OrderUid` (an EIP-712-style struct hash).
- **Full lifecycle** — place → open → (filled | cancelled | expired) with a
  compile-time-enforced state machine.
- **Pluggable signature verification** (Strategy pattern) — permissive stub for
  local runs, real ECDSA/EIP-1271 in production.
- **Concurrent order book** — `dashmap` primary store with a secondary index by
  token pair; `O(n log n)` aggregated depth.
- **Resilience** — timeouts, equal-jitter retry, circuit breaker, token-bucket
  rate limiter — all deterministic and unit-tested.
- **Event-driven CQRS** — every write emits a domain event over a broadcast bus;
  a GraphQL subscription streams them live.
- **Background reaper** — periodic, resilient expiry sweeps.
- **Observability** — structured JSON `tracing` + Prometheus metrics.

## Architecture

Hexagonal (ports & adapters). Dependencies point inward; the domain core has no
knowledge of the web or storage frameworks.

```mermaid
flowchart TB
    subgraph Client
        C[GraphQL client / Postman]
    end
    subgraph node["intentbook-node (composition root)"]
        R[axum router\n+ timeout + trace]
        K[expiry reaper task]
        T[telemetry: tracing + Prometheus]
    end
    subgraph api["intentbook-api"]
        S[async-graphql schema\nQuery / Mutation / Subscription]
    end
    subgraph core["intentbook-core (domain)"]
        E[BookEngine]
        V[Validator strategy]
        P[(Ports: OrderStore, EventSink, EventStream)]
    end
    subgraph infra["intentbook-infra (adapters)"]
        DS[InMemoryOrderStore\n+ pair index]
        BUS[BroadcastBus]
    end
    subgraph res["intentbook-resilience"]
        RES[timeout / retry / breaker / rate-limit]
    end

    C -->|HTTP POST /graphql, WS /ws| R --> S --> E
    E --> V
    E -->|via ports| P
    P -.implemented by.-> DS
    P -.implemented by.-> BUS
    K --> E
    E --> RES
    S -->|subscribe| BUS
    T -.instruments.-> R
```

## Component Reference

| Component | Crate | Responsibility |
|---|---|---|
| `Order`, `Address`, `U256`, `OrderUid` | `intentbook-types` | Pure, dependency-light domain model + deterministic uid hashing. |
| `BookEngine` | `intentbook-core` | Orchestrates validation, storage, and events for the full order lifecycle. Generic over the `Validator`. |
| `Validator` (`AlwaysValid`, …) | `intentbook-core` | **Strategy** for signature verification; swapped at the composition root. |
| `OrderStore`, `EventSink`, `EventStream` | `intentbook-core` | Hexagonal **ports** the engine depends on. |
| `InMemoryOrderStore`, `BroadcastBus` | `intentbook-infra` | Concurrent adapters (dashmap + Tokio broadcast). |
| `ApiSchema` | `intentbook-api` | Typed GraphQL surface (Query/Mutation/Subscription). |
| `RetryPolicy`, `CircuitBreaker`, `RateLimiter` | `intentbook-resilience` | Deterministic fault-tolerance primitives. |
| `router`, `spawn_reaper`, telemetry | `intentbook-node` | Composition root, HTTP server, background reaper. |

## Request & Lifecycle Flows

**Place order (happy path):**

```mermaid
sequenceDiagram
    participant C as Client
    participant A as GraphQL
    participant E as BookEngine
    participant V as Validator
    participant S as OrderStore
    participant B as EventBus
    C->>A: mutation placeOrder(input)
    A->>E: place_order(order, now)
    E->>V: verify_signature + economic checks
    V-->>E: ok
    E->>S: insert(order)  (dup → error)
    E->>B: publish(OrderPlaced)
    E-->>A: OrderUid
    A-->>C: 0x… uid
```

**Order state machine (edge cases enforced at the domain boundary):**

```mermaid
stateDiagram-v2
    [*] --> Open: place_order (validated)
    Open --> Filled: mark_filled
    Open --> Cancelled: cancel_order (owner only)
    Open --> Expired: reaper (valid_to passed)
    Filled --> [*]
    Cancelled --> [*]
    Expired --> [*]
```

Rejected transitions (double-cancel, cancel-by-stranger, fill-after-fill) return
typed errors rather than corrupting state.

## Design Patterns & Principles

- **SOLID** — single-responsibility crates; the engine depends on port
  *abstractions*, not concretions (DIP); open for extension via new adapters/validators.
- **Hexagonal architecture** (ports & adapters) + **CQRS**-style event stream.
- **Creational:** Builder (`Schema::build`), Factory (`build_app`).
- **Structural:** Adapter (infra implements core ports), Facade (`BookEngine`).
- **Behavioral:** Strategy (`Validator`), Observer (broadcast event bus).
- **Type-state safety** — newtypes (`Address`, `U256`, `OrderUid`), enums for
  status/kind make illegal states unrepresentable.

## Getting Started

```bash
# Build & test
cargo test --workspace

# Run the node (GraphiQL at http://localhost:8080/graphql)
cargo run --bin intentbook-node

# Or with Docker + Prometheus + Grafana
docker compose up --build
```

## GraphQL API

| Operation | Type | Description |
|---|---|---|
| `health` | query | Liveness probe. |
| `order(uid)` | query | Fetch one order. |
| `ordersByOwner(owner)` | query | All orders for an address. |
| `bookDepth(tokenA, tokenB)` | query | Aggregated descending-price depth. |
| `stats` | query | Book-wide counters. |
| `placeOrder(input)` | mutation | Validate + accept a signed order. |
| `cancelOrder(uid, owner)` | mutation | Cancel an open order. |
| `orderEvents` | subscription | Live event stream. |

A ready-to-import [Postman collection](postman/IntentBook.postman_collection.json)
is included.

## Configuration

All flags have environment-variable equivalents (see [.env.example](.env.example)):
`INTENTBOOK_BIND`, `INTENTBOOK_METRICS_BIND`, `INTENTBOOK_REAP_SECS`,
`INTENTBOOK_MAX_ORDERS_PER_OWNER`.

## Observability

- **Tracing:** structured JSON logs, `RUST_LOG`-controlled.
- **Metrics:** Prometheus endpoint on `:9090` (`intentbook_graphql_requests_total`,
  `intentbook_orders_expired_total`). Scrape config in
  [monitoring/prometheus](monitoring/prometheus/prometheus.yml); Grafana wired in
  `docker-compose.yml`.

## Testing

Unit + integration tests across every crate (domain logic, adapters, GraphQL
resolvers, resilience primitives, reaper).

```text
cargo test --workspace
   types        ... ok
   resilience   ... ok   (timeout, retry, breaker, rate-limit)
   core::validate ... ok
   core::engine ... ok   (place/cancel/fill/reap/depth/limits)
   infra        ... ok   (store index + broadcast bus)
   api          ... ok   (schema execute: place/query/cancel)
   node::keeper ... ok
   test result: ok. 31 passed; 0 failed
```

## Benchmarks & Complexity

Criterion benches in `crates/node/benches/book.rs`:

```bash
cargo bench
```

| Operation | Time complexity | Notes |
|---|---|---|
| `place_order` | `O(1)` amortised | dashmap insert + index append + event publish |
| `get_order` / `set_status` | `O(1)` | hashed uid lookup |
| `book_depth` | `O(n log n)` | sort by price + linear group-by over the pair's open orders |
| `reap_expired` | `O(n)` | single pass over all orders |
| `stats` | `O(n)` | single pass |

## Project Structure

```
IntentBook/
├── crates/
│   ├── types/        # domain model (Order, Address, U256, OrderUid)
│   ├── resilience/   # timeout, retry, circuit breaker, rate limiter
│   ├── core/         # BookEngine, ports, events, validation (hexagonal core)
│   ├── infra/        # in-memory store + broadcast bus (adapters)
│   ├── api/          # async-graphql schema
│   └── node/         # composition root, axum server, reaper, telemetry
├── monitoring/prometheus/
├── postman/
├── Dockerfile
├── docker-compose.yml
└── .github/workflows/ci.yml
```
