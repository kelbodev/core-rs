//! Kelbo 3: core in Rust (vedi docs/ARCHITECTURE.md).

pub mod app;
pub mod assets;
pub mod env;
pub mod errors;
pub mod i18n;
pub mod security;
#[cfg(feature = "window")]
pub mod window;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
