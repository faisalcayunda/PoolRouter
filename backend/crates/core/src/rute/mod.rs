//! Routing across the accounts of one downstream pool (ADR-0014).
//!
//! One account is one upstream pool. This module holds the parts that need no I/O: the order in which the accounts of a
//! downstream pool are asked for a token ([`pemilih`]), and the model of an account's health ([`sehat`]). Callers ask each
//! account in that order and the first token wins.

pub mod metrik;
pub mod pemilih;
pub mod sehat;

pub use pemilih::{
    AcakRuteAwsLc, AcakRuteTetap, KursorRute, RuteAkun, StrategiRute, SumberAcakRute, urutkan_rute,
};
