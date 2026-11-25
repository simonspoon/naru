//! The wire format of `docs/plugins.md` section 1. It lives in the
//! `naru-plugin-client` crate (a plugin process needs it without `core`);
//! this re-export keeps every `core::plugins::codec::*` path as it was.

pub use naru_plugin_client::codec::*;
