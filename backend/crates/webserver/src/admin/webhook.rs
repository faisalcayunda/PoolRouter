//! Webhook config and delivery log: `getWebhookConfig`, `putWebhookConfig`,
//! `rotateWebhookSecret`, `listWebhookLog` (AC-21–23; DESIGN.md §3.2).
//!
//! A config row may exist without a secret: `secret_versi` and the envelope
//! columns stay NULL until the first rotation, which generates the Standard
//! Webhooks secret at versi 1 (AC-22). The envelope is the shared
//! `core::secret::Brankas` from T1, so `pr_admin_api` cannot SELECT it back.

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use poolrouter_core::admin::NilaiAman;
use poolrouter_core::audit::{
    AksiKonfigurasi, Alasan, EntitasKonfigurasi, KonfigurasiBaru, Penulis, Peran,
};
use poolrouter_core::kredensial::buat_secret_webhook;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::gerbang::{galat_validasi, masuk};
use super::sesi::{AdminState, Galat};
use crate::api::admin::{FieldError, WebhookConfig, WebhookLog, WebhookSecret};
use crate::api::enums::{HasilWebhook, KelasErrorWebhook};
use crate::api::problem::ProblemKodeAdmin;

const PERAN: [Peran; 2] = [Peran::PlatformAdmin, Peran::ClientOwner];
const LOG_MAKS: i64 = 100;

/// One delivery-log row as sqlx returns it: request, time, outcome, status, error class, secret version.
type BarisLog = (
    Uuid,
    DateTime<Utc>,
    String,
    Option<i32>,
    Option<String>,
    Option<i64>,
);

pub(super) async fn get_webhook_config(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(client_id): Path<Uuid>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, &PERAN, "getWebhookConfig").await?;
    pastikan_milik(&peminta, client_id)?;

    // A row created by rotate-first has webhook_url NULL but a secret; a missing row is still 404.
    let baris: Option<(Option<String>, bool, Option<i64>)> = sqlx::query_as(
        "SELECT webhook_url, aktif, secret_versi::bigint FROM client_webhook WHERE client_id = $1",
    )
    .bind(client_id)
    .fetch_optional(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    let Some((webhook_url, aktif, secret_versi)) = baris else {
        return Err(Galat::tidak_ditemukan());
    };

    Ok((
        StatusCode::OK,
        axum::Json(WebhookConfig {
            // Omitted from the wire when the address is not set yet (rotate-first); the schema marks
            // `webhook_url` as nullable and not required, and the client reads it as empty.
            webhook_url,
            aktif,
            secret_versi,
        }),
    )
        .into_response())
}

/// The request body is the shared contract struct from `api::admin`, so the
/// handler and the generated OpenAPI schema cannot drift (AC-1).
pub(super) type PutWebhookBody = crate::api::admin::WebhookConfigPut;

pub(super) async fn put_webhook_config(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(client_id): Path<Uuid>,
    body: super::gerbang::JsonGerbang<PutWebhookBody>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, &PERAN, "putWebhookConfig").await?;
    // The URL decides where the signed deliveries (with NIK) go, so this is a step-up operation (ADR-0011 item 6),
    // checked before the ownership check, the body and any lookup: a refusal costs nothing.
    super::gerbang::periksa_mfa_segar(&s, &peminta)?;
    pastikan_milik(&peminta, client_id)?;
    let body = body.ambil()?;
    ada_client(&s, client_id).await?;
    periksa_skema(&body.webhook_url)?;
    let host = host_url(&body.webhook_url)?;
    // The allowlist gates turning a webhook on. Turning it off must stay possible
    // for a host the platform admin has since removed, otherwise the owner cannot
    // stop the `ditolak_allowlist` failures; the sender skips inactive configs.
    if body.aktif {
        periksa_allowlist(&s, &host).await?;
    }

    let mut tx = s.pool.begin().await.map_err(|e| galat_db(&e))?;
    let secret_versi: Option<i64> = sqlx::query_scalar(
        "INSERT INTO client_webhook (client_id, webhook_url, aktif, diubah_oleh) \
         VALUES ($1, $2, $3, $4) \
         ON CONFLICT (client_id) DO UPDATE \
         SET webhook_url = EXCLUDED.webhook_url, \
             aktif = EXCLUDED.aktif, \
             diubah_oleh = EXCLUDED.diubah_oleh, \
             diubah_at = now() \
         RETURNING secret_versi::bigint",
    )
    .bind(client_id)
    .bind(&body.webhook_url)
    .bind(body.aktif)
    .bind(peminta.pengguna_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| galat_db(&e))?;

    catat(
        &mut tx,
        &peminta,
        AksiKonfigurasi::Ubah,
        client_id,
        None,
        Some(json!({ "webhook_url": body.webhook_url, "aktif": body.aktif })),
        format!("putWebhookConfig {client_id}"),
    )
    .await?;
    tx.commit().await.map_err(|e| galat_db(&e))?;

    Ok((
        StatusCode::OK,
        axum::Json(WebhookConfig {
            webhook_url: Some(body.webhook_url),
            aktif: body.aktif,
            secret_versi,
        }),
    )
        .into_response())
}

