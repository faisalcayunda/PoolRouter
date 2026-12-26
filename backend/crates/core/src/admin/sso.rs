//! The link between an admin account and one SSO identity, `admin_user_sso` (ADR-0011).
//!
//! The webserver reads it at login (the SSO callback) and writes it for the self-service flow; the
//! CLI writes it for `pengguna tautkan-sso` and `lepas-sso` (those live in
//! [`super::kelola_pengguna`] because they need the actor checks of that module and share this
//! module's insert).
//!
//! `subjek` is the identity provider's stable subject, and it is the join key, so it is stored
//! here and nowhere else: never in an audit row, a log line, a metric or an error message.
//! `pr_admin_api` may SELECT, INSERT and DELETE the table but not UPDATE it, so a changed identity
//! is an unlink and a new link, each audited.

use chrono::{DateTime, Utc};
use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

use crate::audit::{AksesBaru, Aksi, GalatAudit, Pelaku, Penulis, Peran};

/// Longest subject the column accepts (`CHECK (length(subjek) BETWEEN 1 AND 255)`).
pub const PANJANG_MAKS_SUBJEK: usize = 255;

/// Is this a value the table would accept as a subject: 1 to 255 characters, no control
/// characters, not only whitespace. Checked before the insert so a bad CLI argument is a clear
/// error instead of a constraint violation.
pub fn subjek_sah(subjek: &str) -> bool {
    let n = subjek.chars().count();
    (1..=PANJANG_MAKS_SUBJEK).contains(&n)
        && !subjek.trim().is_empty()
        && !subjek.chars().any(char::is_control)
}

/// Who a link belongs to, as far as the SSO callback needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AkunTertaut {
    pub pengguna_id: Uuid,
    pub aktif: bool,
}

/// The account linked to `(issuer, subjek)`, if any. One indexed read (`admin_user_sso_identitas_uq`).
pub async fn cari_akun(
    pool: &PgPool,
    issuer: &str,
    subjek: &str,
) -> Result<Option<AkunTertaut>, sqlx::Error> {
    let baris: Option<(Uuid, bool)> = sqlx::query_as(
        "SELECT u.pengguna_id, u.aktif FROM admin_user_sso s \
         JOIN admin_user u USING (pengguna_id) \
         WHERE s.issuer = $1 AND s.subjek = $2",
    )
    .bind(issuer)
    .bind(subjek)
    .fetch_optional(pool)
    .await?;
    Ok(baris.map(|(pengguna_id, aktif)| AkunTertaut { pengguna_id, aktif }))
}

/// Does the account have a link right now?
pub async fn sudah_tertaut(pool: &PgPool, pengguna_id: Uuid) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM admin_user_sso WHERE pengguna_id = $1)")
        .bind(pengguna_id)
        .fetch_one(pool)
        .await
}

/// Why an insert did not link anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HasilTautan {
    Berhasil,
    /// This account already has a link (`admin_user_sso_pkey`).
    AkunSudahTertaut,
    /// This identity is linked to another account (`admin_user_sso_identitas_uq`).
    IdentitasDipakai,
}

