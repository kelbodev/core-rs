//! Kelbo 3: core in Rust (vedi docs/ARCHITECTURE.md).
// ApiError è grande (messaggio e parametri) ma è il ramo raro delle risposte: niente Box ovunque
#![allow(clippy::result_large_err)]

pub mod admin;
pub mod app;
pub mod assets;
pub mod body;
pub mod cli;
pub mod config;
pub mod env;
pub mod errors;
pub mod events;
pub mod extensions;
pub mod host;
pub mod i18n;
pub mod install;
pub mod js;
pub mod layout;
pub mod manifest;
pub mod mcp;
pub mod mux;
pub mod native;
pub mod process;
pub mod projects;
pub mod routes;
pub mod security;
pub mod semver;
pub mod service;
pub mod system;
pub mod update;
pub mod vault;
pub mod vault_crypto;
#[cfg(feature = "window")]
pub mod window;
pub mod ws;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
