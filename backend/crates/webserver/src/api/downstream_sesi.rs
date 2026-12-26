//! Badan handler operasi downstream (ARC-187, ARC-63, ARC-65, ARC-66).
//!
//! Bentuk wire ditetapkan `downstream-api.yaml`, yang dibangkitkan dari anotasi
//! di [`crate::api::downstream`]; modul ini hanya mengisi badannya.
//!
//! Urutan penolakan setelah autentikasi mengikuti `intake.rs` dan `gerbang.rs`:
//! body (400), input/metadata (422), `Idempotency-Key`, replay idempoten,
//! `objek_nonaktif` (403/503), lalu kuota (429). Setiap penolakan mengambil satu
//! token limiter penolakan client; baris `rejected` hanya ditulis selama token
//! ada dan hanya untuk penolakan yang punya `reject_reason`.
//!
//! Setiap jawaban lewat [`jawab`], [`problem`], atau `nirs_cache`, jadi
//! `Cache-Control: no-store` ada di setiap 2xx dan setiap problem (AC-2).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use chrono::{DateTime, Utc};
use poolrouter_core::kuota::pemulihan::member_slot;
use poolrouter_core::kuota::store::{
    HasilIntake, HasilPenolakan, HasilToken, HasilTokenRute, KonteksKuota, ModeJendela,
    PermintaanToken, detik_naik,
};
use poolrouter_core::kuota::sumber_pg::{TIMEOUT_UPSTREAM_BAWAAN_DETIK, jendela_rate};
use poolrouter_core::retry::ErrorClass;
use poolrouter_core::rute::metrik::{PeranRute, akun_transisi, rute_pilih, sync_tanpa_akun};
use poolrouter_core::rute::sehat::{jitter_permil, kelas_sehat};
use poolrouter_core::rute::{AcakRuteAwsLc, KursorRute, RuteAkun, SumberAcakRute, urutkan_rute};
use poolrouter_core::status_api::{
    ProviderResponseStored, StatusApi, StatusInternal, StatusTerpetakan, cancel_reason_api,
    failure_reason_api, provider_response_from_value, status_api,
};
use poolrouter_core::upstream_metrik::{StatusAkses, upstream_attempt};
use serde_json::Value;
use uuid::Uuid;

use super::downstream::{
    EndpointContract, EnqueueResponse, MetadataField, ProviderResponse, RequestStatus,
};
use super::enums::{ApiStatus, CancelReason, FailureReason, ObjectKind};
use super::problem::{CtxGalat, Problem, ProblemCode, ValidationErrorItem, WithheldNameCount};
use crate::downstream::downstream_sesi::{GalatDownstream, Hasil, SesiKlien, SessionDownstream};
use crate::downstream::gerbang::{self, Jawaban};
use crate::downstream::intake::{self, TolakIntake};
use crate::downstream::kuota_gerbang::GerbangKuota;
use crate::downstream::layers::ApiError;
use crate::downstream::pemanggil::{HasilProvider, PanggilanProvider, PemanggilProvider};
use crate::downstream::pengenal::{GalatPengenal, PengenalDownstream};
use crate::downstream::permintaan::{
    Antrean, BarisIdempoten, BarisStatus, HasilAntre, HasilBatal, HasilPanggilan, LanjutSync, Mode,
    MulaiSync, Penolakan, PenyimpanPermintaan, PoolRute, RantaiEndpoint, SelesaiSync, TulisSync,
    akhir_sync,
};
use crate::downstream::pesan;

/// State of the downstream API router: the credential resolver, the contract
/// store and the request operations. The admin pool never reaches this router
/// (ADR-0001 7.2).
pub struct DownstreamState {
    pub pengenal: Arc<dyn PengenalDownstream>,
    pub sesi: Arc<dyn SessionDownstream>,
    pub operasi: Arc<OperasiDownstream>,
}

/// Kunci HMAC sidik idempoten (`POOLROUTER_IDEMPOTENCY_HMAC_KEY`). `Debug`
/// tidak pernah mencetak isinya.
#[derive(Clone)]
pub struct KunciIdempoten(Arc<[u8]>);

impl KunciIdempoten {
    pub fn baru(isi: &[u8]) -> Self {
        Self(Arc::from(isi))
    }

    pub fn isi(&self) -> &[u8] {
        &self.0
    }
}

impl std::fmt::Debug for KunciIdempoten {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KunciIdempoten(<tersembunyi>)")
    }
}

/// Dependensi operasi submit, polling, dan pembatalan.
pub struct OperasiDownstream {
    pub permintaan: Arc<dyn PenyimpanPermintaan>,
    pub kuota: Arc<dyn GerbangKuota>,
    /// Klien provider jalur sync (produksi: `PemanggilHttp`, ARC-66). `None`:
    /// sync menjawab 503 tanpa menulis apa pun.
    pub pemanggil: Option<Arc<dyn PemanggilProvider>>,
    pub kunci_idempoten: KunciIdempoten,
    /// Batas tunggu token sync (§5a.4, default 200 ms).
    pub tunggu_token_sync: Duration,
    /// Sumber acak `berbobot` dan kursor `round_robin` untuk urutan akun downstream pool multi rute (ADR-0014 D5).
    pub acak: Arc<dyn SumberAcakRute>,
    pub kursor: KursorRute,
}

/// Batas tunggu token sync bawaan (ADR-0001 rev 15 §5a.4).
pub const TUNGGU_TOKEN_SYNC: Duration = Duration::from_millis(200);

impl OperasiDownstream {
    /// Operasi di memori untuk uji: penyimpan dan kuota palsu, tanpa klien
    /// provider, kunci HMAC sintetis.
    pub fn palsu() -> Arc<Self> {
        Arc::new(Self {
            permintaan: crate::downstream::permintaan::fake::FakePermintaan::baru(),
            kuota: crate::downstream::kuota_gerbang::fake::FakeKuota::baru(),
            pemanggil: None,
            kunci_idempoten: KunciIdempoten::baru(b"kunci-hmac-sintetis-uji"),
            tunggu_token_sync: TUNGGU_TOKEN_SYNC,
            acak: Arc::new(AcakRuteAwsLc),
            kursor: KursorRute::baru(),
        })
    }
}

/// `Cache-Control: no-store` on a response that already carries its body.
fn nirs_cache(mut res: Response) -> Response {
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn jawab(status: StatusCode, body: impl IntoResponse) -> Response {
    nirs_cache((status, body).into_response())
}

/// One `application/problem+json` answer with `no-store` attached.
fn problem(kode: ProblemCode, status: StatusCode) -> Response {
    let p = Problem::new(kode, status.as_u16());
    let body = serde_json::to_vec(&p).unwrap_or_else(|_| b"{}".to_vec());
    nirs_cache(
        (
            status,
            [(header::CONTENT_TYPE, "application/problem+json")],
            body,
        )
            .into_response(),
    )
}

/// A store failure becomes the documented problem; the cause stays in the logs.
fn galat(e: GalatDownstream) -> Response {
    match e {
        GalatDownstream::EndpointTidakDikenal | GalatDownstream::RequestTidakDikenal => {
            problem(ProblemCode::TidakDitemukan, StatusCode::NOT_FOUND)
        }
        GalatDownstream::ObjekNonaktif => {
            problem(ProblemCode::ObjekNonaktif, StatusCode::FORBIDDEN)
        }
        GalatDownstream::Layanan => {
            let mut res = problem(
                ProblemCode::LayananTidakTersedia,
                StatusCode::SERVICE_UNAVAILABLE,
            );
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
            res
        }
    }
}

/// Authenticates the caller. Bearer OAuth2 and API key are both accepted, at
/// every operation, by the same resolver (AC-3).
#[allow(clippy::result_large_err)]
async fn masuk(state: &DownstreamState, headers: &HeaderMap) -> Result<SesiKlien, Response> {
    match state.pengenal.kenali(headers).await {
        Ok(k) => Ok(k),
        // The credential store did not answer: fail closed with 503, never a
        // false 401 that would make the client discard a valid credential.
        Err(GalatPengenal::Layanan) => {
            let mut res = problem(
                ProblemCode::LayananTidakTersedia,
                StatusCode::SERVICE_UNAVAILABLE,
            );
            res.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("5"));
            Err(res)
        }
        Err(GalatPengenal::Ditolak) => {
            let mut res = problem(ProblemCode::TidakTerautentikasi, StatusCode::UNAUTHORIZED);
            res.headers_mut()
                .insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            Err(res)
        }
    }
}

/// An `{endpoint_id}` or `{queue_id}` that is not a UUID is simply unknown, so
/// it gets the same 404 as an id that exists but belongs to someone else.
#[allow(clippy::result_large_err)]
fn path_id(mentah: &str) -> Result<Uuid, Response> {
    Uuid::parse_str(mentah).map_err(|_| problem(ProblemCode::TidakDitemukan, StatusCode::NOT_FOUND))
}

// ---------------------------------------------------------------------------
// getEndpointContract
// ---------------------------------------------------------------------------

#[allow(clippy::result_large_err)]
pub(crate) async fn get_endpoint_contract(
    State(state): State<Arc<DownstreamState>>,
    headers: HeaderMap,
    Path(mentah): Path<String>,
) -> Response {
    let klien = match masuk(&state, &headers).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    let endpoint = match path_id(&mentah) {
        Ok(id) => id,
        Err(r) => return r,
    };
    match state.sesi.kontrak(klien, endpoint).await {
        Err(e) => galat(e),
        Ok(k) => jawab(
            StatusCode::OK,
            Json(EndpointContract {
                endpoint_id: k.endpoint_id,
                endpoint_config_version: i64::from(k.config_versi_aktif),
                // ADR-0002 rev 5 D6: `{{input.*}}` template provider versi
                // aktif, sama dengan yang divalidasi intake (ARC-66).
                input_fields: k
                    .field_input
                    .into_iter()
                    .map(|f| super::downstream::InputField {
                        name: f.nama,
                        field_type: f.tipe,
                        required: f.wajib,
                    })
                    .collect(),
                metadata_fields: k
                    .input
                    .into_iter()
                    .map(|b| MetadataField {
                        name: b.nama,
                        field_type: b.tipe,
                        required: b.wajib,
                        allowed_values: b
                            .nilai_diizinkan
                            .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok()),
                        description: b.deskripsi,
                        version: i64::from(b.versi),
                    })
                    .collect(),
            }),
        ),
    }
}

// ---------------------------------------------------------------------------
// Bersama: penolakan, status API, kuota
// ---------------------------------------------------------------------------

/// Penolakan setelah autentikasi. Setiap varian mengambil satu token limiter
/// penolakan client (ADR-0001 rev 15 §4.1, ADR-0002 rev 5 D6).
enum Tolakan {
    Gerbang(Jawaban),
    Nonaktif(ObjectKind),
}

impl Tolakan {
    /// `(reject_reason, reject_http_status)` bila penolakan ini ditulis sebagai
    /// baris `rejected`. Idempotensi dan limiter tidak punya `reject_reason`
    /// (`chk_reject_http`), jadi tanpa baris.
    fn baris(&self) -> Option<(&'static str, u16)> {
        match self {
            Self::Gerbang(Jawaban::ValidasiGagal { status, .. }) => {
                Some(("validasi_gagal", *status))
            }
            Self::Gerbang(Jawaban::MetadataTidakValid { .. }) => {
                Some(("metadata_tidak_valid", 422))
            }
            Self::Gerbang(Jawaban::KuotaHabis { .. }) => Some(("kuota_habis", 429)),
            Self::Gerbang(Jawaban::PorsiSyncHabis { .. }) => Some(("porsi_sync_habis", 429)),
            Self::Gerbang(_) => None,
            Self::Nonaktif(ObjectKind::Endpoint) => Some(("objek_nonaktif", 403)),
            Self::Nonaktif(_) => Some(("objek_nonaktif", 503)),
        }
    }

    fn respons(self) -> Response {
        match self {
            Self::Gerbang(j) => nirs_cache(j.into_api_error().into_response()),
            // 403 untuk endpoint (keputusan kebijakan); 503 tanpa Retry-After
            // untuk pool/provider (§4.1).
            Self::Nonaktif(jenis) => {
                let status = if jenis == ObjectKind::Endpoint {
                    StatusCode::FORBIDDEN
                } else {
                    StatusCode::SERVICE_UNAVAILABLE
                };
                nirs_cache(
                    ApiError::new(status, ProblemCode::ObjekNonaktif)
                        .jenis_objek(jenis)
                        .into_response(),
                )
            }
        }
    }
}

fn layanan_503() -> Response {
    nirs_cache(ApiError::unavailable().into_response())
}

