//! RFC 9457 `application/problem+json` (R-10, ADR-0001 section 5a.7).
//!
//! The machine identifier is a closed enum per document (`ProblemCode` /
//! `ProblemKodeAdmin`). Admin bodies carry `type` = `about:blank` and `kode`.
//! Downstream bodies (owner decision 2026-11-20) carry no `type` (absent means
//! `about:blank`, RFC 9457 section 4.1) and name the identifier `code`, also in
//! `errors[]`; the Rust field stays `kode`, only the wire name differs. `title`
//! is the HTTP reason phrase of `status` (RFC 9457 section 4.2.1). Each
//! document's code set must be a subset of the headings in `docs/masalah.md`,
//! asserted by `api::tests::masalah_anchors`, which also checks that the two
//! sets together equal the headings. `docs/masalah.md` stays a single combined
//! reference list shared by both APIs.

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use super::enums::{ApiStatus, ObjectKind};

/// RFC 9457 section 4.2.1: with `type` = `about:blank`, `title` is the standard
/// HTTP reason phrase of `status`. The one place a problem title is chosen.
pub(crate) fn title_dari_status(status: u16) -> String {
    axum::http::StatusCode::from_u16(status)
        .ok()
        .and_then(|s| s.canonical_reason())
        .unwrap_or("Error")
        .to_owned()
}

// Catatan internal (sengaja bukan doc comment, karena doc comment ikut ke YAML
// yang diserahkan ke BGN): menambah nilai di enum ini membekukan ulang daftar kode
// dan memerlukan keputusan versi API; kode khusus admin tidak boleh ditambahkan ke
// enum ini.

/// Kode untuk klien downstream. Daftar kode bersifat tertutup: klien tidak boleh
/// menganggap kode lain mungkin muncul, dan kode baru hanya dikirim bersama versi
/// API baru.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    #[serde(rename = "unauthenticated")]
    TidakTerautentikasi,
    /// 429: token throttle exhausted (60/minute per `client_id`, burst 10).
    #[serde(rename = "token_rate_limited")]
    TokenDibatasi,
    /// 400 (malformed JSON / unsupported grant) and 422 (field validation).
    #[serde(rename = "validation_error")]
    ValidasiGagal,
    /// 422: metadata keys do not match the endpoint contract.
    #[serde(rename = "invalid_metadata")]
    MetadataTidakValid,
    /// 400: `Idempotency-Key` sent on the sync path.
    #[serde(rename = "idempotency_key_unsupported")]
    IdempotencyKeyTidakDidukung,
    /// 422: same key, different fingerprint.
    #[serde(rename = "idempotency_key_conflict")]
    IdempotencyKeyKonflik,
    /// 429: period quota exhausted.
    #[serde(rename = "quota_exhausted")]
    KuotaHabis,
    /// 429: sync portion exhausted on the sync path.
    #[serde(rename = "sync_share_exhausted")]
    PorsiSyncHabis,
    /// 429: rejection limiter engaged.
    #[serde(rename = "too_many_rejections")]
    PenolakanBerlebih,
    /// 403 (endpoint) or 503 (pool/provider).
    #[serde(rename = "object_inactive")]
    ObjekNonaktif,
    /// 409: cancel of a `processing` or terminal request.
    #[serde(rename = "cannot_cancel")]
    TidakBisaDibatalkan,
    /// 503: Redis fail-closed; always `Retry-After: 5`.
    #[serde(rename = "service_unavailable")]
    LayananTidakTersedia,
    /// 502: retry window exhausted.
    #[serde(rename = "retries_exhausted")]
    RetryHabis,
    /// 502: non-retryable provider failure class.
    #[serde(rename = "provider_error")]
    ProviderErrorPermanen,
    /// 504: sync call did not finish in time.
    #[serde(rename = "sync_timeout")]
    TimeoutSync,
    /// 404: unknown resource or another client's resource.
    #[serde(rename = "not_found")]
    TidakDitemukan,
}

