//! Downstream API (consumed by ORG applications outside this repo). After
//! SHAA-175 closes, breaking changes need a new API version.
//!
//! Handlers are 501 stubs until SHAA-19x implements them; annotations are the
//! reviewed contract and must not change when stub bodies are replaced.

use axum::{Json, http::StatusCode};
use serde::{Deserialize, Serialize};
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::enums::{ApiStatus, CancelReason, FailureReason};
use super::problem::Problem;

// ---------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------

/// Body `application/x-www-form-urlencoded`. Kredensial boleh dikirim lewat
/// HTTP Basic; tidak ada nilainya yang dikembalikan pada respons.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct TokenRequest {
    /// Nilai tetap `client_credentials`.
    #[schema(example = "client_credentials")]
    pub grant_type: String,
    /// UUID of the client. Alternative to HTTP Basic; the secret must not
    /// appear in URLs. A value that is not a UUID is answered 401, like any
    /// other wrong credential.
    // Kept as a string in the Rust type so the handler, not the extractor,
    // decides the answer (401, not 400/422) (SHAA-198 U-12).
    #[serde(default)]
    #[schema(format = Uuid, example = "0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e0f")]
    pub client_id: Option<String>,
    /// Secret of the client. Alternative to HTTP Basic; never place it in a URL.
    #[serde(default)]
    #[schema(example = "<client-secret>")]
    pub client_secret: Option<String>,
}

/// Token Bearer. Tidak ada `refresh_token`; klien memanggil `issueToken` lagi
/// setelah kedaluwarsa. Respons membawa `Cache-Control: no-store`.
#[derive(Clone, Serialize, ToSchema)]
pub struct TokenResponse {
    /// JWT mentah tanpa prefiks `Bearer`. Kirim sebagai
    /// `Authorization: <token_type> <access_token>`.
    pub access_token: String,
    /// Selalu `Bearer`; prefiks ini ada di sini, tidak pernah di `access_token`.
    pub token_type: TokenType,
    /// Masa berlaku dalam detik; selalu 900.
    #[schema(example = 900)]
    pub expires_in: i64,
}

// The client secret goes in and the bearer token comes out: neither may reach a log line through `{:?}`.
debug_tersamar!(TokenRequest, TokenResponse);

/// Nilai `token_type` tertutup; satu-satunya anggota adalah `Bearer`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub enum TokenType {
    #[default]
    #[serde(rename = "Bearer")]
    Bearer,
}

/// Satu field input pada kontrak endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct InputField {
    pub name: String,
    /// Tipe logis field, misalnya `string` atau `number`.
    #[serde(rename = "type")]
    pub field_type: String,
    pub required: bool,
}

/// Satu field metadata pada kontrak endpoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct MetadataField {
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    pub required: bool,
    /// Daftar nilai tertutup bila field dibatasi.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_values: Option<Vec<String>>,
    pub description: String,
    /// Versi kontrak field metadata ini.
    #[schema(example = 1)]
    pub version: i64,
}

/// Respons `getEndpointContract`. Path yang menentukan sinkron atau asinkron, jadi
/// tidak ada field mode yang dikirim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct EndpointContract {
    pub endpoint_id: Uuid,
    pub input_fields: Vec<InputField>,
    pub metadata_fields: Vec<MetadataField>,
    #[schema(example = 1)]
    pub endpoint_config_version: i64,
}

/// Envelope untuk kedua jalur pengiriman; `additionalProperties: false` di
/// tingkat envelope. Kunci `metadata` yang tidak dikenal ditolak 422.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SubmitRequest {
    /// Field input milik provider; field yang tidak dikenal (termasuk `TRESHOLD`,
    /// `USER_ID`, `PASSWORD`, `IP_USER`, `transactionId`) ditolak 422 tanpa
    /// mengembalikan nilainya.
    #[schema(value_type = Object)]
    pub input: serde_json::Value,
    /// Metadata sesuai kontrak endpoint; kunci yang tidak dikenal ditolak 422.
    #[schema(value_type = Object)]
    pub metadata: serde_json::Value,
}

/// Respons mentah dari provider dalam mode passthrough (dipakai oleh polling
/// dan webhook `RequestStatus`).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProviderResponse {
    /// Status HTTP yang dikembalikan provider (mis. 200, 400, 502).
    pub http_status: u16,
    /// `Content-Type` provider yang sudah disanitasi, bila ada.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Body respons provider (JSON terurai bila valid JSON, atau string UTF-8),
    /// dengan secret upstream disamarkan.
    pub body: serde_json::Value,
}

/// 202: permintaan asinkron baru. 200 dengan bentuk yang sama: pengulangan
/// permintaan dengan `Idempotency-Key` dan sidik yang identik, tanpa permintaan
/// baru.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EnqueueResponse {
    pub queue_id: Uuid,
    /// `queued` pada 202; status terkini pada 200 hasil pengulangan.
    pub status: ApiStatus,
}