/// Insert one link. A unique violation aborts a PostgreSQL transaction, so the caller must drop
/// (roll back) the transaction on any result other than [`HasilTautan::Berhasil`].
pub async fn sisipkan_tautan(
    conn: &mut PgConnection,
    pengguna_id: Uuid,
    issuer: &str,
    subjek: &str,
    oleh: Uuid,
) -> Result<HasilTautan, sqlx::Error> {
    let hasil = sqlx::query(
        "INSERT INTO admin_user_sso (pengguna_id, issuer, subjek, ditautkan_oleh) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(pengguna_id)
    .bind(issuer)
    .bind(subjek)
    .bind(oleh)
    .execute(conn)
    .await;
    match hasil {
        Ok(_) => Ok(HasilTautan::Berhasil),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Ok(match e.constraint() {
            Some("admin_user_sso_identitas_uq") => HasilTautan::IdentitasDipakai,
            _ => HasilTautan::AkunSudahTertaut,
        }),
        Err(e) => Err(e),
    }
}

/// Delete the account's link. `false` when there was none.
pub async fn hapus_tautan(conn: &mut PgConnection, pengguna_id: Uuid) -> Result<bool, sqlx::Error> {
    let r = sqlx::query("DELETE FROM admin_user_sso WHERE pengguna_id = $1")
        .bind(pengguna_id)
        .execute(conn)
        .await?;
    Ok(r.rows_affected() > 0)
}

#[derive(Debug, thiserror::Error)]
pub enum GalatSso {
    #[error("pengguna tidak aktif")]
    PenggunaTidakAktif,
    /// The session that started a link is gone (logout, revocation) or is not the account's.
    #[error("sesi tidak aktif")]
    SesiTidakAktif,
    #[error("audit: {0}")]
    Audit(#[from] GalatAudit),
    #[error("basis data: {0}")]
    BasisData(#[from] sqlx::Error),
}

/// The caller of a self-service link or unlink, as recorded in `audit_akses`.
#[derive(Debug, Clone)]
pub struct PelakuMandiri {
    pub pengguna_id: Uuid,
    /// The role the session acted under (`audit_akses.peran` is NOT NULL).
    pub peran: Peran,
    /// The session the request was made on: a session id, never the cookie token.
    pub sesi_id: String,
    pub sumber_ip: String,
}

fn baris_audit(pelaku: &PelakuMandiri, aksi: Aksi) -> AksesBaru {
    AksesBaru::berhasil(Pelaku::baru(pelaku.pengguna_id, pelaku.peran), aksi)
        .dengan_target_pengguna(pelaku.pengguna_id)
        .dengan_filter(serde_json::json!({ "cara": "mandiri" }))
        .dengan_sumber_ip(pelaku.sumber_ip.clone())
        .dengan_sesi(pelaku.sesi_id.clone())
}

/// Link the caller's own account to `(issuer, subjek)` and audit `tautkan_sso`, in one
/// transaction. The account row is locked and must still be active, so a user deactivated while
/// the identity provider round trip was in flight links nothing. The session that started the link
/// must still exist, belong to the account and be inside its absolute limit at `sekarang`: a logout,
/// a revocation or an expiry during the round trip cancels the link (`SesiTidakAktif`). The idle
/// limit is not checked here; the round trip is bounded by the 10 minute life of the state.
pub async fn tautkan_mandiri(
    pool: &PgPool,
    pelaku: &PelakuMandiri,
    issuer: &str,
    subjek: &str,
    sekarang: DateTime<Utc>,
) -> Result<HasilTautan, GalatSso> {
    let mut tx = pool.begin().await?;
    let aktif: Option<bool> =
        sqlx::query_scalar("SELECT aktif FROM admin_user WHERE pengguna_id = $1 FOR NO KEY UPDATE")
            .bind(pelaku.pengguna_id)
            .fetch_optional(&mut *tx)
            .await?;
    if aktif != Some(true) {
        return Err(GalatSso::PenggunaTidakAktif);
    }
    let sesi_hidup: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM admin_session \
         WHERE sesi_id = $1::uuid AND pengguna_id = $2 AND kedaluwarsa_at > $3)",
    )
    .bind(&pelaku.sesi_id)
    .bind(pelaku.pengguna_id)
    .bind(sekarang)
    .fetch_one(&mut *tx)
    .await?;
    if !sesi_hidup {
        return Err(GalatSso::SesiTidakAktif);
    }
    let hasil = sisipkan_tautan(
        &mut tx,
        pelaku.pengguna_id,
        issuer,
        subjek,
        pelaku.pengguna_id,
    )
    .await?;
    if hasil != HasilTautan::Berhasil {
        // The transaction is poisoned by the violation; dropping it rolls back.
        return Ok(hasil);
    }
    Penulis::baru(&mut tx)
        .catat_akses(baris_audit(pelaku, Aksi::TautkanSso))
        .await?;
    tx.commit().await?;
    Ok(HasilTautan::Berhasil)
}

/// Remove the caller's own link and audit `lepas_sso`, in one transaction. `false` when the
/// account had no link (nothing is audited then).
pub async fn lepas_mandiri(pool: &PgPool, pelaku: &PelakuMandiri) -> Result<bool, GalatSso> {
    let mut tx = pool.begin().await?;
    if !hapus_tautan(&mut tx, pelaku.pengguna_id).await? {
        return Ok(false);
    }
    Penulis::baru(&mut tx)
        .catat_akses(baris_audit(pelaku, Aksi::LepasSso))
        .await?;
    tx.commit().await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subjek_sah_follows_the_column_check_and_refuses_control_characters() {
        assert!(subjek_sah("7b0c0f3e-1d6e-4c5e-9d1a-0f1a2b3c4d5e"));
        assert!(subjek_sah("a"));
        assert!(subjek_sah(&"x".repeat(PANJANG_MAKS_SUBJEK)));
        assert!(!subjek_sah(""));
        assert!(!subjek_sah("   "));
        assert!(!subjek_sah(&"x".repeat(PANJANG_MAKS_SUBJEK + 1)));
        assert!(!subjek_sah("a\nb"));
        assert!(!subjek_sah("a\u{0}b"));
    }
}