pub(super) async fn rotate_webhook_secret(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(client_id): Path<Uuid>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, &PERAN, "rotateWebhookSecret").await?;
    super::gerbang::periksa_mfa_segar(&s, &peminta)?;
    pastikan_milik(&peminta, client_id)?;
    // An unknown client is still 404 (before, the absent config row gave 404; now the row may be inserted,
    // so check the client explicitly or the FK would surface as a 500).
    ada_client(&s, client_id).await?;

    let mut tx = s.pool.begin().await.map_err(|e| galat_db(&e))?;
    // Lock an existing row, or create it. Rotate-first (owner decision 2026-11-24 B): a client may fetch the
    // signing secret before it saves an address, so the row is inserted with webhook_url NULL, aktif=false.
    // The no-op UPDATE on a hit takes the row lock the old `FOR UPDATE` took, keeping rotations serialized.
    let lama: Option<i64> = sqlx::query_scalar(
        "INSERT INTO client_webhook (client_id, aktif, diubah_oleh) \
         VALUES ($1, false, $2) \
         ON CONFLICT (client_id) DO UPDATE SET diubah_oleh = client_webhook.diubah_oleh \
         RETURNING secret_versi::bigint",
    )
    .bind(client_id)
    .bind(peminta.pengguna_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| galat_db(&e))?;

    let versi = lama.unwrap_or(0) + 1;
    let secret = buat_secret_webhook().map_err(|_| Galat::layanan())?;
    let nama = format!("client_webhook {client_id} v{versi}");
    let amplop = s
        .brankas
        .enkripsi(&nama, &NilaiAman::baru(secret.clone()))
        .map_err(|_| Galat::layanan())?;

    sqlx::query(
        "UPDATE client_webhook \
         SET secret_versi = $2, secret_ciphertext = $3, secret_dek_terbungkus = $4, \
             secret_nonce = $5, kek_id = $6, diubah_oleh = $7, diubah_at = now() \
         WHERE client_id = $1",
    )
    .bind(client_id)
    .bind(versi)
    .bind(&amplop.ciphertext)
    .bind(&amplop.dek_terbungkus)
    .bind(amplop.nonce.as_slice())
    .bind(&amplop.kek_id)
    .bind(peminta.pengguna_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| galat_db(&e))?;

    catat(
        &mut tx,
        &peminta,
        AksiKonfigurasi::Ubah,
        client_id,
        lama.map(|v| json!({ "secret_versi": v })),
        Some(json!({ "secret_versi": versi })),
        format!("rotateWebhookSecret {client_id} v{versi}"),
    )
    .await?;
    tx.commit().await.map_err(|e| galat_db(&e))?;

    Ok((
        StatusCode::OK,
        axum::Json(WebhookSecret {
            secret,
            secret_versi: versi,
        }),
    )
        .into_response())
}

#[derive(Deserialize)]
pub(super) struct ListLogQuery {
    dari: Option<DateTime<Utc>>,
    sampai: Option<DateTime<Utc>>,
    hasil: Option<String>,
    kursor: Option<String>,
}