impl ProblemCode {
    /// Every downstream value, in wire order.
    pub const ALL: &'static [ProblemCode] = &[
        ProblemCode::TidakTerautentikasi,
        ProblemCode::TokenDibatasi,
        ProblemCode::ValidasiGagal,
        ProblemCode::MetadataTidakValid,
        ProblemCode::IdempotencyKeyTidakDidukung,
        ProblemCode::IdempotencyKeyKonflik,
        ProblemCode::KuotaHabis,
        ProblemCode::PorsiSyncHabis,
        ProblemCode::PenolakanBerlebih,
        ProblemCode::ObjekNonaktif,
        ProblemCode::TidakBisaDibatalkan,
        ProblemCode::LayananTidakTersedia,
        ProblemCode::RetryHabis,
        ProblemCode::ProviderErrorPermanen,
        ProblemCode::TimeoutSync,
        ProblemCode::TidakDitemukan,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TidakTerautentikasi => "unauthenticated",
            Self::TokenDibatasi => "token_rate_limited",
            Self::ValidasiGagal => "validation_error",
            Self::MetadataTidakValid => "invalid_metadata",
            Self::IdempotencyKeyTidakDidukung => "idempotency_key_unsupported",
            Self::IdempotencyKeyKonflik => "idempotency_key_conflict",
            Self::KuotaHabis => "quota_exhausted",
            Self::PorsiSyncHabis => "sync_share_exhausted",
            Self::PenolakanBerlebih => "too_many_rejections",
            Self::ObjekNonaktif => "object_inactive",
            Self::TidakBisaDibatalkan => "cannot_cancel",
            Self::LayananTidakTersedia => "service_unavailable",
            Self::RetryHabis => "retries_exhausted",
            Self::ProviderErrorPermanen => "provider_error",
            Self::TimeoutSync => "sync_timeout",
            Self::TidakDitemukan => "not_found",
        }
    }

    /// Default `detail` sentence of the code: short English text without any
    /// request value.
    pub fn detail_bawaan(&self) -> &'static str {
        match self {
            Self::TidakTerautentikasi => "Authentication failed or was not provided.",
            Self::TokenDibatasi => {
                "Too many token requests; retry after the interval in the Retry-After header."
            }
            Self::ValidasiGagal => "The request failed validation.",
            Self::MetadataTidakValid => "The metadata does not match the endpoint contract.",
            Self::IdempotencyKeyTidakDidukung => {
                "The Idempotency-Key header is not supported on the sync path."
            }
            Self::IdempotencyKeyKonflik => {
                "The Idempotency-Key was already used with a different request."
            }
            Self::KuotaHabis => {
                "The period quota is exhausted; retry after the interval in the Retry-After header."
            }
            Self::PorsiSyncHabis => {
                "The sync share is exhausted; retry after the interval in the Retry-After header."
            }
            Self::PenolakanBerlebih => {
                "Too many rejected requests; retry after the interval in the Retry-After header."
            }
            Self::ObjekNonaktif => "The requested object is inactive.",
            Self::TidakBisaDibatalkan => "The request can no longer be cancelled.",
            Self::LayananTidakTersedia => {
                "The service is temporarily unavailable; retry after the interval in the Retry-After header."
            }
            Self::RetryHabis => "The provider call failed and the retry window is exhausted.",
            Self::ProviderErrorPermanen => "The provider call failed and will not be retried.",
            Self::TimeoutSync => "The provider did not answer within the time limit.",
            Self::TidakDitemukan => "The resource was not found.",
        }
    }
}

