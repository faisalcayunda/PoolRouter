//! Request log, NIK search, payload opening, export, and audit reading
//! (US-14, US-16, R-18; AC-32..AC-38).
//!
//! Every operation here reads personal data from `transaction_log`, so the rule
//! that shapes the module is: **the audit row is not optional**.
//! `searchLog` and `getLogEntry` write their own row through
//! [`Penulis`]; the auditor operations call a `SECURITY DEFINER` function that
//! writes the row in the same statement that reads the data (ADR-0003 §3.6c).
//! A request cannot observe a NIK without leaving `cari_log`, `cari_nik`,
//! `lihat_payload`, `ekspor`, or `lihat_audit` behind. A wrong role is caught by
//! [`masuk`] before any of that and lands as `akses_ditolak` (AC-38, AC-4).
//!
//! Two shapes follow from the schema rather than being invented here:
//! - OP sees masked NIK only, always from `v_transaction_log_tersamar`. The view
//!   is the masking; this module never holds the full NIK for an OP caller.
//! - The export bytes, their checksum, and the `ekspor_checksum` audit column all
//!   come out of `fn_ekspor_log_auditor` in one round trip (AC-36, E-01..E-05).
//!   Rust relays the bytes and re-derives the digest header from them so the
//!   client can verify what it received against what was recorded.

use std::net::SocketAddr;

use axum::Json;
use axum::body::Body;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use chrono::{DateTime, Duration, FixedOffset, Utc};
use futures::stream;
use poolrouter_core::admin::{Nik, mengandung_potongan_nik, tersamar_audit};
use poolrouter_core::audit::{AksesBaru, Aksi, Pelaku, Penulis, Peran, TampilanNik};
use poolrouter_core::nik_hmac::nik_hmac;
use serde_json::Value;
use uuid::Uuid;

use super::gerbang::{Peminta, galat_validasi, masuk};
use super::sesi::{AdminState, Galat, periksa_origin};

use crate::api::admin::{
    AuditAksesBaris, AuditAksesPage, AuditCariRequest, EksporRequest, FieldError, LogBaris,
    LogCariRequest, LogEntry, LogPage, NikCariRequest, PayloadOpenRequest, PayloadView,
};
use crate::api::enums::SumberLog;
use crate::api::problem::ProblemKodeAdmin;

/// Roles that may read the request log (AC-32): operator and auditor.
const PERAN_LOG: &[Peran] = &[Peran::Operator, Peran::Auditor];

/// Auditor-only operations (AC-34..AC-38). A platform admin that is not an
/// auditor is refused too, because AU is the only accepted role here.
const PERAN_AU: &[Peran] = &[Peran::Auditor];

/// `searchAuditAkses` refuses a range wider than this (AC-37).
const BATAS_RENTANG_AUDIT: Duration = Duration::days(31);

/// Operational CSV export bounds (max 31 days, max 100,000 rows).
const BATAS_RENTANG_EKSPOR: Duration = Duration::days(31);
const BATAS_EKSPOR_LOG: i64 = 100_000;
const EKSPOR_CHUNK_BARIS: i64 = 1000;

/// `alasan` bounds for the auditor operations (AC-34).
const ALASAN_MIN: f64 = 10.0;
const ALASAN_MAKS: f64 = 500.0;

/// Page size for the log and audit listings; the cursor scheme is a later
/// ticket, so reads cap and say so.
const BATAS_BARIS: i32 = 100;

// ---------------------------------------------------------------------------
// searchLog / getLogEntry (AC-32, AC-33)
// ---------------------------------------------------------------------------

/// `searchLog`: mandatory time range, every free-text parameter screened for a
/// NIK fragment *before* the query runs, one `cari_log` row per call.
pub(super) async fn search_log(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_LOG, "searchLog").await?;
    periksa_origin(&method, &headers, &s.asal)?;

    // The role/NIK check looks at the raw JSON, before the body is matched against the schema: a
    // `nik` field (or any NIK-shaped value, in any key) is 403 `pencarian_nik_dilarang` plus an
    // `akses_ditolak` row (ADR-0001 7.2), not a 422 that names the field. A body that is not JSON at
    // all has nothing to screen and goes on to the ordinary 400/415.
    let mentah = body.map_err(|e| Galat::dari_json(&e))?.0;
    if mengandung_nik_mentah(&mentah) {
        catat_ditolak(&s, &peminta, Aksi::CariLog).await?;
        return Err(Galat::baru(
            StatusCode::FORBIDDEN,
            ProblemKodeAdmin::PencarianNikDilarang,
        ));
    }
    let body: LogCariRequest =
        serde_json::from_value(mentah).map_err(|e| Galat::dari_json_data(&e.to_string()))?;

    if let Some(v) = parameter_ber_nik(&body) {
        let _ = v;
        catat_ditolak(&s, &peminta, Aksi::CariLog).await?;
        return Err(Galat::baru(
            StatusCode::FORBIDDEN,
            ProblemKodeAdmin::PencarianNikDilarang,
        ));
    }

    periksa_filter_log(&body)?;

    let baris = baris_log(&s, &body).await?;
    let jumlah = baris.len() as i64;

    let akses = AksesBaru::berhasil(pelaku_dari(&peminta), Aksi::CariLog)
        .dengan_tampilan_nik(TampilanNik::Tersamar)
        .dengan_filter(filter_cari_log(&body))
        .dengan_jumlah_record(jumlah)
        .dengan_sumber_ip(peminta.sumber_ip.clone())
        .dengan_sesi(peminta.sesi_id.to_string());
    tulis_akses(&s, akses).await?;

    let di_luar = di_luar_retensi_online(&s, body.dari).await?;
    Ok(Json(LogPage {
        baris,
        kursor: None,
        di_luar_retensi_online: di_luar,
    })
    .into_response())
}