pub(super) async fn list_webhook_log(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(client_id): Path<Uuid>,
    Query(params): Query<ListLogQuery>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, &PERAN, "listWebhookLog").await?;
    pastikan_milik(&peminta, client_id)?;
    ada_client(&s, client_id).await?;

    let (terkirim, gagal) = match params.hasil.as_deref() {
        Some("terkirim") => (true, false),
        Some("gagal") => (false, true),
        Some(other) => {
            return Err(galat_validasi(vec![FieldError {
                field: "hasil",
                kode: "format",
                batas: Some(other.len() as f64),
            }]));
        }
        // No filter means both outcomes. The two flags are filters, not selections:
        // `true` keeps only that outcome, so neither flag means everything.
        None => (false, false),
    };
    let (dari, sampai) = (params.dari, params.sampai);
    let kursor = params
        .kursor
        .as_deref()
        .map(urai_kursor)
        .transpose()?
        .unwrap_or_default();

    let rows: Vec<BarisLog> = sqlx::query_as(
        "WITH sumber AS ( \
             SELECT w.* FROM fn_webhook_log_milik_client($1) w \
             UNION ALL \
             SELECT w.* FROM webhook_log w WHERE $2::boolean AND w.client_id = $3 \
         ) \
         SELECT request_id, sent_at, hasil, http_status, error_class, secret_versi::bigint \
           FROM sumber \
          WHERE client_id = $3 \
            AND ($4::timestamptz IS NULL OR sent_at >= $4) \
            AND ($5::timestamptz IS NULL OR sent_at <= $5) \
            AND ($6::boolean = false OR hasil = 'terkirim') \
            AND ($7::boolean = false OR hasil <> 'terkirim') \
            AND ($8::timestamptz IS NULL OR (sent_at, request_id) < ($8, $9)) \
          ORDER BY sent_at DESC, request_id DESC LIMIT $10",
    )
    .bind(peminta.pengguna_id)
    .bind(peminta.peran == Peran::PlatformAdmin)
    .bind(client_id)
    .bind(dari)
    .bind(sampai)
    .bind(terkirim)
    .bind(gagal)
    .bind(kursor.0)
    .bind(kursor.1)
    .bind(LOG_MAKS)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;

    let daftar: Vec<WebhookLog> = rows
        .into_iter()
        .map(
            |(request_id, sent_at, hasil, http_status, error_class, secret_versi)| WebhookLog {
                request_id,
                sent_at,
                hasil: hasil_dari_db(&hasil),
                http_status: http_status.map(i64::from),
                error_class: error_class.as_deref().map(kelas_dari_db),
                secret_versi,
            },
        )
        .collect();

    Ok((StatusCode::OK, axum::Json(daftar)).into_response())
}

fn pastikan_milik(peminta: &super::gerbang::Peminta, client_id: Uuid) -> Result<(), Galat> {
    if peminta.peran == Peran::ClientOwner && peminta.client_id != Some(client_id) {
        return Err(Galat::tidak_ditemukan());
    }
    Ok(())
}

async fn ada_client(s: &AdminState, client_id: Uuid) -> Result<(), Galat> {
    let ada: Option<Uuid> = sqlx::query_scalar("SELECT client_id FROM client WHERE client_id = $1")
        .bind(client_id)
        .fetch_optional(&s.pool)
        .await
        .map_err(|e| galat_db(&e))?;
    if ada.is_none() {
        return Err(Galat::tidak_ditemukan());
    }
    Ok(())
}

/// The address scheme must be `http` or `https` (owner decision 2026-11-24: plain http is now allowed in
/// every environment). Anything else, including a missing scheme, is rejected with `webhook_not_https`;
/// the code keeps its original wire value so existing clients and the contract do not churn.
fn periksa_skema(webhook_url: &str) -> Result<(), Galat> {
    let parsed = webhook_url.parse::<axum::http::Uri>().ok();
    if !matches!(
        parsed.as_ref().and_then(|u| u.scheme_str()),
        Some("http" | "https")
    ) {
        return Err(Galat::baru(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemKodeAdmin::WebhookTidakHttps,
        ));
    }
    // Userinfo (`https://user:pass@host`) would be stored and returned in clear and
    // is never needed: the receiver is authenticated by the HMAC signature.
    if parsed
        .as_ref()
        .and_then(|u| u.authority())
        .is_some_and(|a| a.as_str().contains('@'))
    {
        return Err(galat_validasi(vec![FieldError {
            field: "webhook_url",
            kode: "format",
            batas: None,
        }]));
    }
    Ok(())
}

fn host_url(webhook_url: &str) -> Result<String, Galat> {
    webhook_url
        .parse::<axum::http::Uri>()
        .ok()
        .and_then(|u| u.host().map(str::to_lowercase))
        .ok_or_else(|| {
            Galat::baru(
                StatusCode::UNPROCESSABLE_ENTITY,
                ProblemKodeAdmin::WebhookTidakHttps,
            )
        })
}