/// Admin (Web UI backend) codes. Not visible to external clients, so a new
/// value here does not change the downstream contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKodeAdmin {
    #[serde(rename = "unauthenticated")]
    TidakTerautentikasi,
    /// 401 on `POST /admin/v1/login`: wrong credentials, not distinguished.
    #[serde(rename = "invalid_credentials")]
    KredensialSalah,
    /// 429: login limiter engaged.
    #[serde(rename = "login_rate_limited")]
    LoginDibatasi,
    /// 403: write request from an unknown origin.
    #[serde(rename = "invalid_origin")]
    OriginTidakValid,
    /// 403: role outside the operation's allowed set.
    #[serde(rename = "forbidden")]
    AksesDitolak,
    /// 403: NIK or NIK fragment in log search parameters.
    #[serde(rename = "nik_search_forbidden")]
    PencarianNikDilarang,
    /// 409: webhook secret still used by queued deliveries.
    #[serde(rename = "secret_in_use")]
    SecretDipakai,
    /// 409: credential referenced by an active endpoint.
    #[serde(rename = "credential_revoked")]
    KredensialDicabut,
    /// 409: credential limit per client reached.
    #[serde(rename = "credential_limit_reached")]
    BatasKredensial,
    /// 422: webhook domain outside the allowlist.
    #[serde(rename = "webhook_domain_not_allowed")]
    WebhookDomainTidakDiizinkan,
    /// 422: webhook URL scheme is missing or not http/https.
    #[serde(rename = "webhook_not_https")]
    WebhookTidakHttps,
    /// 422: required metadata field missing from the provider config.
    #[serde(rename = "required_metadata_missing")]
    MetadataWajibHilang,
    /// 422: auditor export above the 10,000-row limit.
    #[serde(rename = "export_too_large")]
    EksporTerlaluBesar,
    /// 400 (malformed JSON) and 422 (field/template validation).
    #[serde(rename = "validation_error")]
    ValidasiGagal,
    /// 404: unknown resource.
    #[serde(rename = "not_found")]
    TidakDitemukan,
    /// 503: Redis fail-closed or component down.
    #[serde(rename = "service_unavailable")]
    LayananTidakTersedia,
    /// 403: the password or code that re-authenticates a self-service MFA call is wrong. Never
    /// 401 inside a session: the client treats any 401 as the end of the session.
    #[serde(rename = "reauthentication_failed")]
    ReautentikasiGagal,
    /// 403: the operation needs a TOTP code verified within the last 15 minutes and the user has
    /// TOTP enrolled. Verify with `verifikasiMfaSesi`, then retry.
    #[serde(rename = "mfa_required")]
    MfaDiperlukan,
    /// 409: the call does not fit the user's MFA state (nothing pending, enrolment expired, MFA
    /// already active or not active).
    #[serde(rename = "mfa_state_conflict")]
    MfaKeadaanTidakCocok,
    /// 409: the call does not fit the account's SSO state (SSO is off, the account is already
    /// linked, it is not linked, or unlinking would leave no way to log in). `detail` names which.
    #[serde(rename = "sso_state_conflict")]
    SsoKeadaanTidakCocok,
    /// 403: the account still holds a temporary password. Every operation except
    /// `gantiPasswordMandiri` (and the session operations `getMe`, `getSesi`, `perpanjangSesi`,
    /// `logout`) answers this until the password is changed.
    #[serde(rename = "password_change_required")]
    GantiPasswordDiperlukan,
    /// 409: the call does not fit the target user's state (already active or inactive, role already
    /// held or not held, no MFA or SSO link to remove).
    #[serde(rename = "user_state_conflict")]
    PenggunaKeadaanTidakCocok,
    /// 409: an admin may not do this to their own account on the admin path (deactivate, revoke their own
    /// `platform_admin`, reset their own password, MFA or SSO link). Own account settings live
    /// under `/auth/me`.
    #[serde(rename = "self_action_forbidden")]
    AksiDiriSendiriDilarang,
    /// 409: the change would leave no active `platform_admin`.
    #[serde(rename = "last_admin")]
    AdminTerakhir,
    /// 409 on `createArsipRestore` with a NIK: an archive object in the range was hashed with a NIK key version this
    /// server does not hold, so the NIK cannot be matched against it. The restore is refused rather than answered
    /// with a silently incomplete result.
    #[serde(rename = "hmac_key_unavailable")]
    KunciHmacTidakTersedia,
    /// 409 on `createArsipRestore`: the auditor already has the maximum number of restore requests that are queued,
    /// running or ready (5 by default, platform setting `restore_aktif_maks_per_auditor`). Each one holds archive rows
    /// (Rahasia) in `arsip_pulih` for 14 days, so a new request waits until one expires or fails.
    #[serde(rename = "active_restore_limit_reached")]
    BatasRestoreAktif,
}

