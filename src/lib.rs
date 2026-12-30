pub mod config;
pub mod device;
pub mod discover;
pub mod queue;
pub mod run;
pub mod send;

/// Comes from `Cargo.toml`, the only place where it is written.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