/// Satu penolakan lewat limiter: token ada → baris `rejected` (bila punya
/// `reject_reason`) dan respons penolakan; token habis → 429
/// `penolakan_berlebih` tanpa baris. Redis mati → 503 tanpa baris.
async fn tolak(
    op: &OperasiDownstream,
    klien: SesiKlien,
    rantai: &Arc<RantaiEndpoint>,
    mode: Mode,
    received_at: DateTime<Utc>,
    t: Tolakan,
    metadata: Option<&Value>,
) -> Response {
    let limiter = match op
        .kuota
        .penolakan(
            klien.client_id.to_string(),
            rantai.limiter_isi_ulang_mikro,
            rantai.limiter_burst,
        )
        .await
    {
        Ok(h) => h,
        Err(_) => return layanan_503(),
    };
    if matches!(limiter, HasilPenolakan::Dibatasi { .. }) {
        return Tolakan::Gerbang(Jawaban::PenolakanBerlebih {
            retry_after: limiter.retry_after_detik().unwrap_or(1),
        })
        .respons();
    }
    if let Some((reason, http)) = t.baris() {
        // Body yang tidak terbaca tidak punya metadata (chk_null_body_tak_terbaca).
        let metadata = if reason == "validasi_gagal" && http == 400 {
            Value::Object(serde_json::Map::new())
        } else {
            rantai.metadata_untuk_tolak(metadata)
        };
        let tolakan = Penolakan {
            request_id: Uuid::now_v7(),
            mode,
            received_at,
            reject_reason: reason,
            http_status: http,
            metadata,
        };
        if op
            .permintaan
            .simpan_ditolak(klien, rantai.clone(), tolakan)
            .await
            .is_err()
        {
            return layanan_503();
        }
    }
    t.respons()
}

/// Status API dari status internal dan `attempt_count` (fungsi `core`, AC-7).
fn status_api_dari(status: StatusInternal, attempt_count: i32) -> Option<ApiStatus> {
    match status_api(status, attempt_count) {
        StatusTerpetakan::Status(s) => Some(match s {
            StatusApi::Queued => ApiStatus::Queued,
            StatusApi::Processing => ApiStatus::Processing,
            StatusApi::Done => ApiStatus::Done,
            StatusApi::Failed => ApiStatus::Failed,
            StatusApi::Expired => ApiStatus::Expired,
            StatusApi::Cancelled => ApiStatus::Cancelled,
        }),
        StatusTerpetakan::TidakBisaDipolling => None,
    }
}

/// Parses an API enum from the name the API uses (already translated from the
/// stored value by the caller).
fn enum_dari<T: serde::de::DeserializeOwned>(teks: Option<&str>) -> Option<T> {
    teks.and_then(|t| serde_json::from_value(Value::String(t.to_owned())).ok())
}

fn provider_response_dari(output: &Value) -> Option<ProviderResponse> {
    let p = provider_response_from_value(output)?;
    Some(ProviderResponse {
        http_status: p.http_status,
        content_type: p.content_type,
        body: p.body,
    })
}

/// Body `RequestStatus`: `provider_response` tersedia untuk `done` dan `failed`
/// bila provider menjawab HTTP (hilang setelah purge P-03); `failure_reason`
/// hanya untuk `failed`, `cancel_reason` hanya untuk `cancelled` (AC-16).
fn request_status(b: &BarisStatus) -> Option<RequestStatus> {
    let status = status_api_dari(b.status, b.attempt_count)?;
    Some(RequestStatus {
        queue_id: b.request_id,
        status,
        provider_response: if matches!(status, ApiStatus::Done | ApiStatus::Failed) {
            b.output.as_ref().and_then(provider_response_dari)
        } else {
            None
        },
        failure_reason: if status == ApiStatus::Failed {
            enum_dari::<FailureReason>(b.failure_reason.as_deref().map(failure_reason_api))
        } else {
            None
        },
        cancel_reason: if status == ApiStatus::Cancelled {
            enum_dari::<CancelReason>(b.cancel_reason.as_deref().map(cancel_reason_api))
        } else {
            None
        },
    })
}

fn konteks(rute: &PoolRute, requested_at: DateTime<Utc>) -> KonteksKuota {
    KonteksKuota {
        pool_id: rute.upstream_pool_id.to_string(),
        periode_mulai: rute.periode_mulai,
        requested_at,
        mode: if rute.kalender {
            ModeJendela::Kalender
        } else {
            ModeJendela::Bergulir
        },
        kuota_efektif: rute.kuota_efektif(),
    }
}

/// `Retry-After` untuk `kuota_habis`: sisa periode (`kalender`) atau waktu
/// sampai ember tertua keluar jendela (`bergulir_24j`), dibaca dari Redis.
async fn retry_after_kuota(
    op: &OperasiDownstream,
    rute: &PoolRute,
    sekarang: DateTime<Utc>,
) -> Option<u64> {
    if rute.kalender {
        let sisa = (rute.periode_selesai - sekarang).num_milliseconds().max(0);
        return Some(detik_naik(sisa.saturating_mul(1_000)));
    }
    op.kuota
        .baca(konteks(rute, sekarang))
        .await
        .ok()
        .map(|b| b.retry_after_detik.max(1))
}

/// Kuota intake (K-12) atas rute aktif, urut `upstream_pool_id`: rute pertama
/// yang lolos dipakai. `Err(Some(detik))`: kuota habis di semua rute, dengan
/// `Retry-After`; `Err(None)`: Redis tidak bisa memutuskan (503).
async fn ambil_kuota_intake<'r>(
    op: &OperasiDownstream,
    klien: SesiKlien,
    rantai: &'r RantaiEndpoint,
    sync: bool,
    sekarang: DateTime<Utc>,
) -> Result<&'r PoolRute, Option<u64>> {
    for rute in &rantai.rute {
        match op
            .kuota
            .intake(konteks(rute, sekarang), sync, klien.client_id.to_string())
            .await
        {
            Err(_) => return Err(None),
            Ok(HasilIntake::Lolos { .. }) => return Ok(rute),
            Ok(_) => {}
        }
    }
    let pertama = rantai.rute.first().ok_or(None)?;
    Err(retry_after_kuota(op, pertama, sekarang).await)
}

/// Isi `NIK` yang sah untuk kolom `transaction_log.nik` (C-01): 16 digit.
fn nik_dari(input: &Value) -> Option<String> {
    input
        .get("NIK")
        .and_then(Value::as_str)
        .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_owned)
}

