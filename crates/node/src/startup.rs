//! Application assembly: wire ports into the engine, build the GraphQL schema,
//! and expose it over an axum router with timeouts and tracing.

use std::sync::Arc;
use std::time::Duration;

use async_graphql::http::GraphiQLSource;
use async_graphql_axum::{GraphQLRequest, GraphQLResponse, GraphQLSubscription};
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::{extract::State, Router};
use intentbook_api::{build_schema, ApiSchema, AppState};
use intentbook_core::validate::AlwaysValid;
use intentbook_core::{BookConfig, BookEngine, Validator};
use intentbook_infra::{BroadcastBus, InMemoryOrderStore};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

use crate::config::Config;

/// The assembled application: an engine, the event bus, and the GraphQL schema.
#[derive(Clone)]
pub struct App {
    /// The GraphQL schema.
    pub schema: ApiSchema,
    /// The shared engine (also driven by the reaper).
    pub engine: Arc<intentbook_core::DynEngine>,
}

/// Build the application graph from configuration.
#[must_use]
pub fn build_app(cfg: &Config) -> App {
    let store = Arc::new(InMemoryOrderStore::new());
    let bus = Arc::new(BroadcastBus::new(4_096));
    let validator: Arc<dyn Validator> = Arc::new(AlwaysValid);
    let engine = Arc::new(BookEngine::new(
        store,
        bus.clone(),
        validator,
        BookConfig {
            max_orders_per_owner: cfg.max_orders_per_owner,
            ..BookConfig::default()
        },
    ));
    let schema = build_schema(AppState {
        engine: engine.clone(),
        events: bus,
    });
    App { schema, engine }
}

/// Build the axum router exposing GraphQL (POST), GraphiQL (GET), a WebSocket
/// subscription endpoint, and a health probe.
pub fn router(app: App) -> Router {
    Router::new()
        .route("/health", get(|| async { "ok" }))
        .route("/graphql", get(graphiql).post(graphql_handler))
        .route_service("/ws", GraphQLSubscription::new(app.schema.clone()))
        .layer(TraceLayer::new_for_http())
        .layer(TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(15),
        ))
        .with_state(app.schema)
}

async fn graphql_handler(State(schema): State<ApiSchema>, req: GraphQLRequest) -> GraphQLResponse {
    metrics::counter!("intentbook_graphql_requests_total").increment(1);
    schema.execute(req.into_inner()).await.into()
}

async fn graphiql() -> impl IntoResponse {
    Html(
        GraphiQLSource::build()
            .endpoint("/graphql")
            .subscription_endpoint("/ws")
            .finish(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_app_wires_engine() {
        let app = build_app(&Config::default());
        assert_eq!(app.engine.config().max_orders_per_owner, 1_000);
    }

    #[tokio::test]
    async fn router_builds() {
        let app = build_app(&Config::default());
        let _ = router(app);
    }
}
