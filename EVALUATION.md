# IntentBook — Self-Evaluation

A candid review of this repository against the production-grade engineering
standards it targets, and the roadmap to close remaining gaps.

## Scorecard

| Standard | Status | Evidence / Gap |
|---|---|---|
| SOLID principles | ✅ | Per-crate SRP; engine depends on port traits (DIP); extension via new adapters/validators (OCP). |
| Microservice pattern | ✅ | Hexagonal + event-driven CQRS (broadcast event stream). |
| Design patterns | ✅ | Strategy (Validator), Adapter, Facade, Builder, Factory, Observer. |
| Partitioning/sharding | ⚠️ | In-memory store is single-node; secondary pair index is a partition seam. Postgres sharding by `owner`/`pair` is the next step. |
| Timeouts/retry/fault tolerance | ✅ | `resilience` crate; reaper wraps sweeps in timeout+retry. |
| Rate limiting / circuit breaker | ✅ | Token bucket + circuit breaker (unit-tested). Not yet mounted as HTTP middleware. |
| Robust error handling | ✅ | `thiserror` typed errors across ports/engine/validation; no `unwrap` on runtime paths. |
| GraphQL over REST | ✅ | 8 operations → `async-graphql`. |
| Test coverage | ✅ | 31 unit/integration tests; every crate covered. Coverage measurement (tarpaulin) is a follow-up. |
| Modular / reusable | ✅ | Clean crate graph; `resilience` reused verbatim across sibling projects. |
| 3rd-party crates | ✅ | Tokio, Serde, thiserror, dashmap, async-graphql, tracing, metrics. |
| Generative/Agentic AI | ⚠️ | Not applicable to a pure orderbook; the CowForge sibling hosts the AI solver-policy layer. |
| Generics | ✅ | `BookEngine<V: Validator>`, generic retry/breaker/limiter over `Clock`. |
| Anchor / on-chain | ⚠️ | Off-chain service by design; settlement is on-chain in CowForge. |
| README + diagrams | ✅ | TOC, badges, mermaid architecture/sequence/state diagrams, flows. |
| Observability | ✅ | JSON tracing + Prometheus metrics. OTLP export is a follow-up. |
| Benchmarks/complexity | ✅ | Criterion benches + documented Big-O table. |
| Monitoring stack | ✅ | Prometheus + Grafana in compose. Alertmanager is a follow-up. |
| CI/CD | ✅ | fmt + clippy(-D warnings) + test + release build. |
| Dockerfile | ✅ | Multi-stage, non-root. |
| Postman collection | ✅ | `postman/IntentBook.postman_collection.json`. |

## Prioritised Improvements

1. **Postgres adapter** with sharding by token pair + the transactional outbox
   pattern for the event stream (durable CQRS).
2. **Real signature recovery** (`secp256k1` / EIP-1271) behind the existing
   `Validator` strategy.
3. **HTTP middleware** mounting the rate limiter + circuit breaker per-IP.
4. **OTLP tracing export** and an Alertmanager ruleset.
5. **Coverage gate** (`cargo tarpaulin`) enforced in CI.
