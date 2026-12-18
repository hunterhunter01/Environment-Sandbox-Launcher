//! Environment Sandbox Launcher: core library.
//!
//! The binary (`src/main.rs`) is a thin wrapper; all logic lives in modules so
//! integration tests can exercise it directly.

pub mod cli;
pub mod environment;
pub mod error;
pub mod executor;
pub mod launcher;
pub mod risk;
pub mod validator;
