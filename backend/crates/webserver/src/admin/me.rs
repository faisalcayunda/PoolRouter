//! `getMe` and `updatePreferensi` (ADR-0003 rev 5 §3.6; Addendum A §7.2).
//!
//! - `getMe` is an ordinary authenticated request: it pushes the idle deadline
//!   like any other call, and returns identity, roles (platform_admin first) and `bahasa_ui`. It
//!   is not gated by the forced password change: it is how the client learns about it
//!   (`ganti_password_wajib`).
//! - `PATCH auth/me/preferensi` changes only the caller's own language. There
//!   is no user id in the path or body (the body denies unknown fields), so
//!   there is nothing to point at another user. It does **not** touch the
//!   session (read-only identity lookup), writes no `audit_akses` row, and is
//!   guarded by the `Origin`/`Sec-Fetch-Site` check like every write.

use axum::extract::State;
use axum::extract::rejection::JsonRejection;
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use poolrouter_core::admin::sesi_store::SesiDitolak;
use uuid::Uuid;

use super::sesi::{AdminState, Galat, hash_dari_cookie, periksa_origin};
use crate::api::admin::{Me, MeMfa, MeSso, PreferensiUpdate};
use crate::api::enums::{BahasaUi, MetodeLogin, Peran};
use crate::api::problem::ProblemKodeAdmin;

/// The `Me.mfa` object for `getMe` (AC-14).
///
/// `aktif` is the enrollment answer, `dikonfirmasi_at` says since when, and `sisa_kode_pemulihan`
/// is the count of unused recovery codes. MFA is optional for every role (ADR-0011), so there is
/// no policy field. Read-only: it writes no `audit_akses` row and does not touch the session.
async fn mfa_untuk(s: &AdminState, pengguna_id: Uuid) -> Result<MeMfa, Galat> {
    let keadaan = s.mfa.keadaan(pengguna_id).await.map_err(|e| {
        tracing::error!(error = %e, "admin: pembacaan status MFA gagal");
        Galat::layanan()
    })?;
    let sisa = s.mfa.sisa_kode_pemulihan(pengguna_id).await.map_err(|e| {
        tracing::error!(error = %e, "admin: penghitungan kode pemulihan gagal");
        Galat::layanan()
    })?;
    Ok(MeMfa {
        aktif: keadaan.aktif,
        dikonfirmasi_at: keadaan.dikonfirmasi_at,
        sisa_kode_pemulihan: sisa,
    })
}

fn peran_dari_teks(t: &str) -> Option<Peran> {
    match t {
        "auditor" => Some(Peran::Auditor),
        "operator" => Some(Peran::Operator),
        "platform_admin" => Some(Peran::PlatformAdmin),
        "client_owner" => Some(Peran::ClientOwner),
        _ => None,
    }
}

fn bahasa_dari_teks(t: &str) -> Option<BahasaUi> {
    match t {
        "id" => Some(BahasaUi::Id),
        "en" => Some(BahasaUi::En),
        _ => None,
    }
}

fn galat_db(e: &sqlx::Error) -> Galat {
    // The driver text can carry connection details; log it, never return it.
    tracing::error!(error = %e, "admin: kueri gagal");
    Galat::layanan()
}

fn tidak_terautentikasi(alasan: SesiDitolak) -> Galat {
    tracing::debug!(?alasan, "admin: sesi ditolak");
    Galat::baru(
        StatusCode::UNAUTHORIZED,
        ProblemKodeAdmin::TidakTerautentikasi,
    )
}

/// Roles that are granted, not revoked and not expired at `sekarang`, in contract priority order
/// (`platform_admin` first), so the first element is the role the shell shows. Only this query is
/// ordered so: `gerbang::peran_aktif` decides the role of an authorised call and keeps its own order.
async fn peran_aktif(
    s: &AdminState,
    pengguna_id: Uuid,
    sekarang: DateTime<Utc>,
) -> Result<Vec<Peran>, Galat> {
    let baris: Vec<(String,)> = sqlx::query_as(
        "SELECT peran FROM admin_user_peran \
         WHERE pengguna_id = $1 AND dicabut_at IS NULL \
           AND (berlaku_sampai IS NULL OR berlaku_sampai > $2) \
         ORDER BY CASE peran WHEN 'platform_admin' THEN 0 WHEN 'auditor' THEN 1 \
                             WHEN 'operator' THEN 2 ELSE 3 END",
    )
    .bind(pengguna_id)
    .bind(sekarang)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    Ok(baris.iter().filter_map(|(p,)| peran_dari_teks(p)).collect())
}

pub(super) async fn get_me(
    State(s): State<AdminState>,
    headers: HeaderMap,
) -> Result<Response, Galat> {
    let hash = hash_dari_cookie(&headers)?;
    let sekarang = (s.jam)();
    let sesi = s
        .sesi
        .autentikasi(&hash, sekarang)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: penyimpanan sesi gagal");
            Galat::layanan()
        })?
        .map_err(tidak_terautentikasi)?;

    let baris: (String, Option<Uuid>, Option<String>) = sqlx::query_as(
        "SELECT username, client_id, bahasa_ui FROM admin_user WHERE pengguna_id = $1",
    )
    .bind(sesi.pengguna_id)
    .fetch_one(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    let peran = peran_aktif(&s, sesi.pengguna_id, sekarang).await?;
    let mfa = mfa_untuk(&s, sesi.pengguna_id).await?;
    let tertaut: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM admin_user_sso WHERE pengguna_id = $1)")
            .bind(sesi.pengguna_id)
            .fetch_one(&s.pool)
            .await
            .map_err(|e| galat_db(&e))?;
    let me = Me {
        pengguna_id: sesi.pengguna_id,
        username: baris.0,
        peran,
        client_id: baris.1,
        bahasa_ui: baris.2.as_deref().and_then(bahasa_dari_teks),
        mfa,
        metode_login: match sesi.metode_login {
            poolrouter_core::audit::MetodeLogin::Password => MetodeLogin::Password,
            poolrouter_core::audit::MetodeLogin::Sso => MetodeLogin::Sso,
        },
        sso: MeSso { tertaut },
        ganti_password_wajib: sesi.ganti_password_wajib,
    };
    Ok((StatusCode::OK, axum::Json(me)).into_response())
}

pub(super) async fn update_preferensi(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    body: Result<axum::Json<PreferensiUpdate>, JsonRejection>,
) -> Result<Response, Galat> {
    periksa_origin(&method, &headers, &s.asal)?;
    let hash = hash_dari_cookie(&headers)?;
    let sesi = s
        .sesi
        .identitas(&hash, (s.jam)())
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: penyimpanan sesi gagal");
            Galat::layanan()
        })?
        .map_err(tidak_terautentikasi)?;
    // After the session check on purpose: an unauthenticated caller learns
    // nothing about the body schema.
    let axum::Json(req) = body.map_err(|e| Galat::dari_json(&e))?;
    let nilai = match req.bahasa_ui {
        BahasaUi::Id => "id",
        BahasaUi::En => "en",
    };
    sqlx::query("UPDATE admin_user SET bahasa_ui = $2, diubah_at = now() WHERE pengguna_id = $1")
        .bind(sesi.pengguna_id)
        .bind(nilai)
        .execute(&s.pool)
        .await
        .map_err(|e| galat_db(&e))?;
    Ok((StatusCode::OK, axum::Json(req)).into_response())
}