/// Respons polling dan body webhook. Status tidak pernah mundur;
/// `provider_response` tersedia untuk `done` dan `failed` bila percobaan
/// terakhir menerima respons HTTP dari provider (hilang setelah masa retensi
/// payload berakhir);
/// `failure_reason` hanya saat `failed`, `cancel_reason` hanya saat `cancelled`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct RequestStatus {
    pub queue_id: Uuid,
    pub status: ApiStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_response: Option<ProviderResponse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<FailureReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancel_reason: Option<CancelReason>,
}

// ---------------------------------------------------------------------------
// Handlers (501 stubs)
// ---------------------------------------------------------------------------

fn stub() -> (StatusCode, Json<Problem>) {
    (StatusCode::NOT_IMPLEMENTED, Json(Problem::stub()))
}

/// Menerbitkan access token downstream. Kredensial boleh lewat HTTP Basic atau
/// body; body 4xx adalah problem+json dengan field `error` menurut RFC 6749,
/// kecuali 429.
#[utoipa::path(
    post,
    path = "/v1/oauth/token",
    operation_id = "issueToken",
    tag = "downstream",
    request_body(content = TokenRequest, content_type = "application/x-www-form-urlencoded", description = "grant_type=client_credentials; kredensial juga boleh lewat HTTP Basic", example = json!({"grant_type": "client_credentials", "client_id": "0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e0f", "client_secret": "<secret>"})),
    responses(
        (status = 200, description = "Token baru; tanpa refresh_token", body = TokenResponse, headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("token" = (summary = "Token bearer 900 detik", value = json!({"access_token": "eyJhbGciOiJFUzI1NiJ9.eyJzdWIiOiJjbGllbnQifQ.c2lnbmF0dXJl", "token_type": "Bearer", "expires_in": 900}))))
        ),
        (status = 400, description = "JSON tidak valid, grant tidak didukung, atau kredensial tidak lengkap", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("validation_error" = (summary = "grant tidak didukung", value = json!({"status": 400, "title": "Bad Request", "code": "validation_error", "detail": "The request failed validation.", "error": "unsupported_grant_type"}))))
        ),
        (status = 401, description = "Kredensial salah; penyebab tidak dibedakan", body = Problem, content_type = "application/problem+json", headers(
            ("WWW-Authenticate" = String, description = "Basic untuk endpoint token"),
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("unauthenticated" = (summary = "client_id/client_secret salah", value = json!({"status": 401, "title": "Unauthorized", "code": "unauthenticated", "detail": "Authentication failed or was not provided.", "error": "invalid_client"}))))
        ),
        (status = 429, description = "Limiter GCRA per client_id (60/menit, burst 10) atau per IP (120/menit) habis", body = Problem, content_type = "application/problem+json", headers(
            ("Retry-After" = i64, description = "Detik bulat (minimal 1) hingga token throttle berikutnya tersedia"),
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("token_rate_limited" = (summary = "Limiter token habis; tanpa field error", value = json!({"status": 429, "title": "Too Many Requests", "code": "token_rate_limited", "detail": "Too many token requests; retry after the interval in the Retry-After header."}))))
        )
    ),
    security(())
)]
async fn issue_token(axum::Json(_body): axum::Json<TokenRequest>) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Kontrak satu endpoint: field input, field metadata, dan pola pemanggilan yang
/// diizinkan.
#[utoipa::path(
    get,
    path = "/v1/endpoints/{endpoint_id}/contract",
    operation_id = "getEndpointContract",
    tag = "downstream",
    params(("endpoint_id" = Uuid, Path, description = "Endpoint yang ditugaskan kepada client pemanggil")),
    responses(
        (status = 200, description = "Kontrak endpoint aktif", body = EndpointContract, headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            example = json!({"endpoint_id": "0193b8a2-7c4e-7d10-8a3f-5e6b7c8d9e10", "input_fields": [{"name": "NIK", "type": "string", "required": true}, {"name": "NAMA_LGKP", "type": "string", "required": true}], "metadata_fields": [{"name": "status_penerima_manfaat", "type": "enum", "required": true, "allowed_values": ["sesuai", "tidak_sesuai"], "description": "Status penerima manfaat", "version": 1}], "endpoint_config_version": 1})
        ),
        (status = 401, response = Problem401),
        (status = 404, description = "Endpoint tidak dikenal atau bukan milik client (tidak dibedakan)", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("not_found" = (summary = "Bukan milik client atau tidak ada", value = json!({"status": 404, "title": "Not Found", "code": "not_found", "detail": "The resource was not found."}))))
        ),
        (status = 503, response = Problem503ServiceUnavailable)
    ),
    security(("oauth2" = []), ("apiKey" = []))
)]
async fn get_endpoint_contract(
    axum::extract::Path(_endpoint_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Pengiriman sinkron: respons HTTP provider (status HTTP, `Content-Type`, dan
/// body dengan secret disamarkan) diteruskan apa adanya dengan header
/// `X-PoolRouter-Request-Id` dan `X-PoolRouter-Source: provider`. Penolakan
/// gerbang atau kegagalan transport tanpa respons HTTP menjawab
/// `application/problem+json` dengan `X-PoolRouter-Source: gateway`.
/// `Idempotency-Key` tidak boleh dikirim; bila ada, jawabannya 400
/// `idempotency_key_unsupported`.
#[utoipa::path(
    post,
    path = "/v1/endpoints/{endpoint_id}/sync",
    operation_id = "submitSync",
    tag = "downstream",
    params(("endpoint_id" = Uuid, Path, description = "Endpoint sinkron; mode ditentukan oleh path")),
    request_body(content = SubmitRequest, content_type = "application/json", description = "Amplop input + metadata dengan additionalProperties false", example = json!({"input": {"NIK": "0000000000000001", "NAMA_LGKP": "Budi Santoso"}, "metadata": {"status_penerima_manfaat": "sesuai"}})),
    responses(
        (status = 200, description = "Respons passthrough langsung dari provider (status HTTP, Content-Type, dan body mentah diteruskan apa adanya; mencakup juga 2xx atau non-2xx bila provider menjawab HTTP)", body = serde_json::Value, headers(
            ("X-PoolRouter-Request-Id" = String, description = "UUID request PoolRouter"),
            ("X-PoolRouter-Source" = String, description = "`provider` bila diteruskan dari upstream, `gateway` bila ditolak gerbang atau gagal transport"),
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        )),
        (status = 400, description = "JSON tidak valid/kunci ganda (validation_error) atau Idempotency-Key pada sync (idempotency_key_unsupported)", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("idempotency_key_unsupported" = (summary = "Header Idempotency-Key dikirim ke path sync", value = json!({"status": 400, "title": "Bad Request", "code": "idempotency_key_unsupported", "detail": "The Idempotency-Key header is not supported on the sync path."}))), ("validation_error" = (summary = "Body bukan JSON yang sah", value = json!({"status": 400, "title": "Bad Request", "code": "validation_error", "detail": "The request failed validation."}))))
        ),
        (status = 401, response = Problem401),
        (status = 403, description = "Endpoint nonaktif (penugasan menentukan akses)", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("object_inactive" = (summary = "Endpoint dinonaktifkan", value = json!({"status": 403, "title": "Forbidden", "code": "object_inactive", "detail": "The requested object is inactive.", "object_kind": "endpoint"}))))
        ),
        (status = 404, response = Problem404),
        (status = 422, description = "Field input/metadata tidak sesuai aturan; nilai yang ditolak tidak dikembalikan", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("validation_error" = (summary = "Field input tak dikenal (termasuk TRESHOLD, USER_ID, PASSWORD, IP_USER, transactionId)", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "validation_error", "detail": "The request has 2 validation errors.", "errors": [{"loc": ["input", "TRESHOLD"], "type": "extra_forbidden", "msg": "TRESHOLD is not an input element of this endpoint"}, {"loc": ["input", "NAMA_LGKAP"], "type": "extra_forbidden", "msg": "NAMA_LGKAP is not an input element of this endpoint"}]}))), ("invalid_metadata" = (summary = "Kunci metadata tidak ada di kontrak endpoint", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "invalid_metadata", "detail": "The request has 1 validation error.", "errors": [{"loc": ["metadata", "status_penerima_manfaat"], "type": "extra_forbidden", "msg": "status_penerima_manfaat is not a metadata field of this endpoint"}]}))), ("rule_violation" = (summary = "Nilai melanggar aturan elemen input; tiap item memuat message tanpa nilai yang dikirim", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "validation_error", "detail": "The request has 5 validation errors.", "errors": [{"loc": ["input", "NIK"], "type": "string_pattern_mismatch", "msg": "NIK does not match the required format"}, {"loc": ["input", "JENIS_KLMIN"], "type": "enum", "msg": "JENIS_KLMIN must be one of: LAKI-LAKI, PEREMPUAN", "ctx": {"expected": ["LAKI-LAKI", "PEREMPUAN"]}}, {"loc": ["input", "NAMA_LGKP"], "type": "string_too_short", "msg": "NAMA_LGKP must be at least 3 characters", "ctx": {"min_length": 3}}, {"loc": ["input", "TGL_LHR"], "type": "date_format", "msg": "TGL_LHR must be a date in format dd/MM/yyyy", "ctx": {"format": "dd/MM/yyyy"}}, {"loc": ["input", "JUMLAH"], "type": "missing", "msg": "JUMLAH is required"}]}))))
        ),
        (status = 429, description = "Kuota periode habis, porsi sync/jam berjalan penuh, atau limiter penolakan aktif; semua dengan Retry-After", body = Problem, content_type = "application/problem+json", headers(
            ("Retry-After" = i64, description = "Detik bulat (minimal 1) hingga percobaan berikutnya. `quota_exhausted` mengikuti jendela kuota: sisa waktu sampai ember tertua keluar dari jendela (`bergulir_24j`) atau sampai `reset_kuota` berikutnya (`kalender`); `sync_share_exhausted` dan `too_many_rejections` mengikuti token limiter berikutnya"),
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("quota_exhausted" = (summary = "Kuota periode upstream pool habis", value = json!({"status": 429, "title": "Too Many Requests", "code": "quota_exhausted", "detail": "The period quota is exhausted; retry after the interval in the Retry-After header."}))), ("sync_share_exhausted" = (summary = "Porsi sync atau rate limit jam berjalan penuh (satu kode)", value = json!({"status": 429, "title": "Too Many Requests", "code": "sync_share_exhausted", "detail": "The sync share is exhausted; retry after the interval in the Retry-After header."}))), ("too_many_rejections" = (summary = "Limiter penolakan client aktif; body hanya empat field", value = json!({"status": 429, "title": "Too Many Requests", "code": "too_many_rejections", "detail": "Too many rejected requests; retry after the interval in the Retry-After header."}))))
        ),
        (status = 502, description = "retries_exhausted atau provider_error, dengan request_id, tanpa Retry-After", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("retries_exhausted" = (summary = "Jendela retry habis (saat ini hanya ada satu percobaan efektif)", value = json!({"status": 502, "title": "Bad Gateway", "code": "retries_exhausted", "detail": "The provider call failed and the retry window is exhausted.", "request_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f"}))), ("provider_error" = (summary = "Kelas kegagalan tidak diulang (auth/kuota provider/kode tak dipetakan/respons invalid/TLS)", value = json!({"status": 502, "title": "Bad Gateway", "code": "provider_error", "detail": "The provider call failed and will not be retried.", "request_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f"}))))
        ),
        (status = 503, description = "Pool/provider nonaktif (object_inactive, tanpa Retry-After), Redis fail-closed (service_unavailable, Retry-After: 5), atau semua akun downstream pool tidak sehat (service_unavailable, Retry-After waktu pulih tercepat)", body = Problem, content_type = "application/problem+json", headers(
            ("Retry-After" = i64, description = "Hanya ada pada service_unavailable: 5 detik untuk Redis fail-closed; waktu pulih tercepat (detik bulat, minimal 1) bila semua akun downstream pool sedang istirahat atau terbuka; tidak ada pada object_inactive"),
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("object_inactive" = (summary = "Upstream pool atau provider dinonaktifkan", value = json!({"status": 503, "title": "Service Unavailable", "code": "object_inactive", "detail": "The requested object is inactive.", "object_kind": "provider"}))), ("service_unavailable" = (summary = "Redis tidak siap (fail-closed)", value = json!({"status": 503, "title": "Service Unavailable", "code": "service_unavailable", "detail": "The service is temporarily unavailable; retry after the interval in the Retry-After header."}))))
        ),
        (status = 504, description = "Panggilan sync tidak selesai dalam batas waktu", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("sync_timeout" = (summary = "Waktu tunggu provider habis", value = json!({"status": 504, "title": "Gateway Timeout", "code": "sync_timeout", "detail": "The provider did not answer within the time limit.", "request_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f"}))))
        )
    ),
    security(("oauth2" = []), ("apiKey" = []))
)]
async fn submit_sync(
    axum::extract::Path(_endpoint_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<SubmitRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Pengiriman asinkron: permintaan masuk antrean dan statusnya diperiksa lewat
/// polling atau webhook. Header `Idempotency-Key` opsional: kunci dan sidik yang
/// sama diulang menghasilkan 200 berisi status terkini; kunci sama dengan sidik
/// berbeda menghasilkan 422 `idempotency_key_conflict`.
#[utoipa::path(
    post,
    path = "/v1/endpoints/{endpoint_id}/async",
    operation_id = "enqueueAsync",
    tag = "downstream",
    params(("endpoint_id" = Uuid, Path, description = "Endpoint asinkron; path menentukan mode"), ("Idempotency-Key" = Option<String>, Header, description = "Opsional; 1 sampai 128 karakter ASCII yang tampak, tanpa spasi (0x21 sampai 0x7E). Kunci sama dengan sidik sama menghasilkan 200 replay; kunci sama dengan sidik beda menghasilkan 422")),
    request_body(content = SubmitRequest, content_type = "application/json", description = "Amplop input + metadata dengan additionalProperties false", example = json!({"input": {"NIK": "0000000000000001", "NAMA_LGKP": "Budi Santoso"}, "metadata": {"status_penerima_manfaat": "sesuai"}})),
    responses(
        (status = 202, description = "Request baru masuk antrean", body = EnqueueResponse, headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("queued" = (summary = "Request baru", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "queued"}))))
        ),
        (status = 200, description = "Replay kunci idempoten yang sudah ada; tidak ada request baru", body = EnqueueResponse, headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("replay" = (summary = "Kunci dan sidik sama", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "done"}))))
        ),
        (status = 400, response = Problem400),
        (status = 401, response = Problem401),
        (status = 403, response = Problem403ObjectInactive),
        (status = 404, response = Problem404),
        (status = 422, description = "Field tak dikenal, metadata tidak valid, atau kunci idempoten dengan sidik berbeda", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("validation_error" = (summary = "Field input tak dikenal", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "validation_error", "detail": "The request has 2 validation errors.", "errors": [{"loc": ["input", "TRESHOLD"], "type": "extra_forbidden", "msg": "TRESHOLD is not an input element of this endpoint"}, {"loc": ["input", "NAMA_LGKAP"], "type": "extra_forbidden", "msg": "NAMA_LGKAP is not an input element of this endpoint"}]}))), ("invalid_metadata" = (summary = "Kunci metadata tidak ada di kontrak endpoint", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "invalid_metadata", "detail": "The request has 1 validation error.", "errors": [{"loc": ["metadata", "status_penerima_manfaat"], "type": "extra_forbidden", "msg": "status_penerima_manfaat is not a metadata field of this endpoint"}]}))), ("rule_violation" = (summary = "Nilai melanggar aturan elemen input; tiap item memuat message tanpa nilai yang dikirim", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "validation_error", "detail": "The request has 5 validation errors.", "errors": [{"loc": ["input", "NIK"], "type": "string_pattern_mismatch", "msg": "NIK does not match the required format"}, {"loc": ["input", "JENIS_KLMIN"], "type": "enum", "msg": "JENIS_KLMIN must be one of: LAKI-LAKI, PEREMPUAN", "ctx": {"expected": ["LAKI-LAKI", "PEREMPUAN"]}}, {"loc": ["input", "NAMA_LGKP"], "type": "string_too_short", "msg": "NAMA_LGKP must be at least 3 characters", "ctx": {"min_length": 3}}, {"loc": ["input", "TGL_LHR"], "type": "date_format", "msg": "TGL_LHR must be a date in format dd/MM/yyyy", "ctx": {"format": "dd/MM/yyyy"}}, {"loc": ["input", "JUMLAH"], "type": "missing", "msg": "JUMLAH is required"}]}))), ("idempotency_key_conflict" = (summary = "Kunci sama, isi berbeda", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "idempotency_key_conflict", "detail": "The Idempotency-Key was already used with a different request."}))))
        ),
        (status = 429, description = "Kuota periode habis atau limiter penolakan aktif; dengan Retry-After", body = Problem, content_type = "application/problem+json", headers(
            ("Retry-After" = i64, description = "Detik bulat (minimal 1) hingga percobaan berikutnya. `quota_exhausted` mengikuti jendela kuota: sisa waktu sampai ember tertua keluar dari jendela (`bergulir_24j`) atau sampai `reset_kuota` berikutnya (`kalender`); `sync_share_exhausted` dan `too_many_rejections` mengikuti token limiter berikutnya"),
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("quota_exhausted" = (summary = "Kuota periode upstream pool habis", value = json!({"status": 429, "title": "Too Many Requests", "code": "quota_exhausted", "detail": "The period quota is exhausted; retry after the interval in the Retry-After header."}))), ("too_many_rejections" = (summary = "Limiter penolakan client aktif; body hanya empat field", value = json!({"status": 429, "title": "Too Many Requests", "code": "too_many_rejections", "detail": "Too many rejected requests; retry after the interval in the Retry-After header."}))))
        ),
        (status = 503, description = "Pool/provider nonaktif (object_inactive, tanpa Retry-After) atau Redis fail-closed (service_unavailable, Retry-After: 5)", body = Problem, content_type = "application/problem+json", headers(
            ("Retry-After" = i64, description = "Hanya ada pada service_unavailable, selalu 5 detik; tidak ada pada object_inactive"),
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("object_inactive" = (summary = "Upstream pool atau provider dinonaktifkan", value = json!({"status": 503, "title": "Service Unavailable", "code": "object_inactive", "detail": "The requested object is inactive.", "object_kind": "provider"}))), ("service_unavailable" = (summary = "Redis tidak siap (fail-closed)", value = json!({"status": 503, "title": "Service Unavailable", "code": "service_unavailable", "detail": "The service is temporarily unavailable; retry after the interval in the Retry-After header."}))))
        )
    ),
    security(("oauth2" = []), ("apiKey" = []))
)]
async fn enqueue_async(
    axum::extract::Path(_endpoint_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<SubmitRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Memeriksa status sebuah permintaan. Tidak memotong kuota; hasil `done` tetap
/// bisa dibaca sedikitnya selama TTL pool downstream sejak `completed_at`.
#[utoipa::path(
    get,
    path = "/v1/requests/{queue_id}",
    operation_id = "getRequest",
    tag = "downstream",
    params(("queue_id" = Uuid, Path, description = "queue_id dari enqueueAsync")),
    responses(
        (status = 200, description = "Status terkini; tidak pernah mundur", body = RequestStatus, headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(
                ("queued" = (summary = "Masih menunggu di antrean", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "queued"}))),
                ("processing" = (summary = "Sedang dikirim ke provider", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "processing"}))),
                ("done" = (summary = "Request selesai; memuat provider_response", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "done", "provider_response": {"http_status": 200, "content_type": "application/json", "body": {"content": [{"NAMA_LGKP": "Sesuai"}]}}}))),
                ("failed" = (summary = "Gagal setelah provider menjawab; memuat failure_reason dan opsional provider_response", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "failed", "failure_reason": "provider_error", "provider_response": {"http_status": 400, "content_type": "application/json", "body": {"error": "invalid_request"}}}))),
                ("cancelled" = (summary = "Dibatalkan client; memuat cancel_reason", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "cancelled", "cancel_reason": "cancelled_by_client"}))),
                ("expired" = (summary = "Kedaluwarsa sebelum diproses", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "expired"})))
            )
        ),
        (status = 401, response = Problem401),
        (status = 404, response = Problem404),
        (status = 503, response = Problem503ServiceUnavailable)
    ),
    security(("oauth2" = []), ("apiKey" = []))
)]
async fn get_request(
    axum::extract::Path(_queue_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Membatalkan permintaan yang masih `queued`. Permintaan berstatus `processing`
/// atau status akhir dijawab 409 `cannot_cancel` dengan status terkini di
/// body.
#[utoipa::path(
    post,
    path = "/v1/requests/{queue_id}/cancel",
    operation_id = "cancelRequest",
    tag = "downstream",
    params(("queue_id" = Uuid, Path, description = "queue_id dari enqueueAsync")),
    responses(
        (status = 200, description = "Request dibatalkan", body = RequestStatus, headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("cancelled" = (summary = "Dibatalkan sebelum diproses", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "cancelled", "cancel_reason": "cancelled_by_client"}))))
        ),
        (status = 401, response = Problem401),
        (status = 404, response = Problem404),
        (status = 409, description = "Request sedang `processing` atau sudah terminal (`done`/`failed`/`expired`/`cancelled`); body memuat status API saat ini", body = Problem, content_type = "application/problem+json", headers(
            ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
        ),
            examples(("cannot_cancel" = (summary = "Status processing atau sudah done/failed/expired/cancelled", value = json!({"status": 409, "title": "Conflict", "code": "cannot_cancel", "detail": "The request can no longer be cancelled.", "current_status": "done"}))))
        ),
        (status = 503, response = Problem503ServiceUnavailable)
    ),
    security(("oauth2" = []), ("apiKey" = []))
)]
async fn cancel_request(
    axum::extract::Path(_queue_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Handler tujuan webhook yang didaftarkan klien.
/// Body memakai bentuk yang sama dengan `RequestStatus`, jadi `status`,
/// `provider_response`, `failure_reason`, dan `cancel_reason` dibaca dengan cara
/// yang sama.
#[utoipa::path(
    post,
    path = "requestTerminal",
    operation_id = "requestTerminal",
    tag = "downstream",
    params(
        ("webhook-id" = String, Header, description = "request_id (= queue_id); tetap sama saat retry di F1", example = json!("0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f")),
        ("webhook-timestamp" = String, Header, description = "Detik Unix; client menolak selisih > 5 menit", example = json!("1762387200")),
        ("webhook-signature" = String, Header, description = "v1,<base64(HMAC-SHA256(kunci, \"{webhook-id}.{webhook-timestamp}.{body}\"))>; kunci = byte hasil decode secret whsec_ (Standard Webhooks)", example = json!("v1,K5x1s0Y2b3Q4c5D6e7F8g9H0i1J2k3L4m5N6o7P8q9R=")),
        ("poolrouter-secret-version" = i64, Header, description = "secret_versi yang dipakai; informatif, tidak ikut ditandatangani", example = json!(3))
    ),
    request_body(content = RequestStatus, content_type = "application/json", description = "Status terminal. Memuat `provider_response` untuk `done` (dan `failed` bila provider menjawab HTTP); tanpa data input dan tanpa NIK", examples(
        ("done" = (summary = "Request selesai; memuat provider_response", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "done", "provider_response": {"http_status": 200, "content_type": "application/json", "body": {"content": [{"NAMA_LGKP": "Sesuai"}]}}}))),
        ("failed" = (summary = "Gagal; memuat failure_reason dan opsional provider_response", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "failed", "failure_reason": "provider_error", "provider_response": {"http_status": 502, "body": "bad gateway"}}))),
        ("cancelled" = (summary = "Dibatalkan client; memuat cancel_reason", value = json!({"queue_id": "0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f", "status": "cancelled", "cancel_reason": "cancelled_by_client"})))
    )),
    responses(
        (status = 200, description = "2xx apa pun dari client berarti terkirim; selain itu gagal dan tidak diulang", headers(
            ("Cache-Control" = String, description = "Respons client; contoh no-store")
        )
        )
    ),
    security(())
)]
fn _request_terminal_webhook() {}

