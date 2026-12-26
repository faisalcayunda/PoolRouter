//! Per-account secret overrides and the health read of an upstream pool (ADR-0014 D2, D3):
//! `listUpstreamPoolSecrets`, `putUpstreamPoolSecret`, `deleteUpstreamPoolSecret`,
//! `getUpstreamPoolKesehatan`.
//!
//! An override replaces one global provider secret for one upstream pool. It is sealed like the global store, with the AAD
//! `upstream_pool:<id>:<nama>` (`core::secret::aad_upstream_pool`), so a ciphertext copied to another account does not open. The
//! value is write-only: no response, audit row or log line carries it, only names and versions. Both writes need fresh MFA, as
//! `putSecret` does, and both forget the account's health (`pr:sehat`) so a new key is not judged by the old key's failures.
//! Forgetting is best effort: Redis being down must not undo a committed override, and the breaker then ages out by its own TTL.

use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use poolrouter_adapter_provider::dokumen::nama_secret;
use poolrouter_core::admin::NilaiAman;
use poolrouter_core::audit::{AksiKonfigurasi, EntitasKonfigurasi, Peran};
use poolrouter_core::rute::sehat::KeadaanAkun;
use poolrouter_core::secret::aad_upstream_pool;
use serde_json::json;
use uuid::Uuid;

use super::gerbang::{masuk, periksa_mfa_segar};
use super::pool::{catat, galat_field};
use super::secret::periksa_nama;
use super::sesi::{AdminState, Galat};
use crate::api::admin::{
    KesehatanUpstreamPool, SecretNilai, UpstreamPoolSecret, UpstreamPoolSecretDaftar,
};
use crate::api::enums::KeadaanAkunUpstream;

/// Overrides are platform-admin only (DESIGN.md section 3).
const PERAN_PA: [Peran; 1] = [Peran::PlatformAdmin];
/// The health read is also open to the operator, who watches the accounts.
const PERAN_KESEHATAN: [Peran; 2] = [Peran::PlatformAdmin, Peran::Operator];

