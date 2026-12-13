//! Dependency-free HTTP/JSON API, Prometheus metrics and the web dashboard.

pub mod http;
pub mod server;
pub mod state;

pub use server::{metrics, serve};
pub use state::{ApiState, generate_token};
