//! The `qa` command and the web API that join every other crate into one tool.
//!
//! - [`runs`]: what the web API needs from a run service (the interface between the two)
//! - [`store`]: run folders, short run IDs and atomic `run.json`
//! - [`pipeline`]: the whole run, from config to `report.html`
//! - [`bridge`]: one client type for the agents, and the conversions their requests need
//! - [`service`]: the real run service behind the web API
//! - [`cli`]: the `qa` command line
//! - [`commands`]: `qa lint-doc`, `qa setup`, `qa doctor` and `qa serve` on the command line
//! - [`serve`]: the Axum web API (`qa serve`)
//! - [`setup`], [`doctor`], [`lint`]: `qa setup`, `qa doctor` and `qa lint-doc`

pub mod app;
pub mod bridge;
pub mod cli;
pub mod commands;
pub mod doctor;
pub mod lint;
pub mod pipeline;
pub mod research;
pub mod runs;
pub mod serve;
pub mod service;
pub mod setup;
pub mod store;