/// `exportLog` (`POST /admin/v1/log/ekspor`): operational UTF-8 CSV streaming
/// over `v_transaction_log_tersamar` for `operator` and `auditor`.
pub(super) async fn export_log(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_LOG, "exportLog").await?;
    periksa_origin(&method, &headers, &s.asal)?;

    let mentah = body.map_err(|e| Galat::dari_json(&e))?.0;
    if mengandung_nik_mentah(&mentah) {
        catat_ditolak(&s, &peminta, Aksi::EksporLog).await?;
        return Err(Galat::baru(
            StatusCode::FORBIDDEN,
            ProblemKodeAdmin::PencarianNikDilarang,
        ));
    }
    let body: LogCariRequest =
        serde_json::from_value(mentah).map_err(|e| Galat::dari_json_data(&e.to_string()))?;

    if parameter_ber_nik(&body).is_some() {
        catat_ditolak(&s, &peminta, Aksi::EksporLog).await?;
        return Err(Galat::baru(
            StatusCode::FORBIDDEN,
            ProblemKodeAdmin::PencarianNikDilarang,
        ));
    }

    periksa_filter_log(&body)?;
    if body.sampai - body.dari > BATAS_RENTANG_EKSPOR {
        return Err(galat_validasi(vec![FieldError {
            field: "sampai",
            kode: "rentang_terlalu_panjang",
            batas: Some(31.0),
        }]));
    }

    let jumlah = hitung_baris_ekspor(&s.pool, &body).await?;
    let filter_json = filter_cari_log(&body);
    if jumlah > BATAS_EKSPOR_LOG {
        return Err(Galat::baru(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemKodeAdmin::EksporTerlaluBesar,
        ));
    }

    let akses = AksesBaru::berhasil(pelaku_dari(&peminta), Aksi::EksporLog)
        .dengan_tampilan_nik(TampilanNik::Tersamar)
        .dengan_filter(filter_json)
        .dengan_jumlah_record(jumlah)
        .dengan_sumber_ip(peminta.sumber_ip.clone())
        .dengan_sesi(peminta.sesi_id.to_string());
    tulis_akses(&s, akses).await?;

    let sekarang_wib = (s.jam)().with_timezone(&zona_wib());
    let nama_berkas = format!(
        "transaction-log-{}.csv",
        sekarang_wib.format("%Y%m%d-%H%M%S")
    );
    let awal_chunk = ambil_chunk_ekspor(
        &s.pool,
        &body,
        None,
        BATAS_EKSPOR_LOG.min(EKSPOR_CHUNK_BARIS),
    )
    .await
    .map_err(|e| galat_kueri(&e))?;
    let stream = stream_ekspor_csv(s.pool.clone(), body, awal_chunk);
    let mut resp = Response::new(Body::from_stream(stream));
    *resp.status_mut() = StatusCode::OK;
    let h = resp.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Ok(val) = HeaderValue::from_str(&format!("attachment; filename=\"{nama_berkas}\"")) {
        h.insert(header::CONTENT_DISPOSITION, val);
    }
    Ok(resp)
}

/// `getLogEntry`: one masked row for OP, one `lihat_log` row, 404 if absent.
pub(super) async fn get_log_entry(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(kode): Path<String>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_LOG, "getLogEntry").await?;

    let kode = Uuid::parse_str(&kode).map_err(|_| Galat::tidak_ditemukan())?;
    let baris: Option<BarisLog> = sqlx::query_as(
        "SELECT coalesce(v.nik_tersamar, '') AS nik_tersamar, v.requested_at, coalesce(v.status_akses, '') AS status_akses,
                v.kode_transaksi, v.request_id, v.client_id, c.nama AS client_nama, v.provider_id,
                v.upstream_pool_id, u.nama AS upstream_pool_nama,
                v.provider_http_status, v.error_class, v.duration_ms, v.attempt_no
           FROM v_transaction_log_tersamar v
           JOIN client c ON c.client_id = v.client_id
           JOIN upstream_pool u ON u.upstream_pool_id = v.upstream_pool_id
          WHERE v.kode_transaksi = $1",
    )
    .bind(kode)
    .fetch_optional(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))?;

    let Some(baris) = baris else {
        return Err(Galat::tidak_ditemukan());
    };

    // `chk_filter_wajib`: every `lihat_log` row must say which row was read.
    let akses = AksesBaru::berhasil(pelaku_dari(&peminta), Aksi::LihatLog)
        .dengan_tampilan_nik(TampilanNik::Tersamar)
        .dengan_filter(serde_json::json!({ "kode_transaksi": kode }))
        .dengan_jumlah_record(1)
        .dengan_sumber_ip(peminta.sumber_ip.clone())
        .dengan_sesi(peminta.sesi_id.to_string());
    tulis_akses(&s, akses).await?;

    Ok(Json(LogEntry {
        nik: baris.nik_tersamar,
        requested_at: baris.requested_at,
        status_akses: baris.status_akses,
        kode_transaksi: baris.kode_transaksi.to_string(),
        queue_id: baris.request_id,
        client_id: baris.client_id,
        client_nama: baris.client_nama,
    })
    .into_response())
}

/// Keys of `searchLog` whose value is a UUID (`client_id`, `queue_id`, `kode_transaksi`) or an RFC 3339
/// timestamp (`dari`, `sampai`). A value under one of these keys is exempt from the NIK screen only when
/// it really parses as that type. A UUID or a timestamp is mostly digits (about 1 in 5 UUIDv7 holds six in
/// a row), so screening it flags honest searches; but a NIK pushed into one of these fields does not
/// parse, so it stays screened. Nothing that fails to parse is ever exempt.
fn nilai_bertipe_sah(kunci: &str, nilai: &str) -> bool {
    match kunci {
        "client_id" | "queue_id" | "kode_transaksi" | "upstream_pool_id" => {
            Uuid::parse_str(nilai).is_ok()
        }
        "dari" | "sampai" => DateTime::parse_from_rfc3339(nilai).is_ok(),
        _ => false,
    }
}

/// True when the raw search body asks for a NIK (AC-32): a key named `nik` (any case), a key that itself
/// holds a NIK-length run of digits, or any string/number value anywhere in the document that does, except a
/// value under a typed key that parses as that type ([`nilai_bertipe_sah`]).
fn mengandung_nik_mentah(v: &Value) -> bool {
    fn periksa(kunci: Option<&str>, v: &Value) -> bool {
        match v {
            Value::Object(o) => o.iter().any(|(k, x)| {
                k.eq_ignore_ascii_case("nik") || mengandung_potongan_nik(k) || periksa(Some(k), x)
            }),
            Value::Array(a) => a.iter().any(|x| periksa(kunci, x)),
            Value::String(t) => {
                !kunci.is_some_and(|k| nilai_bertipe_sah(k, t)) && mengandung_potongan_nik(t)
            }
            Value::Number(n) => mengandung_potongan_nik(&n.to_string()),
            _ => false,
        }
    }
    periksa(None, v)
}

/// The first `searchLog` parameter that carries a NIK fragment (AC-32).
fn parameter_ber_nik(body: &LogCariRequest) -> Option<&str> {
    if let Some(status) = body.provider_http_status
        && status.abs() >= 100_000
    {
        return Some("provider_http_status");
    }
    [
        body.kode_transaksi
            .as_deref()
            .filter(|v| !nilai_bertipe_sah("kode_transaksi", v)),
        body.status_akses.as_deref(),
        body.error_class.as_deref(),
        body.kursor.as_deref(),
    ]
    .into_iter()
    .flatten()
    .find(|v| mengandung_potongan_nik(v))
}

