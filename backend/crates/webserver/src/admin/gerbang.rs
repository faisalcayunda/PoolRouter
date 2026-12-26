//! Role guard for the admin API (DESIGN.md §3; AC-3, AC-4).
//!
//! Every admin write endpoint calls [`masuk`] before it reads its body: valid
//! `Origin` for write methods, a live session, and one of the roles the
//! operation requires. A caller who is authenticated but holds the wrong role
//! gets 403 `akses_ditolak` **and** exactly one `audit_akses` row.
//!
//! The denial row commits in its own transaction. `core::audit::Penulis` shares
//! the caller's transaction so effect and trail commit together, but here the
//! effect is nothing and the row must survive the 403, so it is committed before
//! the response is built. If the row cannot be written the answer is 503: a
//! refusal we cannot record is not a refusal we may answer with 403 (AC-4).

use std::net::SocketAddr;

use axum::extract::rejection::JsonRejection;
use axum::extract::{FromRequest, Request};
use serde::de::DeserializeOwned;

use axum::http::{HeaderMap, Method, StatusCode};
use chrono::{DateTime, Utc};
use poolrouter_core::admin::{GalatSesi, SesiDitolak, SesiTersimpan};
use poolrouter_core::audit::{AksesBaru, Pelaku, Penulis, Peran};
use serde_json::json;
use uuid::Uuid;

use super::login::sumber_ip;
use super::sesi::{AdminState, Galat, hash_dari_cookie, periksa_origin};
use crate::api::admin::FieldError;
use crate::api::problem::ValidasiErrorAdmin;

/// The caller of an authorized admin operation.
#[derive(Debug, Clone)]
pub(super) struct Peminta {
    pub pengguna_id: Uuid,
    /// The role that authorized this call: the first accepted role the caller
    /// holds, in the order the caller passed as `diterima`.
    pub peran: Peran,
    pub sesi_id: Uuid,
    pub sumber_ip: String,
    /// The client a `client_owner` administers (`admin_user.client_id`). Loaded
    /// only when the operation accepts `client_owner`; `None` for every other
    /// role.
    pub client_id: Option<Uuid>,
    /// MFA verification timestamp, if the session has passed the MFA step (AC-15).
    pub mfa_terverifikasi_at: Option<DateTime<Utc>>,
    /// The user has active TOTP right now. Read with the session, so
    /// [`periksa_mfa_segar`] costs no extra query.
    pub mfa_aktif: bool,
}

/// Check `Origin` (write methods only), the session, and the role, in that
/// order. The order matters: a foreign origin must not reach the session row
/// (ADR-0003 rev 5 §3.6f) and must not write an audit row either.
///
/// `operasi` names the attempted operation in the denial row (`putSecret`, ...).
pub(super) async fn masuk(
    s: &AdminState,
    method: &Method,
    headers: &HeaderMap,
    peer: SocketAddr,
    diterima: &[Peran],
    operasi: &'static str,
) -> Result<Peminta, Galat> {
    let (sesi, sekarang) = sesi_dari_permintaan(s, method, headers).await?;
    // The forced password change comes before the role check: an account that still holds a
    // temporary password may do nothing but change it. No audit row: nothing was attempted.
    if sesi.ganti_password_wajib {
        tracing::debug!(
            pengguna_id = %sesi.pengguna_id,
            operasi,
            "admin: kata sandi sementara belum diganti"
        );
        return Err(Galat::baru(
            StatusCode::FORBIDDEN,
            crate::api::problem::ProblemKodeAdmin::GantiPasswordDiperlukan,
        ));
    }

    let ditemukan = peran_aktif(s, sesi.pengguna_id, sekarang).await?;
    let ip = sumber_ip(headers, peer);
    let Some(peran) = ditemukan.iter().find(|p| diterima.contains(p)).copied() else {
        // The row keeps a role even for a caller with no active role: the column
        // is NOT NULL, and recording the role the operation needed states what
        // was attempted instead of inventing a role the caller does not have.
        let tercatat = ditemukan
            .first()
            .copied()
            .or_else(|| diterima.first().copied())
            .unwrap_or(Peran::PlatformAdmin);
        catat_penolakan(s, sesi.clone(), tercatat, operasi, &ip).await?;
        tracing::debug!(
            pengguna_id = %sesi.pengguna_id,
            ditemukan = ?ditemukan,
            diterima = ?diterima,
            "admin: peran tidak mencukupi"
        );
        return Err(Galat::baru(
            StatusCode::FORBIDDEN,
            crate::api::problem::ProblemKodeAdmin::AksesDitolak,
        ));
    };

    let peminta = Peminta {
        pengguna_id: sesi.pengguna_id,
        peran,
        sesi_id: sesi.sesi_id,
        sumber_ip: ip,
        client_id: None,
        mfa_terverifikasi_at: sesi.mfa_terverifikasi_at,
        mfa_aktif: sesi.mfa_aktif,
    };
    let peminta = if diterima.contains(&Peran::ClientOwner) {
        let client_id = sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT client_id FROM admin_user WHERE pengguna_id = $1",
        )
        .bind(peminta.pengguna_id)
        .fetch_one(&s.pool)
        .await
        .map_err(|e| galat_db(&e))?;
        Peminta {
            client_id,
            ..peminta
        }
    } else {
        peminta
    };
    // One line per authorized admin operation: who, as which role, from where,
    // doing what. Ids and names only — never a payload value (AC-6).
    tracing::debug!(
        pengguna_id = %peminta.pengguna_id,
        peran = %peminta.peran,
        sesi_id = %peminta.sesi_id,
        sumber_ip = %peminta.sumber_ip,
        operasi,
        "admin: operasi diizinkan"
    );
    Ok(peminta)
}