// ---------------------------------------------------------------------------
// Reusable problem responses (satu contoh per kode)
// ---------------------------------------------------------------------------

/// 401 on authenticated paths: `WWW-Authenticate: Bearer`, no request row,
/// no quota consumed.
#[derive(utoipa::ToResponse)]
#[response(description = "Token atau API key tidak valid atau kedaluwarsa; tidak disimpan", content_type = "application/problem+json", headers(
    ("WWW-Authenticate" = String, description = "Bearer untuk endpoint resource"),
    ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
), examples(
    ("unauthenticated" = (summary = "Token kedaluwarsa atau salah", value = json!({"status": 401, "title": "Unauthorized", "code": "unauthenticated", "detail": "Authentication failed or was not provided."})))
))]
pub struct Problem401(pub Problem);

/// 400 on downstream paths (malformed JSON).
#[derive(utoipa::ToResponse)]
#[response(description = "Body bukan JSON yang sah", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
), examples(
    ("validation_error" = (summary = "JSON tidak dapat diurai", value = json!({"status": 400, "title": "Bad Request", "code": "validation_error", "detail": "The request failed validation."})))
))]
pub struct Problem400(pub Problem);

/// 404 on downstream paths: unknown or other client's resource, not
/// distinguished.
#[derive(utoipa::ToResponse)]
#[response(description = "Tidak ditemukan atau bukan milik client (tidak dibedakan)", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
), examples(
    ("not_found" = (summary = "queue_id/endpoint_id tidak dikenal", value = json!({"status": 404, "title": "Not Found", "code": "not_found", "detail": "The resource was not found."})))
))]
pub struct Problem404(pub Problem);