async fn periksa_allowlist(s: &AdminState, host: &str) -> Result<(), Galat> {
    let jumlah: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM webhook_domain_allowlist WHERE domain = $1 AND aktif",
    )
    .bind(host)
    .fetch_one(&s.pool)
    .await
    .map_err(|e| galat_db(&e))?;
    if jumlah == 0 {
        return Err(Galat::baru(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemKodeAdmin::WebhookDomainTidakDiizinkan,
        ));
    }
    Ok(())
}

/// `kursor` = `<RFC 3339 sent_at>|<request_id>`; the unique (request_id,
/// attempt_no) pair keeps the ordering total.
fn urai_kursor(raw: &str) -> Result<(Option<DateTime<Utc>>, Option<Uuid>), Galat> {
    let (waktu, id) = raw.split_once('|').ok_or_else(|| {
        galat_validasi(vec![FieldError {
            field: "kursor",
            kode: "format",
            batas: None,
        }])
    })?;
    let waktu = DateTime::parse_from_rfc3339(waktu)
        .map_err(|_| {
            galat_validasi(vec![FieldError {
                field: "kursor",
                kode: "format",
                batas: None,
            }])
        })?
        .with_timezone(&Utc);
    let id = Uuid::parse_str(id).map_err(|_| {
        galat_validasi(vec![FieldError {
            field: "kursor",
            kode: "format",
            batas: None,
        }])
    })?;
    Ok((Some(waktu), Some(id)))
}

fn hasil_dari_db(hasil: &str) -> HasilWebhook {
    match hasil {
        "terkirim" => HasilWebhook::Terkirim,
        "gagal_http" => HasilWebhook::GagalHttp,
        "gagal_jaringan" => HasilWebhook::GagalJaringan,
        "ditolak_allowlist" => HasilWebhook::DitolakAllowlist,
        _ => HasilWebhook::GagalInternal,
    }
}

fn kelas_dari_db(kelas: &str) -> KelasErrorWebhook {
    match kelas {
        "timeout" => KelasErrorWebhook::Timeout,
        "koneksi" => KelasErrorWebhook::Koneksi,
        "rate_limit_provider" => KelasErrorWebhook::RateLimitProvider,
        "respons_tidak_valid" => KelasErrorWebhook::ResponsTidakValid,
        "tls" => KelasErrorWebhook::Tls,
        "provider_sementara" => KelasErrorWebhook::ProviderSementara,
        "domain_tidak_diizinkan" => KelasErrorWebhook::DomainTidakDiizinkan,
        "ip_terlarang" => KelasErrorWebhook::IpTerlarang,
        "redirect_ditolak" => KelasErrorWebhook::RedirectDitolak,
        "http_bukan_2xx" => KelasErrorWebhook::HttpBukan2xx,
        "gagal_jaringan" => KelasErrorWebhook::GagalJaringan,
        "klaim_kedaluwarsa" => KelasErrorWebhook::KlaimKedaluwarsa,
        "dekripsi_gagal" => KelasErrorWebhook::DekripsiGagal,
        // `gagal_internal` and any value a newer sender writes that this build does not know yet.
        _ => KelasErrorWebhook::GagalInternal,
    }
}

#[allow(clippy::too_many_arguments)]
async fn catat(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    peminta: &super::gerbang::Peminta,
    aksi: AksiKonfigurasi,
    id: Uuid,
    nilai_lama: Option<serde_json::Value>,
    nilai_baru: Option<serde_json::Value>,
    alasan: String,
) -> Result<(), Galat> {
    let alasan = Alasan::baru(alasan).map_err(|_| {
        galat_validasi(vec![FieldError {
            field: "alasan",
            kode: "rentang",
            batas: Some(500.0),
        }])
    })?;
    Penulis::baru(tx)
        .catat_konfigurasi(&KonfigurasiBaru {
            pelaku: peminta.pengguna_id,
            entitas: EntitasKonfigurasi::ClientWebhook,
            entitas_id: Some(id),
            aksi,
            nilai_lama,
            nilai_baru,
            alasan,
        })
        .await
        .map_err(|e| {
            tracing::error!(error = ?e, "admin: audit konfigurasi webhook gagal");
            Galat::layanan()
        })?;
    Ok(())
}

fn galat_db(e: &sqlx::Error) -> Galat {
    tracing::error!(error = %e, "admin: kueri webhook gagal");
    Galat::layanan()
}