impl ProblemKodeAdmin {
    /// Every admin value, in wire order.
    pub const ALL: &'static [ProblemKodeAdmin] = &[
        ProblemKodeAdmin::TidakTerautentikasi,
        ProblemKodeAdmin::KredensialSalah,
        ProblemKodeAdmin::LoginDibatasi,
        ProblemKodeAdmin::OriginTidakValid,
        ProblemKodeAdmin::AksesDitolak,
        ProblemKodeAdmin::PencarianNikDilarang,
        ProblemKodeAdmin::SecretDipakai,
        ProblemKodeAdmin::KredensialDicabut,
        ProblemKodeAdmin::BatasKredensial,
        ProblemKodeAdmin::WebhookDomainTidakDiizinkan,
        ProblemKodeAdmin::WebhookTidakHttps,
        ProblemKodeAdmin::MetadataWajibHilang,
        ProblemKodeAdmin::EksporTerlaluBesar,
        ProblemKodeAdmin::ValidasiGagal,
        ProblemKodeAdmin::TidakDitemukan,
        ProblemKodeAdmin::LayananTidakTersedia,
        ProblemKodeAdmin::ReautentikasiGagal,
        ProblemKodeAdmin::MfaDiperlukan,
        ProblemKodeAdmin::MfaKeadaanTidakCocok,
        ProblemKodeAdmin::SsoKeadaanTidakCocok,
        ProblemKodeAdmin::GantiPasswordDiperlukan,
        ProblemKodeAdmin::PenggunaKeadaanTidakCocok,
        ProblemKodeAdmin::AksiDiriSendiriDilarang,
        ProblemKodeAdmin::AdminTerakhir,
        ProblemKodeAdmin::KunciHmacTidakTersedia,
        ProblemKodeAdmin::BatasRestoreAktif,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::TidakTerautentikasi => "unauthenticated",
            Self::KredensialSalah => "invalid_credentials",
            Self::LoginDibatasi => "login_rate_limited",
            Self::OriginTidakValid => "invalid_origin",
            Self::AksesDitolak => "forbidden",
            Self::PencarianNikDilarang => "nik_search_forbidden",
            Self::SecretDipakai => "secret_in_use",
            Self::KredensialDicabut => "credential_revoked",
            Self::BatasKredensial => "credential_limit_reached",
            Self::WebhookDomainTidakDiizinkan => "webhook_domain_not_allowed",
            Self::WebhookTidakHttps => "webhook_not_https",
            Self::MetadataWajibHilang => "required_metadata_missing",
            Self::EksporTerlaluBesar => "export_too_large",
            Self::ValidasiGagal => "validation_error",
            Self::TidakDitemukan => "not_found",
            Self::LayananTidakTersedia => "service_unavailable",
            Self::ReautentikasiGagal => "reauthentication_failed",
            Self::MfaDiperlukan => "mfa_required",
            Self::MfaKeadaanTidakCocok => "mfa_state_conflict",
            Self::SsoKeadaanTidakCocok => "sso_state_conflict",
            Self::GantiPasswordDiperlukan => "password_change_required",
            Self::PenggunaKeadaanTidakCocok => "user_state_conflict",
            Self::AksiDiriSendiriDilarang => "self_action_forbidden",
            Self::AdminTerakhir => "last_admin",
            Self::KunciHmacTidakTersedia => "hmac_key_unavailable",
            Self::BatasRestoreAktif => "active_restore_limit_reached",
        }
    }

    /// Default `detail` sentence of the code: short English text without any
    /// request value.
    pub fn detail_bawaan(&self) -> &'static str {
        match self {
            Self::TidakTerautentikasi => "Authentication failed or was not provided.",
            Self::KredensialSalah => "The username or password is wrong.",
            Self::LoginDibatasi => {
                "Too many login attempts; retry after the interval in the Retry-After header."
            }
            Self::OriginTidakValid => "The request origin is not allowed.",
            Self::AksesDitolak => "The role of the current user does not allow this operation.",
            Self::PencarianNikDilarang => {
                "NIK search parameters are not allowed on this operation."
            }
            Self::SecretDipakai => "The secret is still in use.",
            Self::KredensialDicabut => "The credential is revoked or still in use.",
            Self::BatasKredensial => {
                "The client already has the maximum number of active credentials."
            }
            Self::WebhookDomainTidakDiizinkan => "The webhook domain is not in the allowlist.",
            Self::WebhookTidakHttps => "The webhook URL must use http or https.",
            Self::MetadataWajibHilang => {
                "A required metadata field is missing from the provider configuration."
            }
            Self::EksporTerlaluBesar => "The export exceeds the row limit.",
            Self::ValidasiGagal => "The request failed validation.",
            Self::TidakDitemukan => "The resource was not found.",
            Self::LayananTidakTersedia => "A required service is unavailable.",
            Self::ReautentikasiGagal => "The password or code used to re-authenticate is wrong.",
            Self::MfaDiperlukan => "This operation needs a recent TOTP verification.",
            Self::MfaKeadaanTidakCocok => {
                "The call does not fit the current MFA state of the user."
            }
            Self::SsoKeadaanTidakCocok => {
                "The call does not fit the current SSO state of the account."
            }
            Self::GantiPasswordDiperlukan => "The temporary password must be changed first.",
            Self::PenggunaKeadaanTidakCocok => {
                "The call does not fit the current state of the target user."
            }
            Self::AksiDiriSendiriDilarang => "An admin may not do this to their own account.",
            Self::AdminTerakhir => "The change would leave no active platform admin.",
            Self::KunciHmacTidakTersedia => {
                "An archive object uses a NIK key version this server does not hold."
            }
            Self::BatasRestoreAktif => {
                "The auditor already has the maximum number of active restore requests."
            }
        }
    }
}