/// 403 `object_inactive` for the endpoint itself (before enqueue).
#[derive(utoipa::ToResponse)]
#[response(description = "Endpoint nonaktif", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
), examples(
    ("object_inactive" = (summary = "Endpoint dinonaktifkan", value = json!({"status": 403, "title": "Forbidden", "code": "object_inactive", "detail": "The requested object is inactive.", "object_kind": "endpoint"})))
))]
pub struct Problem403ObjectInactive(pub Problem);

/// 503 `service_unavailable`: Redis fail-closed; always `Retry-After: 5`.
#[derive(utoipa::ToResponse)]
#[response(description = "Redis fail-closed atau komponen tidak siap", content_type = "application/problem+json", headers(
    ("Retry-After" = i64, description = "Selalu 5 detik"),
    ("Cache-Control" = String, description = "Selalu `no-store`; respons tidak boleh disimpan cache")
), examples(
    ("service_unavailable" = (summary = "Redis tidak siap", value = json!({"status": 503, "title": "Service Unavailable", "code": "service_unavailable", "detail": "The service is temporarily unavailable; retry after the interval in the Retry-After header."})))
))]
pub struct Problem503ServiceUnavailable(pub Problem);

// ---------------------------------------------------------------------------
// Document assembly
// ---------------------------------------------------------------------------

