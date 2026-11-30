//! What a Naru plugin process needs to talk to core (`docs/plugins.md`): the
//! wire codec ([`codec`]) and a small async client ([`client`]). This crate
//! never depends on naru's `core`.

pub mod client;
pub mod codec;

pub use client::{ClientError, Core, Env, HandlerResult, run_from_env, serve_stream};
