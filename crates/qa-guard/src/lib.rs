//! The one way out to the network: ownership check, request filter and SSRF-safe proxy.
//!
//! - [`Guard`]: decides every request (host, mode, budget, ownership) and records refusals
//! - [`Proxy`]: listens on `127.0.0.1` and connects only to addresses the guard checked
//! - [`addr`]: the private and reserved addresses a live site may never reach

pub mod addr;
mod guard;
mod proxy;

pub use guard::{
    Guard, GuardError, Layer, Lookup, OwnershipError, Resolve, is_local_target, system_resolver,
};
pub use proxy::Proxy;