/// One element of `loc`: a member name or an array index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(untagged)]
pub enum LocSegment {
    Nama(String),
    Indeks(u32),
}

impl From<&str> for LocSegment {
    fn from(nama: &str) -> Self {
        Self::Nama(nama.to_owned())
    }
}

impl From<String> for LocSegment {
    fn from(nama: String) -> Self {
        Self::Nama(nama)
    }
}

/// `ctx` of an error item: safe configuration values only (a bound, an allowed
/// list, a date layout), never a submitted value.
pub type CtxGalat = serde_json::Map<String, serde_json::Value>;

/// `detail` of a validation problem: how many items `errors` holds.
pub fn detail_validasi(jumlah: usize) -> String {
    format!(
        "The request has {jumlah} validation error{}.",
        if jumlah == 1 { "" } else { "s" }
    )
}

/// `loc` of an admin field written as a JSON pointer or a slash path
/// (`/parameters/0/rule/pola`, `peran/0/berlaku_sampai`): numeric segments
/// become indexes.
pub fn loc_dari_jalur(jalur: &str) -> Vec<LocSegment> {
    jalur
        .split('/')
        .filter(|x| !x.is_empty())
        .map(|x| match x.parse::<u32>() {
            Ok(n) => LocSegment::Indeks(n),
            Err(_) => LocSegment::Nama(x.to_owned()),
        })
        .collect()
}