/// Adds the downstream security schemes (oauth2 client credentials + API key
/// header) to the document components.
pub struct SecurityAddon;

impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{
            ApiKey, ApiKeyValue, ClientCredentials, Flow, OAuth2, Scopes, SecurityScheme,
        };
        // Generated code samples need a base URL; the host is a variable with a placeholder
        // default, never a real domain.
        openapi.servers = Some(vec![
            utoipa::openapi::server::ServerBuilder::new()
                .url("https://{host}")
                .description(Some(
                    "PoolRouter downstream API; replace host with the deployed hostname",
                ))
                .parameter(
                    "host",
                    utoipa::openapi::server::ServerVariableBuilder::new()
                        .default_value("host-poolrouter")
                        .description(Some("Hostname of the PoolRouter deployment")),
                )
                .build(),
        ]);
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "oauth2",
            SecurityScheme::OAuth2(OAuth2::new([Flow::ClientCredentials(
                ClientCredentials::new("/v1/oauth/token", Scopes::new()),
            )])),
        );
        components.add_security_scheme(
            "apiKey",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                "X-API-Key",
                "API key downstream; token oauth2 adalah pilihan pertama",
            ))),
        );
        rapi_retry_after(openapi);
        super::header::rapi_idempotency_key(openapi);
        super::header::rapi_objek_tertutup(openapi);
        rapi_object_kind(openapi);
    }
}