/// Validasi body bersama kedua jalur, urutan `intake.rs`: JSON tanpa kunci
/// ganda (400), envelope, `input` (422), `metadata` (422), lalu NIK wajib bila
/// provider mewajibkan log NIK (C-01).
fn validasi_body(
    rantai: &RantaiEndpoint,
    body: &[u8],
) -> Result<(Value, Value), (Jawaban, Option<Value>)> {
    let nilai = intake::baca_body(body).map_err(|t| (gerbang::jawaban_untuk(t), None))?;
    let Some(objek) = nilai.as_object() else {
        return Err((
            gerbang::jawaban_untuk(TolakIntake::InputTidakValid {
                errors: vec![ValidationErrorItem::baru(
                    vec!["body".into()],
                    "dict_type",
                    pesan::tipe_salah("body", "object"),
                    None,
                )],
                jumlah_nama_tidak_cocok: None,
            }),
            None,
        ));
    };
    let input = objek.get("input").cloned().unwrap_or(Value::Null);
    let metadata = objek.get("metadata").cloned().unwrap_or(Value::Null);
    let asing: Vec<ValidationErrorItem> = objek
        .keys()
        .filter(|k| k.as_str() != "input" && k.as_str() != "metadata")
        .filter(|k| {
            (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .map(|k| {
            ValidationErrorItem::baru(
                vec!["body".into(), k.clone().into()],
                "extra_forbidden",
                pesan::body_tak_dikenal(k),
                None,
            )
        })
        .collect();
    let jumlah_asing = objek
        .keys()
        .filter(|k| k.as_str() != "input" && k.as_str() != "metadata")
        .count();
    if jumlah_asing > 0 {
        let tak_wajar = u32::try_from(jumlah_asing - asing.len()).unwrap_or(u32::MAX);
        return Err((
            gerbang::jawaban_untuk(TolakIntake::InputTidakValid {
                errors: asing,
                jumlah_nama_tidak_cocok: WithheldNameCount::try_from(tak_wajar).ok(),
            }),
            Some(metadata),
        ));
    }
    if let Err(t) = intake::validasi_input(&input, &rantai.field_input) {
        return Err((gerbang::jawaban_untuk(t), Some(metadata)));
    }
    if let Err(t) = intake::validasi_metadata(&metadata, &rantai.field_metadata) {
        return Err((gerbang::jawaban_untuk(t), Some(metadata)));
    }
    if rantai.wajib_log_nik && nik_dari(&input).is_none() {
        return Err((
            gerbang::jawaban_untuk(TolakIntake::InputTidakValid {
                errors: vec![ValidationErrorItem::baru(
                    vec!["input".into(), "NIK".into()],
                    "missing",
                    pesan::wajib("NIK"),
                    None,
                )],
                jumlah_nama_tidak_cocok: None,
            }),
            Some(metadata),
        ));
    }
    Ok((input, metadata))
}

/// Ambil header `Client-Reference`; nilai yang tidak sah menjadi 422 `validasi_gagal`.
fn referensi_client(headers: &HeaderMap) -> Result<Option<String>, Jawaban> {
    let Some(v) = headers.get("client-reference") else {
        return Ok(None);
    };
    let salah = || Jawaban::ValidasiGagal {
        status: 422,
        detail: None,
        errors: vec![ValidationErrorItem::baru(
            vec!["header".into(), "Client-Reference".into()],
            "value_error",
            pesan::referensi_client(128),
            Some(CtxGalat::from_iter([(
                "max_length".to_owned(),
                serde_json::json!(128),
            )])),
        )],
        jumlah_nama_tidak_cocok: None,
    };
    let s = v.to_str().map_err(|_| salah())?;
    // varchar(128): ditolak, bukan dipotong, supaya dua referensi tidak menyatu.
    if s.len() > 128 {
        return Err(salah());
    }
    Ok(Some(s.to_owned()))
}

fn header_idempoten(headers: &HeaderMap) -> Result<Option<&str>, ()> {
    match headers.get("idempotency-key") {
        None => Ok(None),
        Some(v) => v.to_str().map(Some).map_err(|_| ()),
    }
}

/// Memuat rantai endpoint; 404 untuk endpoint yang tidak ditugaskan.
#[allow(clippy::result_large_err)]
async fn muat(
    state: &DownstreamState,
    klien: SesiKlien,
    endpoint: Uuid,
    sekarang: DateTime<Utc>,
) -> Result<Arc<RantaiEndpoint>, Response> {
    match state
        .operasi
        .permintaan
        .muat_rantai(klien, endpoint, sekarang)
        .await
    {
        Err(e) => Err(galat(e)),
        Ok(None) => Err(galat(GalatDownstream::EndpointTidakDikenal)),
        Ok(Some(r)) => Ok(Arc::new(r)),
    }
}

// ---------------------------------------------------------------------------
// enqueueAsync (ARC-63)
// ---------------------------------------------------------------------------

/// Memilih akun yang membukukan `antre` request async dan menaikkan counter-nya (ADR-0014 D7 butir 1).
/// `Err(Some(detik))`: setiap akun menolak karena kuota, dengan `Retry-After` terkecil; `Err(None)`: Redis tidak bisa
/// memutuskan (503). Kesehatan tidak pernah menjadi alasan menolak: antrean menyerap gangguan provider.
///
/// Satu rute memakai intake F0 seperti sebelum F2 (R-1). Dua rute atau lebih: putaran pertama memakai `_rute` dalam
/// urutan pemilih dan berhenti di akun pertama yang lolos (hanya `antre` akun itu yang naik); bila tidak ada yang lolos
/// tetapi ada yang `akun_terbuka`, putaran kedua memakai intake F0 pada akun-akun itu saja.
async fn pilih_booking_async(
    op: &OperasiDownstream,
    klien: SesiKlien,
    rantai: &RantaiEndpoint,
    sekarang: DateTime<Utc>,
) -> Result<Uuid, Option<u64>> {
    if rantai.rute.len() < 2 {
        return ambil_kuota_intake(op, klien, rantai, false, sekarang)
            .await
            .map(|r| r.upstream_pool_id);
    }
    let client_id = klien.client_id.to_string();
    let mut terbuka: Vec<&PoolRute> = Vec::new();
    let mut kuota_habis: Vec<u64> = Vec::new();
    for id in urutan_akun(op, rantai, None) {
        let Some(rute) = rantai.rute.iter().find(|r| r.upstream_pool_id == id) else {
            continue;
        };
        match op
            .kuota
            .intake_rute(konteks(rute, sekarang), false, client_id.clone())
            .await
        {
            Err(_) => return Err(None),
            Ok(HasilIntake::Lolos { .. }) => return Ok(id),
            Ok(HasilIntake::KuotaHabis { .. } | HasilIntake::AntreanPenuh { .. }) => {
                kuota_habis.push(retry_after_kuota(op, rute, sekarang).await.ok_or(None)?);
            }
            Ok(HasilIntake::AkunTerbuka { .. }) => terbuka.push(rute),
        }
    }
    for rute in terbuka {
        match op
            .kuota
            .intake(konteks(rute, sekarang), false, client_id.clone())
            .await
        {
            Ok(HasilIntake::Lolos { .. }) => return Ok(rute.upstream_pool_id),
            Ok(HasilIntake::KuotaHabis { .. } | HasilIntake::AntreanPenuh { .. }) => {
                kuota_habis.push(retry_after_kuota(op, rute, sekarang).await.ok_or(None)?);
            }
            // Skrip F0 tidak pernah menjawab `akun_terbuka`; bila muncul, akun itu tidak bisa dipakai: fail-closed.
            Err(_) | Ok(HasilIntake::AkunTerbuka { .. }) => return Err(None),
        }
    }
    Err(kuota_habis.into_iter().min())
}

pub(crate) async fn enqueue_async(
    State(state): State<Arc<DownstreamState>>,
    headers: HeaderMap,
    Path(mentah): Path<String>,
    body: Bytes,
) -> Response {
    let klien = match masuk(&state, &headers).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    let endpoint = match path_id(&mentah) {
        Ok(id) => id,
        Err(r) => return r,
    };
    let received_at = Utc::now();
    let rantai = match muat(&state, klien, endpoint, received_at).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let op = state.operasi.as_ref();
    let mode = Mode::Async;

    let referensi = match referensi_client(&headers) {
        Ok(r) => r,
        Err(j) => {
            return tolak(
                op,
                klien,
                &rantai,
                mode,
                received_at,
                Tolakan::Gerbang(j),
                None,
            )
            .await;
        }
    };
    let (input, metadata) = match validasi_body(&rantai, &body) {
        Ok(v) => v,
        Err((j, meta)) => {
            return tolak(
                op,
                klien,
                &rantai,
                mode,
                received_at,
                Tolakan::Gerbang(j),
                meta.as_ref(),
            )
            .await;
        }
    };
    let kunci = match header_idempoten(&headers)
        .map_err(|_| TolakIntake::IdempotencyKeyTidakSah)
        .and_then(|h| intake::baca_idempotency_key(h, true))
    {
        Ok(k) => k,
        Err(t) => {
            let j = gerbang::jawaban_untuk(t);
            return tolak(
                op,
                klien,
                &rantai,
                mode,
                received_at,
                Tolakan::Gerbang(j),
                Some(&metadata),
            )
            .await;
        }
    };

    // Replay sebelum cek kuota: kunci + sidik sama tidak menyentuh Redis
    // (§4.1, AC-11).
    let kanonik = serde_json::json!({"input": input, "metadata": metadata});
    let idempoten = kunci.map(|k| {
        let sidik = intake::sidik_idempoten(op.kunci_idempoten.isi(), endpoint, &kanonik);
        (k.as_str().to_owned(), sidik)
    });
    if let Some((k, sidik)) = &idempoten {
        match op.permintaan.cari_idempoten(klien, k.clone()).await {
            Err(e) => return galat(e),
            Ok(Some(ada)) => {
                return jawab_idempoten(op, klien, &rantai, received_at, &ada, sidik, &metadata)
                    .await;
            }
            Ok(None) => {}
        }
    }

    if let Some(jenis) = rantai.nonaktif {
        return tolak(
            op,
            klien,
            &rantai,
            mode,
            received_at,
            Tolakan::Nonaktif(jenis),
            Some(&metadata),
        )
        .await;
    }

    let booking = match pilih_booking_async(op, klien, &rantai, received_at).await {
        Ok(akun) => akun,
        Err(None) => return layanan_503(),
        Err(Some(retry_after)) => {
            let t = Tolakan::Gerbang(Jawaban::KuotaHabis { retry_after });
            return tolak(op, klien, &rantai, mode, received_at, t, Some(&metadata)).await;
        }
    };

    let request_id = Uuid::now_v7();
    let antrean = Antrean {
        request_id,
        dispatch_key: dispatch_key(),
        received_at,
        input,
        metadata: metadata.clone(),
        idempoten: idempoten.clone(),
        referensi_client: referensi,
        antre_upstream_pool_id: booking,
    };
    match op
        .permintaan
        .simpan_antre(klien, rantai.clone(), antrean)
        .await
    {
        Err(e) => galat(e),
        Ok(HasilAntre::Baru) => {
            tracing::info!(%request_id, "downstream: request async masuk antrean");
            jawab(
                StatusCode::ACCEPTED,
                Json(EnqueueResponse {
                    queue_id: request_id,
                    status: ApiStatus::Queued,
                }),
            )
        }
        // Kalah balapan unique constraint: jawab seperti replay (AC-12).
        Ok(HasilAntre::Ada(ada)) => {
            let sidik = idempoten.map(|(_, s)| s).unwrap_or_default();
            jawab_idempoten(op, klien, &rantai, received_at, &ada, &sidik, &metadata).await
        }
    }
}

/// Kunci sama: sidik sama → 200 status terkini; sidik beda → 422
/// `idempotency_key_konflik` tanpa baris.
async fn jawab_idempoten(
    op: &OperasiDownstream,
    klien: SesiKlien,
    rantai: &Arc<RantaiEndpoint>,
    received_at: DateTime<Utc>,
    ada: &BarisIdempoten,
    sidik: &str,
    metadata: &Value,
) -> Response {
    if ada.sidik != sidik {
        let t = Tolakan::Gerbang(Jawaban::IdempotencyKeyKonflik);
        return tolak(
            op,
            klien,
            rantai,
            Mode::Async,
            received_at,
            t,
            Some(metadata),
        )
        .await;
    }
    match status_api_dari(ada.status, ada.attempt_count) {
        Some(status) => jawab(
            StatusCode::OK,
            Json(EnqueueResponse {
                queue_id: ada.request_id,
                status,
            }),
        ),
        None => layanan_503(),
    }
}

/// `dispatch_key` dari CSPRNG (K-05).
fn dispatch_key() -> Uuid {
    let mut acak = [0u8; 16];
    if aws_lc_rs::rand::fill(&mut acak).is_err() {
        // Tanpa CSPRNG tidak ada kunci acak yang layak; UUIDv7 masih memuat
        // 74 bit acak dari sumber yang sama dengan `request_id`.
        return Uuid::now_v7();
    }
    uuid::Builder::from_random_bytes(acak).into_uuid()
}

// ---------------------------------------------------------------------------
// getRequest / cancelRequest (ARC-65)
// ---------------------------------------------------------------------------

pub(crate) async fn get_request(
    State(state): State<Arc<DownstreamState>>,
    headers: HeaderMap,
    Path(mentah): Path<String>,
) -> Response {
    let klien = match masuk(&state, &headers).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    let id = match path_id(&mentah) {
        Ok(id) => id,
        Err(r) => return r,
    };
    // Polling tidak menyentuh Redis dan tidak memotong kuota (AC-16).
    match state.operasi.permintaan.status(klien, id).await {
        Err(e) => galat(e),
        Ok(None) => galat(GalatDownstream::RequestTidakDikenal),
        Ok(Some(b)) => match request_status(&b) {
            Some(s) => jawab(StatusCode::OK, Json(s)),
            None => galat(GalatDownstream::RequestTidakDikenal),
        },
    }
}

pub(crate) async fn cancel_request(
    State(state): State<Arc<DownstreamState>>,
    headers: HeaderMap,
    Path(mentah): Path<String>,
) -> Response {
    let klien = match masuk(&state, &headers).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    let id = match path_id(&mentah) {
        Ok(id) => id,
        Err(r) => return r,
    };
    match state.operasi.permintaan.batalkan(klien, id).await {
        Err(e) => galat(e),
        Ok(HasilBatal::TidakAda) => galat(GalatDownstream::RequestTidakDikenal),
        Ok(HasilBatal::Dibatalkan) => {
            tracing::info!(request_id = %id, "downstream: request dibatalkan client");
            jawab(
                StatusCode::OK,
                Json(RequestStatus {
                    queue_id: id,
                    status: ApiStatus::Cancelled,
                    provider_response: None,
                    failure_reason: None,
                    cancel_reason: Some(CancelReason::DibatalkanClient),
                }),
            )
        }
        Ok(HasilBatal::TidakBisa(b)) => match status_api_dari(b.status, b.attempt_count) {
            Some(s) => nirs_cache(
                ApiError::new(StatusCode::CONFLICT, ProblemCode::TidakBisaDibatalkan)
                    .status_api(s)
                    .into_response(),
            ),
            None => galat(GalatDownstream::RequestTidakDikenal),
        },
    }
}

// ---------------------------------------------------------------------------
// submitSync (ARC-66)
// ---------------------------------------------------------------------------

const HEADER_REQUEST_ID: HeaderName = HeaderName::from_static("x-poolrouter-request-id");
const HEADER_SOURCE: HeaderName = HeaderName::from_static("x-poolrouter-source");

fn set_sync_headers(headers: &mut HeaderMap, request_id: Uuid, source: &'static str) {
    if let Ok(v) = HeaderValue::from_str(&request_id.to_string()) {
        headers.insert(HEADER_REQUEST_ID, v);
    }
    headers.insert(HEADER_SOURCE, HeaderValue::from_static(source));
}

fn dengan_sumber_gateway(mut resp: Response) -> Response {
    if !resp.headers().contains_key(HEADER_SOURCE) {
        resp.headers_mut()
            .insert(HEADER_SOURCE, HeaderValue::from_static("gateway"));
    }
    resp
}

/// Respons gagal sync tanpa respons HTTP dari provider: 502/504 dengan
/// `request_id` dan `X-PoolRouter-Source: gateway`, tanpa `Retry-After`.
fn gagal_sync(request_id: Uuid, failure_reason: Option<&str>) -> Response {
    let (status, kode) = match failure_reason {
        Some("timeout_sync") => (StatusCode::GATEWAY_TIMEOUT, ProblemCode::TimeoutSync),
        Some("retry_habis") => (StatusCode::BAD_GATEWAY, ProblemCode::RetryHabis),
        Some("provider_error_permanen") => {
            (StatusCode::BAD_GATEWAY, ProblemCode::ProviderErrorPermanen)
        }
        _ => return dengan_sumber_gateway(layanan_503()),
    };
    let mut resp = nirs_cache(
        ApiError::new(status, kode)
            .request_id(request_id)
            .into_response(),
    );
    set_sync_headers(resp.headers_mut(), request_id, "gateway");
    resp
}

/// Meneruskan respons HTTP provider apa adanya (status HTTP, `Content-Type`,
/// dan body mentah dengan secret disamarkan) dengan header `Cache-Control: no-store`,
/// `X-PoolRouter-Request-Id`, dan `X-PoolRouter-Source: provider`.
fn jawab_provider(
    request_id: Uuid,
    http_status: u16,
    content_type: Option<&str>,
    raw_body: Vec<u8>,
) -> Response {
    let status = if (200..=599).contains(&http_status) {
        StatusCode::from_u16(http_status).unwrap_or(StatusCode::BAD_GATEWAY)
    } else {
        StatusCode::BAD_GATEWAY
    };
    let body = if matches!(status, StatusCode::NO_CONTENT | StatusCode::NOT_MODIFIED) {
        Body::empty()
    } else {
        Body::from(raw_body)
    };
    let mut resp = Response::new(body);
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Some(ct) = content_type
        && let Ok(val) = HeaderValue::from_str(ct)
    {
        h.insert(header::CONTENT_TYPE, val);
    }
    set_sync_headers(h, request_id, "provider");
    resp
}

fn is_json_content_type(ct: Option<&str>) -> bool {
    ct.and_then(|v| v.split(';').next())
        .map(str::trim)
        .is_some_and(|m| m.eq_ignore_ascii_case("application/json") || m.ends_with("+json"))
}

fn jawab_provider_tersimpan(request_id: Uuid, pr: ProviderResponseStored) -> Response {
    let raw_body = match &pr.body {
        Value::String(s) if !is_json_content_type(pr.content_type.as_deref()) => {
            s.as_bytes().to_vec()
        }
        other => serde_json::to_vec(other).unwrap_or_default(),
    };
    jawab_provider(
        request_id,
        pr.http_status,
        pr.content_type.as_deref(),
        raw_body,
    )
}

/// Parameter token sync dari `parameter_dispatch` pool. `None` bila bentuknya
/// tidak sah: fail-closed, sama dengan rebuild.
fn permintaan_token(rute: &PoolRute, request_id: Uuid, nomor: i64) -> Option<PermintaanToken> {
    let p = &rute.parameter_dispatch;
    let timeout = timeout_upstream_detik(rute);
    Some(PermintaanToken {
        request_id: request_id.to_string(),
        nomor_percobaan: nomor,
        sync: true,
        maks_konkurensi: p
            .get("maks_konkurensi")
            .and_then(Value::as_i64)
            .unwrap_or(MAKS_KONKURENSI_BAWAAN),
        ttl_slot_mikro: (timeout + 60) * 1_000_000,
        rasio_retry: rute.retry_rasio,
        retry_min: rute.retry_min_per_jam,
        porsi_sync: rute.porsi_sync_maks,
        jendela_rate: jendela_rate(p).ok()?,
    })
}

/// Token sync dengan batas tunggu (`tunggu_token_sync`, default 200 ms, §5a.4).
/// Penolakan berbentuk rate ditunggu selama masih muat dalam batas.
async fn ambil_token_sync(
    op: &OperasiDownstream,
    ctx: &KonteksKuota,
    p: &PermintaanToken,
) -> Result<(), Option<Jawaban>> {
    let batas = tokio::time::Instant::now() + op.tunggu_token_sync;
    loop {
        let jawab = op
            .kuota
            .token(ctx.clone(), p.clone())
            .await
            .map_err(|_| None)?;
        let tunggu = match &jawab {
            HasilToken::Diberikan(_) => return Ok(()),
            // `Retry-After` kuota dihitung pemanggil dari jendela kuota.
            HasilToken::KuotaHabis(_) => return Err(Some(Jawaban::KuotaHabis { retry_after: 0 })),
            HasilToken::SlotGanda(_) => return Err(None),
            HasilToken::RateLimit(s)
            | HasilToken::PorsiSyncHabis(s)
            | HasilToken::KonkurensiPenuh(s)
            | HasilToken::RetryBudgetHabis(s)
            | HasilToken::AnggaranHabis(s)
            // ADR-0014: only the `_rute` script answers this, never the F0 script this path calls today; when it can,
            // it is a refusal that waits like a rate limit while the wait still fits.
            | HasilToken::AkunIstirahat(s) => Duration::from_micros(s.tunggu_mikro.max(1) as u64),
        };
        if tokio::time::Instant::now() + tunggu > batas {
            return Err(Some(Jawaban::PorsiSyncHabis {
                retry_after: jawab.retry_after_detik().unwrap_or(1),
            }));
        }
        tokio::time::sleep(tunggu).await;
    }
}

/// Kelas penolakan satu akun untuk request sync ini (ADR-0014 D6 butir 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KelasTolak {
    /// Kuota habis: final untuk request ini.
    Kuota,
    /// Akun istirahat atau breaker terbuka: final untuk request ini, tidak ditunggu.
    Kesehatan,
    /// Rate, porsi sync, konkurensi, retry budget: pulih dalam hitungan detik, boleh ditunggu.
    Laju,
}

/// Hasil memilih akun sebelum panggilan sync.
#[derive(Debug, PartialEq)]
enum HasilPilihSync {
    /// Token sudah dipegang di akun ini; semua langkah berikutnya memakai `rute` ini.
    Dapat { rute: PoolRute, peran: PeranRute },
    /// Penolakan yang lewat limiter penolakan dan ditulis sebagai baris `rejected`.
    Tolak(Jawaban),
    /// 503 `service_unavailable` tanpa baris dan tanpa token limiter: Redis tidak memutuskan (5 detik) atau semua
    /// akun tidak sehat (waktu pulih tercepat).
    Layanan503 { retry_after: u64 },
}

/// Jawaban bila tidak ada akun yang memberi token (ADR-0014 D6 butir 2, urutan tetap): semua akun habis kuota
/// menjadi 429 `quota_exhausted`; selain itu, ada yang berkelas laju menjadi 429 `sync_share_exhausted`; sisanya (akun
/// yang tidak habis kuota semuanya istirahat atau terbuka) menjadi 503 `service_unavailable`. `Retry-After` selalu
/// waktu pulih tercepat di antara semua yang menolak, paling sedikit satu detik.
fn jawaban_tanpa_akun(tolak: &[(KelasTolak, u64)]) -> HasilPilihSync {
    let retry_after = tolak.iter().map(|(_, d)| *d).min().unwrap_or(5).max(1);
    if !tolak.is_empty() && tolak.iter().all(|(k, _)| *k == KelasTolak::Kuota) {
        HasilPilihSync::Tolak(Jawaban::KuotaHabis { retry_after })
    } else if tolak.iter().any(|(k, _)| *k == KelasTolak::Laju) {
        HasilPilihSync::Tolak(Jawaban::PorsiSyncHabis { retry_after })
    } else {
        HasilPilihSync::Layanan503 { retry_after }
    }
}

/// Konteks satu pemilihan akun, supaya fungsi bantunya tidak membawa delapan argumen.
struct PilihSync<'a> {
    op: &'a OperasiDownstream,
    klien: SesiKlien,
    rantai: &'a RantaiEndpoint,
    request_id: Uuid,
    sekarang: DateTime<Utc>,
    kecuali: Option<Uuid>,
    nomor: i64,
    boleh_tunggu: bool,
}

/// Memilih akun dan mengambil token sebelum panggilan sync (ADR-0014 D6). Downstream pool dengan satu rute aktif
/// menjalankan skrip F0 persis seperti sebelum F2 (R-1); dua rute atau lebih memakai skrip `_rute` dalam urutan
/// pemilih, dan akun pertama yang memberi token menang.
#[allow(clippy::too_many_arguments)]
async fn pilih_akun_sync(
    op: &OperasiDownstream,
    klien: SesiKlien,
    rantai: &RantaiEndpoint,
    request_id: Uuid,
    sekarang: DateTime<Utc>,
    kecuali: Option<Uuid>,
    nomor: i64,
    boleh_tunggu: bool,
) -> HasilPilihSync {
    let p = PilihSync {
        op,
        klien,
        rantai,
        request_id,
        sekarang,
        kecuali,
        nomor,
        boleh_tunggu,
    };
    if rantai.rute.len() < 2 {
        pilih_satu_rute(&p).await
    } else {
        pilih_multi_rute(&p).await
    }
}

/// Urutan akun downstream pool menurut strateginya (ADR-0014 D5); `kecuali` dipindah ke ujung. Sync dan intake async
/// memakai fungsi yang sama dengan dispatcher: pemilih murni di `core`.
fn urutan_akun(
    op: &OperasiDownstream,
    rantai: &RantaiEndpoint,
    kecuali: Option<Uuid>,
) -> Vec<Uuid> {
    let akun: Vec<RuteAkun> = rantai
        .rute
        .iter()
        .map(|r| RuteAkun {
            upstream_pool_id: r.upstream_pool_id,
            prioritas_rute: r.prioritas_rute,
            bobot: r.bobot,
        })
        .collect();
    urutkan_rute(
        rantai.strategi_rute,
        &akun,
        op.kursor.ambil(rantai.downstream_pool_id),
        op.acak.as_ref(),
        kecuali,
    )
}

/// Jalur `_rute`: akun diminta berurutan, intake sekali per akun (hasilnya diingat), lalu token; token pertama yang
/// diberikan menang dan tidak ada akun lain yang disentuh sesudahnya, jadi tidak ada slot yang tertahan di dua akun
/// (I-2). Penolakan berkelas kuota atau kesehatan final untuk request ini; berkelas laju ditunggu dalam satu batas
/// `tunggu_token_sync` bersama, dan hanya akun itu yang ditanya ulang.
async fn pilih_multi_rute(p: &PilihSync<'_>) -> HasilPilihSync {
    let mut urut = urutan_akun(p.op, p.rantai, p.kecuali);
    // Pindah akun sync (`nomor` 2, ADR-0014 D8 butir 2): "tanpa A". Akun percobaan 1 tidak ditanya lagi, bukan hanya diurutkan ke
    // ujung: token keduanya di A akan memakan jendela rate dan retry budget A untuk panggilan yang tidak pernah terjadi.
    if p.nomor >= 2
        && let Some(lama) = p.kecuali
    {
        urut.retain(|id| *id != lama);
    }
    let batas = tokio::time::Instant::now() + p.op.tunggu_token_sync;
    let mut intake_lolos: HashSet<Uuid> = HashSet::new();
    let mut final_tolak: HashMap<Uuid, (KelasTolak, u64)> = HashMap::new();
    let mut ditanya = urut.clone();
    let mut laju: Vec<(Duration, u64)> = Vec::new();

    loop {
        laju.clear();
        let mut ulang: Vec<Uuid> = Vec::new();
        for id in &ditanya {
            let Some(rute) = p.rantai.rute.iter().find(|r| r.upstream_pool_id == *id) else {
                continue;
            };
            if !intake_lolos.contains(id) {
                match p
                    .op
                    .kuota
                    .intake_rute(
                        konteks(rute, p.sekarang),
                        true,
                        p.klien.client_id.to_string(),
                    )
                    .await
                {
                    Err(_) => return HasilPilihSync::Layanan503 { retry_after: 5 },
                    Ok(HasilIntake::Lolos { .. }) => {
                        intake_lolos.insert(*id);
                    }
                    Ok(HasilIntake::KuotaHabis { .. } | HasilIntake::AntreanPenuh { .. }) => {
                        let Some(detik) = retry_after_kuota(p.op, rute, p.sekarang).await else {
                            return HasilPilihSync::Layanan503 { retry_after: 5 };
                        };
                        final_tolak.insert(*id, (KelasTolak::Kuota, detik));
                        continue;
                    }
                    Ok(HasilIntake::AkunTerbuka { tunggu_mikro }) => {
                        final_tolak.insert(*id, (KelasTolak::Kesehatan, detik_naik(tunggu_mikro)));
                        continue;
                    }
                }
            }
            let Some(token) = permintaan_token(rute, p.request_id, p.nomor) else {
                // Akun yang konfigurasinya rusak tidak bisa dipakai, tetapi akun lain mungkin bisa: fail-closed untuk
                // akun ini saja, dengan waktu coba ulang sama dengan 503 Redis.
                tracing::error!(pool = %rute.upstream_pool_id, "downstream: parameter_dispatch tidak sah");
                final_tolak.insert(*id, (KelasTolak::Kesehatan, 5));
                continue;
            };
            let HasilTokenRute { hasil, probe } = match p
                .op
                .kuota
                .token_rute(konteks(rute, p.sekarang), token)
                .await
            {
                Ok(h) => h,
                Err(_) => return HasilPilihSync::Layanan503 { retry_after: 5 },
            };
            match hasil {
                HasilToken::Diberikan(_) => {
                    let peran = if probe {
                        PeranRute::Probe
                    } else if urut.first() == Some(id) {
                        PeranRute::Utama
                    } else {
                        PeranRute::Limpahan
                    };
                    // Hanya jalur multi rute; `pilih_satu_rute` memakai skrip F0 dan tidak menghitung apa pun.
                    rute_pilih(p.rantai.downstream_pool_id, rute.upstream_pool_id, peran);
                    return HasilPilihSync::Dapat {
                        rute: rute.clone(),
                        peran,
                    };
                }
                HasilToken::KuotaHabis(_) => {
                    let Some(detik) = retry_after_kuota(p.op, rute, p.sekarang).await else {
                        return HasilPilihSync::Layanan503 { retry_after: 5 };
                    };
                    final_tolak.insert(*id, (KelasTolak::Kuota, detik));
                }
                HasilToken::AkunIstirahat(s) => {
                    final_tolak.insert(*id, (KelasTolak::Kesehatan, detik_naik(s.tunggu_mikro)));
                }
                HasilToken::SlotGanda(_) => return HasilPilihSync::Layanan503 { retry_after: 5 },
                HasilToken::RateLimit(ref s)
                | HasilToken::PorsiSyncHabis(ref s)
                | HasilToken::KonkurensiPenuh(ref s)
                | HasilToken::RetryBudgetHabis(ref s)
                | HasilToken::AnggaranHabis(ref s) => {
                    laju.push((
                        Duration::from_micros(s.tunggu_mikro.max(1).cast_unsigned()),
                        hasil.retry_after_detik().unwrap_or(1),
                    ));
                    ulang.push(*id);
                }
            }
        }
        let Some(tunggu) = laju.iter().map(|(t, _)| *t).min() else {
            break;
        };
        if !p.boleh_tunggu || tokio::time::Instant::now() + tunggu > batas {
            break;
        }
        tokio::time::sleep(tunggu).await;
        ditanya = ulang;
    }

    let tolak: Vec<(KelasTolak, u64)> = final_tolak
        .into_values()
        .chain(laju.iter().map(|(_, detik)| (KelasTolak::Laju, *detik)))
        .collect();
    let jawaban = jawaban_tanpa_akun(&tolak);
    // Only the first selection is a routing decision about the client's answer; a failed search for the second account
    // (`nomor` 2, after an explicit refusal) ends with the answer of attempt 1.
    if p.nomor == 1 {
        let kode = match &jawaban {
            HasilPilihSync::Tolak(Jawaban::KuotaHabis { .. }) => ProblemCode::KuotaHabis,
            HasilPilihSync::Tolak(_) => ProblemCode::PorsiSyncHabis,
            _ => ProblemCode::LayananTidakTersedia,
        };
        sync_tanpa_akun(p.rantai.downstream_pool_id, kode.as_str());
    }
    jawaban
}

/// Jalur F0 untuk downstream pool dengan satu rute aktif: satu intake, token dengan loop tunggu, jawaban yang sama
/// dengan sebelum F2.
async fn pilih_satu_rute(p: &PilihSync<'_>) -> HasilPilihSync {
    let rute = match ambil_kuota_intake(p.op, p.klien, p.rantai, true, p.sekarang).await {
        Ok(r) => r,
        Err(None) => return HasilPilihSync::Layanan503 { retry_after: 5 },
        Err(Some(retry_after)) => {
            return HasilPilihSync::Tolak(Jawaban::KuotaHabis { retry_after });
        }
    };
    let ctx = konteks(rute, p.sekarang);
    let Some(token) = permintaan_token(rute, p.request_id, p.nomor) else {
        tracing::error!(pool = %rute.upstream_pool_id, "downstream: parameter_dispatch tidak sah");
        return HasilPilihSync::Layanan503 { retry_after: 5 };
    };
    match ambil_token_sync(p.op, &ctx, &token).await {
        Ok(()) => HasilPilihSync::Dapat {
            rute: rute.clone(),
            peran: PeranRute::Utama,
        },
        Err(None) => HasilPilihSync::Layanan503 { retry_after: 5 },
        Err(Some(Jawaban::KuotaHabis { .. })) => {
            match retry_after_kuota(p.op, rute, p.sekarang).await {
                Some(retry_after) => HasilPilihSync::Tolak(Jawaban::KuotaHabis { retry_after }),
                None => HasilPilihSync::Layanan503 { retry_after: 5 },
            }
        }
        Err(Some(j)) => HasilPilihSync::Tolak(j),
    }
}

pub(crate) async fn submit_sync(
    State(state): State<Arc<DownstreamState>>,
    headers: HeaderMap,
    Path(mentah): Path<String>,
    body: Bytes,
) -> Response {
    dengan_sumber_gateway(submit_sync_dalam(state, headers, mentah, body).await)
}

async fn submit_sync_dalam(
    state: Arc<DownstreamState>,
    headers: HeaderMap,
    mentah: String,
    body: Bytes,
) -> Response {
    let klien = match masuk(&state, &headers).await {
        Ok(k) => k,
        Err(r) => return r,
    };
    let endpoint = match path_id(&mentah) {
        Ok(id) => id,
        Err(r) => return r,
    };
    let received_at = Utc::now();
    let rantai = match muat(&state, klien, endpoint, received_at).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let op = state.operasi.as_ref();
    // Tanpa klien provider tidak ada panggilan yang bisa dilakukan: 503 sebelum
    // kuota disentuh dan sebelum baris apa pun ditulis.
    let Some(pemanggil) = op.pemanggil.clone() else {
        return layanan_503();
    };
    let mode = Mode::Sync;

    let referensi = match referensi_client(&headers) {
        Ok(r) => r,
        Err(j) => {
            return tolak(
                op,
                klien,
                &rantai,
                mode,
                received_at,
                Tolakan::Gerbang(j),
                None,
            )
            .await;
        }
    };
    let (input, metadata) = match validasi_body(&rantai, &body) {
        Ok(v) => v,
        Err((j, meta)) => {
            return tolak(
                op,
                klien,
                &rantai,
                mode,
                received_at,
                Tolakan::Gerbang(j),
                meta.as_ref(),
            )
            .await;
        }
    };
    // Sync tidak mendukung Idempotency-Key: 400 tanpa baris, tetap memakai satu
    // token limiter penolakan (AC-25, U-45h).
    if headers.contains_key("idempotency-key") {
        let t = Tolakan::Gerbang(Jawaban::IdempotencyKeyTidakDidukung);
        return tolak(op, klien, &rantai, mode, received_at, t, Some(&metadata)).await;
    }
    if let Some(jenis) = rantai.nonaktif {
        return tolak(
            op,
            klien,
            &rantai,
            mode,
            received_at,
            Tolakan::Nonaktif(jenis),
            Some(&metadata),
        )
        .await;
    }
    // Urutan ADR-0001 bagian 4: kuota intake, token, baru render. Request yang
    // akan ditolak 429 tidak membaca dokumen dan secret, dan kuota habis dijawab
    // 429 (K-12) walau konfigurasinya rusak.
    let request_id = Uuid::now_v7();
    let kode_transaksi = Uuid::now_v7();
    let rute =
        match pilih_akun_sync(op, klien, &rantai, request_id, received_at, None, 1, true).await {
            HasilPilihSync::Dapat { rute, .. } => rute,
            HasilPilihSync::Tolak(j) => {
                let t = Tolakan::Gerbang(j);
                return tolak(op, klien, &rantai, mode, received_at, t, Some(&metadata)).await;
            }
            HasilPilihSync::Layanan503 { retry_after } => {
                return nirs_cache(ApiError::unavailable_setelah(retry_after).into_response());
            }
        };
    let pool_id = rute.upstream_pool_id.to_string();

    // Langkah yang bisa gagal karena konfigurasi (dokumen versi aktif, secret,
    // render, klien TLS, allowlist): gagal = 503 tanpa baris dan tanpa INCR,
    // seperti worker (M-03). Slot dari token dikembalikan, seperti pada gagal
    // `mulai_sync`. `kode_transaksi` UUIDv7 satu per panggilan (K-25) dirender
    // ke template.
    let siap = match pemanggil
        .siapkan(PanggilanProvider {
            request_id,
            kode_transaksi,
            provider_id: rantai.provider_id,
            upstream_pool_id: rute.upstream_pool_id,
            endpoint_id: rantai.endpoint_id,
            provider_config_version: rantai.provider_config_version,
            endpoint_config_version: rantai.endpoint_config_version,
            full_payload: rantai.log_mode == "full_payload",
            input: input.clone(),
        })
        .await
    {
        Ok(s) => s,
        Err(_) => {
            let _ = op.kuota.lepas(pool_id, request_id.to_string(), 1).await;
            return layanan_503();
        }
    };

    // Transaksi pertama: request `in_flight`, history, log `status_akses` NULL.
    // Periode dan ember dihitung dari `requested_at` yang sama dengan baris log
    // (§5a.1 butir 1d).
    let requested_at = Utc::now();
    let ctx = konteks(&rute, requested_at);
    let mulai = MulaiSync {
        request_id,
        kode_transaksi,
        upstream_pool_id: rute.upstream_pool_id,
        received_at,
        requested_at,
        input: input.clone(),
        metadata,
        nik: nik_dari(&input),
        referensi_client: referensi,
        request_payload: siap.request_payload,
    };
    if let Err(e) = op.permintaan.mulai_sync(klien, rantai.clone(), mulai).await {
        // Tidak ada yang ditulis: slot dikembalikan.
        let _ = op.kuota.lepas(pool_id, request_id.to_string(), 1).await;
        return galat(e);
    }
    // INCR setelah log ter-commit, sebelum panggilan. Gagal atau slot
    // kedaluwarsa: tidak memanggil upstream, log dibiarkan untuk reconciler
    // (§5a.4).
    match op.kuota.tambah(ctx, request_id.to_string(), 1).await {
        Ok(t) if t.boleh_memanggil_upstream() => {}
        _ => return layanan_503(),
    }

    // Panggilan dan transaksi kedua berjalan di task sendiri: client yang
    // memutus koneksi tidak membatalkan panggilan upstream (AC-29). Pindah akun
    // sesudah penolakan eksplisit (ADR-0014 D8 butir 2) juga di sini.
    let permintaan = op.permintaan.clone();
    let kuota = op.kuota.clone();
    let batas = batas_upstream(&rute);
    let kirim = siap.kirim;
    let upstream_pool_id = rute.upstream_pool_id;
    let pindah = KonteksPindah {
        operasi: state.operasi.clone(),
        pemanggil: pemanggil.clone(),
        rantai: rantai.clone(),
        klien,
        request_id,
        input: input.clone(),
        nik: nik_dari(&input),
        akun_lama: upstream_pool_id,
    };
    let tugas = tokio::spawn(async move {
        let mulai = std::time::Instant::now();
        // Tenggat total dua percobaan: timeout total upstream akun pertama (ADR-0014 D8 butir 2).
        let tenggat = mulai + batas;
        let HasilProvider {
            hasil,
            response_payload,
            retry_after,
        } = kirim(batas).await;
        let durasi = i32::try_from(mulai.elapsed().as_millis()).unwrap_or(i32::MAX);
        // Satu kenaikan per panggilan yang kembali, sebelum penulisan database
        // (juga bila reconciler menang di `selesai_sync`).
        let kelas = match &hasil {
            HasilPanggilan::Gagal { kelas, .. } => Some(*kelas),
            HasilPanggilan::Berhasil { .. } => None,
        };
        upstream_attempt(
            upstream_pool_id,
            StatusAkses::dari_str(akhir_sync(&hasil).status_akses),
            kelas,
        );
        // Every call that returned is an input of the account's health, before the database write (ADR-0014 D3 butir 7, 8).
        catat_sehat_sync(
            &*kuota,
            &*permintaan,
            upstream_pool_id,
            member_slot(&request_id.to_string(), 1),
            &hasil,
            retry_after,
        )
        .await;
        let responded_at = Utc::now();
        // Penolakan eksplisit akun dengan akun lain yang aktif: satu kali pindah, sebelum menulis hasil percobaan 1.
        if let Some(lanjut) = pindah_sync(
            &pindah,
            tenggat,
            LogLama {
                kode: kode_transaksi,
                hasil: &hasil,
                responded_at,
                durasi_ms: durasi,
                response_payload: response_payload.as_ref(),
            },
        )
        .await
        {
            return lanjut;
        }
        let selesai = SelesaiSync {
            request_id,
            kode_transaksi,
            responded_at,
            duration_ms: durasi,
            hasil: hasil.clone(),
            response_payload,
        };
        let tulis = permintaan.selesai_sync(klien, selesai).await;
        // Slot dilepas setelah log dilengkapi (§5a.1 butir 5).
        let _ = kuota.lepas(pool_id, request_id.to_string(), 1).await;
        (hasil, tulis)
    });
    let Ok((hasil, tulis)) = tugas.await else {
        return layanan_503();
    };
    match tulis {
        Ok(TulisSync::Ditulis) => match &hasil {
            HasilPanggilan::Berhasil(r)
            | HasilPanggilan::Gagal {
                respons: Some(r), ..
            } => jawab_provider(
                request_id,
                r.http_status,
                r.content_type.as_deref(),
                r.raw_body.clone(),
            ),
            HasilPanggilan::Gagal { respons: None, .. } => {
                gagal_sync(request_id, akhir_sync(&hasil).failure_reason)
            }
        },
        // Reconciler menang: respons mengikuti PostgreSQL (T-06, AC-28).
        Ok(TulisSync::Kalah(Some(b))) => {
            if let Some(pr) = b.output.as_ref().and_then(provider_response_from_value) {
                jawab_provider_tersimpan(request_id, pr)
            } else if b.status == StatusInternal::Failed {
                gagal_sync(request_id, b.failure_reason.as_deref())
            } else {
                layanan_503()
            }
        }
        Ok(TulisSync::Kalah(None)) | Err(_) => layanan_503(),
    }
}

/// Records what a returned sync call means for the account's health. Best-effort, bounded by the gate's 250 ms: a failure
/// only means the account learns nothing from this call and never changes the response. The line carries the account id
/// only, no URL and no secret.
async fn catat_sehat_sync(
    kuota: &dyn GerbangKuota,
    permintaan: &dyn PenyimpanPermintaan,
    upstream_pool_id: Uuid,
    member: String,
    hasil: &HasilPanggilan,
    retry_after: Option<Duration>,
) {
    let kelas = match hasil {
        HasilPanggilan::Gagal { kelas, .. } => Some(*kelas),
        HasilPanggilan::Berhasil { .. } => None,
    };
    let konf = permintaan.konfigurasi_sehat().await;
    match kuota
        .catat_sehat(
            upstream_pool_id.to_string(),
            member,
            kelas_sehat(kelas, retry_after),
            konf,
            jitter_permil(),
        )
        .await
    {
        Ok(Some(t)) => akun_transisi(upstream_pool_id, &t),
        Ok(None) => {}
        Err(_) => {
            tracing::warn!(upstream_pool_id = %upstream_pool_id, "sync: pencatatan kesehatan akun gagal");
        }
    }
}

/// Kelas yang boleh memicu pindah akun sync: penolakan eksplisit provider (ADR-0014 D8 butir 2). Timeout, koneksi, TLS, dan
/// 5xx tidak: hasilnya tidak diketahui, jadi panggilan kedua bisa menggandakan efek dan melipatgandakan latensi client.
fn boleh_pindah_sync(kelas: ErrorClass) -> bool {
    matches!(
        kelas,
        ErrorClass::RateLimitProvider | ErrorClass::AuthDitolak | ErrorClass::KuotaProviderHabis
    )
}

/// Sisa tenggat paling sedikit untuk memulai percobaan kedua (ADR-0014 D8 butir 2). Panggilan kedua mendapat sisa timeout total
/// akun pertama; kurang dari satu detik sudah tidak cukup untuk koneksi dan jawaban provider, jadi percobaan itu hanya
/// memakai token, baris log, dan INCR untuk timeout yang pasti. Satu detik: urutan besar yang sama dengan batas koneksi.
const SISA_TENGGAT_MIN: Duration = Duration::from_secs(1);

/// Tenggat dua percobaan hampir habis atau sudah lewat.
fn sisa_kurang(tenggat: std::time::Instant) -> bool {
    tenggat.saturating_duration_since(std::time::Instant::now()) < SISA_TENGGAT_MIN
}

/// Yang dibutuhkan task sync untuk pindah akun, dibawa ke dalam `tokio::spawn`.
struct KonteksPindah {
    operasi: Arc<OperasiDownstream>,
    pemanggil: Arc<dyn PemanggilProvider>,
    rantai: Arc<RantaiEndpoint>,
    klien: SesiKlien,
    request_id: Uuid,
    input: Value,
    nik: Option<String>,
    akun_lama: Uuid,
}

/// Hasil percobaan 1 yang belum ditulis.
struct LogLama<'a> {
    kode: Uuid,
    hasil: &'a HasilPanggilan,
    responded_at: DateTime<Utc>,
    durasi_ms: i32,
    response_payload: Option<&'a Value>,
}

