//! Pluggable proxy-list providers: proxmint, zuli-proxybroker-extended, crawlex.
//!
//! Every adapter implements the common [`Provider`](crate::Provider) contract so
//! the pool is source-agnostic and `compare` can run all three side by side.

pub mod crawlex;
pub mod proxmint;
pub mod zuli;