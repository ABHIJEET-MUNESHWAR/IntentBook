//! IntentBook node entrypoint.

use std::time::Duration;

use clap::Parser;
use intentbook_node::keeper::spawn_reaper;
use intentbook_node::{build_app, config::Config, router, telemetry};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    dotenvy::dotenv().ok();
    telemetry::init_tracing();

    let cfg = Config::parse();

    if let Ok(addr) = cfg.metrics_bind.parse() {
        if let Err(e) = telemetry::init_metrics(addr) {
            tracing::warn!(error = %e, "metrics exporter not started");
        }
    }

    let app = build_app(&cfg);
    let reaper = spawn_reaper(app.engine.clone(), Duration::from_secs(cfg.reap_secs));

    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!(bind = %cfg.bind, "IntentBook listening");

    let serve = axum::serve(listener, router(app).into_make_service());
    tokio::select! {
        r = serve => r?,
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("shutdown signal received");
        }
    }
    reaper.abort();
    Ok(())
}