/// `ObjectKind` is shared with the admin document, whose member is
/// `jenis_objek`. The downstream document names its own member, so the
/// description is set here and the admin document stays as it is.
fn rapi_object_kind(openapi: &mut utoipa::openapi::OpenApi) {
    use utoipa::openapi::{RefOr, Schema};

    let Some(components) = openapi.components.as_mut() else {
        return;
    };
    if let Some(RefOr::T(Schema::Object(obj))) = components.schemas.get_mut("ObjectKind") {
        obj.description = Some(
            "Jenis objek yang bisa dinonaktifkan. Dikirim di `object_kind` pada 403/503\n`object_inactive`."
                .to_owned(),
        );
    }
}

/// `Retry-After` is integer seconds, rounded up, at least 1. The `headers(..)`
/// attribute can only set type and description, so the floor is applied here,
/// after both documents are assembled.
pub fn rapi_retry_after(openapi: &mut utoipa::openapi::OpenApi) {
    let skema = || {
        utoipa::openapi::schema::ObjectBuilder::new()
            .schema_type(utoipa::openapi::schema::Type::Integer)
            .format(Some(utoipa::openapi::schema::SchemaFormat::KnownFormat(
                utoipa::openapi::schema::KnownFormat::Int64,
            )))
            .minimum(Some(1))
            .build()
    };

    let terapkan = |headers: &mut utoipa::openapi::response::Response| {
        if let Some(utoipa::openapi::RefOr::T(header)) = headers.headers.get_mut("Retry-After") {
            header.schema = Some(skema().into());
        }
    };

    for item in openapi.paths.paths.values_mut() {
        for operation in [
            &mut item.get,
            &mut item.put,
            &mut item.post,
            &mut item.delete,
            &mut item.options,
            &mut item.head,
            &mut item.patch,
            &mut item.trace,
        ]
        .into_iter()
        .flatten()
        {
            for response in operation.responses.responses.values_mut() {
                if let utoipa::openapi::RefOr::T(response) = response {
                    terapkan(response);
                }
            }
        }
    }
    if let Some(components) = openapi.components.as_mut() {
        for response in components.responses.values_mut() {
            if let utoipa::openapi::RefOr::T(response) = response {
                terapkan(response);
            }
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(title = "PoolRouter Downstream API", description = "API publik PoolRouter untuk klien ORG. Errors use RFC 9457 problem+json with a closed list of `code` values. There is no `type` member (absent means `about:blank`), `title` is the HTTP reason phrase of `status`, `detail` is an English sentence, and `errors[]` items have `loc`, `type`, `msg` and optional `ctx` (never the submitted value); `code` identifies the problem, and the meaning of each `code` is in the API documentation. Semua respons selalu `no-store`; respons tidak boleh disimpan cache."),
    paths(issue_token, get_endpoint_contract, submit_sync, enqueue_async, get_request, cancel_request),
    components(schemas(
        TokenRequest, TokenResponse, EndpointContract, InputField, MetadataField,
        SubmitRequest, ProviderResponse, EnqueueResponse, RequestStatus,
        super::enums::ApiStatus, super::enums::FailureReason, super::enums::CancelReason,
        super::problem::Problem,
        super::problem::ProblemCode, super::problem::ValidationErrorItem,
        super::problem::LocSegment,
        super::problem::WithheldNameCount, super::enums::ObjectKind
    ), responses(Problem401, Problem400, Problem404, Problem403ObjectInactive, Problem503ServiceUnavailable)),
    modifiers(&SecurityAddon),
    tags((name = "downstream", description = "Endpoint yang dipanggil aplikasi ORG (MPM/LKS/SIPHR)"))
)]
pub struct DownstreamDoc;

/// Webhook document fragment; its `paths` are moved into `webhooks:` at
/// generation time because the utoipa derive has no webhooks attribute.
#[derive(OpenApi)]
#[openapi(
    info(title = "PoolRouter Downstream API webhooks"),
    paths(_request_terminal_webhook),
    components(schemas(
        RequestStatus,
        super::enums::ApiStatus,
        super::enums::FailureReason,
        super::enums::CancelReason,
        ProviderResponse,
        super::problem::Problem
    ))
)]
pub struct WebhookDoc;