// ---------------------------------------------------------------------------
// searchLogByNik (AC-34)
// ---------------------------------------------------------------------------

/// `searchLogByNik`: exact 16-digit NIK, `alasan` 10..500, one `cari_nik` row
/// per call including page turns and empty results, written by
/// `fn_auditor_cari_nik` itself.
pub(super) async fn search_log_by_nik(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<Json<NikCariRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_AU, "searchLogByNik").await?;
    super::gerbang::periksa_mfa_segar(&s, &peminta)?;

    // The body is extracted before the handler runs, so a malformed one
    // must not shadow the 401/403 the gate just decided: unwrap it only now.
    let axum::Json(body) = body.map_err(|e| Galat::dari_json(&e))?;

    let mut galat = Vec::new();
    let nik = match Nik::parse(body.nik.trim()) {
        Ok(n) => Some(n),
        Err(_) => {
            galat.push(FieldError {
                field: "nik",
                kode: "format",
                batas: Some(Nik::PANJANG as f64),
            });
            None
        }
    };
    let alasan = periksa_alasan(&body.alasan, &mut galat);
    rentang_ke_galat(body.dari, body.sampai, &mut galat);
    if !galat.is_empty() {
        return Err(galat_validasi(galat));
    }
    let (Some(nik), Some(alasan)) = (nik, alasan) else {
        return Err(Galat::layanan());
    };

    // The HMAC column is what lets a later `audit_akses` row say "the same NIK
    // was searched again" without storing the NIK (contract 8.2). It is keyed and
    // versioned (BE-4): the bare SHA-256 it replaced could be brute-forced from the
    // 16-digit space, and the version says which key to use to look for it later.
    let kunci = super::arsip::kunci_nik(&s)?;
    let versi = kunci.versi_aktif();
    let hmac = nik_hmac(kunci, versi, &nik).map_err(|e| {
        tracing::error!(error = %e, "admin: hmac NIK gagal");
        Galat::layanan()
    })?;

    // Online rows and the rows of the caller's own `siap` restores, in one call that writes one
    // `cari_nik` row for the online side and one per restore it consulted.
    let baris: Vec<BarisNik> = sqlx::query_as(
        "SELECT l.kode_transaksi, l.request_id, l.client_id, l.requested_at, l.status_akses,
                c.nama AS client_nama, l.sumber, l.provider_id
           FROM fn_auditor_cari_nik($1, $2, $3, $4, $5, $6, $7, $8, $9)
             l JOIN client c ON c.client_id = l.client_id
          ORDER BY requested_at DESC, kode_transaksi DESC",
    )
    .bind(peminta.pengguna_id)
    .bind(nik.utuh().expose())
    .bind(hmac.as_str())
    .bind(body.dari)
    .bind(body.sampai)
    .bind(&alasan)
    .bind(&peminta.sumber_ip)
    .bind(peminta.sesi_id.to_string())
    .bind(versi.nilai())
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))?;

    // AC-34: the answer carries no payload and no secret metadata, and only the
    // auditor sees the full NIK the caller already supplied.
    let nik_utuh = nik.utuh().expose().to_string();
    let baris = baris
        .into_iter()
        .map(|b| LogBaris {
            nik: nik_utuh.clone(),
            requested_at: b.requested_at,
            status_akses: b.status_akses.unwrap_or_default(),
            kode_transaksi: b.kode_transaksi.to_string(),
            queue_id: b.request_id,
            client_id: b.client_id,
            client_nama: b.client_nama,
            provider_id: b.provider_id,
            upstream_pool_id: None,
            upstream_pool_nama: None,
            provider_http_status: None,
            error_class: None,
            duration_ms: None,
            attempt_no: None,
            sumber: SumberLog::dari_kolom(&b.sumber),
        })
        .collect();

    let di_luar = di_luar_retensi_online(&s, body.dari).await?;
    Ok(Json(LogPage {
        baris,
        kursor: None,
        di_luar_retensi_online: di_luar,
    })
    .into_response())
}

/// Is the start of a searched range before the online window? The window is `retensi_online_hari` WIB days
/// (`fn_arsip_batas_tanggal`, 90 by default [asumsi Q-02]); rows older than that live in the archive and show up only
/// after a restore. A range that starts inside the window answers `false`.
async fn di_luar_retensi_online(s: &AdminState, dari: DateTime<Utc>) -> Result<bool, Galat> {
    sqlx::query_scalar("SELECT $1::timestamptz < (fn_arsip_batas_tanggal()::timestamp AT TIME ZONE 'Asia/Jakarta')")
        .bind(dari)
        .fetch_one(&s.pool)
        .await
        .map_err(|e| galat_kueri(&e))
}

// ---------------------------------------------------------------------------
// openPayload (AC-35)
// ---------------------------------------------------------------------------

/// `openPayload`: exactly one of `request_id` or `kode_transaksi`, plus
/// `alasan`. The `lihat_payload` row is written by
/// `fn_auditor_lihat_transaksi` in the same statement that returns the payload.
pub(super) async fn open_payload(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<Json<PayloadOpenRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_AU, "openPayload").await?;
    super::gerbang::periksa_mfa_segar(&s, &peminta)?;

    // The body is extracted before the handler runs, so a malformed one
    // must not shadow the 401/403 the gate just decided: unwrap it only now.
    let axum::Json(body) = body.map_err(|e| Galat::dari_json(&e))?;

    let mut galat = Vec::new();
    let kode_terisi = body
        .kode_transaksi
        .as_deref()
        .map(str::trim)
        .is_some_and(|k| !k.is_empty());
    if body.request_id.is_some() == kode_terisi {
        // Neither or both: AC-35 asks for exactly one.
        galat.push(FieldError {
            field: "request_id",
            kode: "wajib_pilih_satu",
            batas: None,
        });
    }
    let alasan = periksa_alasan(&body.alasan, &mut galat);
    if !galat.is_empty() {
        return Err(galat_validasi(galat));
    }
    let Some(alasan) = alasan else {
        return Err(Galat::layanan());
    };

    let kode = match (body.request_id, body.kode_transaksi.as_deref()) {
        (_, Some(k)) if kode_terisi => match Uuid::parse_str(k.trim()) {
            Ok(kode) => Some(kode),
            Err(_) => return Err(Galat::tidak_ditemukan()),
        },
        // `pr_admin_api` has no direct grant on `transaction_log`; the mapping is
        // read from the masked view, which is what the role is allowed to see.
        (Some(rid), _) => sqlx::query_scalar::<_, Option<Uuid>>(
            "SELECT final_kode_transaksi FROM v_request_tersamar WHERE request_id = $1",
        )
        .bind(rid)
        .fetch_optional(&s.pool)
        .await
        .map_err(|e| galat_kueri(&e))?
        .flatten(),
        _ => None,
    };
    let Some(kode) = kode else {
        return Err(Galat::tidak_ditemukan());
    };

    let baris: Option<BarisPayload> = sqlx::query_as(
        "SELECT request_id, requested_at, coalesce(status_akses, '') AS status_akses, log_mode,
                request_payload, response_payload, provider_response_code
           FROM fn_auditor_lihat_transaksi($1, $2, $3, $4, $5)",
    )
    .bind(peminta.pengguna_id)
    .bind(&alasan)
    .bind(kode)
    .bind(&peminta.sumber_ip)
    .bind(peminta.sesi_id.to_string())
    .fetch_optional(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))?;

    let Some(b) = baris else {
        return Err(Galat::tidak_ditemukan());
    };

    Ok(Json(PayloadView {
        request_id: b.request_id,
        kode_transaksi: kode.to_string(),
        status_akses: b.status_akses,
        requested_at: b.requested_at,
        input: b.request_payload,
        metadata: b.provider_response_code.map(Value::from),
        hasil: b.response_payload,
    })
    .into_response())
}

