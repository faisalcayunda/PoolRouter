//! Shared domain types and infrastructure for PoolRouter components.
//!
//! The webserver, controller and worker binaries share this crate but never
//! call each other directly; they talk through PostgreSQL and the queue
//! (ADR-0001 section 2).

pub mod admin;
pub mod ambang;
pub mod arsip;
pub mod audit;
pub mod config;
pub mod data_balikan;
pub mod kredensial;
pub mod kuota;
pub mod nik_hmac;
pub mod pem;
pub mod platform_metrik;
pub mod queue;
pub mod retry;
pub mod runtime;
pub mod rute;
pub mod secret;
pub mod secret_akun;
pub mod skema;
pub mod status_api;
pub mod template;
pub mod upstream_metrik;
pub mod webhook;

pub use nik_hmac::nik_hmac;