/// `Origin` (write methods only), then the session cookie, in that order: a foreign origin must
/// not reach the session row. Authenticating pushes the idle deadline like any ordinary request.
async fn sesi_dari_permintaan(
    s: &AdminState,
    method: &Method,
    headers: &HeaderMap,
) -> Result<(SesiTersimpan, DateTime<Utc>), Galat> {
    periksa_origin(method, headers, &s.asal)?;
    let hash = hash_dari_cookie(headers)?;
    let sekarang = (s.jam)();
    let sesi = s
        .sesi
        .autentikasi(&hash, sekarang)
        .await
        .map_err(|e| galat_sesi(&e))?
        .map_err(tidak_terautentikasi)?;
    Ok((sesi, sekarang))
}

/// The caller of `gantiPasswordMandiri`: the one operation a session with a temporary password may
/// call. It needs no role (a user who has been created but not yet granted a role must still be
/// able to replace the password), so `peran` is the first active role if there is one.
#[derive(Debug, Clone)]
pub(super) struct PemintaMandiri {
    pub pengguna_id: Uuid,
    pub sesi_id: Uuid,
    pub sumber_ip: String,
    pub peran: Option<Peran>,
}

/// [`masuk`] for `gantiPasswordMandiri`: origin, session, and nothing else. Not gated by the
/// forced password change (it is the way out of it) and not by a role.
pub(super) async fn masuk_mandiri(
    s: &AdminState,
    method: &Method,
    headers: &HeaderMap,
    peer: SocketAddr,
) -> Result<PemintaMandiri, Galat> {
    let (sesi, sekarang) = sesi_dari_permintaan(s, method, headers).await?;
    let peran = peran_aktif(s, sesi.pengguna_id, sekarang)
        .await?
        .first()
        .copied();
    Ok(PemintaMandiri {
        pengguna_id: sesi.pengguna_id,
        sesi_id: sesi.sesi_id,
        sumber_ip: sumber_ip(headers, peer),
        peran,
    })
}

/// One `audit_akses` row per refused request, committed on its own so it
/// outlives the 403 (AC-4).
async fn catat_penolakan(
    s: &AdminState,
    sesi: SesiTersimpan,
    peran: Peran,
    operasi: &'static str,
    ip: &str,
) -> Result<(), Galat> {
    let baris = AksesBaru::ditolak(Pelaku::baru(sesi.pengguna_id, peran))
        .dengan_filter(json!({ "operasi": operasi }))
        .dengan_sumber_ip(ip)
        .dengan_sesi(sesi.sesi_id.to_string());
    let mut tx = s.pool.begin().await.map_err(|e| galat_db(&e))?;
    Penulis::baru(&mut tx)
        .catat_akses(baris)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: gagal menulis audit akses ditolak");
            Galat::layanan()
        })?;
    tx.commit().await.map_err(|e| galat_db(&e))?;
    Ok(())
}

/// Roles that are granted, not revoked and not expired at `sekarang`.
pub(super) async fn peran_aktif(
    s: &AdminState,
    pengguna_id: Uuid,
    sekarang: DateTime<Utc>,
) -> Result<Vec<Peran>, Galat> {
    let baris: Vec<(String,)> = sqlx::query_as(
        "SELECT peran FROM admin_user_peran \
         WHERE pengguna_id = $1 AND dicabut_at IS NULL \
           AND (berlaku_sampai IS NULL OR berlaku_sampai > $2) \
         ORDER BY peran",
    )
    .bind(pengguna_id)
    .bind(sekarang)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    Ok(baris
        .iter()
        .filter_map(|(p,)| p.parse::<Peran>().ok())
        .collect())
}