/// Pindah akun sync paling banyak satu kali, sesudah penolakan eksplisit (ADR-0014 D8 butir 2). Urutannya:
///
/// 1. token akun B untuk percobaan 2 (`nomor = 2`, A tidak ditanya lagi, tanpa tidur);
/// 2. `lanjut_sync`: satu transaksi melengkapi log 1, menulis log 2, dan menunjuk request ke B;
/// 3. baru lalu slot A dilepas, supaya slot dilepas setelah lognya lengkap, dan kedua slot milik dua percobaan berbeda
///    (`<id>:1` di A, `<id>:2` di B), jadi I-2 utuh;
/// 4. INCR `attempts` B, panggilan ke B dengan sisa tenggat A, hasilnya ditulis seperti percobaan biasa.
///
/// `None`: tidak ada pindah (kelas bukan penolakan eksplisit, hanya satu rute, tenggat habis, B tidak memberi token,
/// secret B tidak bisa dirender, atau `lanjut_sync` kalah dari reconciler atau gagal). Pemanggil lalu menyelesaikan
/// percobaan 1 seperti sebelum F2, dan tidak ada slot B yang tertahan. `Some`: percobaan 2 berjalan sampai akhir.
async fn pindah_sync(
    k: &KonteksPindah,
    tenggat: std::time::Instant,
    lama: LogLama<'_>,
) -> Option<(HasilPanggilan, Hasil<TulisSync>)> {
    let HasilPanggilan::Gagal { kelas, .. } = lama.hasil else {
        return None;
    };
    if !boleh_pindah_sync(*kelas) || k.rantai.rute.len() < 2 || sisa_kurang(tenggat) {
        return None;
    }
    let op = &*k.operasi;
    let rid = k.request_id.to_string();
    let HasilPilihSync::Dapat { rute: b, .. } = pilih_akun_sync(
        op,
        k.klien,
        &k.rantai,
        k.request_id,
        Utc::now(),
        Some(k.akun_lama),
        2,
        false,
    )
    .await
    else {
        return None;
    };
    let id_b = b.upstream_pool_id.to_string();
    let kode_baru = Uuid::now_v7();
    let siap = match k
        .pemanggil
        .siapkan(PanggilanProvider {
            request_id: k.request_id,
            kode_transaksi: kode_baru,
            provider_id: k.rantai.provider_id,
            upstream_pool_id: b.upstream_pool_id,
            endpoint_id: k.rantai.endpoint_id,
            provider_config_version: k.rantai.provider_config_version,
            endpoint_config_version: k.rantai.endpoint_config_version,
            full_payload: k.rantai.log_mode == "full_payload",
            input: k.input.clone(),
        })
        .await
    {
        Ok(s) => s,
        Err(_) => {
            let _ = op.kuota.lepas(id_b, rid, 2).await;
            return None;
        }
    };
    // Token, pencarian akun, dan render memakan waktu: jangan menulis log 2 untuk panggilan yang sudah tidak punya sisa tenggat.
    if sisa_kurang(tenggat) {
        let _ = op.kuota.lepas(id_b, rid, 2).await;
        return None;
    }
    let requested_at_baru = Utc::now();
    let ditulis = op
        .permintaan
        .lanjut_sync(
            k.klien,
            k.rantai.clone(),
            LanjutSync {
                request_id: k.request_id,
                kode_lama: lama.kode,
                hasil_lama: lama.hasil.clone(),
                responded_at_lama: lama.responded_at,
                duration_ms_lama: lama.durasi_ms,
                response_payload_lama: lama.response_payload.cloned(),
                kode_baru,
                upstream_pool_id_baru: b.upstream_pool_id,
                requested_at_baru,
                request_payload_baru: siap.request_payload,
                nik: k.nik.clone(),
            },
        )
        .await;
    if !matches!(ditulis, Ok(TulisSync::Ditulis)) {
        // Reconciler menang atau basis data gagal: tidak ada yang ditulis. B tidak dipanggil dan slotnya dikembalikan.
        let _ = op.kuota.lepas(id_b, rid, 2).await;
        return None;
    }
    // Log 1 sudah lengkap: sekarang slot A boleh pergi.
    let _ = op
        .kuota
        .lepas(k.akun_lama.to_string(), k.request_id.to_string(), 1)
        .await;

    // INCR `attempts` B sesudah log 2 ter-commit, sebelum panggilan. Gagal: log 2 dibiarkan untuk reconciler (§5a.4).
    match op
        .kuota
        .tambah(konteks(&b, requested_at_baru), rid.clone(), 2)
        .await
    {
        Ok(t) if t.boleh_memanggil_upstream() => {}
        _ => return Some((lama.hasil.clone(), Err(GalatDownstream::Layanan))),
    }
    let sisa = tenggat.saturating_duration_since(std::time::Instant::now());
    let batas_b = sisa.min(batas_upstream(&b)).max(Duration::from_millis(1));
    let mulai_b = std::time::Instant::now();
    let HasilProvider {
        hasil,
        response_payload,
        retry_after,
    } = (siap.kirim)(batas_b).await;
    let durasi_b = i32::try_from(mulai_b.elapsed().as_millis()).unwrap_or(i32::MAX);
    let kelas_b = match &hasil {
        HasilPanggilan::Gagal { kelas, .. } => Some(*kelas),
        HasilPanggilan::Berhasil { .. } => None,
    };
    upstream_attempt(
        b.upstream_pool_id,
        StatusAkses::dari_str(akhir_sync(&hasil).status_akses),
        kelas_b,
    );
    catat_sehat_sync(
        &*op.kuota,
        &*op.permintaan,
        b.upstream_pool_id,
        member_slot(&rid, 2),
        &hasil,
        retry_after,
    )
    .await;
    let tulis = op
        .permintaan
        .selesai_sync(
            k.klien,
            SelesaiSync {
                request_id: k.request_id,
                kode_transaksi: kode_baru,
                responded_at: Utc::now(),
                duration_ms: durasi_b,
                hasil: hasil.clone(),
                response_payload,
            },
        )
        .await;
    let _ = op.kuota.lepas(id_b, rid, 2).await;
    Some((hasil, tulis))
}