/// The English `type` of an admin validation item, from the per-field code the
/// admin modules use internally. One table, so the wire never carries an
/// Indonesian token; an unmapped code is the generic `value_error`.
pub fn tipe_dari_kode(kode: &str) -> &'static str {
    match kode {
        "wajib" => "missing",
        "tidak_dikenal" | "field_tak_dikenal" => "extra_forbidden",
        "tipe_salah" => "string_type",
        "format" => "string_pattern_mismatch",
        "nilai_tidak_diizinkan" => "enum",
        "terlalu_pendek" => "string_too_short",
        "terlalu_panjang" => "string_too_long",
        "tidak_valid" => "value_error",
        "rentang" => "out_of_range",
        "rentang_terlalu_panjang" => "range_too_long",
        "sudah_dipakai" => "already_exists",
        "butuh_client" => "client_required",
        "lewat" => "expired",
        "tidak_diizinkan" => "not_allowed",
        "tidak_ditemukan" => "not_found",
        "tidak_ada" => "does_not_exist",
        "duplikat" => "duplicate",
        "wajib_pilih_satu" => "one_required",
        "terlalu_umum" => "too_common",
        "sama_dengan_lama" => "same_as_current",
        "literal_tidak_ada" => "literal_missing",
        "lebih_longgar_dari_provider" => "looser_than_provider",
        "metadata_wajib_hilang" => "required_metadata_missing",
        "template_tidak_seimbang" => "template_unbalanced",
        "template_secret_tidak_ada" => "template_secret_missing",
        "template_parameter_tidak_ada" => "template_parameter_missing",
        "template_placeholder_tidak_dikenal" => "template_placeholder_unknown",
        "data_balikan_tidak_sah" => "return_data_invalid",
        "data_balikan_skema_terlalu_tua" => "return_data_schema_too_old",
        "data_balikan_skema_terlalu_baru" => "return_data_schema_too_new",
        "config_schema_version_tidak_didukung" => "config_schema_version_unsupported",
        "alokasi_kelebihan" => "allocation_exceeded",
        "urutan" => "invalid_order",
        "tidak_untuk_http" => "not_for_http",
        "tidak_untuk_mode" => "not_for_mode",
        "pem_tidak_sah" => "invalid_pem",
        "terlalu_besar" => "too_large",
        "jumlah" => "invalid_count",
        "pin_tidak_sah" => "invalid_pin",
        "ganda" => "repeated",
        "provider_berbeda" => "provider_mismatch",
        "minimal_satu_aktif" => "at_least_one_active",
        "bentuk_lama_pada_multi_rute" => "legacy_shape_on_multi_route",
        "alokasi_multi_rute_belum_didukung" => "multi_route_allocation_unsupported",
        "required_untuk_versi_2" => "required_for_version_2",
        "tidak_sah" => "invalid_tls_material",
        _ => "value_error",
    }
}

/// Default English `msg` of an admin item from its `type` and `loc`; the console
/// shows its own text mapped by `type`. Never carries a value.
pub fn msg_admin(loc: &[LocSegment], tipe: &str) -> String {
    let jalur = loc
        .iter()
        .map(|x| match x {
            LocSegment::Nama(n) => n.clone(),
            LocSegment::Indeks(i) => i.to_string(),
        })
        .collect::<Vec<_>>()
        .join(".");
    let jalur = if jalur.is_empty() {
        "value".to_owned()
    } else {
        jalur
    };
    match tipe {
        "missing" => format!("{jalur} is required"),
        "extra_forbidden" => format!("{jalur} is not an accepted field"),
        "string_pattern_mismatch" => format!("{jalur} does not match the required format"),
        "out_of_range" => format!("{jalur} is outside the allowed range"),
        "already_exists" => format!("{jalur} already exists"),
        "not_found" | "does_not_exist" => format!("{jalur} does not exist"),
        "expired" => format!("{jalur} is in the past"),
        "not_allowed" => format!("{jalur} is not allowed here"),
        "duplicate" | "repeated" => format!("{jalur} is duplicated"),
        _ => format!("{jalur} is not valid"),
    }
}