/// 422 `validasi_gagal` from a pure validator's output (AC-7): every failing
/// field with its code, `batas` only when the rule has a numeric parameter, and
/// never the rejected input value.
pub(super) fn galat_validasi(errors: Vec<FieldError>) -> Galat {
    let errors = errors
        .into_iter()
        .map(|e| ValidasiErrorAdmin::dari_kode(e.field, e.kode, e.batas))
        .collect();
    Galat::validasi(errors)
}

fn tidak_terautentikasi(alasan: SesiDitolak) -> Galat {
    tracing::debug!(?alasan, "admin: sesi ditolak");
    Galat::tidak_terautentikasi()
}

fn galat_sesi(e: &GalatSesi) -> Galat {
    // The driver text can carry connection details; log it, never return it.
    tracing::error!(error = %e, "admin: penyimpanan sesi gagal");
    Galat::layanan()
}

fn galat_db(e: &sqlx::Error) -> Galat {
    tracing::error!(error = %e, "admin: kueri gagal");
    Galat::layanan()
}

/// Fresh step-up for the sensitive operations (ADR-0011). Twenty-eight operations: the eight writes of
/// the user management (`createUser`, `resetUserPassword`, `grantUserRole`, `revokeUserRole`,
/// `nonaktifkanUser`, `aktifkanUser`, `resetUserMfa`, `unlinkUserSso`), `tautkanSsoMandiri` (a link
/// the IdP can vouch for without the TOTP code), `createArsipRestore` (the one operation of the archive that starts a copy of
/// archive rows; `listArsipRestore` only reads the caller's own requests with a masked NIK and is not a step-up operation),
/// plus the eighteen that open
/// full NIK, payloads and exports (`searchLogByNik`, `openPayload`, `exportLogAuditor`), the ones that
/// create or change secrets and credentials (`createCredential`, `aktifkanCredential`, `putSecret`,
/// `deleteSecret`, `putUpstreamPoolSecret`, `deleteUpstreamPoolSecret`, `rotateWebhookSecret`), the webhook allowlist (`putWebhookAllowlistEntry`,
/// `deleteWebhookAllowlistEntry`), and the ones whose body decides where secrets and NIK are sent
/// (`createProvider`, `updateProvider`, `createEndpoint`, `updateEndpoint`, `setClientEndpoints`:
/// `base_url` and `body_template` may reference provider secrets and carry every NIK) and `putWebhookConfig`
/// (its `webhook_url` is where every signed delivery of a client goes).
///
/// A user who HAS active TOTP needs an MFA stamp no older than 15 minutes; otherwise 403
/// `mfa_diperlukan` and the client verifies with `verifikasiMfaSesi` and retries. A user without
/// TOTP passes (owner decision): MFA is optional, so nothing here forces enrolment. This replaces
/// the old guard that refused every unstamped session of an auditor or platform admin.
pub(super) fn periksa_mfa_segar(s: &AdminState, peminta: &Peminta) -> Result<(), Galat> {
    if poolrouter_core::admin::mfa::kebijakan::mfa_segar(
        peminta.mfa_aktif,
        peminta.mfa_terverifikasi_at,
        (s.jam)(),
    ) {
        return Ok(());
    }
    tracing::debug!(
        pengguna_id = %peminta.pengguna_id,
        peran = %peminta.peran,
        "admin: verifikasi MFA tidak segar"
    );
    Err(Galat::baru(
        StatusCode::FORBIDDEN,
        crate::api::problem::ProblemKodeAdmin::MfaDiperlukan,
    ))
}

/// Body extractor that never rejects. axum runs extractors before the handler, so a plain `Json<T>`
/// answers 400/415/422 for a bad body before [`masuk`] has decided 401 or 403. This wrapper keeps the
/// parse result instead; the handler calls [`JsonGerbang::ambil`] only after `masuk` (and the MFA guard)
/// succeeded, so authentication, Origin and role always come first (DESIGN.md section 3) and the
/// `akses_ditolak` audit row is written for a wrong role regardless of what the body looks like.
pub(super) struct JsonGerbang<T>(Result<T, JsonRejection>);

impl<T, S> FromRequest<S> for JsonGerbang<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(
            axum::Json::<T>::from_request(req, state)
                .await
                .map(|axum::Json(v)| v),
        ))
    }
}

impl<T> JsonGerbang<T> {
    /// The parsed body, or the central 400/415/422 problem. Call after the gate.
    pub(super) fn ambil(self) -> Result<T, Galat> {
        self.0.map_err(|e| Galat::dari_json(&e))
    }
}