/// `parameter_dispatch.timeout_total_upstream_detik` pool; absen atau tidak
/// positif memakai bawaan `core` (20 s, ADR-0001 bagian 5a.4), sama dengan
/// worker. TTL slot token dan batas panggilan sync membaca satu fungsi ini.
fn timeout_upstream_detik(rute: &PoolRute) -> i64 {
    rute.parameter_dispatch
        .get("timeout_total_upstream_detik")
        .and_then(Value::as_i64)
        .filter(|d| *d > 0)
        .unwrap_or(TIMEOUT_UPSTREAM_BAWAAN_DETIK)
}

/// Timeout total panggilan sync: nilai yang sama dengan TTL slot dan penyapu,
/// supaya reconciler tidak menutup percobaan yang masih berjalan.
fn batas_upstream(rute: &PoolRute) -> Duration {
    Duration::from_secs(timeout_upstream_detik(rute).cast_unsigned())
}
/// `maks_konkurensi` bila `parameter_dispatch` tidak menyebutnya.
const MAKS_KONKURENSI_BAWAAN: i64 = 10;

/// Only the router assembly uses this; kept next to the handlers it wires.
pub fn router(state: Arc<DownstreamState>) -> axum::Router<()> {
    use axum::routing::{get, post};

    axum::Router::new()
        .route(
            "/v1/endpoints/{endpoint_id}/contract",
            get(get_endpoint_contract),
        )
        .route("/v1/endpoints/{endpoint_id}/sync", post(submit_sync))
        .route("/v1/endpoints/{endpoint_id}/async", post(enqueue_async))
        .route("/v1/requests/{queue_id}", get(get_request))
        .route("/v1/requests/{queue_id}/cancel", post(cancel_request))
        .with_state(state)
}