/// One failing element of a downstream 422 `errors` array, in the shape of a
/// Pydantic v2 error without `input`: where (`loc`), what kind (`type`), a
/// sentence (`msg`) and safe configuration values (`ctx`). The submitted value is
/// never returned.
///
// `PartialEq` hanya untuk uji; `ctx` memuat `serde_json::Value`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ValidationErrorItem {
    /// Path of the failing element: `["input", "NIK"]`, `["metadata", "tujuan"]`,
    /// `["body"]` or `["header", "Client-Reference"]`. A name that does not match
    /// `^[A-Za-z0-9_]{1,64}$` is never returned; it is only counted in
    /// `withheld_name_count`.
    pub loc: Vec<LocSegment>,
    /// Error type: `missing` (required element absent, `null` or blank),
    /// `extra_forbidden` (not an element of this endpoint), `string_type` or
    /// another `*_type` (wrong JSON type), and for a present value
    /// `string_pattern_mismatch` (regex rule), `date_format` (date layout),
    /// `enum` (not an allowed value), `string_too_short`, `string_too_long`
    /// (length in characters) and `value_error` (any other refusal). An absent,
    /// `null` or blank optional element is never refused.
    #[serde(rename = "type")]
    pub tipe: String,
    /// English sentence for a person, for example `NIK is required`. Built from
    /// the element name, the type and the endpoint configuration (or the message
    /// an administrator set on the rule). It never contains the submitted value or
    /// a regex pattern. Match on `type`, not on this text.
    pub msg: String,
    /// Safe configuration values of the violated rule, if any: `min_length`,
    /// `max_length`, `expected` (the allowed values) or `format` (the date
    /// layout). Never the rejected value.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>, nullable = false)]
    pub ctx: Option<CtxGalat>,
}

impl ValidationErrorItem {
    /// Last `loc` segment as text, for module tests.
    #[cfg(test)]
    pub(crate) fn nama(&self) -> String {
        match self.loc.last() {
            Some(LocSegment::Nama(n)) => n.clone(),
            Some(LocSegment::Indeks(i)) => i.to_string(),
            None => String::new(),
        }
    }

    pub(crate) fn baru(
        loc: Vec<LocSegment>,
        tipe: &str,
        msg: String,
        ctx: Option<CtxGalat>,
    ) -> Self {
        Self {
            loc,
            tipe: tipe.to_owned(),
            msg,
            ctx,
        }
    }
}

/// One failing field of an admin 422 `errors` array, same shape as the
/// downstream item: `loc` is the path in the request body (`["parameters", 0,
/// "rule", "pola"]`), `type` the English error type, `msg` an English sentence,
/// `ctx` safe values (`limit`, `line`, `column`, `name`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ValidasiErrorAdmin {
    /// Path of the failing member in the request body or query.
    pub loc: Vec<LocSegment>,
    /// English error type, for example `missing`, `out_of_range`,
    /// `already_exists`, `template_unbalanced`.
    #[serde(rename = "type")]
    pub tipe: String,
    /// English sentence for a person; never the rejected value.
    pub msg: String,
    /// Safe values: `limit` (numeric bound of the violated rule), `line` and
    /// `column` (template position), `name` (the parameter or secret a template
    /// referenced that does not exist; an operator-typed name, never a value).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>, nullable = false)]
    pub ctx: Option<CtxGalat>,
}

impl ValidasiErrorAdmin {
    /// From the per-field code the admin modules use internally; the wire gets
    /// the English `type` of [`tipe_dari_kode`]. `batas` becomes `ctx.limit`.
    pub fn dari_kode(jalur: &str, kode: &str, batas: Option<f64>) -> Self {
        let loc = loc_dari_jalur(jalur);
        let tipe = tipe_dari_kode(kode);
        let ctx = batas.map(|b| {
            let mut m = CtxGalat::new();
            m.insert("limit".to_owned(), serde_json::json!(b));
            m
        });
        let msg = msg_admin(&loc, tipe);
        Self {
            loc,
            tipe: tipe.to_owned(),
            msg,
            ctx,
        }
    }

    /// Adds one `ctx` member.
    pub fn dengan_ctx(mut self, kunci: &str, nilai: serde_json::Value) -> Self {
        self.ctx
            .get_or_insert_with(CtxGalat::new)
            .insert(kunci.to_owned(), nilai);
        self
    }

    /// The per-field type, for module tests.
    pub fn tipe(&self) -> &str {
        &self.tipe
    }