/// `listUpstreamPoolSecrets` (PA): the secrets this account overrides, and the names its provider template references.
pub(super) async fn list_upstream_pool_secrets(
    State(s): State<AdminState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Response, Galat> {
    masuk(
        &s,
        &Method::GET,
        &headers,
        peer,
        &PERAN_PA,
        "listUpstreamPoolSecrets",
    )
    .await?;

    // One row when the pool exists (the LEFT JOINs keep it without a provider document), none when it does not.
    let dokumen: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT v.dokumen->>'base_url', v.dokumen->>'body_template' \
         FROM upstream_pool u \
         LEFT JOIN provider p ON p.provider_id = u.provider_id \
         LEFT JOIN provider_config_versi v ON v.provider_id = p.provider_id \
           AND v.versi = coalesce(p.config_versi_aktif, \
             (SELECT max(v2.versi) FROM provider_config_versi v2 WHERE v2.provider_id = p.provider_id)) \
         WHERE u.upstream_pool_id = $1",
    )
    .bind(id)
    .fetch_optional(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    let Some((base_url, body_template)) = dokumen else {
        return Err(Galat::tidak_ditemukan());
    };
    let dirujuk_template = nama_secret(&[
        base_url.as_deref().unwrap_or_default(),
        body_template.as_deref().unwrap_or_default(),
    ]);

    let baris: Vec<(String, i32, DateTime<Utc>)> = sqlx::query_as(
        "SELECT nama_secret, secret_versi, diubah_at FROM upstream_pool_secret \
         WHERE upstream_pool_id = $1 ORDER BY nama_secret",
    )
    .bind(id)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    let ditimpa = baris
        .into_iter()
        .map(|(nama_secret, versi, diubah_at)| UpstreamPoolSecret {
            nama_secret,
            secret_versi: i64::from(versi),
            diubah_at,
        })
        .collect();
    Ok(Json(UpstreamPoolSecretDaftar {
        ditimpa,
        dirujuk_template,
    })
    .into_response())
}

/// `putUpstreamPoolSecret` (PA, step-up): create or replace the override. 422 `tidak_ada` on `nama` when no global secret has
/// that name; 404 when the pool does not exist.
pub(super) async fn put_upstream_pool_secret(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((id, nama)): Path<(Uuid, String)>,
    body: Result<Json<SecretNilai>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(
        &s,
        &method,
        &headers,
        peer,
        &PERAN_PA,
        "putUpstreamPoolSecret",
    )
    .await?;
    periksa_mfa_segar(&s, &peminta)?;
    let axum::Json(req) = body.map_err(|e| Galat::dari_json(&e))?;
    periksa_nama(&nama)?;

    // The AAD binds the envelope to this account and name; the plaintext never leaves this function.
    let amplop = s
        .brankas
        .enkripsi(&aad_upstream_pool(id, &nama), &NilaiAman::baru(req.nilai))
        .map_err(|e| {
            tracing::error!(error = %e, "admin: gagal menyegel override secret");
            Galat::layanan()
        })?;

    let mut tx = s.pool.begin().await.map_err(|e| galat_db(&e))?;
    let pool_ada: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM upstream_pool WHERE upstream_pool_id = $1)",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| galat_db(&e))?;
    if !pool_ada {
        return Err(Galat::tidak_ditemukan());
    }
    let global_ada: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM provider_secret WHERE nama_secret = $1)")
            .bind(&nama)
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| galat_db(&e))?;
    if !global_ada {
        return Err(Galat::validasi(vec![galat_field(
            "nama",
            "tidak_ada",
            None,
        )]));
    }

    // One statement decides insert or replace (see `putSecret`): two first writes of an override cannot both insert.
    let versi: i32 = sqlx::query_scalar(
        "INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_versi, \
         secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh) \
         VALUES ($1, $2, 1, $3, $4, $5, $6, $7) \
         ON CONFLICT (upstream_pool_id, nama_secret) DO UPDATE SET \
         secret_versi = upstream_pool_secret.secret_versi + 1, secret_ciphertext = EXCLUDED.secret_ciphertext, \
         secret_dek_terbungkus = EXCLUDED.secret_dek_terbungkus, secret_nonce = EXCLUDED.secret_nonce, \
         kek_id = EXCLUDED.kek_id, diubah_at = now(), diubah_oleh = EXCLUDED.diubah_oleh \
         RETURNING secret_versi",
    )
    .bind(id)
    .bind(&nama)
    .bind(&amplop.ciphertext)
    .bind(&amplop.dek_terbungkus)
    .bind(amplop.nonce.as_slice())
    .bind(&amplop.kek_id)
    .bind(peminta.pengguna_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| {
        // The global secret was deleted between the check above and this insert.
        if matches!(&e, sqlx::Error::Database(d) if d.is_foreign_key_violation()) {
            return Galat::validasi(vec![galat_field("nama", "tidak_ada", None)]);
        }
        galat_db(&e)
    })?;
    // An insert returns 1; a replace returns the old version plus one, which is at least 2.
    let lama = (versi > 1).then_some(versi - 1);

    catat(
        &mut tx,
        &peminta,
        EntitasKonfigurasi::UpstreamPoolSecret,
        if lama.is_some() {
            AksiKonfigurasi::Ubah
        } else {
            AksiKonfigurasi::Buat
        },
        id,
        lama.map(|v| json!({ "nama_secret": nama, "secret_versi": v })),
        Some(json!({ "nama_secret": nama, "secret_versi": versi })),
        format!("putUpstreamPoolSecret {nama}"),
    )
    .await?;
    tx.commit().await.map_err(|e| galat_db(&e))?;

    lupakan_sehat(&s, id).await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `deleteUpstreamPoolSecret` (PA, step-up): the account falls back to the global value. 404 when it has no override (also for
/// a pool that does not exist).
pub(super) async fn delete_upstream_pool_secret(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path((id, nama)): Path<(Uuid, String)>,
) -> Result<Response, Galat> {
    let peminta = masuk(
        &s,
        &method,
        &headers,
        peer,
        &PERAN_PA,
        "deleteUpstreamPoolSecret",
    )
    .await?;
    periksa_mfa_segar(&s, &peminta)?;
    periksa_nama(&nama)?;

    let mut tx = s.pool.begin().await.map_err(|e| galat_db(&e))?;
    let lama: Option<i32> = sqlx::query_scalar(
        "SELECT secret_versi FROM upstream_pool_secret \
         WHERE upstream_pool_id = $1 AND nama_secret = $2 FOR UPDATE",
    )
    .bind(id)
    .bind(&nama)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| galat_db(&e))?;
    let Some(versi) = lama else {
        return Err(Galat::tidak_ditemukan());
    };
    sqlx::query(
        "DELETE FROM upstream_pool_secret WHERE upstream_pool_id = $1 AND nama_secret = $2",
    )
    .bind(id)
    .bind(&nama)
    .execute(&mut *tx)
    .await
    .map_err(|e| galat_db(&e))?;
    catat(
        &mut tx,
        &peminta,
        EntitasKonfigurasi::UpstreamPoolSecret,
        AksiKonfigurasi::Cabut,
        id,
        Some(json!({ "nama_secret": nama, "secret_versi": versi })),
        Some(json!({ "nama_secret": nama })),
        format!("deleteUpstreamPoolSecret {nama}"),
    )
    .await?;
    tx.commit().await.map_err(|e| galat_db(&e))?;

    lupakan_sehat(&s, id).await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// `getUpstreamPoolKesehatan` (PA, operator): the state Redis holds for the account. 503 while Redis cannot answer.
pub(super) async fn get_upstream_pool_kesehatan(
    State(s): State<AdminState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> Result<Response, Galat> {
    masuk(
        &s,
        &Method::GET,
        &headers,
        peer,
        &PERAN_KESEHATAN,
        "getUpstreamPoolKesehatan",
    )
    .await?;
    let ada: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM upstream_pool WHERE upstream_pool_id = $1)",
    )
    .bind(id)
    .fetch_one(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    if !ada {
        return Err(Galat::tidak_ditemukan());
    }
    let status = s.kuota.baca_sehat(&id.to_string()).await.map_err(|_| {
        tracing::warn!(upstream_pool_id = %id, "admin: kesehatan akun tidak terbaca, Redis tidak siap");
        Galat::layanan()
    })?;
    Ok(Json(KesehatanUpstreamPool {
        keadaan: match status.keadaan {
            KeadaanAkun::Tertutup => KeadaanAkunUpstream::Tertutup,
            KeadaanAkun::Istirahat => KeadaanAkunUpstream::Istirahat,
            KeadaanAkun::Terbuka => KeadaanAkunUpstream::Terbuka,
            KeadaanAkun::SetengahTerbuka => KeadaanAkunUpstream::SetengahTerbuka,
        },
        sampai: status.sampai,
        alasan: status.alasan.map(str::to_owned),
        gagal_beruntun: i64::from(status.gagal_beruntun),
    })
    .into_response())
}

/// Forget the account's health after a committed override change. A failure is logged and ignored: the override is already
/// durable, and a breaker that stays is only more cautious.
async fn lupakan_sehat(s: &AdminState, id: Uuid) {
    if s.kuota.hapus_sehat(&id.to_string()).await.is_err() {
        tracing::warn!(upstream_pool_id = %id, "admin: kesehatan akun tidak terhapus, Redis tidak siap");
    }
}

fn galat_db(e: &sqlx::Error) -> Galat {
    tracing::error!(error = %e, "admin: kueri override secret gagal");
    Galat::layanan()
}
