//! The two MFA rules, in one place (ADR-0011: MFA is never mandatory, for any role).
//!
//! - After the first factor: does the user still owe a code? Decided by whether the user has
//!   active TOTP, never by role or environment. An identity provider that proves a second
//!   factor in its ID token (`mfa_idp`, SSO only) waives the local code.
//! - Before a sensitive operation: is the session's MFA stamp fresh? Only a user who HAS active
//!   TOTP is asked; a user without TOTP is allowed (owner decision).
//!
//! Pure functions, so the login handler, `GET /auth/me` and the fresh-step-up guard cannot drift.

use chrono::{DateTime, Duration, Utc};

/// How long a verified code keeps the session "fresh" for the sensitive operations.
pub const JENDELA_MFA_SEGAR: Duration = Duration::minutes(15);

/// Whether login must stop at the code step: the user has active TOTP and the identity
/// provider did not already prove a second factor.
#[must_use]
pub const fn langkah_kode(mfa_aktif: bool, mfa_idp: bool) -> bool {
    mfa_aktif && !mfa_idp
}

/// Whether the session may perform a sensitive operation now. A user without active TOTP always
/// may; a user with it needs a stamp no older than [`JENDELA_MFA_SEGAR`]. A stamp in the future
/// (clock moved back) does not count.
#[must_use]
pub fn mfa_segar(
    mfa_aktif: bool,
    mfa_terverifikasi_at: Option<DateTime<Utc>>,
    sekarang: DateTime<Utc>,
) -> bool {
    if !mfa_aktif {
        return true;
    }
    mfa_terverifikasi_at.is_some_and(|t| t <= sekarang && sekarang - t <= JENDELA_MFA_SEGAR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn t0() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap()
    }

    #[test]
    fn kode_ditanya_bila_totp_aktif_kecuali_idp_membuktikan() {
        assert!(langkah_kode(true, false));
        assert!(!langkah_kode(true, true));
        assert!(!langkah_kode(false, false));
        assert!(!langkah_kode(false, true));
    }

    #[test]
    fn pengguna_tanpa_totp_selalu_lolos_segar() {
        assert!(mfa_segar(false, None, t0()));
        assert!(mfa_segar(false, Some(t0() - Duration::days(3)), t0()));
    }

    #[test]
    fn pengguna_ber_totp_butuh_stempel_dalam_lima_belas_menit() {
        assert!(!mfa_segar(true, None, t0()));
        assert!(mfa_segar(true, Some(t0()), t0()));
        assert!(mfa_segar(true, Some(t0() - Duration::minutes(15)), t0()));
        assert!(!mfa_segar(
            true,
            Some(t0() - Duration::minutes(15) - Duration::seconds(1)),
            t0()
        ));
        // A stamp from the future is not a proof.
        assert!(!mfa_segar(true, Some(t0() + Duration::seconds(1)), t0()));
    }
}