/// Assembled downstream document, `webhooks:` included.
pub fn doc() -> utoipa::openapi::OpenApi {
    let mut doc = DownstreamDoc::openapi();
    let webhook = WebhookDoc::openapi();
    doc.webhooks = Some(webhook.paths);
    doc
}

pub fn yaml() -> Result<String, Box<dyn std::error::Error>> {
    Ok(doc().to_yaml()?)
}

/// Router with the six operation stubs (utoipa-axum keeps annotations and
/// routes from the same functions).
pub fn router() -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(issue_token))
        .routes(routes!(get_endpoint_contract))
        .routes(routes!(submit_sync))
        .routes(routes!(enqueue_async))
        .routes(routes!(get_request))
        .routes(routes!(cancel_request))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn contract_serializes_english_names() {
        let contract = EndpointContract {
            endpoint_id: Uuid::nil(),
            input_fields: vec![InputField {
                name: "NIK".to_owned(),
                field_type: "string".to_owned(),
                required: true,
            }],
            metadata_fields: vec![MetadataField {
                name: "status_penerima_manfaat".to_owned(),
                field_type: "enum".to_owned(),
                required: false,
                allowed_values: Some(vec!["sesuai".to_owned()]),
                description: "Sintetis.".to_owned(),
                version: 1,
            }],
            endpoint_config_version: 3,
        };
        assert_eq!(
            serde_json::to_value(&contract).unwrap(),
            json!({
                "endpoint_id": Uuid::nil(),
                "input_fields": [{"name": "NIK", "type": "string", "required": true}],
                "metadata_fields": [{
                    "name": "status_penerima_manfaat",
                    "type": "enum",
                    "required": false,
                    "allowed_values": ["sesuai"],
                    "description": "Sintetis.",
                    "version": 1
                }],
                "endpoint_config_version": 3
            })
        );
    }

    #[test]
    fn provider_response_serializes_passthrough() {
        let resp = ProviderResponse {
            http_status: 200,
            content_type: Some("application/json".to_owned()),
            body: json!({"ok": true}),
        };
        assert_eq!(
            serde_json::to_value(&resp).unwrap(),
            json!({"http_status": 200, "content_type": "application/json", "body": {"ok": true}})
        );
        let tanpa_ct = ProviderResponse {
            http_status: 502,
            content_type: None,
            body: json!("bad gateway"),
        };
        assert_eq!(
            serde_json::to_value(&tanpa_ct).unwrap(),
            json!({"http_status": 502, "body": "bad gateway"})
        );
    }
}
