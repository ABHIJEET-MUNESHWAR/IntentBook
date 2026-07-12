//! # intentbook-node — composition root and HTTP server
//!
//! Wires the hexagonal crates together, exposes the GraphQL API over axum, runs
//! the background expiry reaper, and installs telemetry.
#![forbid(unsafe_code)]

pub mod config;
pub mod keeper;
pub mod startup;
pub mod telemetry;

pub use config::Config;
pub use startup::{build_app, router, App};
