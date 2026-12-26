//! API modules: shared enums, problem+json, downstream and admin contracts
//! (SHAA-175), plus the generation tests.

/// `Debug` for the bodies that carry a password, a code, a TOTP secret, recovery codes or a NIK: it names
/// the type and nothing else, so a stray `{:?}` or `?body` in a log line cannot print a secret.
macro_rules! debug_tersamar {
    ($($tipe:ty),+ $(,)?) => {$(
        impl std::fmt::Debug for $tipe {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(concat!(stringify!($tipe), " { .. }"))
            }
        }
    )+};
}

pub mod admin;
pub mod downstream;
pub mod downstream_sesi;
pub mod enums;
pub mod header;
pub mod penolakan;
pub mod problem;
pub mod problem_admin;
#[cfg(test)]
mod tests;
