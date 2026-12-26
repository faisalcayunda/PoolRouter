//! Metrics owned by MFA: recovery codes used (AC-7) and changes to a user's MFA state.

use crate::audit::Aksi;

pub const KODE_PEMULIHAN_TOTAL: &str = "poolrouter_mfa_kode_pemulihan_total";
/// Changes to a user's MFA state, labelled by the closed set of [`PerubahanMfa`].
pub const PERUBAHAN_TOTAL: &str = "poolrouter_mfa_perubahan_total";

/// AC-7: exactly one increment per recovery code consumed.
pub fn kode_pemulihan() {
    metrics::counter!(KODE_PEMULIHAN_TOTAL).increment(1);
}

/// The values the `aksi` label of [`PERUBAHAN_TOTAL`] can take. A closed enum, so a new audit
/// action cannot add a label value by accident. The label equals the `audit_akses.aksi` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PerubahanMfa {
    DaftarMfa,
    NonaktifkanMfa,
    GantiKodePemulihan,
    ResetMfa,
}

impl PerubahanMfa {
    pub const SEMUA: [Self; 4] = [
        Self::DaftarMfa,
        Self::NonaktifkanMfa,
        Self::GantiKodePemulihan,
        Self::ResetMfa,
    ];

    pub const fn aksi(self) -> Aksi {
        match self {
            Self::DaftarMfa => Aksi::DaftarMfa,
            Self::NonaktifkanMfa => Aksi::NonaktifkanMfa,
            Self::GantiKodePemulihan => Aksi::GantiKodePemulihan,
            Self::ResetMfa => Aksi::ResetMfa,
        }
    }
}

/// One increment per committed change.
pub fn perubahan(p: PerubahanMfa) {
    metrics::counter!(PERUBAHAN_TOTAL, "aksi" => p.aksi().as_str()).increment(1);
}