    /// `loc` joined with `/`, for module tests and "already reported" checks.
    pub fn jalur(&self) -> String {
        self.loc
            .iter()
            .map(|x| match x {
                LocSegment::Nama(n) => n.clone(),
                LocSegment::Indeks(i) => i.to_string(),
            })
            .collect::<Vec<_>>()
            .join("/")
    }
}

/// Count of failing names that are withheld instead of echoed (D6). A count of
/// zero is never emitted: the field is absent when no name was withheld.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(try_from = "u32", into = "u32")]
#[schema(value_type = u32, minimum = 1)]
pub struct WithheldNameCount(u32);

impl TryFrom<u32> for WithheldNameCount {
    type Error = &'static str;

    fn try_from(nilai: u32) -> Result<Self, Self::Error> {
        if nilai >= 1 {
            Ok(Self(nilai))
        } else {
            Err("jumlah_nama_tidak_cocok minimal 1")
        }
    }
}

impl From<WithheldNameCount> for u32 {
    fn from(nilai: WithheldNameCount) -> Self {
        nilai.0
    }
}

/// Body problem RFC 9457 untuk API downstream: `status`, `title`, `code`,
/// `detail` (kalimat ringkasan berbahasa Inggris tanpa nilai input, NIK, atau
/// secret), dan anggota ekstensi bila relevan. Tidak ada anggota `type`: tiadanya
/// berarti `about:blank` (RFC 9457).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Problem {
    /// HTTP status, 400..=599.
    #[schema(minimum = 400, maximum = 599)]
    pub status: u16,
    /// HTTP reason phrase of `status`, for example `Not Found`.
    pub title: String,
    /// Pengenal mesin masalah ini, dari daftar tertutup.
    #[serde(rename = "code")]
    pub kode: ProblemCode,
    /// English sentence summarising the problem; never an input value.
    pub detail: String,
    /// Elemen yang gagal validasi; hanya pada body 422 `validation_error` dan
    /// `invalid_metadata`. Isinya lokasi dan jenis galat, tidak pernah nilai yang
    /// dikirim. Tidak ada bila tidak ada elemen yang gagal; tidak pernah `null`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub errors: Option<Vec<ValidationErrorItem>>,
    /// Jumlah nama yang gagal validasi karena tidak cocok dengan
    /// `^[A-Za-z0-9_]{1,64}$`, sehingga hanya dihitung dan tidak dikembalikan. Field
    /// ini ada hanya bila sedikitnya satu nama seperti itu ditolak; tidak pernah
    /// `null`.
    #[serde(
        rename = "withheld_name_count",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(nullable = false)]
    pub jumlah_nama_tidak_cocok: Option<WithheldNameCount>,
    /// Jenis objek yang nonaktif; hanya pada `object_inactive`, tidak pernah `null`.
    #[serde(rename = "object_kind", skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub jenis_objek: Option<ObjectKind>,
    /// Status API terkini; hanya pada 409 `cannot_cancel`.
    #[serde(rename = "current_status", skip_serializing_if = "Option::is_none")]
    pub status_api: Option<ApiStatus>,
    /// `queue_id` permintaan yang mengalami kegagalan (body 502/504).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<Uuid>,
    /// Kode `error` menurut RFC 6749 untuk token endpoint. Tidak pernah dikirim
    /// bersama 429.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Problem {
    pub(crate) fn new(kode: ProblemCode, status: u16) -> Self {
        Self {
            status,
            title: title_dari_status(status),
            kode,
            detail: kode.detail_bawaan().to_owned(),
            errors: None,
            jumlah_nama_tidak_cocok: None,
            jenis_objek: None,
            status_api: None,
            request_id: None,
            error: None,
        }
    }

    /// Placeholder body of the 501 handler stubs.
    pub fn stub() -> Self {
        Self::new(ProblemCode::ValidasiGagal, 501)
    }
}

impl Default for Problem {
    fn default() -> Self {
        Self::stub()
    }
}