#[cfg(test)]
mod uji_pilih {
    //! Pemilihan akun sync (ADR-0014 D6). Kuota palsu dengan jawaban terskrip per akun; tanpa PostgreSQL atau Redis.

    use std::time::Instant;

    use poolrouter_core::rute::{AcakRuteTetap, StrategiRute};
    use serde_json::json;

    use super::*;
    use crate::downstream::kuota_gerbang::fake::{FakeKuota, SkripAkun, status_token};
    use crate::downstream::permintaan::fake::FakePermintaan;

    const DETIK: i64 = 1_000_000;

    fn rute(id: Uuid, prioritas_rute: i16) -> PoolRute {
        PoolRute {
            upstream_pool_id: id,
            kuota_harian: 1000,
            margin_kuota: 0.01,
            kalender: false,
            periode_mulai: Utc::now(),
            periode_selesai: Utc::now(),
            porsi_sync_maks: 0.2,
            retry_rasio: 0.1,
            retry_min_per_jam: 20,
            parameter_dispatch: json!({}),
            prioritas_rute,
            bobot: 1,
        }
    }

    fn rantai(rute: Vec<PoolRute>) -> RantaiEndpoint {
        RantaiEndpoint {
            endpoint_id: Uuid::now_v7(),
            provider_id: Uuid::now_v7(),
            downstream_pool_id: Uuid::now_v7(),
            prioritas: 1,
            ttl_antrean_detik: 86_400,
            provider_config_version: 1,
            endpoint_config_version: 1,
            log_mode: "metadata_only".to_owned(),
            wajib_log_nik: false,
            field_input: Vec::new(),
            field_metadata: Vec::new(),
            metadata_rahasia: Vec::new(),
            nonaktif: None,
            rute,
            strategi_rute: StrategiRute::Urutan,
            limiter_burst: 20,
            limiter_isi_ulang_mikro: 1_000_000,
        }
    }