// ---------------------------------------------------------------------------
// exportLogAuditor (AC-36)
// ---------------------------------------------------------------------------

/// `exportLogAuditor`: the CSV bytes, their checksum, and the `ekspor` audit row
/// come from one function call. Over the row limit the answer is 422 with no
/// file and a `ditolak` row (E-03).
pub(super) async fn export_log_auditor(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<Json<EksporRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_AU, "exportLogAuditor").await?;
    super::gerbang::periksa_mfa_segar(&s, &peminta)?;

    // The body is extracted before the handler runs, so a malformed one
    // must not shadow the 401/403 the gate just decided: unwrap it only now.
    let axum::Json(body) = body.map_err(|e| Galat::dari_json(&e))?;

    let mut galat = Vec::new();
    let nik_bersih = body.nik.trim().to_owned();
    if Nik::parse(&nik_bersih).is_err() {
        galat.push(FieldError {
            field: "nik",
            kode: "format",
            batas: Some(Nik::PANJANG as f64),
        });
    }
    let alasan = periksa_alasan(&body.alasan, &mut galat);
    rentang_ke_galat(body.dari, body.sampai, &mut galat);
    if !galat.is_empty() {
        return Err(galat_validasi(galat));
    }
    let Some(alasan) = alasan else {
        return Err(Galat::layanan());
    };

    let kunci = super::arsip::kunci_nik(&s)?;
    let versi = kunci.versi_aktif();
    let (hmac_nik, nik_tersamar) = match Nik::parse(&nik_bersih) {
        Ok(n) => (
            nik_hmac(kunci, versi, &n)
                .map_err(|e| {
                    tracing::error!(error = %e, "admin: hmac NIK gagal");
                    Galat::layanan()
                })?
                .as_str()
                .to_owned(),
            // `audit_akses.nik_tersamar` is constrained to `^\*{12}[0-9]{4}$`.
            tersamar_audit(&nik_bersih),
        ),
        Err(_) => return Err(Galat::layanan()),
    };

    let audit_id = Uuid::now_v7();
    let baris: Option<BarisEkspor> = sqlx::query_as(
        "SELECT audit_id, berkas, ekspor_checksum, jumlah_record, hasil
           FROM fn_ekspor_log_auditor($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(peminta.pengguna_id)
    .bind(audit_id)
    .bind(&alasan)
    .bind(&hmac_nik)
    .bind(&nik_tersamar)
    .bind(body.dari)
    .bind(body.sampai)
    .bind(Option::<Uuid>::None)
    .bind(&peminta.sumber_ip)
    .bind(peminta.sesi_id.to_string())
    .bind(&nik_bersih)
    .bind(versi.nilai())
    .fetch_optional(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))?;

    let Some(b) = baris else {
        return Err(Galat::layanan());
    };
    if b.hasil.as_deref() == Some("ditolak") {
        return Err(Galat::baru(
            StatusCode::UNPROCESSABLE_ENTITY,
            ProblemKodeAdmin::EksporTerlaluBesar,
        ));
    }
    let (Some(berkas), Some(checksum)) = (b.berkas.clone(), b.ekspor_checksum.clone()) else {
        return Err(Galat::layanan());
    };

    // AC-36: re-derive the digest from the bytes actually sent. If the two ever
    // disagree the audit row describes something the client did not receive,
    // which is worse than a 500 — so it is an error, not a warning.
    let sebenarnya = hex_dari(sha256(&berkas));
    if sebenarnya != checksum {
        tracing::error!(
            audit_id = %audit_id,
            "admin: checksum ekspor tidak cocok dengan byte respons"
        );
        return Err(Galat::layanan());
    }

    // `Content-Disposition` never carries a NIK: the filename is the date range
    // and nothing else (AC-36).
    let nama = format!(
        "log-{}-{}.csv",
        body.dari.format("%Y%m%d"),
        body.sampai.format("%Y%m%d")
    );

    let mut respon = Response::new(Body::from(berkas));
    let h = respon.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    h.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{nama}\""))
            .map_err(|_| Galat::layanan())?,
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("none"));
    h.insert(
        HeaderName::from_static("repr-digest"),
        HeaderValue::from_str(&format!("sha-256=:{checksum}:")).map_err(|_| Galat::layanan())?,
    );
    Ok(respon)
}

// ---------------------------------------------------------------------------
// searchAuditAkses (AC-37)
// ---------------------------------------------------------------------------

