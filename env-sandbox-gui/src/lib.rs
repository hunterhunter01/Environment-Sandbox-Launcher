//! EnvSandbox GUI: an egui front end for the `env-sandbox` core library.
//!
//! * `models`: settings, presets, logs, persistence (no UI, no security logic)
//! * `runner`: background execution via the core
//! * `gui`: egui pages that render state and forward user intent to the core

pub mod gui;
pub mod models;
pub mod runner;