    fn operasi(kuota: Arc<FakeKuota>) -> OperasiDownstream {
        OperasiDownstream {
            permintaan: FakePermintaan::baru(),
            kuota,
            pemanggil: None,
            kunci_idempoten: KunciIdempoten::baru(b"kunci-hmac-sintetis"),
            tunggu_token_sync: TUNGGU_TOKEN_SYNC,
            acak: Arc::new(AcakRuteTetap::baru(vec![0.5])),
            kursor: KursorRute::baru(),
        }
    }

    fn klien() -> SesiKlien {
        SesiKlien {
            client_id: Uuid::now_v7(),
            credential_id: Uuid::now_v7(),
        }
    }

    /// Dua akun `a` < `b` menurut id, keduanya prioritas 1 (urutan id).
    fn dua_akun() -> (Uuid, Uuid, RantaiEndpoint) {
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        (a, b, rantai(vec![rute(a, 1), rute(b, 1)]))
    }

    async fn pilih(
        op: &OperasiDownstream,
        rantai: &RantaiEndpoint,
        kecuali: Option<Uuid>,
    ) -> HasilPilihSync {
        pilih_akun_sync(
            op,
            klien(),
            rantai,
            Uuid::now_v7(),
            Utc::now(),
            kecuali,
            1,
            true,
        )
        .await
    }

    fn istirahat(mikro: i64) -> HasilToken {
        HasilToken::AkunIstirahat(status_token(mikro))
    }

    fn rate(mikro: i64) -> HasilToken {
        HasilToken::RateLimit(status_token(mikro))
    }

    fn diberikan() -> HasilToken {
        HasilToken::Diberikan(status_token(0))
    }

    fn id_teks(id: Uuid) -> String {
        id.to_string()
    }

    // ------------------------------------------------------------- jawaban_tanpa_akun

    #[test]
    fn jawaban_tanpa_akun_mengikuti_urutan_tetap_dan_retry_after_terkecil() {
        use KelasTolak::{Kesehatan, Kuota, Laju};
        // Semua kuota: 429 quota_exhausted.
        assert_eq!(
            jawaban_tanpa_akun(&[(Kuota, 30), (Kuota, 10)]),
            HasilPilihSync::Tolak(Jawaban::KuotaHabis { retry_after: 10 })
        );
        // Kuota dan kesehatan: 503, waktu pulih tercepat dari keduanya.
        assert_eq!(
            jawaban_tanpa_akun(&[(Kuota, 30), (Kesehatan, 10)]),
            HasilPilihSync::Layanan503 { retry_after: 10 }
        );
        assert_eq!(
            jawaban_tanpa_akun(&[(Kuota, 5), (Kesehatan, 60)]),
            HasilPilihSync::Layanan503 { retry_after: 5 }
        );
        // Kesehatan saja: 503.
        assert_eq!(
            jawaban_tanpa_akun(&[(Kesehatan, 30), (Kesehatan, 12)]),
            HasilPilihSync::Layanan503 { retry_after: 12 }
        );
        // Laju menang atas kesehatan dan kuota: 429 sync_share_exhausted, tercepat dari semuanya.
        assert_eq!(
            jawaban_tanpa_akun(&[(Laju, 7), (Kesehatan, 3)]),
            HasilPilihSync::Tolak(Jawaban::PorsiSyncHabis { retry_after: 3 })
        );
        assert_eq!(
            jawaban_tanpa_akun(&[(Laju, 9), (Kuota, 4)]),
            HasilPilihSync::Tolak(Jawaban::PorsiSyncHabis { retry_after: 4 })
        );
        // Paling sedikit satu detik.
        assert_eq!(
            jawaban_tanpa_akun(&[(Kesehatan, 0)]),
            HasilPilihSync::Layanan503 { retry_after: 1 }
        );
    }

    // ------------------------------------------------------------- satu rute (R-1)