/// `searchAuditAkses`: at most 31 days, never returns `nik_hmac`, one
/// `lihat_audit` row per call written by `fn_lihat_audit`.
pub(super) async fn search_audit_akses(
    State(s): State<AdminState>,
    method: Method,
    headers: HeaderMap,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    body: Result<Json<AuditCariRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Response, Galat> {
    let peminta = masuk(&s, &method, &headers, peer, PERAN_AU, "searchAuditAkses").await?;

    // The body is extracted before the handler runs, so a malformed one
    // must not shadow the 401/403 the gate just decided: unwrap it only now.
    let axum::Json(body) = body.map_err(|e| Galat::dari_json(&e))?;

    let mut galat = Vec::new();
    rentang_ke_galat(body.dari, body.sampai, &mut galat);
    if body.sampai - body.dari > BATAS_RENTANG_AUDIT {
        // AC-37: the 31-day bound is about scan cost, and the client is told the
        // numeric rule so it can narrow the range rather than guess.
        galat.push(FieldError {
            field: "sampai",
            kode: "rentang",
            batas: Some(31.0),
        });
    }
    if !galat.is_empty() {
        return Err(galat_validasi(galat));
    }

    // The function returns no `nik_hmac` column at all, which is what keeps AC-37
    // true structurally instead of by a filter someone could delete.
    let batas = BATAS_BARIS;
    let baris: Vec<BarisAudit> = sqlx::query_as(
        "SELECT audit_id, pengguna_id, peran, aksi, hasil, alasan, terjadi_at
           FROM fn_lihat_audit($1, $2, $3, $4, $5, $6)
          WHERE ($7::text IS NULL OR aksi = $7)
            AND ($8::text IS NULL OR hasil = $8)
            AND ($9::uuid IS NULL OR pengguna_id = $9)
          ORDER BY terjadi_at DESC, audit_id DESC
          LIMIT $10",
    )
    .bind(peminta.pengguna_id)
    .bind(body.dari)
    .bind(body.sampai)
    .bind(batas)
    .bind(&peminta.sumber_ip)
    .bind(peminta.sesi_id.to_string())
    .bind(&body.aksi)
    .bind(&body.hasil)
    .bind(body.pengguna_id)
    .bind(batas)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))?;

    let baris = baris
        .into_iter()
        .map(|b| AuditAksesBaris {
            audit_id: b.audit_id,
            dilakukan_pada: b.terjadi_at,
            pengguna_id: b.pengguna_id,
            aksi: b.aksi,
            hasil: b.hasil,
            alasan: b.alasan,
        })
        .collect();

    Ok(Json(AuditAksesPage {
        baris,
        kursor: None,
    })
    .into_response())
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn pelaku_dari(peminta: &Peminta) -> Pelaku {
    Pelaku::baru(peminta.pengguna_id, peminta.peran)
}

/// A driver error is logged, never returned: the text can carry connection
/// details (same rule as `gerbang::galat_db`, which is private to that module).
fn galat_kueri(e: &sqlx::Error) -> Galat {
    tracing::error!(error = %e, "admin: kueri log gagal");
    Galat::layanan()
}

/// Validates `alasan` (AC-34: 10..500 characters after trimming) and returns the
/// trimmed value. Checked here so the caller gets a field error rather than a
/// check violation from the database.
fn periksa_alasan(raw: &str, galat: &mut Vec<FieldError>) -> Option<String> {
    let bersih = raw.trim();
    let panjang = bersih.chars().count() as f64;
    if panjang < ALASAN_MIN || panjang > ALASAN_MAKS {
        galat.push(FieldError {
            field: "alasan",
            kode: "rentang",
            batas: Some(ALASAN_MAKS),
        });
        return None;
    }
    Some(bersih.to_owned())
}

/// `sampai` must be strictly after `dari`; an empty or reversed range is a field
/// error, not an empty page.
fn rentang_ke_galat(dari: DateTime<Utc>, sampai: DateTime<Utc>, galat: &mut Vec<FieldError>) {
    if sampai <= dari {
        galat.push(FieldError {
            field: "sampai",
            kode: "rentang",
            batas: None,
        });
    }
}

fn periksa_rentang(dari: DateTime<Utc>, sampai: DateTime<Utc>) -> Result<(), Galat> {
    let mut galat = Vec::new();
    rentang_ke_galat(dari, sampai, &mut galat);
    if galat.is_empty() {
        Ok(())
    } else {
        Err(galat_validasi(galat))
    }
}

fn periksa_filter_log(body: &LogCariRequest) -> Result<(), Galat> {
    if body
        .kode_transaksi
        .as_deref()
        .is_some_and(|k| Uuid::parse_str(k).is_err())
    {
        return Err(galat_validasi(vec![FieldError {
            field: "kode_transaksi",
            kode: "format",
            batas: None,
        }]));
    }
    if body
        .provider_http_status
        .is_some_and(|s| !(100..=599).contains(&s))
    {
        return Err(galat_validasi(vec![FieldError {
            field: "provider_http_status",
            kode: "rentang",
            batas: Some(599.0),
        }]));
    }
    periksa_rentang(body.dari, body.sampai)
}

/// The `filter_kueri` recorded with a `cari_log` or `ekspor_log` row: which
/// filters were used, never the values that could identify a person.
fn filter_cari_log(body: &LogCariRequest) -> Value {
    serde_json::json!({
        "dari": body.dari,
        "sampai": body.sampai,
        "kode_transaksi": body.kode_transaksi,
        "queue_id": body.queue_id,
        "client_id": body.client_id,
        "status_akses": body.status_akses,
        "upstream_pool_id": body.upstream_pool_id,
        "error_class": body.error_class,
        "provider_http_status": body.provider_http_status,
    })
}

async fn baris_log(s: &AdminState, body: &LogCariRequest) -> Result<Vec<LogBaris>, Galat> {
    let baris: Vec<BarisLog> = sqlx::query_as(
        "SELECT coalesce(v.nik_tersamar, '') AS nik_tersamar, v.requested_at, coalesce(v.status_akses, '') AS status_akses,
                v.kode_transaksi, v.request_id, v.client_id, c.nama AS client_nama, v.provider_id,
                v.upstream_pool_id, u.nama AS upstream_pool_nama,
                v.provider_http_status, v.error_class, v.duration_ms, v.attempt_no
           FROM v_transaction_log_tersamar v
           JOIN client c ON c.client_id = v.client_id
           JOIN upstream_pool u ON u.upstream_pool_id = v.upstream_pool_id
          WHERE v.requested_at >= $1 AND v.requested_at < $2
            AND ($3::uuid IS NULL OR v.kode_transaksi = $3)
            AND ($4::uuid IS NULL OR v.client_id = $4)
            AND ($5::uuid IS NULL OR v.request_id = $5)
            AND ($6::text IS NULL OR v.status_akses = $6)
            AND ($7::uuid IS NULL OR v.upstream_pool_id = $7)
            AND ($8::text IS NULL OR v.error_class = $8)
            AND ($9::integer IS NULL OR v.provider_http_status = $9)
          ORDER BY v.requested_at DESC, v.kode_transaksi DESC
           LIMIT $10",
    )
    .bind(body.dari)
    .bind(body.sampai)
    .bind(
        body.kode_transaksi
            .as_deref()
            .and_then(|k| Uuid::parse_str(k).ok()),
    )
    .bind(body.client_id)
    .bind(body.queue_id)
    .bind(&body.status_akses)
    .bind(body.upstream_pool_id)
    .bind(&body.error_class)
    .bind(body.provider_http_status)
    .bind(BATAS_BARIS)
    .fetch_all(&s.pool)
    .await
    .map_err(|e| galat_kueri(&e))?;

    Ok(baris
        .into_iter()
        .map(|b| LogBaris {
            nik: b.nik_tersamar,
            requested_at: b.requested_at,
            status_akses: b.status_akses,
            kode_transaksi: b.kode_transaksi.to_string(),
            queue_id: b.request_id,
            client_id: b.client_id,
            client_nama: b.client_nama,
            provider_id: b.provider_id,
            upstream_pool_id: Some(b.upstream_pool_id),
            upstream_pool_nama: Some(b.upstream_pool_nama),
            provider_http_status: b.provider_http_status,
            error_class: b.error_class,
            duration_ms: b.duration_ms,
            attempt_no: Some(b.attempt_no),
            sumber: SumberLog::Online,
        })
        .collect())
}

