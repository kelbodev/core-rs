//! Kelbo 3: core in Rust (vedi docs/ARCHITECTURE.md).

pub mod app;
pub mod env;
pub mod errors;
pub mod i18n;
pub mod security;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