    #[tokio::test]
    async fn satu_rute_diberikan_memakai_skrip_f0_saja() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let a = Uuid::now_v7();
        let r = rantai(vec![rute(a, 1)]);
        let HasilPilihSync::Dapat { rute, peran } = pilih(&op, &r, None).await else {
            panic!("harus diberikan");
        };
        assert_eq!((rute.upstream_pool_id, peran), (a, PeranRute::Utama));
        assert_eq!(
            kuota.urutan_panggilan(),
            vec![(id_teks(a), "intake"), (id_teks(a), "token")]
        );
        let h = kuota.hitung.lock().unwrap();
        assert_eq!((h.intake_rute, h.token_rute), (0, 0));
    }

    #[tokio::test]
    async fn satu_rute_kuota_habis_di_intake_tidak_meminta_token() {
        let kuota = FakeKuota::baru();
        *kuota.kuota.lock().unwrap() = 0;
        let op = operasi(kuota.clone());
        let r = rantai(vec![rute(Uuid::now_v7(), 1)]);
        assert_eq!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Tolak(Jawaban::KuotaHabis { retry_after: 42 })
        );
        let h = kuota.hitung.lock().unwrap();
        assert_eq!((h.intake, h.token, h.token_rute), (1, 0, 0));
    }

    #[tokio::test]
    async fn satu_rute_kuota_habis_di_token() {
        let kuota = FakeKuota::baru();
        *kuota.token_ditolak.lock().unwrap() = Some(HasilToken::KuotaHabis(status_token(0)));
        let op = operasi(kuota.clone());
        let r = rantai(vec![rute(Uuid::now_v7(), 1)]);
        assert_eq!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Tolak(Jawaban::KuotaHabis { retry_after: 42 })
        );
        let h = kuota.hitung.lock().unwrap();
        assert_eq!((h.intake, h.token), (1, 1));
    }

    #[tokio::test]
    async fn satu_rute_rate_ditunggu_lalu_diberikan() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let a = Uuid::now_v7();
        kuota.atur(
            a,
            SkripAkun {
                token: vec![rate(20_000), diberikan()],
                ..SkripAkun::default()
            },
        );
        let r = rantai(vec![rute(a, 1)]);
        assert!(matches!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Dapat { .. }
        ));
        let h = kuota.hitung.lock().unwrap();
        assert_eq!((h.intake, h.token, h.token_rute), (1, 2, 0));
    }

    // ------------------------------------------------------------- multi rute

    #[tokio::test]
    async fn dua_rute_a_kuota_habis_maka_b_dipanggil_sebagai_limpahan() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                intake: vec![HasilIntake::KuotaHabis {
                    terpakai: 0,
                    antre: 0,
                }],
                ..SkripAkun::default()
            },
        );
        let HasilPilihSync::Dapat { rute, peran } = pilih(&op, &r, None).await else {
            panic!("B harus dipakai");
        };
        assert_eq!((rute.upstream_pool_id, peran), (b, PeranRute::Limpahan));
        assert_eq!(
            kuota.urutan_panggilan(),
            vec![
                (id_teks(a), "intake_rute"),
                (id_teks(b), "intake_rute"),
                (id_teks(b), "token_rute")
            ]
        );
        assert_eq!(kuota.hitung.lock().unwrap().intake, 0, "bukan skrip F0");
    }

    #[tokio::test]
    async fn dua_rute_urutan_mengikuti_prioritas_rute_lalu_id() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        // A punya id lebih kecil tetapi prioritas 2: B ditanya lebih dulu.
        let r = rantai(vec![rute(a, 2), rute(b, 1)]);
        let HasilPilihSync::Dapat { rute, peran } = pilih(&op, &r, None).await else {
            panic!("harus diberikan");
        };
        assert_eq!((rute.upstream_pool_id, peran), (b, PeranRute::Utama));
        assert_eq!(
            kuota.urutan_panggilan().first(),
            Some(&(id_teks(b), "intake_rute"))
        );
    }

    #[tokio::test]
    async fn dua_rute_kecuali_memindahkan_akun_itu_ke_ujung() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        let HasilPilihSync::Dapat { rute, peran } = pilih(&op, &r, Some(a)).await else {
            panic!("harus diberikan");
        };
        assert_eq!((rute.upstream_pool_id, peran), (b, PeranRute::Utama));
    }

    #[tokio::test]
    async fn dua_rute_token_probe_membawa_peran_probe() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, _, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                probe: true,
                ..SkripAkun::default()
            },
        );
        let HasilPilihSync::Dapat { rute, peran } = pilih(&op, &r, None).await else {
            panic!("harus diberikan");
        };
        assert_eq!((rute.upstream_pool_id, peran), (a, PeranRute::Probe));
    }

    /// Keputusan pemilik: semua akun tidak sehat (bukan kuota) menjawab 503 dengan waktu pulih tercepat.
    #[tokio::test]
    async fn dua_rute_istirahat_dan_terbuka_menjawab_503_dengan_pulih_tercepat() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                token: vec![istirahat(30 * DETIK)],
                ..SkripAkun::default()
            },
        );
        kuota.atur(
            b,
            SkripAkun {
                intake: vec![HasilIntake::AkunTerbuka {
                    tunggu_mikro: 10 * DETIK,
                }],
                ..SkripAkun::default()
            },
        );
        assert_eq!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Layanan503 { retry_after: 10 }
        );
    }

    /// ADR-0014 D8 butir 2: hanya penolakan eksplisit provider yang boleh memicu pindah akun sync.
    #[test]
    fn pindah_akun_sync_hanya_untuk_penolakan_eksplisit() {
        for k in [
            ErrorClass::RateLimitProvider,
            ErrorClass::AuthDitolak,
            ErrorClass::KuotaProviderHabis,
        ] {
            assert!(boleh_pindah_sync(k), "{k:?}");
        }
        for k in [
            ErrorClass::Timeout,
            ErrorClass::Koneksi,
            ErrorClass::Tls,
            ErrorClass::ProviderSementara,
            ErrorClass::ResponsTidakValid,
            ErrorClass::Lainnya,
        ] {
            assert!(!boleh_pindah_sync(k), "{k:?}");
        }
    }

    /// ADR-0014 D8 butir 2, "tanpa A": pada `nomor` 2 akun percobaan 1 tidak ditanya lagi sama sekali (bukan hanya diurutkan ke
    /// ujung, seperti pada `nomor` 1); akun lain yang menolak berarti tidak ada token.
    #[tokio::test]
    async fn nomor_dua_tidak_menanyakan_akun_percobaan_satu() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            b,
            SkripAkun {
                token: vec![istirahat(30 * DETIK)],
                ..SkripAkun::default()
            },
        );
        let hasil = pilih_akun_sync(
            &op,
            klien(),
            &r,
            Uuid::now_v7(),
            Utc::now(),
            Some(a),
            2,
            false,
        )
        .await;
        assert!(
            matches!(hasil, HasilPilihSync::Layanan503 { .. }),
            "{hasil:?}"
        );
        let ditanya: Vec<String> = kuota
            .urutan_panggilan()
            .into_iter()
            .map(|(akun, _)| akun)
            .collect();
        assert!(
            !ditanya.is_empty() && ditanya.iter().all(|akun| *akun == id_teks(b)),
            "hanya B: {ditanya:?}"
        );
    }

    /// ADR-0014 D10: `poolrouter_rute_pilih_total` menghitung token yang diberikan di jalur multi rute dengan perannya
    /// (`utama`, `limpahan`); jalur satu rute memakai skrip F0 dan tidak menghitung apa pun.
    #[tokio::test]
    async fn rute_pilih_dihitung_di_jalur_multi_rute_dan_tidak_di_satu_rute() {
        use metrics_exporter_prometheus::PrometheusBuilder;
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _jaga = metrics::set_default_local_recorder(&recorder);

        // Dua rute: A habis kuota, B memberi token, jadi B limpahan; sesudahnya A pulih dan menjadi utama.
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                intake: vec![HasilIntake::KuotaHabis {
                    terpakai: 0,
                    antre: 0,
                }],
                ..SkripAkun::default()
            },
        );
        assert!(matches!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Dapat {
                peran: PeranRute::Limpahan,
                ..
            }
        ));
        kuota.atur(a, SkripAkun::default());
        assert!(matches!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Dapat {
                peran: PeranRute::Utama,
                ..
            }
        ));
        let dp = r.downstream_pool_id;
        let out = handle.render();
        for harap in [
            format!(
                r#"poolrouter_rute_pilih_total{{downstream_pool_id="{dp}",upstream_pool_id="{b}",peran="limpahan"}} 1"#
            ),
            format!(
                r#"poolrouter_rute_pilih_total{{downstream_pool_id="{dp}",upstream_pool_id="{a}",peran="utama"}} 1"#
            ),
        ] {
            assert!(out.contains(&harap), "{harap} tidak ada di:\n{out}");
        }

        // Satu rute: tidak ada seri untuk downstream pool itu.
        let sendiri = rantai(vec![rute(Uuid::now_v7(), 1)]);
        assert!(matches!(
            pilih(&op, &sendiri, None).await,
            HasilPilihSync::Dapat { .. }
        ));
        assert!(
            !handle
                .render()
                .contains(&sendiri.downstream_pool_id.to_string()),
            "satu rute tidak menghitung rute_pilih"
        );
    }

    /// Pencarian akun kedua (`nomor` 2) yang gagal berakhir dengan jawaban percobaan 1, jadi bukan keputusan routing
    /// yang dihitung `poolrouter_sync_tanpa_akun_total`; pencarian pertama tetap dihitung.
    #[tokio::test]
    async fn pencarian_akun_kedua_yang_gagal_tidak_menghitung_sync_tanpa_akun() {
        use metrics_exporter_prometheus::PrometheusBuilder;
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        for akun in [a, b] {
            kuota.atur(
                akun,
                SkripAkun {
                    token: vec![istirahat(30 * DETIK)],
                    ..SkripAkun::default()
                },
            );
        }
        let recorder = PrometheusBuilder::new().build_recorder();
        let handle = recorder.handle();
        let _jaga = metrics::set_default_local_recorder(&recorder);
        let cari = |nomor| {
            pilih_akun_sync(
                &op,
                klien(),
                &r,
                Uuid::now_v7(),
                Utc::now(),
                Some(a),
                nomor,
                false,
            )
        };
        assert!(matches!(cari(2).await, HasilPilihSync::Layanan503 { .. }));
        assert!(
            !handle.render().contains("poolrouter_sync_tanpa_akun_total"),
            "nomor 2 tidak dihitung"
        );
        assert!(matches!(cari(1).await, HasilPilihSync::Layanan503 { .. }));
        assert!(handle.render().contains("poolrouter_sync_tanpa_akun_total"));
    }

    /// Kelas kesehatan final untuk request ini: tidak ditunggu seperti rate, dan tidak pernah menjadi 429.
    #[tokio::test]
    async fn dua_rute_kesehatan_tidak_ditunggu_dan_tidak_menjadi_429() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                token: vec![istirahat(20_000)],
                ..SkripAkun::default()
            },
        );
        kuota.atur(
            b,
            SkripAkun {
                intake: vec![HasilIntake::AkunTerbuka {
                    tunggu_mikro: 20_000,
                }],
                ..SkripAkun::default()
            },
        );
        let mulai = Instant::now();
        assert!(matches!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Layanan503 { .. }
        ));
        assert!(mulai.elapsed() < Duration::from_millis(15), "tidak tidur");
        let h = kuota.hitung.lock().unwrap();
        assert_eq!(h.token_rute, 1, "token A hanya sekali");
    }

    #[tokio::test]
    async fn dua_rute_semua_kuota_habis_menjawab_429_dengan_retry_after_terkecil() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                intake: vec![HasilIntake::AntreanPenuh {
                    terpakai: 0,
                    antre: 0,
                }],
                retry_after_kuota: Some(90),
                ..SkripAkun::default()
            },
        );
        kuota.atur(
            b,
            SkripAkun {
                token: vec![HasilToken::KuotaHabis(status_token(0))],
                retry_after_kuota: Some(30),
                ..SkripAkun::default()
            },
        );
        assert_eq!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Tolak(Jawaban::KuotaHabis { retry_after: 30 })
        );
    }

    #[tokio::test]
    async fn dua_rute_laju_di_a_tidak_ditunggu_bila_b_memberi_token() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                token: vec![HasilToken::KonkurensiPenuh(status_token(0))],
                ..SkripAkun::default()
            },
        );
        let mulai = Instant::now();
        let HasilPilihSync::Dapat { rute, peran } = pilih(&op, &r, None).await else {
            panic!("B harus dipakai");
        };
        assert_eq!((rute.upstream_pool_id, peran), (b, PeranRute::Limpahan));
        assert!(mulai.elapsed() < Duration::from_millis(15), "tidak tidur");
        assert_eq!(kuota.hitung.lock().unwrap().token_rute, 2);
    }

    /// Satu batas tunggu bersama: hanya akun berkelas laju yang ditanya ulang, intake tidak diulang.
    #[tokio::test]
    async fn dua_rute_laju_ditunggu_lalu_diberikan_tanpa_mengulang_intake_atau_akun_final() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                token: vec![rate(20_000), diberikan()],
                ..SkripAkun::default()
            },
        );
        kuota.atur(
            b,
            SkripAkun {
                intake: vec![HasilIntake::KuotaHabis {
                    terpakai: 0,
                    antre: 0,
                }],
                ..SkripAkun::default()
            },
        );
        let HasilPilihSync::Dapat { rute, peran } = pilih(&op, &r, None).await else {
            panic!("A harus dipakai di putaran kedua");
        };
        assert_eq!((rute.upstream_pool_id, peran), (a, PeranRute::Utama));
        let urutan = kuota.urutan_panggilan();
        let hitung = |pool: Uuid, jenis: &str| {
            urutan
                .iter()
                .filter(|(p, j)| *p == id_teks(pool) && *j == jenis)
                .count()
        };
        assert_eq!(hitung(a, "intake_rute"), 1, "intake A sekali");
        assert_eq!(
            hitung(b, "intake_rute"),
            1,
            "intake B sekali, hasilnya diingat"
        );
        assert_eq!(hitung(a, "token_rute"), 2);
        assert_eq!(hitung(b, "token_rute"), 0);
    }

    #[tokio::test]
    async fn dua_rute_laju_di_luar_batas_tunggu_menjawab_429_porsi() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                token: vec![rate(9 * DETIK)],
                ..SkripAkun::default()
            },
        );
        kuota.atur(
            b,
            SkripAkun {
                token: vec![HasilToken::PorsiSyncHabis(status_token(5 * DETIK))],
                ..SkripAkun::default()
            },
        );
        assert_eq!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Tolak(Jawaban::PorsiSyncHabis { retry_after: 5 })
        );
    }

    #[tokio::test]
    async fn dua_rute_slot_ganda_dan_redis_mati_menjawab_503_lima_detik() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, _, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                token: vec![HasilToken::SlotGanda(status_token(0))],
                ..SkripAkun::default()
            },
        );
        assert_eq!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Layanan503 { retry_after: 5 }
        );
        assert_eq!(
            kuota.hitung.lock().unwrap().token_rute,
            1,
            "B tidak ditanya"
        );

        *kuota.mati.lock().unwrap() = true;
        assert_eq!(
            pilih(&op, &r, None).await,
            HasilPilihSync::Layanan503 { retry_after: 5 }
        );
    }

    // ------------------------------------------------------------- booking async

    async fn booking(op: &OperasiDownstream, rantai: &RantaiEndpoint) -> Result<Uuid, Option<u64>> {
        pilih_booking_async(op, klien(), rantai, Utc::now()).await
    }

    fn terbuka(detik: i64) -> HasilIntake {
        HasilIntake::AkunTerbuka {
            tunggu_mikro: detik * DETIK,
        }
    }

    fn penuh() -> HasilIntake {
        HasilIntake::AntreanPenuh {
            terpakai: 0,
            antre: 0,
        }
    }

    fn lolos() -> HasilIntake {
        HasilIntake::Lolos {
            terpakai: 0,
            antre: 0,
        }
    }

    /// Jawaban intake berurutan: skrip F0 dan `_rute` memakai daftar yang sama, jadi putaran kedua membaca elemen kedua.
    fn skrip_berurutan(h: Vec<HasilIntake>) -> SkripAkun {
        SkripAkun {
            intake: h,
            ..SkripAkun::default()
        }
    }

    fn skrip_intake(h: HasilIntake) -> SkripAkun {
        SkripAkun {
            intake: vec![h],
            ..SkripAkun::default()
        }
    }

    #[tokio::test]
    async fn booking_satu_rute_memakai_intake_f0_sekali() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let a = Uuid::now_v7();
        assert_eq!(booking(&op, &rantai(vec![rute(a, 1)])).await, Ok(a));
        assert_eq!(kuota.urutan_panggilan(), vec![(id_teks(a), "intake")]);
    }

    #[tokio::test]
    async fn booking_dua_rute_berhenti_di_akun_pertama_yang_lolos() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(a, skrip_intake(penuh()));
        assert_eq!(booking(&op, &r).await, Ok(b));
        assert_eq!(
            kuota.urutan_panggilan(),
            vec![(id_teks(a), "intake_rute"), (id_teks(b), "intake_rute")],
            "satu intake per akun, tidak ada skrip F0, akun sesudah yang lolos tidak disentuh"
        );
        // Akun pertama yang lolos menang: yang berikutnya tidak ditanya sama sekali.
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        assert_eq!(booking(&op, &r).await, Ok(a));
        assert_eq!(kuota.urutan_panggilan(), vec![(id_teks(a), "intake_rute")]);
    }

    #[tokio::test]
    async fn booking_akun_terbuka_dilewati_demi_akun_yang_punya_kuota() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(a, skrip_intake(terbuka(30)));
        assert_eq!(booking(&op, &r).await, Ok(b));
        assert_eq!(
            kuota.hitung.lock().unwrap().intake,
            0,
            "tanpa putaran kedua"
        );
    }

    /// Async tidak menolak karena kesehatan: semua terbuka, putaran kedua memakai F0 dan akun pertama menang.
    #[tokio::test]
    async fn booking_semua_terbuka_putaran_kedua_memakai_skrip_f0() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(a, skrip_berurutan(vec![terbuka(30), lolos()]));
        kuota.atur(b, skrip_berurutan(vec![terbuka(10), lolos()]));
        assert_eq!(booking(&op, &r).await, Ok(a));
        assert_eq!(
            kuota.urutan_panggilan(),
            vec![
                (id_teks(a), "intake_rute"),
                (id_teks(b), "intake_rute"),
                (id_teks(a), "intake")
            ]
        );
    }

    /// Putaran kedua hanya untuk akun yang terbuka: akun yang sudah menolak karena kuota tidak ditanya lagi.
    #[tokio::test]
    async fn booking_putaran_kedua_hanya_pada_akun_terbuka() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(a, skrip_berurutan(vec![terbuka(30), lolos()]));
        kuota.atur(b, skrip_intake(penuh()));
        assert_eq!(booking(&op, &r).await, Ok(a));
        let urutan = kuota.urutan_panggilan();
        assert_eq!(urutan.last(), Some(&(id_teks(a), "intake")));
        assert!(
            urutan
                .iter()
                .all(|(p, j)| *j != "intake" || *p == id_teks(a)),
            "{urutan:?}"
        );
    }

    #[tokio::test]
    async fn booking_semua_menolak_karena_kuota_429_dengan_retry_after_terkecil() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                intake: vec![penuh()],
                retry_after_kuota: Some(90),
                ..SkripAkun::default()
            },
        );
        kuota.atur(
            b,
            SkripAkun {
                intake: vec![HasilIntake::KuotaHabis {
                    terpakai: 0,
                    antre: 0,
                }],
                retry_after_kuota: Some(30),
                ..SkripAkun::default()
            },
        );
        assert_eq!(booking(&op, &r).await, Err(Some(30)));
    }

    /// Terbuka di putaran pertama, tetapi putaran kedua menemukan kuotanya habis: tetap 429, bukan 503.
    #[tokio::test]
    async fn booking_terbuka_lalu_kuota_habis_di_putaran_kedua_429_terkecil() {
        let kuota = FakeKuota::baru();
        let op = operasi(kuota.clone());
        let (a, b, r) = dua_akun();
        kuota.atur(
            a,
            SkripAkun {
                intake: vec![terbuka(30), penuh()],
                retry_after_kuota: Some(50),
                ..SkripAkun::default()
            },
        );
        kuota.atur(
            b,
            SkripAkun {
                intake: vec![penuh()],
                retry_after_kuota: Some(20),
                ..SkripAkun::default()
            },
        );
        assert_eq!(booking(&op, &r).await, Err(Some(20)));
    }

    #[tokio::test]
    async fn booking_redis_mati_adalah_galat_tanpa_retry_after() {
        let kuota = FakeKuota::baru();
        *kuota.mati.lock().unwrap() = true;
        let op = operasi(kuota);
        let (_, _, r) = dua_akun();
        assert_eq!(booking(&op, &r).await, Err(None));
    }
}