async fn hitung_baris_ekspor(pool: &sqlx::PgPool, body: &LogCariRequest) -> Result<i64, Galat> {
    sqlx::query_scalar::<_, i64>(
        "SELECT count(*)::bigint
           FROM v_transaction_log_tersamar v
           JOIN client c ON c.client_id = v.client_id
           JOIN upstream_pool u ON u.upstream_pool_id = v.upstream_pool_id
          WHERE v.requested_at >= $1 AND v.requested_at < $2
            AND ($3::uuid IS NULL OR v.kode_transaksi = $3)
            AND ($4::uuid IS NULL OR v.client_id = $4)
            AND ($5::uuid IS NULL OR v.request_id = $5)
            AND ($6::text IS NULL OR v.status_akses = $6)
            AND ($7::uuid IS NULL OR v.upstream_pool_id = $7)
            AND ($8::text IS NULL OR v.error_class = $8)
            AND ($9::integer IS NULL OR v.provider_http_status = $9)",
    )
    .bind(body.dari)
    .bind(body.sampai)
    .bind(
        body.kode_transaksi
            .as_deref()
            .and_then(|k| Uuid::parse_str(k).ok()),
    )
    .bind(body.client_id)
    .bind(body.queue_id)
    .bind(&body.status_akses)
    .bind(body.upstream_pool_id)
    .bind(&body.error_class)
    .bind(body.provider_http_status)
    .fetch_one(pool)
    .await
    .map_err(|e| galat_kueri(&e))
}

#[derive(sqlx::FromRow)]
struct BarisEksporOperasional {
    requested_at: DateTime<Utc>,
    responded_at: Option<DateTime<Utc>>,
    duration_ms: Option<i32>,
    kode_transaksi: Uuid,
    queue_id: Uuid,
    attempt_no: i32,
    mode: String,
    client_id: Uuid,
    client_nama: String,
    endpoint_id: Uuid,
    upstream_pool_id: Uuid,
    upstream_pool_nama: String,
    nik_tersamar: String,
    status_akses: String,
    provider_http_status: Option<i32>,
    provider_response_code: Option<String>,
    error_class: Option<String>,
    referensi_client: Option<String>,
}

const CSV_HEADER: &str = "requested_at,responded_at,duration_ms,kode_transaksi,queue_id,attempt_no,mode,client_id,client_nama,endpoint_id,upstream_pool_id,upstream_pool_nama,nik_tersamar,status_akses,provider_http_status,provider_response_code,error_class,referensi_client\n";

struct EksporState {
    pool: sqlx::PgPool,
    body: LogCariRequest,
    awal: Option<Vec<BarisEksporOperasional>>,
    header_terkirim: bool,
    kursor: Option<(DateTime<Utc>, Uuid)>,
    sisa: i64,
    selesai: bool,
}

async fn ambil_chunk_ekspor(
    pool: &sqlx::PgPool,
    body: &LogCariRequest,
    kursor: Option<(DateTime<Utc>, Uuid)>,
    limit: i64,
) -> Result<Vec<BarisEksporOperasional>, sqlx::Error> {
    let kode = body
        .kode_transaksi
        .as_deref()
        .and_then(|k| Uuid::parse_str(k).ok());
    match kursor {
        None => {
            sqlx::query_as(
                "SELECT v.requested_at, v.responded_at, v.duration_ms, v.kode_transaksi,
                        v.request_id AS queue_id, v.attempt_no, coalesce(r.mode, '') AS mode,
                        v.client_id, c.nama AS client_nama, v.downstream_endpoint_id AS endpoint_id,
                        v.upstream_pool_id, u.nama AS upstream_pool_nama,
                        coalesce(v.nik_tersamar, '') AS nik_tersamar,
                        coalesce(v.status_akses, '') AS status_akses,
                        v.provider_http_status, v.provider_response_code, v.error_class,
                        r.referensi_client
                   FROM v_transaction_log_tersamar v
                   JOIN client c ON c.client_id = v.client_id
                   JOIN upstream_pool u ON u.upstream_pool_id = v.upstream_pool_id
                   LEFT JOIN request r ON r.request_id = v.request_id
                  WHERE v.requested_at >= $1 AND v.requested_at < $2
                    AND ($3::uuid IS NULL OR v.kode_transaksi = $3)
                    AND ($4::uuid IS NULL OR v.client_id = $4)
                    AND ($5::uuid IS NULL OR v.request_id = $5)
                    AND ($6::text IS NULL OR v.status_akses = $6)
                    AND ($7::uuid IS NULL OR v.upstream_pool_id = $7)
                    AND ($8::text IS NULL OR v.error_class = $8)
                    AND ($9::integer IS NULL OR v.provider_http_status = $9)
                  ORDER BY v.requested_at ASC, v.kode_transaksi ASC
                  LIMIT $10",
            )
            .bind(body.dari)
            .bind(body.sampai)
            .bind(kode)
            .bind(body.client_id)
            .bind(body.queue_id)
            .bind(&body.status_akses)
            .bind(body.upstream_pool_id)
            .bind(&body.error_class)
            .bind(body.provider_http_status)
            .bind(limit)
            .fetch_all(pool)
            .await
        }
        Some((last_ts, last_id)) => {
            sqlx::query_as(
                "SELECT v.requested_at, v.responded_at, v.duration_ms, v.kode_transaksi,
                        v.request_id AS queue_id, v.attempt_no, coalesce(r.mode, '') AS mode,
                        v.client_id, c.nama AS client_nama, v.downstream_endpoint_id AS endpoint_id,
                        v.upstream_pool_id, u.nama AS upstream_pool_nama,
                        coalesce(v.nik_tersamar, '') AS nik_tersamar,
                        coalesce(v.status_akses, '') AS status_akses,
                        v.provider_http_status, v.provider_response_code, v.error_class,
                        r.referensi_client
                   FROM v_transaction_log_tersamar v
                   JOIN client c ON c.client_id = v.client_id
                   JOIN upstream_pool u ON u.upstream_pool_id = v.upstream_pool_id
                   LEFT JOIN request r ON r.request_id = v.request_id
                  WHERE v.requested_at >= $1 AND v.requested_at < $2
                    AND ($3::uuid IS NULL OR v.kode_transaksi = $3)
                    AND ($4::uuid IS NULL OR v.client_id = $4)
                    AND ($5::uuid IS NULL OR v.request_id = $5)
                    AND ($6::text IS NULL OR v.status_akses = $6)
                    AND ($7::uuid IS NULL OR v.upstream_pool_id = $7)
                    AND ($8::text IS NULL OR v.error_class = $8)
                    AND ($9::integer IS NULL OR v.provider_http_status = $9)
                    AND (v.requested_at, v.kode_transaksi) > ($10, $11)
                  ORDER BY v.requested_at ASC, v.kode_transaksi ASC
                  LIMIT $12",
            )
            .bind(body.dari)
            .bind(body.sampai)
            .bind(kode)
            .bind(body.client_id)
            .bind(body.queue_id)
            .bind(&body.status_akses)
            .bind(body.upstream_pool_id)
            .bind(&body.error_class)
            .bind(body.provider_http_status)
            .bind(last_ts)
            .bind(last_id)
            .bind(limit)
            .fetch_all(pool)
            .await
        }
    }
}

fn stream_ekspor_csv(
    pool: sqlx::PgPool,
    body: LogCariRequest,
    awal_chunk: Vec<BarisEksporOperasional>,
) -> impl futures::Stream<Item = Result<Bytes, sqlx::Error>> + Send {
    let state = EksporState {
        pool,
        body,
        awal: Some(awal_chunk),
        header_terkirim: false,
        kursor: None,
        sisa: BATAS_EKSPOR_LOG,
        selesai: false,
    };
    stream::try_unfold(state, |mut st| async move {
        if st.selesai || st.sisa <= 0 {
            return Ok(None);
        }
        let mut out = String::new();
        if !st.header_terkirim {
            out.push_str(CSV_HEADER);
            st.header_terkirim = true;
        }
        let limit = st.sisa.min(EKSPOR_CHUNK_BARIS);
        let rows = match st.awal.take() {
            Some(chunk) => chunk,
            None => match ambil_chunk_ekspor(&st.pool, &st.body, st.kursor, limit).await {
                Ok(rows) => rows,
                Err(e) => {
                    tracing::error!(error = %e, "ekspor log CSV: kueri chunk gagal di tengah stream");
                    return Err(e);
                }
            },
        };

        if rows.is_empty() {
            st.selesai = true;
            if out.is_empty() {
                return Ok(None);
            }
            return Ok(Some((Bytes::from(out), st)));
        }
        let n = rows.len() as i64;
        if let Some(last) = rows.last() {
            st.kursor = Some((last.requested_at, last.kode_transaksi));
        }
        st.sisa -= n;
        if n < limit {
            st.selesai = true;
        }
        for row in &rows {
            tulis_baris_csv(&mut out, row);
        }
        Ok(Some((Bytes::from(out), st)))
    })
}

fn zona_wib() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).expect("offset WIB sah")
}

fn format_wib(ts: DateTime<Utc>) -> String {
    ts.with_timezone(&zona_wib())
        .format("%Y-%m-%dT%H:%M:%S%.6f+07:00")
        .to_string()
}

/// Lindungi sel CSV dari formula injection (`=`, `+`, `-`, `@`, `\t`, `\r`, `\n`,
/// atau whitespace awal diikuti operator formula) serta kutip sesuai RFC 4180.
fn csv_sel(nilai: &str) -> String {
    let trimmed = nilai.trim_start_matches([' ', '\t', '\r', '\n']);
    let berisiko = matches!(
        nilai.as_bytes().first(),
        Some(b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r' | b'\n')
    ) || matches!(trimmed.as_bytes().first(), Some(b'=' | b'+' | b'-' | b'@'));
    let aman = if berisiko {
        std::borrow::Cow::Owned(format!("'{nilai}"))
    } else {
        std::borrow::Cow::Borrowed(nilai)
    };
    if aman.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", aman.replace('"', "\"\""))
    } else {
        aman.into_owned()
    }
}

fn tulis_baris_csv(out: &mut String, r: &BarisEksporOperasional) {
    let cols: [String; 18] = [
        format_wib(r.requested_at),
        r.responded_at.map(format_wib).unwrap_or_default(),
        r.duration_ms.map(|d| d.to_string()).unwrap_or_default(),
        r.kode_transaksi.to_string(),
        r.queue_id.to_string(),
        r.attempt_no.to_string(),
        r.mode.clone(),
        r.client_id.to_string(),
        r.client_nama.clone(),
        r.endpoint_id.to_string(),
        r.upstream_pool_id.to_string(),
        r.upstream_pool_nama.clone(),
        r.nik_tersamar.clone(),
        r.status_akses.clone(),
        r.provider_http_status
            .map(|s| s.to_string())
            .unwrap_or_default(),
        r.provider_response_code.clone().unwrap_or_default(),
        r.error_class.clone().unwrap_or_default(),
        r.referensi_client.clone().unwrap_or_default(),
    ];
    for (i, c) in cols.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&csv_sel(c));
    }
    out.push('\n');
}

/// Writes one audit row in its own transaction. Used where the read has no other
/// effect to share a transaction with.
async fn tulis_akses(s: &AdminState, akses: AksesBaru) -> Result<(), Galat> {
    let mut tx = s.pool.begin().await.map_err(|e| galat_kueri(&e))?;
    Penulis::baru(&mut tx)
        .catat_akses(akses)
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "admin: gagal menulis audit akses");
            Galat::layanan()
        })?;
    tx.commit().await.map_err(|e| galat_kueri(&e))?;
    Ok(())
}

/// The `akses_ditolak` row AC-32 requires when a search smuggles a NIK in.
async fn catat_ditolak(s: &AdminState, peminta: &Peminta, aksi: Aksi) -> Result<(), Galat> {
    let _ = aksi;
    // `chk_filter_wajib` applies to `akses_ditolak` too. The filter says why the
    // refusal happened; it never echoes the NIK-shaped value back into the trail.
    let akses = AksesBaru::ditolak(pelaku_dari(peminta))
        .dengan_filter(serde_json::json!({ "sebab": "potongan_nik" }))
        .dengan_sumber_ip(peminta.sumber_ip.clone())
        .dengan_sesi(peminta.sesi_id.to_string());
    tulis_akses(s, akses).await
}

fn sha256(bytes: &[u8]) -> aws_lc_rs::digest::Digest {
    aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes)
}

fn hex_dari(digest: aws_lc_rs::digest::Digest) -> String {
    use std::fmt::Write as _;
    digest.as_ref().iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Row shapes for `query_as`; kept private so the OpenAPI types stay the
/// contract and these stay an implementation detail.
#[derive(sqlx::FromRow)]
struct BarisLog {
    nik_tersamar: String,
    requested_at: DateTime<Utc>,
    status_akses: String,
    kode_transaksi: Uuid,
    request_id: Uuid,
    client_id: Uuid,
    client_nama: String,
    provider_id: Uuid,
    upstream_pool_id: Uuid,
    upstream_pool_nama: String,
    provider_http_status: Option<i32>,
    error_class: Option<String>,
    duration_ms: Option<i32>,
    attempt_no: i32,
}

#[derive(sqlx::FromRow)]
struct BarisNik {
    kode_transaksi: Uuid,
    request_id: Uuid,
    client_id: Uuid,
    requested_at: DateTime<Utc>,
    status_akses: Option<String>,
    client_nama: String,
    sumber: String,
    provider_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct BarisPayload {
    request_id: Uuid,
    requested_at: DateTime<Utc>,
    status_akses: String,
    #[allow(dead_code)]
    log_mode: Option<String>,
    request_payload: Option<Value>,
    response_payload: Option<Value>,
    provider_response_code: Option<String>,
}

#[derive(sqlx::FromRow)]
struct BarisEkspor {
    #[allow(dead_code)]
    audit_id: Uuid,
    berkas: Option<Vec<u8>>,
    ekspor_checksum: Option<String>,
    #[allow(dead_code)]
    jumlah_record: i32,
    hasil: Option<String>,
}

#[derive(sqlx::FromRow)]
struct BarisAudit {
    audit_id: Uuid,
    pengguna_id: Uuid,
    #[allow(dead_code)]
    peran: String,
    aksi: String,
    hasil: String,
    alasan: Option<String>,
    terjadi_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn dari_sampai() -> (DateTime<Utc>, DateTime<Utc>) {
        let dari = Utc::now();
        (dari, dari + Duration::hours(1))
    }

    #[test]
    fn alasan_di_luar_batas_ditolak() {
        let mut galat = Vec::new();
        assert!(periksa_alasan("pendek", &mut galat).is_none());
        assert_eq!(galat.len(), 1);
        assert_eq!(galat[0].field, "alasan");

        let mut galat = Vec::new();
        let panjang = "a".repeat(501);
        assert!(periksa_alasan(&panjang, &mut galat).is_none());
        assert_eq!(galat.len(), 1);

        let mut galat = Vec::new();
        assert!(periksa_alasan(&"a".repeat(10), &mut galat).is_some());
        assert!(galat.is_empty());
        assert!(periksa_alasan(&"a".repeat(500), &mut galat).is_some());
    }

    #[test]
    fn alasan_dipangkas_sebelum_dihitung() {
        let mut galat = Vec::new();
        // Ten characters' worth once the padding is gone.
        let isi = format!("   {}   ", "a".repeat(10));
        assert_eq!(
            periksa_alasan(&isi, &mut galat).as_deref(),
            Some("aaaaaaaaaa")
        );
        assert!(galat.is_empty());
    }

    #[test]
    fn rentang_terbalik_atau_kosong_ditolak() {
        let (dari, sampai) = dari_sampai();
        let mut galat = Vec::new();
        rentang_ke_galat(dari, dari, &mut galat);
        assert_eq!(galat.len(), 1);
        assert_eq!(galat[0].field, "sampai");

        let mut galat = Vec::new();
        rentang_ke_galat(sampai, dari, &mut galat);
        assert_eq!(galat.len(), 1);

        let mut galat = Vec::new();
        rentang_ke_galat(dari, sampai, &mut galat);
        assert!(galat.is_empty());
    }

    fn cari(kode: Option<&str>, status: Option<&str>, kursor: Option<&str>) -> LogCariRequest {
        let (dari, sampai) = dari_sampai();
        LogCariRequest {
            dari,
            sampai,
            kode_transaksi: kode.map(str::to_owned),
            queue_id: None,
            client_id: None,
            status_akses: status.map(str::to_owned),
            upstream_pool_id: None,
            error_class: None,
            provider_http_status: None,
            kursor: kursor.map(str::to_owned),
        }
    }

    #[test]
    fn nik_di_parameter_mana_pun_terdeteksi() {
        // AC-32: six consecutive digits in any field is a NIK fragment.
        assert!(parameter_ber_nik(&cari(Some("3201234567890001"), None, None)).is_some());
        assert!(parameter_ber_nik(&cari(None, Some("klien 3201234567890001"), None)).is_some());
        assert!(parameter_ber_nik(&cari(None, None, Some("000123"))).is_some());
        let mut dengan_err = cari(None, None, None);
        dengan_err.error_class = Some("000123".to_owned());
        assert!(parameter_ber_nik(&dengan_err).is_some());
        // Ordinary filters pass through.
        assert!(parameter_ber_nik(&cari(None, Some("ditolak"), None)).is_none());
        assert!(parameter_ber_nik(&cari(None, None, Some("12345"))).is_none());
        assert!(parameter_ber_nik(&cari(None, None, None)).is_none());
    }

    #[test]
    fn csv_sel_melindungi_formula_injection_dan_kutip() {
        assert_eq!(csv_sel("=CMD()"), "'=CMD()");
        assert_eq!(csv_sel("+1+1"), "'+1+1");
        assert_eq!(csv_sel("-2"), "'-2");
        assert_eq!(csv_sel("@SUM(A1)"), "'@SUM(A1)");
        assert_eq!(csv_sel("a,b"), "\"a,b\"");
        assert_eq!(csv_sel("=a,\"b\""), "\"'=a,\"\"b\"\"\"");
        assert_eq!(csv_sel(" =CMD()"), "' =CMD()");
        assert_eq!(csv_sel("\n+1"), "\"'\n+1\"");
        assert_eq!(csv_sel("aman"), "aman");
    }

    #[test]
    fn nik_mentah_mengecualikan_uuid_upstream_pool_id_dan_menolak_angka_nik() {
        assert!(!mengandung_nik_mentah(&serde_json::json!({
            "dari": "2026-12-08T00:00:00Z",
            "sampai": "2026-12-08T01:00:00Z",
            "upstream_pool_id": "0193b8a2-1234-7567-8901-234567890123"
        })));
        assert!(mengandung_nik_mentah(&serde_json::json!({
            "provider_http_status": 320123
        })));
    }

    #[test]
    fn format_wib_menggunakan_offset_plus_tujuh() {
        let ts = Utc.with_ymd_and_hms(2026, 12, 8, 1, 2, 3).unwrap();
        assert_eq!(format_wib(ts), "2026-12-08T08:02:03.000000+07:00");
    }
}
