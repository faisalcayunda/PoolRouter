//! Admin API (Web UI backend). Session cookie auth; role column per contract
//! section 8.1 (`platform_admin`, `auditor`, `operator`, `client_owner`).
//! Roles outside the column get 403 `forbidden` and an `audit_akses` row.
//!
//! Handlers are 501 stubs; annotations are the reviewed contract and must not
//! change when stub bodies are replaced (SHAA-175 note).

use std::collections::BTreeMap;

use axum::{Json, http::StatusCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::enums::{
    AlokasiJenis, AmbangAlertNama, BahasaUi, HasilWebhook, JendelaKuota, JenisKredensial,
    JenisMasalahDashboard, KeadaanAkunUpstream, KelasErrorUpstream, KelasErrorWebhook,
    KlasifikasiMetadata, LogMode, MetodeLogin, MetodeProvider, ModePassword, Peran,
    RentangDashboard, RuleJenis, SatuanAmbang, SifatAlokasi, StatusKredensial, StatusRestore,
    StrategiRute, SumberLog, TipeMetadata, TlsTrust,
};
use super::problem_admin::ProblemAdmin as Problem;

// ---------------------------------------------------------------------------
// Schemas
// ---------------------------------------------------------------------------

/// Login body. Two consecutive failures count against the limiter (5 per 15
/// minutes per username).
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LoginRequest {
    #[schema(example = "auditor_01")]
    pub username: String,
    pub password: String,
}

/// Langkah yang harus ditempuh client setelah kata sandi benar (AC-9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Langkah {
    /// Akun punya TOTP aktif: kirim kode TOTP atau kode pemulihan ke `/auth/mfa`. Satu-satunya
    /// langkah sejak ADR-0011: akun tanpa TOTP langsung mendapat sesi (204).
    Mfa,
}

/// `POST /auth/login` 200: kata sandi benar tapi sesi belum terbit (AC-9).
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct LangkahLogin {
    pub langkah: Langkah,
}

/// Body of `POST /auth/mfa` (AC-10): exactly one of the two code kinds.
#[derive(Clone, Deserialize, ToSchema)]
pub struct KodeMfaRequest {
    /// Six-digit TOTP code.
    #[schema(example = "123456")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kode: Option<String>,
    /// One of the 10 recovery codes issued at enrollment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kode_pemulihan: Option<String>,
}

/// Body of `POST /auth/me/mfa/daftar`: the password is typed again in the same request.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MfaMulaiRequest {
    pub password: String,
}

/// Body of `POST /auth/me/mfa/daftar/konfirmasi`.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct KonfirmasiMfaRequest {
    #[schema(example = "123456")]
    pub kode_totp: String,
}

/// Body of `POST /auth/me/mfa/nonaktifkan`: the password plus exactly one of the two code kinds.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MfaNonaktifRequest {
    pub password: String,
    /// Six-digit TOTP code.
    #[schema(example = "123456")]
    #[serde(default)]
    pub kode: Option<String>,
    /// One of the unused recovery codes.
    #[serde(default)]
    pub kode_pemulihan: Option<String>,
}

/// Body of `POST /auth/me/mfa/kode-pemulihan`.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MfaKodePemulihanRequest {
    pub password: String,
    /// Six-digit TOTP code.
    #[schema(example = "123456")]
    pub kode: String,
}

/// `POST /auth/me/mfa/daftar` response: shown once, never logged (AC-12).
#[derive(Clone, Serialize, ToSchema)]
pub struct MfaDaftar {
    /// `otpauth://totp/...` for the authenticator app (issuer `PoolRouter`).
    #[schema(
        example = "otpauth://totp/PoolRouter:auditor_01?secret=JBSWY3DPEHPK3PXP&issuer=PoolRouter"
    )]
    pub otpauth_uri: String,
    /// The same secret in base32, for manual entry.
    pub rahasia_base32: String,
    /// The pending secret is refused at confirmation after this instant (10 minutes).
    pub kedaluwarsa_at: DateTime<Utc>,
}

/// Recovery codes, shown once: the response of `konfirmasiDaftarMfaMandiri` and `gantiKodePemulihan`.
#[derive(Clone, Serialize, ToSchema)]
pub struct MfaKonfirmasi {
    /// 10 codes; each works once.
    pub kode_pemulihan: Vec<String>,
}

/// Body of `POST /auth/me/sso/tautkan` and `POST /auth/me/sso/lepas`: the password is typed again
/// in the same request.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SsoMandiriRequest {
    pub password: String,
}

/// `POST /auth/me/sso/tautkan` response: where the page navigates to link the identity.
#[derive(Clone, Serialize, ToSchema)]
pub struct SsoTautkanUrl {
    /// The identity provider's authorization URL for a login in link mode, bound to the caller.
    /// Single use; the state in it expires in 10 minutes. Navigate to it (`location.assign`).
    #[schema(
        example = "https://sso.example.test/oauth2/auth?response_type=code&client_id=poolrouter-admin"
    )]
    pub url: String,
}

/// `GET /auth/metode` (public): what the login screen may offer.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct MetodeAuth {
    /// An OIDC issuer is configured, so the SSO button works.
    pub sso: bool,
    /// Who may use the password form.
    pub password: ModePassword,
}

debug_tersamar!(
    LoginRequest,
    KodeMfaRequest,
    MfaMulaiRequest,
    KonfirmasiMfaRequest,
    MfaNonaktifRequest,
    MfaKodePemulihanRequest,
    MfaDaftar,
    MfaKonfirmasi,
    SsoMandiriRequest,
    SsoTautkanUrl,
    PenggunaBuatHasil,
    PasswordSementara,
    GantiPasswordRequest,
    // the bodies that carry a NIK (and a reason that may name a person): never printed
    ArsipRestoreRequest,
    NikCariRequest,
    EksporRequest,
    // a secret written by the caller, secrets and credentials shown exactly once, and the rows that carry a NIK (full for
    // an auditor) or a payload
    SecretNilai,
    CredentialSecret,
    WebhookSecret,
    LogBaris,
    LogEntry,
    PayloadView,
);

/// Current identity (U-1: "identitas, peran, client_id").
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Me {
    pub pengguna_id: Uuid,
    #[schema(example = "auditor_01")]
    pub username: String,
    /// Roles in force now, in contract priority order: `platform_admin`, `auditor`, `operator`,
    /// `client_owner`. The first element is the role the shell shows. Empty for a user with no role.
    pub peran: Vec<Peran>,
    /// Set only for `client_owner` sessions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bahasa_ui: Option<BahasaUi>,
    /// MFA state for this account (AC-14, MF3).
    pub mfa: MeMfa,
    /// How this session's first factor was proven.
    pub metode_login: MetodeLogin,
    pub sso: MeSso,
    /// The password is a temporary one (the account was created or reset by a platform admin) and
    /// must be replaced with `gantiPasswordMandiri` before anything else works: every other
    /// operation answers 403 `password_change_required` while this is `true`.
    pub ganti_password_wajib: bool,
}

/// `Me.sso`.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct MeSso {
    /// This account is linked to an SSO identity.
    pub tertaut: bool,
}

/// `Me.mfa` (AC-14): whether TOTP is enrolled, since when, and how many recovery codes remain.
/// MFA is optional for every role (ADR-0011), so there is no "required" flag.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MeMfa {
    /// `true` once a TOTP secret is confirmed (`pengguna_mfa.status = 'aktif'`).
    pub aktif: bool,
    /// When the secret was confirmed; absent while MFA is off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dikonfirmasi_at: Option<DateTime<Utc>>,
    /// Unused recovery codes: 10 right after enrollment, 9 after one login.
    pub sisa_kode_pemulihan: i64,
}

/// Preference update (Addendum A section 7.2). No user id is accepted.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PreferensiUpdate {
    pub bahasa_ui: BahasaUi,
}

/// `PenggunaAdmin.mfa.status`: whether the account has TOTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatusMfaPengguna {
    /// No TOTP enrolment.
    TidakAda,
    /// Enrolment started and not confirmed yet (a pending secret).
    Tertunda,
    /// TOTP confirmed: a code is owed at every login.
    Aktif,
}

/// One role in force for a user.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaPeran {
    pub peran: Peran,
    /// Expiry of the grant; `null` when it does not expire.
    #[schema(required = true)]
    pub berlaku_sampai: Option<DateTime<Utc>>,
    pub diberikan_at: DateTime<Utc>,
}

/// `PenggunaAdmin.mfa`.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaMfa {
    pub status: StatusMfaPengguna,
}

/// `PenggunaAdmin.sso`: the link itself (issuer, subject) is never returned.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaSso {
    pub tertaut: bool,
    /// When the link was made; `null` when the account has none.
    #[schema(required = true)]
    pub ditautkan_at: Option<DateTime<Utc>>,
}

/// An admin account as `listUsers` and `getUser` show it. Never carries a hash, a password, or the
/// raw SSO subject.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaAdmin {
    pub pengguna_id: Uuid,
    #[schema(example = "siti-operator")]
    pub username: String,
    pub aktif: bool,
    /// The client a `client_owner` administers; `null` for everyone else.
    #[schema(required = true)]
    pub client_id: Option<Uuid>,
    /// Name of that client; `null` when `client_id` is.
    #[schema(required = true)]
    pub client_nama: Option<String>,
    /// Roles in force now (not revoked, not expired), by role name.
    pub peran: Vec<PenggunaPeran>,
    pub mfa: PenggunaMfa,
    pub sso: PenggunaSso,
    /// The password is a temporary one the holder has not replaced yet.
    pub ganti_password_wajib: bool,
    pub dibuat_at: DateTime<Utc>,
}

/// Body of `createUser`. The server generates the password; none is accepted here.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaBuatRequest {
    /// 3 to 100 characters from `a-z`, `0-9`, `.`, `_` and `-` (anything else is 422 `format`).
    #[schema(example = "siti-operator")]
    pub username: String,
    /// Required for a user who will hold `client_owner`; fixed at creation.
    #[serde(default)]
    pub client_id: Option<Uuid>,
    /// Why, for the audit trail: 10 to 500 characters.
    #[schema(
        min_length = 10,
        max_length = 500,
        example = "Penugasan operator baru, tiket ARC-300."
    )]
    pub alasan: String,
    /// Roles granted together with the account, in one transaction: either the account and every
    /// role exist afterwards or nothing does. Each item follows the rules of `grantUserRole`
    /// (`client_owner` needs `client_id`; `auditor` in the `poc` environment needs `berlaku_sampai`;
    /// `platform_admin` takes none). `alasan` above covers the whole operation, and the audit trail is
    /// the one of creating the user and then granting each role in turn. Omitted or empty: no role.
    #[serde(default)]
    #[schema(max_items = 4)]
    pub peran: Vec<PenggunaBuatPeran>,
}

/// One role of `createUser.peran`: the role fields of `grantUserRole`, without its `alasan`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaBuatPeran {
    pub peran: Peran,
    /// Expiry of the grant. Required for `auditor` in the `poc` environment; must be in the future.
    #[serde(default)]
    pub berlaku_sampai: Option<DateTime<Utc>>,
}

/// `createUser` response: the account and its temporary password, shown once.
#[derive(Clone, Serialize, ToSchema)]
pub struct PenggunaBuatHasil {
    pub pengguna: PenggunaAdmin,
    /// 20 characters, `A-Z` and `2-7`. Shown only here: it is not stored in clear and cannot be
    /// read again. The user must replace it at the first login (`ganti_password_wajib`).
    pub password_sementara: String,
}

/// `resetUserPassword` response: the new temporary password, shown once.
#[derive(Clone, Serialize, ToSchema)]
pub struct PasswordSementara {
    /// 20 characters, `A-Z` and `2-7`. Shown only here.
    pub password_sementara: String,
}

/// Body of `grantUserRole`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaBeriPeranRequest {
    pub peran: Peran,
    /// Expiry of the grant. Required for `auditor` in the `poc` environment; must be in the future.
    #[serde(default)]
    pub berlaku_sampai: Option<DateTime<Utc>>,
    /// Why, for the audit trail: 10 to 500 characters (an SPTJM reference for auditor and operator).
    #[schema(
        min_length = 10,
        max_length = 500,
        example = "SPTJM-001 penugasan auditor PoC."
    )]
    pub alasan: String,
}

/// The reason of a user operation that needs nothing else.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PenggunaAlasan {
    /// Why, for the audit trail: 10 to 500 characters.
    #[schema(
        min_length = 10,
        max_length = 500,
        example = "Perangkat hilang, tiket ARC-301."
    )]
    pub alasan: String,
}

/// Body of `gantiPasswordMandiri`.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GantiPasswordRequest {
    /// The password in force now (the temporary one on a forced change).
    pub password_lama: String,
    /// At least 15 characters, not on the common list, and not the same as the old one.
    pub password_baru: String,
}

/// Session state (rev 5 section 3.6f). All fields required, UTC date-time.
/// Closed object: no extra members.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SesiStatus {
    pub idle_berakhir_pada: DateTime<Utc>,
    pub absolut_berakhir_pada: DateTime<Utc>,
    pub waktu_server: DateTime<Utc>,
}

/// Provider configuration body (`createProvider`/`updateProvider`, US-01/04).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    /// Provider name, unique across the deployment (`provider.nama`). It is part
    /// of the body because `provider.nama` is NOT NULL UNIQUE, so the create
    /// call has to carry it (AD5).
    #[schema(min_length = 1, max_length = 200, example = "dukcapil-produksi")]
    pub nama: String,
    /// HTTP method the provider call uses. `GET` with a body is allowed
    /// (ADR-0002 D1): the template is no longer tied to the method.
    pub metode: MetodeProvider,
    /// Provider base URL: `https://` or `http://`. Plain `http://` sends NIK and
    /// credentials unencrypted and is meant for providers on a private network
    /// only. It is accepted only with `tls_trust = system` (the TLS fields are
    /// irrelevant without TLS); any other mode with an `http://` base URL is a
    /// 422 (`/tls_trust`, `tidak_untuk_http`). Redirects are never followed and
    /// the egress allowlist pins the exact scheme, host and port of this URL.
    #[schema(example = "https://provider.example.go.id/api")]
    pub base_url: String,
    /// Body template. Placeholders `{{secret.X}}` must reference an existing
    /// secret; `{{endpoint.*}}` must have a literal in the endpoint config.
    #[schema(example = "{\"NIK\":\"{{input.NIK}}\",\"UID\":\"{{endpoint.USER_ID}}\"}")]
    pub body_template: String,
    /// Provider parameters plus their validation rules.
    pub parameters: Vec<ParameterRule>,
    /// Response schema (deprecated; ignored in passthrough mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub respons_skema: Option<serde_json::Value>,
    /// TLS trust setting for the provider call (ADR-0002 D5, amended
    /// 2026-11-20). `tanpa_verifikasi` skips certificate chain and host name
    /// verification (the provider is not authenticated); it takes no
    /// `tls_ca_pem` and no `tls_pin_spki` (422 `tidak_untuk_mode`), like `system`.
    /// With an `http://` `base_url` only `system` is accepted.
    pub tls_trust: TlsTrust,
    /// CA certificate bundle in PEM for `tls_trust = ca_kustom` (ADR-0002 D5).
    /// Required for `ca_kustom`, forbidden for every other mode (422
    /// `tidak_untuk_mode`). Only `CERTIFICATE` blocks are accepted: 1 to 10
    /// blocks, at most 64 KiB. Not a secret: stored in the provider config
    /// version and returned by reads.
    #[serde(default)]
    #[schema(value_type = Option<String>, max_length = 65536)]
    pub tls_ca_pem: Option<String>,
    /// SHA-256 SPKI pins for `tls_trust = pin_spki` (ADR-0002 D5): standard
    /// base64 of exactly 32 bytes each, 1 to 10 distinct pins. The pin is
    /// matched against the leaf certificate. Required for `pin_spki`,
    /// forbidden for every other mode (422 `tidak_untuk_mode`). One pin is
    /// accepted; two (old and new) are recommended for rotation.
    #[serde(default)]
    #[schema(value_type = Option<Vec<String>>, max_items = 10)]
    pub tls_pin_spki: Option<Vec<String>>,
    pub log_mode: LogMode,
    /// 1 in F0; 2 in F1. Other values are 422.
    #[schema(minimum = 1, maximum = 2, example = 1)]
    pub config_schema_version: i64,
    /// Data balikan configuration block; only valid when config_schema_version = 2 (AC-20).
    /// Ignored for version 1; required and validated for version 2.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Object)]
    pub data_balikan: Option<serde_json::Value>,
    /// Reason; required on update (written to the config audit).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 10, max_length = 500)]
    pub alasan: Option<String>,
}

/// One provider parameter with an optional validation rule (US-03). Also
/// serialized: the provider entity returns it for the edit form. The rule is
/// applied only to a value the client actually sent (non-empty); an empty
/// optional element is accepted without consulting it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ParameterRule {
    /// Parameter name stored verbatim (`USER_ID`, `TRESHOLD`, `NAMA_LGKP`).
    #[schema(example = "USER_ID")]
    pub nama: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nilai: Option<String>,
    /// The client must send this element, non-empty, when the template uses
    /// it as `{{input.NAME}}` (ADR-0002 D6, amended 2026-11-20). Defaults to
    /// `false`, which is also how documents stored before this field existed
    /// read: an optional element may be omitted or empty and renders as an
    /// empty string. Mark `NIK` (or any element the provider cannot answer
    /// without) explicitly; nothing marks it automatically.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wajib: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<RuleValidasi>,
}

/// Validation rule for a provider parameter (BRD US-03; closed `jenis`). Also
/// serialized: the provider entity returns it for the edit form.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RuleValidasi {
    pub jenis: RuleJenis,
    /// Regex pattern for `jenis = regex` (Rust `regex` syntax). It is matched
    /// against the whole value, so `\d{16}` and `^\d{16}$` are the same rule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pola: Option<String>,
    /// Allowed values for `jenis = enum`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nilai_diizinkan: Option<Vec<String>>,
    /// Minimum length in characters for `jenis = panjang`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panjang_min: Option<i64>,
    /// Maximum length in characters for `jenis = panjang`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub panjang_maks: Option<i64>,
    /// Date layout for `jenis = format_tanggal`: `yyyy`, `MM` and `dd`, each
    /// exactly once, joined by punctuation (`yyyy-MM-dd`, `dd/MM/yyyy`). Parts
    /// are zero padded and the date must exist in the calendar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_tanggal: Option<String>,
    /// Optional error message shown to the downstream client when a value
    /// breaks this rule: it becomes the `msg` of that item in the 422
    /// `errors` array and replaces the default text. It is not used for
    /// `wajib`, `tipe_salah` or `field_tak_dikenal`. Write it without the
    /// submitted value or any personal data: the text is returned as typed.
    #[serde(rename = "message", skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 1, max_length = 200, example = "NIK must be 16 digits")]
    pub pesan: Option<String>,
}

/// Provider entity (list/get/create/update/activate responses). Every field of
/// [`ProviderConfig`] except `alasan` is present, so the Web UI edit form
/// (US-01/04) can be pre-filled from a read. Secrets never appear here:
/// `body_template` only carries `{{secret.X}}` names, never secret values
/// (R-16).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Provider {
    pub provider_id: Uuid,
    /// Provider name, unique across the deployment (`provider.nama`).
    #[schema(example = "dukcapil-produksi")]
    pub nama: String,
    /// HTTP method the provider call uses (ADR-0002 D1).
    pub metode: MetodeProvider,
    /// Provider base URL: `https://` or `http://` (plain http only with
    /// `tls_trust = system`).
    #[schema(example = "https://provider.example.go.id/api")]
    pub base_url: String,
    /// Body template. Placeholders `{{secret.X}}` reference a secret by name;
    /// the value is never returned.
    #[schema(example = "{\"NIK\":\"{{input.NIK}}\",\"UID\":\"{{endpoint.USER_ID}}\"}")]
    pub body_template: String,
    /// Provider parameters plus their validation rules.
    pub parameters: Vec<ParameterRule>,
    /// Response schema (deprecated; ignored in passthrough mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub respons_skema: Option<serde_json::Value>,
    /// TLS trust setting for the provider call (ADR-0002 D5).
    pub tls_trust: TlsTrust,
    /// CA bundle in PEM, set only when `tls_trust = ca_kustom`; otherwise null.
    #[schema(value_type = Option<String>)]
    pub tls_ca_pem: Option<String>,
    /// SHA-256 SPKI pins (base64), set only when `tls_trust = pin_spki`;
    /// otherwise null.
    #[schema(value_type = Option<Vec<String>>)]
    pub tls_pin_spki: Option<Vec<String>>,
    pub log_mode: LogMode,
    /// 1 in F0; 2 in F1. Mirrors `ProviderConfig::config_schema_version`.
    #[schema(minimum = 1, maximum = 2, example = 1)]
    pub config_schema_version: i64,
    /// Data balikan configuration block, present only for documents with
    /// config_schema_version = 2. Mirrors `ProviderConfig::data_balikan` so a
    /// read pre-fills the edit form and the full-replacement PUT keeps it.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Object)]
    pub data_balikan: Option<serde_json::Value>,
    #[schema(example = 2)]
    pub provider_config_version: i64,
    pub aktif: bool,
}

/// Secret list item. The value itself is never returned.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct SecretRingkas {
    #[schema(example = "DUKCAPIL_PASSWORD")]
    pub nama: String,
    /// true: masked in UI.
    pub tersamar: bool,
    pub dipakai_oleh_provider_count: i64,
}

/// `putSecret` body; write-only value.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretNilai {
    /// Secret value; never echoed back, never logged (R-16).
    pub nilai: String,
}

/// One secret an upstream pool (account) overrides. Name and version only: the value is write-only.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UpstreamPoolSecret {
    #[schema(example = "GOOGLE_MAPS_KEY")]
    pub nama_secret: String,
    #[schema(minimum = 1)]
    pub secret_versi: i64,
    pub diubah_at: DateTime<Utc>,
}

/// The overrides of one upstream pool, and the secret names its provider's active template references
/// (so a console can show which names an account may override).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UpstreamPoolSecretDaftar {
    pub ditimpa: Vec<UpstreamPoolSecret>,
    /// `{{secret.<nama>}}` names in the `base_url` and `body_template` of the active provider configuration,
    /// sorted.
    pub dirujuk_template: Vec<String>,
}

/// Health of one upstream pool as the router tracks it (ADR-0014 D3). A pool with no recorded state is
/// `tertutup`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct KesehatanUpstreamPool {
    pub keadaan: KeadaanAkunUpstream,
    /// End of the rest or of the open period; can lie in the past while the account waits for its probe.
    /// `null` when the account is `tertutup` or has no recorded end.
    #[schema(required = true)]
    pub sampai: Option<DateTime<Utc>>,
    /// Why the state changed: `rate_limit`, `kuota_provider`, `auth` or `gagal_sementara`; `null` when none
    /// is recorded.
    #[schema(required = true)]
    pub alasan: Option<String>,
    /// Consecutive transient failures counted toward opening the breaker.
    #[schema(minimum = 0)]
    pub gagal_beruntun: i64,
}

/// Upstream pool configuration body (US-04/05; KP-01/KP-02 ranges enforced
/// server-side with 422, SHAA-280).
///
/// Ranges follow KP-01 (ADR-0001 section 5a "Parameter per upstream pool dan
/// rentangnya") exactly as decided for SHAA-280; the table lives in
/// `backend/openapi/DESIGN.md` section 3.2 and `KP01` in `api/tests.rs` asserts
/// it on the generated document.
///
/// Seven fields are **required with no default**, so the server never silently
/// picks a value the operator did not choose: `provider_id`, `jeda_min`,
/// `jeda_maks`, `ambang_berdampingan`, `kuota_harian`, `rate_limit_per_jam`, and
/// `porsi_sync`. The remaining parameters keep the KP-01 defaults.
///
/// Bounds that `minimum`/`maximum` cannot express are documented here and
/// enforced by [`UpstreamPoolConfig::validate`] (wiring into the handlers
/// follows SHAA-175):
/// - `retry_backoff_cap_detik` must be greater than or equal to
///   `retry_backoff_base_detik`;
/// - `jeda_maks` must be greater than or equal to `jeda_min`;
/// - both `jeda_min` and `jeda_maks` must be at most
///   `floor(3_600_000 / rate_limit_per_jam)` milliseconds. That is the mean
///   inter-request spacing the hourly rate limit allows, so a longer pause
///   would drop the pool below `rate_limit_per_jam` on its own. The `maximum`
///   of 60_000 below is only the static ceiling for `rate_limit_per_jam = 60`
///   and above; for example `rate_limit_per_jam = 36_000` caps both delays at
///   100 ms.
///
/// The `example` values are deliberately values a caller could send, not the
/// defaults.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpstreamPoolConfig {
    /// Account name, 1..=200 characters after trimming, unique. Optional: a create without it names the
    /// pool `upstream-<id>`, and an update without it keeps the stored name.
    #[schema(min_length = 1, max_length = 200, example = "akun-google-maps-1")]
    pub nama: Option<String>,
    pub provider_id: Uuid,
    /// Daily upstream quota, at least 1 with no upper bound (range kept as it
    /// was before SHAA-280). Required: no default, so a create must state the
    /// quota it wants.
    #[schema(minimum = 1, example = 500)]
    pub kuota_harian: i64,
    /// Upstream rate limit per hour, at least 1 with no upper bound (range kept
    /// as it was before SHAA-280). Required: no default. Also caps
    /// `jeda_min`/`jeda_maks` at `floor(3_600_000 / rate_limit_per_jam)`
    /// milliseconds.
    #[schema(minimum = 1, example = 60)]
    pub rate_limit_per_jam: i64,
    /// Sync portion of the pool, 0.0..1.0 (KP-01: `porsi_sync_maks`). Required:
    /// no default.
    #[schema(minimum = 0, maximum = 1, example = 0.1)]
    pub porsi_sync: f64,
    /// Quota reservation margin, 0.001..0.200 (KP-01). Default 0.01.
    #[schema(minimum = 0.001, maximum = 0.2, default = 0.01, example = 0.05)]
    pub margin_kuota: f64,
    /// Attempts per request, 1..=5 (KP-01). Default 3.
    #[schema(minimum = 1, maximum = 5, default = 3, example = 2)]
    pub batas_percobaan: i64,
    /// Backoff base in seconds, 1..=300 (KP-01). Default 5.
    #[schema(minimum = 1, maximum = 300, default = 5, example = 2)]
    pub retry_backoff_base_detik: i64,
    /// Backoff cap in seconds, `retry_backoff_base_detik`..=3600. The lower
    /// bound is per request, not a fixed `minimum`: `retry_backoff_cap_detik`
    /// must be greater than or equal to `retry_backoff_base_detik` (cross-field
    /// 422, see [`UpstreamPoolConfig::validate`]). Default 300.
    #[schema(minimum = 1, maximum = 3600, default = 300, example = 60)]
    pub retry_backoff_cap_detik: i64,
    /// Retry budget as a ratio of `kuota_harian`, 0.0..=0.5 (KP-01).
    /// Default 0.1.
    #[schema(minimum = 0, maximum = 0.5, default = 0.1, example = 0.5)]
    pub retry_rasio: f64,
    /// Retry budget floor per hour, 0..=10_000 (KP-01). Default 20.
    #[schema(minimum = 0, maximum = 10_000, default = 20, example = 10)]
    pub retry_min_per_jam: i64,
    pub jendela_kuota: JendelaKuota,
    /// Hour of the period reset (0..=23), interpreted in `reset_kuota_zona`.
    #[schema(minimum = 0, maximum = 23, default = 0, example = 0)]
    pub reset_kuota_jam: i64,
    /// IANA time zone; the offset is pinned to this zone (KP-02).
    #[schema(default = "Asia/Jakarta", example = "Asia/Jayapura")]
    pub reset_kuota_zona: String,
    /// Minimum inter-request delay in milliseconds, 0..=60_000 and at most
    /// `floor(3_600_000 / rate_limit_per_jam)` (cross-field 422). Required: no
    /// default.
    #[schema(minimum = 0, maximum = 60_000, example = 250)]
    pub jeda_min: i64,
    /// Maximum inter-request delay in milliseconds, 0..=60_000 and at most
    /// `floor(3_600_000 / rate_limit_per_jam)`, and never below `jeda_min`
    /// (cross-field 422). Required: no default.
    #[schema(minimum = 0, maximum = 60_000, example = 1500)]
    pub jeda_maks: i64,
    /// Concurrency threshold (`ambang berdampingan`, US-22), at least 1 with no
    /// upper bound. Required: no default.
    #[schema(minimum = 1, example = 8)]
    pub ambang_berdampingan: i64,
    /// Reason; required on update, and required with `kalender` (source of
    /// certainty of the calendar window).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 10, max_length = 500)]
    pub alasan: Option<String>,
}

/// One rejected field of a pure validator, in the shape the admin 422 body needs
/// (Addendum A §6.1, AC-7): the field, the validation code, and the numeric
/// rule parameter when the rule has one. Never the input value.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldError {
    /// Field name exactly as it appears in the JSON body and the OpenAPI schema,
    /// so a client can point at the offending member.
    pub field: &'static str,
    /// Validation code, e.g. `rentang`, `wajib`, `format`.
    pub kode: &'static str,
    /// Numeric parameter of the violated rule, if any (always a number, never
    /// the rejected input).
    pub batas: Option<f64>,
}

impl FieldError {
    fn new(field: &'static str, kode: &'static str) -> Self {
        Self {
            field,
            kode,
            batas: None,
        }
    }

    fn dengan_batas(mut self, batas: f64) -> Self {
        self.batas = Some(batas);
        self
    }
}

impl UpstreamPoolConfig {
    /// Mean inter-request spacing, in milliseconds, that `rate_limit_per_jam`
    /// allows: `floor(3_600_000 / rate_limit_per_jam)`. It is the cross-field
    /// ceiling for `jeda_min` and `jeda_maks` (KP-01, SHAA-280).
    ///
    /// Returns `None` when `rate_limit_per_jam` is not positive, because then the
    /// field's own `minimum` bound already fails and there is no meaningful
    /// ceiling to compare against.
    #[must_use]
    pub fn batas_jeda_dari_rate_limit(&self) -> Option<i64> {
        (self.rate_limit_per_jam > 0).then(|| 3_600_000 / self.rate_limit_per_jam)
    }

    /// Pure validation of every KP-01 bound, including the cross-field rules that
    /// a JSON Schema `minimum`/`maximum` cannot express (SHAA-280 AC 3).
    ///
    /// Returns every violation found, not just the first, so a client can fix the
    /// whole body in one round trip. An empty `Ok(())` means the body is valid.
    /// Field bounds are checked here as well as in the schema, so this function is
    /// self-contained: a caller can rely on it alone.
    ///
    /// No I/O and no environment access, which is what makes it unit-testable and
    /// what later lets the handler call it unchanged (SHAA-175).
    pub fn validate(&self) -> Result<(), Vec<FieldError>> {
        let mut errors = Vec::new();

        // Single-field ranges (KP-01 + Sisipan H for the jeda triad).
        rentang_min(&mut errors, "kuota_harian", self.kuota_harian, 1);
        rentang_min(
            &mut errors,
            "rate_limit_per_jam",
            self.rate_limit_per_jam,
            1,
        );
        rentang(&mut errors, "batas_percobaan", self.batas_percobaan, 1, 5);
        rentang(
            &mut errors,
            "retry_backoff_base_detik",
            self.retry_backoff_base_detik,
            1,
            300,
        );
        rentang(
            &mut errors,
            "retry_backoff_cap_detik",
            self.retry_backoff_cap_detik,
            1,
            3_600,
        );
        rentang_pecahan(&mut errors, "retry_rasio", self.retry_rasio, 0.0, 0.5);
        rentang(
            &mut errors,
            "retry_min_per_jam",
            self.retry_min_per_jam,
            0,
            10_000,
        );
        rentang(&mut errors, "jeda_min", self.jeda_min, 0, 60_000);
        rentang(&mut errors, "jeda_maks", self.jeda_maks, 0, 60_000);
        // `ambang_berdampingan` has no upper bound (Shu, SHAA-280).
        rentang_min(
            &mut errors,
            "ambang_berdampingan",
            self.ambang_berdampingan,
            1,
        );
        rentang_pecahan(&mut errors, "margin_kuota", self.margin_kuota, 0.001, 0.2);
        rentang(&mut errors, "reset_kuota_jam", self.reset_kuota_jam, 0, 23);
        rentang_pecahan(&mut errors, "porsi_sync", self.porsi_sync, 0.0, 1.0);

        // Cross-field: the retry cap never undershoots the base.
        if self.retry_backoff_cap_detik < self.retry_backoff_base_detik {
            errors.push(
                FieldError::new("retry_backoff_cap_detik", "rentang")
                    .dengan_batas(self.retry_backoff_base_detik as f64),
            );
        }

        // Cross-field: the maximum delay never undershoots the minimum delay.
        if self.jeda_maks < self.jeda_min {
            errors.push(FieldError::new("jeda_maks", "rentang").dengan_batas(self.jeda_min as f64));
        }

        // Cross-field: both delays respect the interval the hourly rate limit
        // leaves between requests.
        if let Some(batas) = self.batas_jeda_dari_rate_limit() {
            if self.jeda_min > batas {
                errors.push(FieldError::new("jeda_min", "rentang").dengan_batas(batas as f64));
            }
            if self.jeda_maks > batas {
                errors.push(FieldError::new("jeda_maks", "rentang").dengan_batas(batas as f64));
            }
        }

        // One error per field: static bounds are checked first, so a field that
        // is already out of its own range is not reported a second time by a
        // cross-field rule that the same bad value also breaks.
        let mut dilaporkan: Vec<&'static str> = Vec::new();
        errors.retain(|e| {
            if dilaporkan.contains(&e.field) {
                false
            } else {
                dilaporkan.push(e.field);
                true
            }
        });

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

/// `batas` carries the bound the value broke, so the 422 says which rule
/// parameter failed without repeating the rejected value (AC-7).
fn rentang(errors: &mut Vec<FieldError>, field: &'static str, nilai: i64, min: i64, max: i64) {
    if nilai < min {
        errors.push(FieldError::new(field, "rentang").dengan_batas(min as f64));
    } else if nilai > max {
        errors.push(FieldError::new(field, "rentang").dengan_batas(max as f64));
    }
}

fn rentang_min(errors: &mut Vec<FieldError>, field: &'static str, nilai: i64, min: i64) {
    if nilai < min {
        errors.push(FieldError::new(field, "rentang").dengan_batas(min as f64));
    }
}

fn rentang_pecahan(
    errors: &mut Vec<FieldError>,
    field: &'static str,
    nilai: f64,
    min: f64,
    max: f64,
) {
    // NaN is not expressible in JSON, but it is in Rust: reject it rather than
    // letting a comparison that is always false slip through.
    if !nilai.is_finite() || nilai < min {
        errors.push(FieldError::new(field, "rentang").dengan_batas(min));
    } else if nilai > max {
        errors.push(FieldError::new(field, "rentang").dengan_batas(max));
    }
}

/// Upstream pool entity (list/get/create/update/activate responses). Every field
/// of [`UpstreamPoolConfig`] except `alasan` is present, so the Web UI edit form
/// (US-04/05) can be pre-filled from a read: the `PUT` is a full replacement and
/// a missing field would be submitted as a default, silently overwriting the
/// current configuration.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UpstreamPool {
    pub upstream_pool_id: Uuid,
    /// Account name (ADR-0014 D1); `upstream-<id>` until an admin sets one.
    #[schema(example = "akun-google-maps-1")]
    pub nama: String,
    pub provider_id: Uuid,
    // Stored values, so no `default` here: a read never reports what a create
    // would have used (SHAA-280 scopes the KP-01 ranges/defaults to the body).
    #[schema(minimum = 1, example = 500)]
    pub kuota_harian: i64,
    #[schema(minimum = 1, example = 60)]
    pub rate_limit_per_jam: i64,
    /// Sync portion of the pool, 0.0..1.0.
    #[schema(minimum = 0, maximum = 1, example = 0.1)]
    pub porsi_sync: f64,
    /// 0.001..0.200 (KP-01).
    #[schema(minimum = 0.001, maximum = 0.2, example = 0.05)]
    pub margin_kuota: f64,
    /// 1..5 attempts (KP-01).
    #[schema(minimum = 1, maximum = 5, example = 3)]
    pub batas_percobaan: i64,
    #[schema(example = 2)]
    pub retry_backoff_base_detik: i64,
    #[schema(example = 60)]
    pub retry_backoff_cap_detik: i64,
    #[schema(example = 0.5)]
    pub retry_rasio: f64,
    #[schema(example = 10)]
    pub retry_min_per_jam: i64,
    pub jendela_kuota: JendelaKuota,
    /// Hour of the period reset (0..23), interpreted in `reset_kuota_zona`.
    #[schema(minimum = 0, maximum = 23, example = 0)]
    pub reset_kuota_jam: i64,
    /// IANA time zone; the offset is pinned to this zone (KP-02).
    #[schema(example = "Asia/Jakarta")]
    pub reset_kuota_zona: String,
    /// Minimum inter-request delay in milliseconds.
    #[schema(example = 200)]
    pub jeda_min: i64,
    /// Maximum inter-request delay in milliseconds.
    #[schema(example = 800)]
    pub jeda_maks: i64,
    /// Concurrency threshold (`ambang berdampingan`).
    #[schema(example = 4)]
    pub ambang_berdampingan: i64,
    pub aktif: bool,
}

/// One route of a downstream pool in a create/update body (ADR-0014 D11): the
/// account (upstream pool), where it sits in the order or how heavy it is, a
/// soft switch, and the allocation of that route.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RuteConfig {
    pub upstream_pool_id: Uuid,
    /// 1..=100; 1 is tried first under `urutan`. Default 1.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 100, example = 1)]
    pub prioritas_rute: Option<i64>,
    /// 1..=1000; read only under `berbobot`. Default 1.
    #[serde(default)]
    #[schema(minimum = 1, maximum = 1000, example = 1)]
    pub bobot: Option<i64>,
    /// Soft switch: `false` takes the account out of this downstream pool's
    /// rotation without closing or moving any request (not a K-20 deactivation).
    /// Default `true`.
    #[serde(default)]
    pub aktif: Option<bool>,
    /// Allocation of this route (ADR-0006 D2). Only a downstream pool with a
    /// single route may carry one; with two or more routes it is refused (422
    /// `multi_route_allocation_unsupported`, ADR-0014 D12).
    #[serde(default)]
    pub alokasi_jenis: Option<AlokasiJenis>,
    #[serde(default)]
    #[schema(minimum = 0.01, example = 25.0)]
    pub alokasi_nilai: Option<f64>,
    #[serde(default)]
    pub sifat: Option<SifatAlokasi>,
    /// As on the legacy body: must be `true` (or absent) for a route without
    /// allocation; absent with an allocation means `false`.
    #[serde(default)]
    pub boleh_pinjam: Option<bool>,
}

/// One route of a downstream pool as read back.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Rute {
    pub upstream_pool_id: Uuid,
    #[schema(minimum = 1, maximum = 100, example = 1)]
    pub prioritas_rute: i64,
    #[schema(minimum = 1, maximum = 1000, example = 1)]
    pub bobot: i64,
    /// Soft switch of the route; `false` = out of rotation.
    pub aktif: bool,
    pub alokasi_jenis: Option<AlokasiJenis>,
    pub alokasi_nilai: Option<f64>,
    pub sifat: Option<SifatAlokasi>,
    pub boleh_pinjam: bool,
}

/// Downstream pool create/update body. Mode is not here: the path decides it
/// (a downstream pool serves both `/sync` and `/async`). `prioritas` is derived
/// by the allocation and never writable.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DownstreamPoolConfig {
    /// Pool name; unique across downstream pools (schema `NOT NULL UNIQUE`).
    #[schema(example = "BGN MPM")]
    pub nama: String,
    /// Queue TTL in seconds; default 86_400 (24 hours). Column
    /// `ttl_antrean_detik`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, example = 86400)]
    pub ttl_antrean_detik: Option<i64>,
    /// Legacy shape: exactly one upstream pool, with the flat allocation fields
    /// below. Still accepted; send either this or `rute`, never both (422
    /// `not_allowed`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(min_items = 1, max_items = 1)]
    pub upstream_pool_ids: Option<Vec<Uuid>>,
    /// The routes of this downstream pool, one per account (ADR-0014 D11): 1 to
    /// 10 entries, all upstream pools of one provider when there are two or more
    /// (422 `provider_mismatch`). At least one route must be `aktif`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(min_items = 1, max_items = 10)]
    pub rute: Option<Vec<RuteConfig>>,
    /// How requests are spread over the routes; default `urutan`. A PUT is a full
    /// replacement, so an absent value resets it to `urutan`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategi_rute: Option<StrategiRute>,
    /// Legacy shape only: allocation of the single route (ADR-0006 D2); absent or
    /// `null` = no allocation, the route then only uses the unallocated
    /// remainder. `alokasi_jenis`, `alokasi_nilai` and `sifat` are all set or all
    /// absent. With `rute`, set these per route instead.
    #[serde(default)]
    pub alokasi_jenis: Option<AlokasiJenis>,
    /// `exact`: whole number >= 1 per period; `persen`: 0.01..=100.00 of the
    /// upstream pool's effective quota. The sum over the routes of one upstream
    /// pool may not exceed its effective quota (422 `alokasi_kelebihan`, `batas`
    /// = the excess).
    #[serde(default)]
    #[schema(minimum = 0.01, example = 25.0)]
    pub alokasi_nilai: Option<f64>,
    #[serde(default)]
    pub sifat: Option<SifatAlokasi>,
    /// Whether the pool may borrow from the remainder and from shareable
    /// budgets. Must be `true` (or absent) for a route without allocation;
    /// absent with an allocation means `false`.
    #[serde(default)]
    pub boleh_pinjam: Option<bool>,
    /// Reason; required on update.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 10, max_length = 500)]
    pub alasan: Option<String>,
}

/// Downstream pool entity. `prioritas` is derived by the allocation: read-only
/// here, always 1 in F0.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DownstreamPool {
    pub downstream_pool_id: Uuid,
    pub nama: String,
    pub ttl_antrean_detik: i64,
    /// Every route's upstream pool, in the order of `rute`.
    pub upstream_pool_ids: Vec<Uuid>,
    pub strategi_rute: StrategiRute,
    /// The routes ordered by `(prioritas_rute, upstream_pool_id)`.
    pub rute: Vec<Rute>,
    /// Flat allocation of the route when there is exactly one; `null` for a pool
    /// with two or more routes (read it per route in `rute`).
    pub alokasi_jenis: Option<AlokasiJenis>,
    pub alokasi_nilai: Option<f64>,
    pub sifat: Option<SifatAlokasi>,
    pub boleh_pinjam: bool,
    /// Derived priority; read-only, always 1 in F0.
    #[schema(example = 1, read_only)]
    pub prioritas: i64,
    pub aktif: bool,
}

/// Client configuration body (US-02; L-04 limiter ranges).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientConfig {
    #[schema(example = "BGN MPM Production")]
    pub nama: String,
    /// 1..=1000, default 20 (L-04).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 1000, example = 20)]
    pub limiter_penolakan_burst: Option<i64>,
    /// 0.10..=100.00 per second, default 1.00 (L-04).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 0.1, maximum = 100.0, example = 1.0)]
    pub limiter_penolakan_isi_ulang_per_detik: Option<f64>,
    /// Reason; required when changing the limiter.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 10, max_length = 500)]
    pub alasan: Option<String>,
}

/// Client entity.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Client {
    pub client_id: Uuid,
    #[schema(example = "BGN MPM Production")]
    pub nama: String,
    pub limiter_penolakan_burst: i64,
    pub limiter_penolakan_isi_ulang_per_detik: f64,
    pub aktif: bool,
}

/// `setClientEndpoints` body and `getClientEndpoints` response (U-7 shape), so
/// the GET result can be fed back to the PUT.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientEndpoints {
    /// Complete assignment; replaces the previous set. An empty set revokes
    /// every assignment, so the client then receives 404 from every endpoint.
    #[schema(min_items = 0)]
    pub endpoint_ids: Vec<Uuid>,
}

/// Credential entity (list response; no hash is ever returned).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Credential {
    pub credential_id: Uuid,
    pub jenis: JenisKredensial,
    pub status: StatusKredensial,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kedaluwarsa_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dicabut_at: Option<DateTime<Utc>>,
}

/// `createCredential` body (contract section 3.1b). Default and maximum
/// expiry 365 days.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CredentialCreate {
    pub jenis: JenisKredensial,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kedaluwarsa_at: Option<DateTime<Utc>>,
}

/// Secret response; returned exactly once, `no-store`.
#[derive(Clone, Serialize, ToSchema)]
pub struct CredentialSecret {
    pub credential_id: Uuid,
    pub client_id: Uuid,
    /// Client secret: 256-bit base64url. API key: the full string
    /// `pr_<credential_id 32 hex>_<secret 256-bit base64url>` (ADR-0001 5a.5,
    /// SHAA-198 U-13). Never returned again (contract 3.1b).
    #[schema(
        example = "pr_0193b8a27c4e7d108a3f5e6b7c8d9e0f_2fJ8N0qk0e6h7h0F1D2J3k4L5m6N7o8P9Q0r1S2t3U4"
    )]
    pub secret: String,
    pub kedaluwarsa_at: Option<DateTime<Utc>>,
}

/// Webhook configuration view; the secret itself is never returned.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WebhookConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
    pub aktif: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_versi: Option<i64>,
}

/// `putWebhookConfig` body (US-06). The URL must use `http` or `https` (owner decision 2026-11-24; plain
/// http is a security relaxation: NIK travels without TLS). With `aktif: true` its host must also be
/// allowlisted (checked on save and on send); `aktif: false` skips the allowlist so a webhook can always
/// be turned off.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct WebhookConfigPut {
    #[schema(example = "https://mpm.example.go.id/webhook/poolrouter")]
    pub webhook_url: String,
    pub aktif: bool,
}

/// Rotated webhook secret; returned exactly once (F-5). Creating the first
/// secret sets `secret_versi: 1`.
#[derive(Clone, Serialize, ToSchema)]
pub struct WebhookSecret {
    pub secret_versi: i64,
    /// `whsec_` + 32-byte base64 (Standard Webhooks).
    #[schema(example = "whsec_<secret-contoh-bukan-nilai-nyata>")]
    pub secret: String,
}

/// One webhook delivery (US-06).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WebhookLog {
    pub request_id: Uuid,
    pub sent_at: DateTime<Utc>,
    pub hasil: HasilWebhook,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_class: Option<KelasErrorWebhook>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secret_versi: Option<i64>,
}

/// One allowlist entry (US-06).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AllowlistEntry {
    #[schema(example = "mpm.example.go.id")]
    pub domain: String,
    pub aktif: bool,
}

/// `putWebhookAllowlistEntry` body.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AllowlistPut {
    pub aktif: bool,
}

/// Endpoint entity.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Endpoint {
    pub endpoint_id: Uuid,
    /// Read-only here; set through `nama` on create and update.
    #[schema(min_length = 1, max_length = 80, example = "dukcapil-sync-utama")]
    pub nama: String,
    pub provider_id: Uuid,
    pub downstream_pool_id: Uuid,
    /// Literal parameters, including `TRESHOLD` (BGN mandate).
    pub parameter_literal: BTreeMap<String, String>,
    /// Never looser than the provider's `log_mode`.
    pub log_mode: LogMode,
    /// Metadata field definitions; Dukcapil endpoints must include
    /// `status_penerima_manfaat` (M-R1).
    pub metadata_fields: Vec<MetadataFieldDef>,
    /// Fixed 1 in F0.
    #[schema(minimum = 1, maximum = 1, example = 1)]
    pub config_schema_version: i64,
    #[schema(example = 3)]
    pub endpoint_config_version: i64,
    pub aktif: bool,
}

/// Endpoint configuration body (US-15; M-R1).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EndpointConfig {
    /// Human-readable name that tells two endpoints apart in the admin UI. Optional: when absent
    /// on create the server uses `endpoint-<endpoint_id>`, and when absent on update the existing
    /// name is kept. 1 to 80 characters after trimming, no control characters. Names are globally
    /// unique; a name already in use is a 422.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 1, max_length = 80, example = "dukcapil-sync-utama")]
    pub nama: Option<String>,
    pub provider_id: Uuid,
    pub downstream_pool_id: Uuid,
    /// Literal parameters, including `TRESHOLD` (BGN mandate).
    pub parameter_literal: BTreeMap<String, String>,
    /// Never looser than the provider's `log_mode` (`full_payload` on a
    /// `metadata_only` provider is 422).
    pub log_mode: LogMode,
    /// Metadata field definitions; Dukcapil endpoints must include
    /// `status_penerima_manfaat` (M-R1).
    pub metadata_fields: Vec<MetadataFieldDef>,
    /// Fixed 1 in F0.
    #[schema(minimum = 1, maximum = 1, example = 1)]
    pub config_schema_version: i64,
    /// Reason; required on update.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(min_length = 10, max_length = 500)]
    pub alasan: Option<String>,
}

/// Metadata field definition (US-15). Also serialized: the endpoint entity
/// returns it so the edit form can be pre-filled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct MetadataFieldDef {
    /// `^[a-z][a-z0-9_]*$`, at most 64 characters.
    #[schema(example = "status_penerima_manfaat", max_length = 64)]
    pub nama_field: String,
    pub tipe: TipeMetadata,
    pub wajib: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nilai_diizinkan: Option<Vec<String>>,
    /// Validation rule reference, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aturan_validasi: Option<String>,
    /// Classification (`Rahasia` fields are never logged or sent to callbacks).
    pub klasifikasi: KlasifikasiMetadata,
    /// Whether the field is sent to the data-balikan callback.
    pub kirim_ke_data_balikan: bool,
    pub deskripsi: String,
}

/// K-20 preview (section 3a; no request_id, NIK or payload). Upstream pool
/// previews add the last-active-upstream detail (section 3a.10).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PratinjauK20 {
    pub akan_cancelled: i64,
    pub akan_failed: i64,
    /// Upstream pool previews only: waiting requests that would move to another active account of their downstream
    /// pool instead of being closed (ADR-0014 D14). They are not counted in the two numbers above.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub akan_dipindah: Option<i64>,
    pub dihitung_pada: DateTime<Utc>,
    /// Upstream pool previews only: downstream pools whose last active
    /// upstream is this pool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_aktif_terakhir_untuk: Option<Vec<UpstreamAktifTerakhir>>,
    /// Upstream pool previews only: number of downstream pools allocated.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dipakai_oleh_downstream_pool_count: Option<i64>,
}

/// Last-active-upstream detail in a preview (section 3a.10).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct UpstreamAktifTerakhir {
    pub downstream_pool_id: Uuid,
    pub nama: String,
}

/// K-20 execution result; the same numbers go to the config audit.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct HasilK20 {
    pub jumlah_cancelled: i64,
    pub jumlah_failed: i64,
    /// Upstream pool deactivations only: requests moved to another active account, not closed (ADR-0014 D14). The
    /// same number goes to `audit_konfigurasi.jumlah_dipindah`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jumlah_dipindah: Option<i64>,
    pub dilakukan_pada: DateTime<Utc>,
}

/// Reason body for deactivate/revoke (K-20).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AlasanK20 {
    #[schema(
        min_length = 10,
        max_length = 500,
        example = "Kontrak client berakhir."
    )]
    pub alasan: String,
}

/// One quota tracker row (US-12; KP-07: numbers from the DB, not Redis).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct KuotaTracker {
    pub upstream_pool_id: Uuid,
    pub periode_mulai: DateTime<Utc>,
    pub periode_selesai: DateTime<Utc>,
    pub kuota_harian: i64,
    pub kuota_efektif: i64,
    pub terpakai_periode: i64,
    pub sisa_periode: i64,
    pub porsi_sync_maks: i64,
    pub terpakai_sync_jam_berjalan: i64,
    pub terpakai_jam_berjalan: i64,
    pub rate_limit_per_jam: i64,
    pub dihitung_pada: DateTime<Utc>,
}

// ---------------------------------------------------------------------------
// Dashboard and alert thresholds (F1 monitoring, ADR-0006 section 7)
// ---------------------------------------------------------------------------

/// `getDashboard` response (US-11). Every number is read from Prometheus with
/// fixed queries (ADR-0006 section 7 item 1). A series with no data is `null`,
/// never 0: the Web UI shows "data tidak tersedia" for it. Quota is not repeated
/// here; it lives at `/admin/v1/kuota` (`getQuotaTracker`).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Dashboard {
    pub rentang: RentangDashboard,
    pub dihitung_pada: DateTime<Utc>,
    /// `true` bila status kesehatan akun dari Redis berhasil dibaca; `false`
    /// saat Redis tidak tersedia (kolom kesehatan akun bernilai `null`,
    /// metrik lalu lintas PostgreSQL tetap tersedia).
    pub redis_tersedia: bool,
    pub filter_opsi: DashboardFilterOpsi,
    pub ringkasan: DashboardRingkasan,
    pub deret_waktu: Vec<DashboardTitikWaktu>,
    /// Every upstream pool, by name.
    pub upstream_pools: Vec<DashboardUpstreamPool>,
    pub rincian_masalah: DashboardRincianMasalah,
    pub masalah_terbaru: Vec<DashboardMasalahItem>,
    pub antrean: DashboardAntrean,
    pub webhook: DashboardWebhook,
    /// Messages in the dead-letter queues; `null` when unavailable.
    #[schema(required = true)]
    pub dlq_pesan: Option<i64>,
    pub data_balikan: DashboardDataBalikan,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardOpsiItem {
    pub id: Uuid,
    pub nama: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardFilterOpsi {
    pub clients: Vec<DashboardOpsiItem>,
    pub upstream_pools: Vec<DashboardOpsiItem>,
    pub endpoints: Vec<DashboardOpsiItem>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardRingkasan {
    pub total_permintaan: i64,
    pub total_percobaan: i64,
    pub berhasil: i64,
    pub gagal_upstream: i64,
    pub ditolak_gerbang: i64,
    #[schema(required = true)]
    pub tingkat_berhasil_persen: Option<f64>,
    #[schema(required = true)]
    pub latensi_p50_ms: Option<i64>,
    #[schema(required = true)]
    pub latensi_p95_ms: Option<i64>,
    pub antrean_aktif: i64,
    #[schema(required = true)]
    pub dlq_pesan: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardTitikWaktu {
    pub bucket_at: DateTime<Utc>,
    pub berhasil: i64,
    pub gagal_provider: i64,
    pub gagal_jaringan: i64,
    pub ditolak_gerbang: i64,
    #[schema(required = true)]
    pub latensi_p50_ms: Option<i64>,
    #[schema(required = true)]
    pub latensi_p95_ms: Option<i64>,
}

/// One upstream pool on the dashboard. Counts cover the `rentang` window.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardUpstreamPool {
    pub upstream_pool_id: Uuid,
    pub nama: String,
    /// Upstream attempts in the window.
    #[schema(required = true)]
    pub percobaan: Option<i64>,
    pub berhasil: i64,
    pub http_2xx: i64,
    pub http_4xx: i64,
    pub http_5xx: i64,
    pub tanpa_http: i64,
    #[schema(required = true)]
    pub tingkat_berhasil_persen: Option<f64>,
    #[schema(required = true)]
    pub latensi_p95_ms: Option<i64>,
    /// Failed attempts by error class.
    #[schema(required = true)]
    pub galat: Option<Vec<DashboardGalat>>,
    pub antrean: DashboardAntrean,
    /// Age in seconds of the oldest request still waiting (`queued` or
    /// `dispatched`); `null` when queue is empty.
    #[schema(required = true)]
    pub umur_tertua_detik: Option<f64>,
    /// Health state of the account (ADR-0014 D3); `null` when Redis is unavailable.
    #[schema(required = true)]
    pub keadaan: Option<KeadaanAkunUpstream>,
    #[schema(required = true)]
    pub pulih_pada: Option<DateTime<Utc>>,
    #[schema(required = true)]
    pub gagal_beruntun: Option<i64>,
    #[schema(required = true)]
    pub galat_terakhir: Option<String>,
    /// Reserved for route-selection share; `null` when not tracked.
    #[schema(required = true)]
    pub rute_dipilih: Option<i64>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardRincianMasalah {
    pub per_client: Vec<DashboardMasalahClient>,
    pub per_status_http: Vec<DashboardMasalahHttp>,
    pub per_alasan_tolak: Vec<DashboardMasalahTolak>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardMasalahClient {
    pub client_id: Uuid,
    pub client_nama: String,
    pub total: i64,
    pub gagal_upstream: i64,
    pub ditolak_gerbang: i64,
    pub tingkat_galat_persen: f64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardMasalahHttp {
    #[schema(required = true)]
    pub provider_http_status: Option<i32>,
    #[schema(required = true)]
    pub error_class: Option<String>,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardMasalahTolak {
    pub reject_reason: String,
    #[schema(required = true)]
    pub reject_http_status: Option<i32>,
    pub jumlah: i64,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardMasalahItem {
    pub waktu: DateTime<Utc>,
    pub jenis: JenisMasalahDashboard,
    #[schema(required = true)]
    pub kode_transaksi: Option<Uuid>,
    pub queue_id: Uuid,
    pub client_id: Uuid,
    pub client_nama: String,
    pub endpoint_id: Uuid,
    #[schema(required = true)]
    pub upstream_pool_id: Option<Uuid>,
    #[schema(required = true)]
    pub upstream_pool_nama: Option<String>,
    #[schema(required = true)]
    pub http_status: Option<i32>,
    pub ringkasan_galat: String,
    #[schema(required = true)]
    pub duration_ms: Option<i32>,
    pub mode: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardGalat {
    pub error_class: KelasErrorUpstream,
    /// Failed attempts of this class in the window (at least 1).
    pub jumlah: i64,
}

/// Requests per internal status; each `null` when unavailable.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardAntrean {
    #[schema(required = true)]
    pub queued: Option<i64>,
    #[schema(required = true)]
    pub dispatched: Option<i64>,
    #[schema(required = true)]
    pub in_flight: Option<i64>,
}

/// Webhook deliveries in the window by outcome (`HasilWebhook`); each `null`
/// without data.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardWebhook {
    #[schema(required = true)]
    pub terkirim: Option<i64>,
    #[schema(required = true)]
    pub gagal_http: Option<i64>,
    #[schema(required = true)]
    pub gagal_jaringan: Option<i64>,
    #[schema(required = true)]
    pub ditolak_allowlist: Option<i64>,
    #[schema(required = true)]
    pub gagal_internal: Option<i64>,
}

/// Data balikan backlog and failures; each `null` without data.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DashboardDataBalikan {
    /// Requests waiting to be composed into a batch.
    #[schema(required = true)]
    pub tertunda: Option<i64>,
    /// Batches that ended `gagal_permanen` in the window.
    #[schema(required = true)]
    pub gagal_permanen: Option<i64>,
}

/// One alert threshold (ADR-0006 section 7 item 3). The controller exports `nilai`
/// as `poolrouter_ambang_alert{nama}`; the static Prometheus rules compare metrics
/// with it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AmbangAlert {
    pub nama: AmbangAlertNama,
    pub nilai: f64,
    pub satuan: SatuanAmbang,
    /// Lowest value `updateAlertThreshold` accepts.
    pub batas_min: f64,
    /// Highest value `updateAlertThreshold` accepts.
    pub batas_maks: f64,
    pub diubah_at: DateTime<Utc>,
}

/// `updateAlertThreshold` body. `nilai` must be a whole number for `dlq_pesan`,
/// `kredensial_sisa_hari` and `admin_mfa_aktif_min`, and a ratio with at most two
/// decimals for `kuota_peringatan` and `kuota_kritis` (`kuota_peringatan` stays
/// below `kuota_kritis`). `alasan` is 10 to 500 characters.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AmbangAlertPut {
    pub nilai: f64,
    #[schema(
        min_length = 10,
        max_length = 500,
        example = "Menyesuaikan dengan kapasitas kuota baru"
    )]
    pub alasan: String,
}

// ---------------------------------------------------------------------------
// Log, audit akses, ekspor schemas (US-14, 16; ADR-0003 section 3.6)
// ---------------------------------------------------------------------------

/// `searchLog` body (POST so filters stay out of the access log). Time range
/// required. NIK or NIK fragments in any parameter are 403
/// `nik_search_forbidden` (US-16).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct LogCariRequest {
    pub dari: DateTime<Utc>,
    pub sampai: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kode_transaksi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_id: Option<Uuid>,
    /// `berhasil` | `gagal_provider` | `gagal_jaringan` | `tidak_diketahui`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_akses: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_pool_id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_http_status: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kursor: Option<String>,
}

/// One log row (US-14). `nik` is masked by the server for OP; never the
/// client (U-1).
#[derive(Clone, Serialize, ToSchema)]
pub struct LogBaris {
    /// Masked for OP: `************1234`; full for auditor searches.
    #[schema(example = "************1234")]
    pub nik: String,
    pub requested_at: DateTime<Utc>,
    pub status_akses: String,
    pub kode_transaksi: String,
    pub queue_id: Uuid,
    pub client_id: Uuid,
    /// Client name joined by the server (F-4); UI needs it for pagination.
    #[schema(example = "BGN MPM Production")]
    pub client_nama: String,
    /// The provider the attempt went to. The auditor console prefills the archive restore form with it.
    pub provider_id: Uuid,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_pool_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream_pool_nama: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_http_status: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_class: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt_no: Option<i32>,
    /// `online`: the live table. `arsip`: a row a restore of the caller's own made searchable (BE-4); only
    /// `searchLogByNik` ever answers `arsip`.
    pub sumber: SumberLog,
}

/// Paginated log result.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LogPage {
    pub baris: Vec<LogBaris>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kursor: Option<String>,
    /// true: the searched range starts before the online window (`retensi_online_hari`, 90 days by default
    /// [asumsi Q-02]), so older rows live in the archive. They appear in `searchLogByNik` only once a restore of the
    /// caller's own (`createArsipRestore`) is `siap`.
    pub di_luar_retensi_online: bool,
}

/// `createArsipRestore` body (auditor only): ask for archived `transaction_log` rows of one provider to be copied
/// into a temporary, auditor-only store (14 days) so `searchLogByNik` can find them. With a `nik` the range may be
/// up to 12 months and only that NIK's rows are restored; without one it is at most 7 days and every row is restored
/// (both limits are platform settings, `restore_rentang_*`). The NIK is hashed in the server and never stored or
/// queued in clear text: the request keeps its keyed HMAC and its last four digits.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ArsipRestoreRequest {
    pub provider_id: Uuid,
    /// First WIB date of the range, inclusive.
    pub dari: chrono::NaiveDate,
    /// Last WIB date of the range, inclusive; not before `dari`.
    pub sampai: chrono::NaiveDate,
    /// Exact 16 digits. Optional: omitted means a full restore of the (short) range.
    #[schema(pattern = "^[0-9]{16}$", example = "3175000000000001")]
    #[serde(default)]
    pub nik: Option<String>,
    #[schema(min_length = 10, max_length = 500, example = "Audit aduan W-2026-07.")]
    pub alasan: String,
}

/// `createArsipRestore` answer: the request is queued (202), the restore runs in the background.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ArsipRestoreDiterima {
    pub restore_id: Uuid,
    /// Always `antre` here.
    pub status: StatusRestore,
}

/// One restore request of the caller. Never carries the NIK or its HMAC, only the masked form.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ArsipRestoreItem {
    pub restore_id: Uuid,
    pub provider_id: Uuid,
    pub dari: chrono::NaiveDate,
    pub sampai: chrono::NaiveDate,
    /// `************1234`; absent for a full restore, and after the request expired (the pseudonyms are emptied).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(example = "************1234")]
    pub nik_tersamar: Option<String>,
    pub status: StatusRestore,
    pub diminta_at: DateTime<Utc>,
    /// When the rows became searchable (`siap` and later).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub siap_at: Option<DateTime<Utc>>,
    /// When the restored rows are removed (14 days after `siap_at` by default).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kedaluwarsa_at: Option<DateTime<Utc>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jumlah_baris_pulih: Option<i64>,
    /// Short code of the last failure (`gagal` only), for example `kek_tidak_membuka`; never row content.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_terakhir: Option<String>,
}

/// The caller's own restore requests, newest first.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ArsipRestorePage {
    pub baris: Vec<ArsipRestoreItem>,
    /// Cursor for the next page (`<unix microseconds>_<restore id>` of the last row shown, so it names a time and a
    /// request of the caller's own, nothing else); pass it back as `kursor`. Absent on the last page. A value that does not
    /// parse is a 422 on `kursor`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kursor: Option<String>,
}

/// One provider as the auditor console lists it (id and name only).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProviderAuditor {
    pub provider_id: Uuid,
    #[schema(example = "Dukcapil")]
    pub nama: String,
}

/// Every provider, by name. An auditor reads it to choose the provider of an archive restore.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProviderAuditorPage {
    pub baris: Vec<ProviderAuditor>,
}

/// Full one-entry log row (US-14). Masked for OP.
#[derive(Clone, Serialize, ToSchema)]
pub struct LogEntry {
    #[schema(example = "************1234")]
    pub nik: String,
    pub requested_at: DateTime<Utc>,
    pub status_akses: String,
    pub kode_transaksi: String,
    pub queue_id: Uuid,
    pub client_id: Uuid,
    #[schema(example = "BGN MPM Production")]
    pub client_nama: String,
}

/// `searchLogByNik` body (auditor only; exact 16-digit NIK, no wildcard or
/// prefix). One `audit_akses` `cari_nik` row per call, including page turns
/// and empty results.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NikCariRequest {
    #[schema(pattern = "^[0-9]{16}$", example = "3175000000000001")]
    pub nik: String,
    pub dari: DateTime<Utc>,
    pub sampai: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kursor: Option<String>,
    #[schema(min_length = 10, max_length = 500, example = "Audit aduan W-2026-07.")]
    pub alasan: String,
}

/// `openPayload` body (auditor only; exactly one of `request_id` or
/// `kode_transaksi`).
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct PayloadOpenRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kode_transaksi: Option<String>,
    #[schema(
        min_length = 10,
        max_length = 500,
        example = "Riset banding aduan W-2026-07."
    )]
    pub alasan: String,
}

/// Payload view opened by an auditor (US-16). One `lihat_payload` row per
/// opening; no cache.
#[derive(Clone, Serialize, ToSchema)]
pub struct PayloadView {
    pub request_id: Uuid,
    pub kode_transaksi: String,
    pub status_akses: String,
    pub requested_at: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hasil: Option<serde_json::Value>,
}

/// `exportLogAuditor` body (R-18). Above 10,000 rows: 422
/// `export_too_large` without a file and with a `ditolak` audit row.
#[derive(Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EksporRequest {
    #[schema(pattern = "^[0-9]{16}$", example = "3175000000000001")]
    pub nik: String,
    pub dari: DateTime<Utc>,
    pub sampai: DateTime<Utc>,
    #[schema(min_length = 10, max_length = 500, example = "Ekspor audit Q4 2026.")]
    pub alasan: String,
}

/// `searchAuditAkses` body (auditor only; range max 31 days). Rows carry no
/// `nik_hmac`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditCariRequest {
    pub dari: DateTime<Utc>,
    pub sampai: DateTime<Utc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pengguna_id: Option<Uuid>,
    /// Action filter. Values of `audit_akses.aksi`: `lihat_log`, `cari_log`, `cari_nik`,
    /// `lihat_payload`, `ekspor`, `lihat_audit`, `restore_arsip`, `ubah_peran`, `forbidden`,
    /// `minta_restore`, `terbit_kode_daftar`, `daftar_mfa`, `bootstrap_mfa`, `pakai_kode_pemulihan`,
    /// `reset_mfa`, `reset_mfa_darurat`, `nonaktifkan_mfa`, `ganti_kode_pemulihan`, `verifikasi_mfa`,
    /// `tautkan_sso`, `lepas_sso`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aksi: Option<String>,
    /// `berhasil` | `ditolak`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hasil: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kursor: Option<String>,
}

/// One `audit_akses` row (no `nik_hmac`).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AuditAksesBaris {
    pub audit_id: Uuid,
    pub dilakukan_pada: DateTime<Utc>,
    pub pengguna_id: Uuid,
    #[schema(example = "lihat_payload")]
    /// One of the `audit_akses.aksi` values listed on `AuditCariRequest.aksi`. `terbit_kode_daftar`
    /// (a platform admin issued an MFA registration code) only appears on rows written before
    /// ADR-0011; nothing writes it any more.
    pub aksi: String,
    /// `berhasil` | `ditolak`.
    pub hasil: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alasan: Option<String>,
}

/// Paginated audit akses result.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct AuditAksesPage {
    pub baris: Vec<AuditAksesBaris>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kursor: Option<String>,
}

// ---------------------------------------------------------------------------
// Reusable problem responses (R-10: one example per kode, R-16 no-store)
// ---------------------------------------------------------------------------

/// 401 admin: no session (or session expired). On `login` it is
/// `invalid_credentials` without distinguishing username/password (U-1).
#[derive(utoipa::ToResponse)]
#[response(description = "Tanpa sesi (401) atau kredensial login salah; penyebab tidak dibedakan (U-1)", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("unauthenticated" = (summary = "Tanpa sesi atau sesi kedaluwarsa", value = json!({"status": 401, "title": "Unauthorized", "code": "unauthenticated", "detail": "Authentication failed or was not provided."}))),
    ("invalid_credentials" = (summary = "Username atau password salah (tidak dibedakan)", value = json!({"status": 401, "title": "Unauthorized", "code": "invalid_credentials", "detail": "The username or password is wrong."})))
))]
pub struct Problem401Admin(pub Problem);

/// 403 admin: role outside the allowed set, unknown Origin on write, NIK
/// search outside the auditor path, a stale MFA step-up, or a temporary password.
#[derive(utoipa::ToResponse)]
#[response(description = "Peran di luar kolom (forbidden), Origin tidak sah pada tulis (invalid_origin), atau pencarian NIK di luar jalur auditor (nik_search_forbidden), kata sandi atau kode MFA yang diketik ulang salah (reauthentication_failed), atau verifikasi MFA yang sudah lebih dari 15 menit untuk pengguna ber-TOTP (mfa_required), atau kata sandi sementara yang belum diganti (password_change_required)", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("forbidden" = (summary = "Peran tidak termasuk kolom Peran operasi", value = json!({"status": 403, "title": "Forbidden", "code": "forbidden", "detail": "The role of the current user does not allow this operation."}))),
    ("invalid_origin" = (summary = "Tulis tanpa Origin yang sah", value = json!({"status": 403, "title": "Forbidden", "code": "invalid_origin", "detail": "The request origin is not allowed."}))),
    ("nik_search_forbidden" = (summary = "Parameter memuat NIK atau potongannya", value = json!({"status": 403, "title": "Forbidden", "code": "nik_search_forbidden", "detail": "NIK search parameters are not allowed on this operation."}))),
    ("reauthentication_failed" = (summary = "Kata sandi atau kode yang diketik ulang pada panggilan MFA mandiri salah; tidak pernah 401 di dalam sesi", value = json!({"status": 403, "title": "Forbidden", "code": "reauthentication_failed", "detail": "The password or code used to re-authenticate is wrong."}))),
    ("mfa_required" = (summary = "Pengguna ber-TOTP: operasi ini butuh kode yang diverifikasi dalam 15 menit terakhir; panggil verifikasiMfaSesi lalu ulangi", value = json!({"status": 403, "title": "Forbidden", "code": "mfa_required", "detail": "This operation needs a recent TOTP verification."}))),
    ("password_change_required" = (summary = "Akun masih memegang kata sandi sementara: semua operasi ditolak kecuali gantiPasswordMandiri (getMe, getSesi, perpanjangSesi, updatePreferensi, logout tetap jalan); panggil gantiPasswordMandiri", value = json!({"status": 403, "title": "Forbidden", "code": "password_change_required", "detail": "The temporary password must be changed first."})))
))]
pub struct Problem403Admin(pub Problem);

/// 400 admin: malformed JSON.
#[derive(utoipa::ToResponse)]
#[response(description = "Body bukan JSON yang sah, atau id pada path bukan UUID", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("validation_error" = (summary = "JSON tidak dapat diurai", value = json!({"status": 400, "title": "Bad Request", "code": "validation_error", "detail": "The request failed validation."})))
))]
pub struct Problem400Admin(pub Problem);

/// 415 admin: body sent with a content type other than `application/json`.
#[derive(utoipa::ToResponse)]
#[response(description = "Content-Type bukan application/json", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("validation_error" = (summary = "Content-Type salah", value = json!({"status": 415, "title": "Unsupported Media Type", "code": "validation_error", "detail": "The request failed validation."})))
))]
pub struct Problem415Admin(pub Problem);

/// 404 admin: unknown id or code.
#[derive(utoipa::ToResponse)]
#[response(description = "Objek tidak ditemukan", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("not_found" = (summary = "Id atau kode transaksi tidak dikenal", value = json!({"status": 404, "title": "Not Found", "code": "not_found", "detail": "The resource was not found."})))
))]
pub struct Problem404Admin(pub Problem);

/// 422 admin. Template errors carry `posisi {baris, kolom}` (U-9); numeric
/// rule violations carry `batas` with the rule parameter only (R-16).
#[derive(utoipa::ToResponse)]
#[response(description = "Validasi gagal; termasuk template tidak seimbang (dengan posisi), {{secret.X}} tidak ada (nama secret di errors), config_schema_version salah, webhook tidak https / di luar allowlist, metadata wajib hilang (M-R1), atau ekspor di atas 10.000 baris", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("validation_error" = (summary = "Template body tidak seimbang; posisi menunjuk baris/kolom (U-9)", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "validation_error", "detail": "The request has 1 validation error.", "errors": [{"loc": ["body_template"], "type": "template_unbalanced", "msg": "body_template is not valid", "ctx": {"line": 2, "column": 18}}]}))),
    ("required_metadata_missing" = (summary = "Endpoint Dukcapil tanpa status_penerima_manfaat (M-R1)", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "required_metadata_missing", "detail": "The request has 1 validation error.", "errors": [{"loc": ["metadata_fields"], "type": "value_error", "msg": "metadata_fields is not valid"}]}))),
    ("webhook_not_https" = (summary = "Skema URL webhook bukan http/https", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "webhook_not_https", "detail": "The webhook URL must use http or https."}))),
    ("webhook_domain_not_allowed" = (summary = "Domain di luar allowlist", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "webhook_domain_not_allowed", "detail": "The webhook domain is not in the allowlist."}))),
    ("export_too_large" = (summary = "Lebih dari 10.000 baris; tanpa berkas, baris audit ditolak (R-18)", value = json!({"status": 422, "title": "Unprocessable Entity", "code": "export_too_large", "detail": "The export exceeds the row limit."})))
))]
pub struct Problem422Admin(pub Problem);

/// 429 admin: login limiter (5 failures per 15 minutes per username).
#[derive(utoipa::ToResponse)]
#[response(description = "Limiter login aktif", content_type = "application/problem+json", headers(
    ("Retry-After" = String, description = "Detik hingga percobaan berikutnya (GCRA)"),
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("login_rate_limited" = (summary = "5 kali gagal dalam 15 menit", value = json!({"status": 429, "title": "Too Many Requests", "code": "login_rate_limited", "detail": "Too many login attempts; retry after the interval in the Retry-After header."})))
))]
pub struct Problem429Admin(pub Problem);

/// 409 admin: secret or credential still referenced, or credential limit
/// reached.
#[derive(utoipa::ToResponse)]
#[response(description = "Secret masih dipakai provider aktif (secret_in_use), kredensial sudah dicabut sehingga tidak bisa dicabut atau diaktifkan lagi (credential_revoked), atau batas dua kredensial aktif per client (credential_limit_reached), panggilan MFA mandiri yang tidak cocok dengan keadaan MFA pengguna (mfa_state_conflict), atau panggilan SSO mandiri yang tidak cocok dengan keadaan SSO (sso_state_conflict; `detail` memuat salah satu dari sso_tidak_aktif, sudah_tertaut, tidak_tertaut, kata_sandi_dimatikan), atau operasi pengguna yang tidak cocok dengan keadaan pengguna sasaran (user_state_conflict; `detail` seperti pada contohnya), aksi admin pada akunnya sendiri (self_action_forbidden), atau perubahan yang meninggalkan sistem tanpa platform_admin aktif (last_admin); createArsipRestore dengan NIK: sebuah objek arsip dalam rentang memakai versi kunci HMAC NIK yang tidak dipegang server ini (hmac_key_unavailable); createArsipRestore: auditor sudah punya batas permintaan restore aktif (active_restore_limit_reached)", content_type = "application/problem+json", headers(
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("secret_in_use" = (summary = "Daftar provider aktif yang memakai secret ada di detail", value = json!({"status": 409, "title": "Conflict", "code": "secret_in_use", "detail": "The secret is still in use."}))),
    ("credential_revoked" = (summary = "Kredensial sudah dicabut (terminal): cabut ulang atau aktifkan ulang selalu 409 (U-54b)", value = json!({"status": 409, "title": "Conflict", "code": "credential_revoked", "detail": "The credential is revoked or still in use."}))),
    ("credential_limit_reached" = (summary = "Sudah ada dua kredensial aktif", value = json!({"status": 409, "title": "Conflict", "code": "credential_limit_reached", "detail": "The client already has the maximum number of active credentials."}))),
    ("mfa_state_conflict" = (summary = "Panggilan MFA mandiri tidak cocok dengan keadaan: tidak ada pendaftaran tertunda, pendaftaran lebih dari 10 menit, MFA sudah aktif, atau belum aktif", value = json!({"status": 409, "title": "Conflict", "code": "mfa_state_conflict", "detail": "The call does not fit the current MFA state of the user."}))),
    ("sso_state_conflict" = (summary = "Panggilan SSO mandiri tidak cocok dengan keadaan: SSO tidak aktif, akun sudah tertaut, akun belum tertaut, atau melepas tautan akan mengunci pengguna karena login kata sandi dimatikan", value = json!({"status": 409, "title": "Conflict", "code": "sso_state_conflict", "detail": "The account is already linked to an SSO identity.", "errors": [{"loc": [], "type": "already_linked", "msg": "The account is already linked to an SSO identity."}]}))),
    ("user_state_conflict" = (summary = "Operasi pengguna tidak cocok dengan keadaan sasaran: sudah aktif atau nonaktif, peran sudah dipegang atau tidak dipegang, tidak ada MFA atau tautan SSO untuk dilepas, login kata sandi dimatikan untuk sasaran, atau kata sandi akun berubah saat diganti sendiri; `detail` memuat salah satu dari sudah_aktif, sudah_nonaktif, peran_sudah_ada, peran_tidak_ada, mfa_tidak_ada, sso_tidak_ada, kata_sandi_dimatikan, password_berubah", value = json!({"status": 409, "title": "Conflict", "code": "user_state_conflict", "detail": "The user already holds this role.", "errors": [{"loc": [], "type": "role_already_held", "msg": "The user already holds this role."}]}))),
    ("self_action_forbidden" = (summary = "Admin tidak boleh menonaktifkan dirinya, mencabut platform_admin miliknya, atau mereset kata sandi, MFA, atau tautan SSO miliknya lewat jalur admin; pengaturan akun sendiri ada di /auth/me", value = json!({"status": 409, "title": "Conflict", "code": "self_action_forbidden", "detail": "An admin may not do this to their own account."}))),
    ("last_admin" = (summary = "Perubahan akan meninggalkan sistem tanpa platform_admin aktif", value = json!({"status": 409, "title": "Conflict", "code": "last_admin", "detail": "The change would leave no active platform admin."}))),
    ("active_restore_limit_reached" = (summary = "createArsipRestore: auditor sudah punya batas permintaan restore aktif (antre, berjalan, siap); tunggu satu selesai atau kedaluwarsa", value = json!({"status": 409, "title": "Conflict", "code": "active_restore_limit_reached", "detail": "The auditor already has the maximum number of active restore requests."}))),
    ("hmac_key_unavailable" = (summary = "createArsipRestore dengan NIK: ada objek arsip dalam rentang yang di-hash dengan versi kunci NIK yang tidak dipegang server ini", value = json!({"status": 409, "title": "Conflict", "code": "hmac_key_unavailable", "detail": "An archive object uses a NIK key version this server does not hold."})))
))]
pub struct Problem409Admin(pub Problem);

/// 503 admin: a dependency the operation needs is down or not configured.
#[derive(utoipa::ToResponse)]
#[response(description = "Layanan yang dibutuhkan tidak tersedia (service_unavailable); untuk getDashboard: Prometheus tidak dikonfigurasi, tidak terjangkau, atau melewati batas 2 detik, atau database gagal dibaca. Tidak pernah angka nol sebagai pengganti. Untuk listAlertThresholds dan updateAlertThreshold: database gagal dibaca atau ditulis (pada updateAlertThreshold perubahan dan baris audit dibatalkan bersama)", content_type = "application/problem+json", headers(
    ("Retry-After" = String, description = "Detik hingga coba lagi"),
    ("Cache-Control" = String, description = "Selalu no-store (R-16)")
), examples(
    ("service_unavailable" = (summary = "Prometheus tidak tersedia", value = json!({"status": 503, "title": "Service Unavailable", "code": "service_unavailable", "detail": "The service is temporarily unavailable; retry after the interval in the Retry-After header."})))
))]
pub struct Problem503Admin(pub Problem);

// ---------------------------------------------------------------------------
// Handlers: 501 stubs
// ---------------------------------------------------------------------------

fn stub() -> (StatusCode, Json<Problem>) {
    (StatusCode::NOT_IMPLEMENTED, Json(Problem::stub()))
}

/// Login (ADR-0003 section 3.6). Success sets `__Host-pr_session` cookie (204); an account with
/// active TOTP gets 200 `{langkah: "mfa"}` and the `__Host-pr_mfa` pre-session cookie instead.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/login",
    operation_id = "login",
    tag = "admin",
    request_body(content = LoginRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "Kata sandi benar dan akun punya TOTP aktif: cookie pra-sesi `__Host-pr_mfa` (5 menit) dan langkah berikutnya; belum ada sesi", body = LangkahLogin, headers(
            ("Set-Cookie" = String, description = "__Host-pr_mfa=...; HttpOnly; Secure; SameSite=Strict; Path=/; Max-Age=300"),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 204, description = "Login berhasil; cookie sesi diterbitkan", headers(
            ("Set-Cookie" = String, description = "__Host-pr_session=...; HttpOnly; Secure; SameSite=Strict; Path=/"),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 429, response = Problem429Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(())
)]
async fn login(axum::Json(_body): axum::Json<LoginRequest>) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Second login step: TOTP or a recovery code (ADR-0006 §9, AC-10).
///
/// Reads the `__Host-pr_mfa` pre-session cookie; on success sets
/// `__Host-pr_session` and clears the pre-session cookie.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/mfa",
    operation_id = "mfaVerifikasi",
    tag = "admin",
    request_body(content = KodeMfaRequest, content_type = "application/json"),
    responses(
        (status = 204, description = "Kode diterima; cookie sesi diterbitkan", headers(
            ("Set-Cookie" = String, description = "__Host-pr_session=...; HttpOnly; Secure; SameSite=Strict; Path=/"),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 429, response = Problem429Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(())
)]
async fn mfa_verifikasi(
    axum::Json(_body): axum::Json<KodeMfaRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Which login methods the login screen may offer. Public: it says nothing about any account.
#[utoipa::path(
    get,
    path = "/admin/v1/auth/metode",
    operation_id = "getMetodeAuth",
    tag = "admin",
    responses(
        (status = 200, description = "SSO tersedia atau tidak, dan siapa yang boleh memakai kata sandi", body = MetodeAuth, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        )
    ),
    security(())
)]
async fn get_metode_auth() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Start enrolling TOTP for the caller: the password is typed again; returns the `otpauth://` URI
/// once. A pending secret lives 10 minutes; starting again replaces it.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/mfa/daftar",
    operation_id = "mulaiDaftarMfaMandiri",
    tag = "admin",
    request_body(content = MfaMulaiRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "URI otpauth dan secret base32; ditampilkan sekali", body = MfaDaftar, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 503, response = Problem503Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn mulai_daftar_mfa_mandiri(
    axum::Json(_body): axum::Json<MfaMulaiRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Confirm the pending enrolment with one TOTP code. One transaction: MFA active, 10 new recovery
/// codes (returned once), every other session of the caller deleted, this session stamped.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/mfa/daftar/konfirmasi",
    operation_id = "konfirmasiDaftarMfaMandiri",
    tag = "admin",
    request_body(content = KonfirmasiMfaRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "MFA aktif; kode pemulihan ditampilkan sekali", body = MfaKonfirmasi, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 503, response = Problem503Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn konfirmasi_daftar_mfa_mandiri(
    axum::Json(_body): axum::Json<KonfirmasiMfaRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Remove the caller's own TOTP: password plus a TOTP or recovery code. One transaction: MFA row
/// and recovery codes deleted, every other session deleted, this session's stamp cleared.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/mfa/nonaktifkan",
    operation_id = "nonaktifkanMfaMandiri",
    tag = "admin",
    request_body(content = MfaNonaktifRequest, content_type = "application/json"),
    responses(
        (status = 204, description = "MFA dilepas", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 503, response = Problem503Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn nonaktifkan_mfa_mandiri(
    axum::Json(_body): axum::Json<MfaNonaktifRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Replace the caller's recovery codes: password plus a TOTP code. The old codes are deleted.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/mfa/kode-pemulihan",
    operation_id = "gantiKodePemulihan",
    tag = "admin",
    request_body(content = MfaKodePemulihanRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "Sepuluh kode baru, ditampilkan sekali; kode lama tidak berlaku", body = MfaKonfirmasi, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 503, response = Problem503Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn ganti_kode_pemulihan(
    axum::Json(_body): axum::Json<MfaKodePemulihanRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Step-up: prove a TOTP code (or a recovery code) so the session counts as freshly verified for
/// the next 15 minutes. Needed by the operations that answer 403 `mfa_required` for a user with
/// TOTP (28 operations): `searchLogByNik`, `openPayload`, `exportLogAuditor`, `createArsipRestore`,
/// `createCredential`, `aktifkanCredential`, `putSecret`, `deleteSecret`, `putUpstreamPoolSecret`,
/// `deleteUpstreamPoolSecret`, `rotateWebhookSecret`,
/// `putWebhookAllowlistEntry`, `deleteWebhookAllowlistEntry`, `createProvider`, `updateProvider`,
/// `createEndpoint`, `updateEndpoint`, `setClientEndpoints`, `putWebhookConfig`,
/// `tautkanSsoMandiri`, and the eight user-management writes `createUser`, `resetUserPassword`,
/// `grantUserRole`, `revokeUserRole`, `nonaktifkanUser`, `aktifkanUser`, `resetUserMfa` and
/// `unlinkUserSso`. The reads (`listArsipRestore`, `listUsers`, `getUser`) do not need it.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/mfa/verifikasi",
    operation_id = "verifikasiMfaSesi",
    tag = "admin",
    request_body(content = KodeMfaRequest, content_type = "application/json"),
    responses(
        (status = 204, description = "Kode diterima; sesi ini berstempel MFA baru", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 503, response = Problem503Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn verifikasi_mfa_sesi(
    axum::Json(_body): axum::Json<KodeMfaRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Start an SSO login (ADR-0011). A plain browser navigation (a form POST would be blocked by the
/// CSP `form-action 'self'`): the answer is a redirect to the identity provider, with the binding
/// cookie `__Host-pr_oidc`. When the identity provider cannot be reached, the redirect goes to
/// `/login?sso=tidak_tersedia` instead. `kembali` must be a same-origin path.
#[utoipa::path(
    get,
    path = "/admin/v1/auth/oidc/mulai",
    operation_id = "mulaiOidc",
    tag = "admin",
    params(
        ("kembali" = Option<String>, Query, description = "Path relatif satu origin untuk kembali setelah login (mulai dengan satu `/`; tanpa `//`, `\\`, skema, atau karakter kontrol). Bawaan `/`.", example = "/clients")
    ),
    responses(
        (status = 302, description = "Alihkan ke IdP (otorisasi code + PKCE) dengan cookie pengikat; atau ke `/login?sso=tidak_tersedia` bila IdP atau Redis tidak tersedia", headers(
            ("Location" = String, description = "URL otorisasi IdP, atau /login?sso=tidak_tersedia"),
            ("Set-Cookie" = String, description = "__Host-pr_oidc=...; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=600 (dipakai ulang antar tab)"),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 429, response = Problem429Admin)
    ),
    security(())
)]
async fn mulai_oidc() -> (StatusCode, Json<Problem>) {
    stub()
}

/// The identity provider returns here (`redirect_uri`). A GET, because a `Lax` cookie is not sent on
/// a cross-site POST. Every outcome is a redirect to the UI; nothing from the identity provider is
/// echoed. Success in login mode redirects to `kembali` with `__Host-pr_session`; an account with
/// TOTP that the ID token does not prove a second factor for gets `/login?langkah=mfa` and the
/// pre-session cookie `__Host-pr_mfa`. Failures go to `/login?sso=<alasan>` with `alasan` one of
/// `tidak_tersedia`, `ditolak_idp`, `akun_tidak_terdaftar`, `kedaluwarsa`, `gagal`; in link mode the
/// result is `/keamanan?sso=<alasan>` with `tertaut` or `sudah_tertaut` added.
#[utoipa::path(
    get,
    path = "/admin/v1/auth/oidc/callback",
    operation_id = "callbackOidc",
    tag = "admin",
    params(
        ("code" = Option<String>, Query, description = "Authorization code dari IdP (sekali pakai; tidak pernah dicatat)"),
        ("state" = Option<String>, Query, description = "State dari alur yang dimulai (sekali pakai)"),
        ("error" = Option<String>, Query, description = "Galat dari IdP; dipetakan ke himpunan tertutup, teksnya dibuang")
    ),
    responses(
        (status = 302, description = "Alihkan ke UI: ke `kembali` dengan cookie sesi, ke `/login?langkah=mfa` dengan cookie pra-sesi, atau ke `/login?sso=<alasan>` (`/keamanan?sso=<alasan>` pada mode tautkan)", headers(
            ("Location" = String, description = "Tujuan di UI"),
            ("Set-Cookie" = String, description = "__Host-pr_session=...; HttpOnly; Secure; SameSite=Strict; Path=/ (login berhasil), atau __Host-pr_mfa=...; Max-Age=300 (langkah kode)"),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 404, response = Problem404Admin),
        (status = 429, response = Problem429Admin)
    ),
    security(())
)]
async fn callback_oidc() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Link the caller's account to an SSO identity: the password is typed again, then the answer is
/// the identity provider URL of a login in link mode, bound to the caller. After the identity
/// provider login the callback links the identity (refused when it is linked to someone else) and
/// returns to `/keamanan?sso=tertaut`. 409 `sso_state_conflict` when SSO is off or the account
/// already has a link.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/sso/tautkan",
    operation_id = "tautkanSsoMandiri",
    tag = "admin",
    request_body(content = SsoMandiriRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "URL otorisasi IdP untuk mode tautkan; cookie pengikat dipasang", body = SsoTautkanUrl, headers(
            ("Set-Cookie" = String, description = "__Host-pr_oidc=...; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age=600"),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 503, response = Problem503Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn tautkan_sso_mandiri(
    axum::Json(_body): axum::Json<SsoMandiriRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Remove the caller's SSO link: the password is typed again. 409 `sso_state_conflict` when the
/// account has no link, or when the password could not get the account back in (it is switched off
/// for this account by `POOLROUTER_ADMIN_LOGIN_PASSWORD`). Sessions already issued stay valid.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/sso/lepas",
    operation_id = "lepasSsoMandiri",
    tag = "admin",
    request_body(content = SsoMandiriRequest, content_type = "application/json"),
    responses(
        (status = 204, description = "Tautan SSO dilepas", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 503, response = Problem503Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn lepas_sso_mandiri(
    axum::Json(_body): axum::Json<SsoMandiriRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Logout: cookie expired.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/logout",
    operation_id = "logout",
    tag = "admin",
    responses(
        (status = 204, description = "Sesi diakhiri; cookie kedaluwarsa", headers(
            ("Set-Cookie" = String, description = "__Host-pr_session=; Max-Age=0; HttpOnly; Secure; SameSite=Strict; Path=/"),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn logout() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Current identity (U-1).
#[utoipa::path(
    get,
    path = "/admin/v1/auth/me",
    operation_id = "getMe",
    tag = "admin",
    responses(
        (status = 200, description = "Identitas sesi saat ini", body = Me, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_me() -> (StatusCode, Json<Problem>) {
    stub()
}

/// UI preference update (Addendum A section 7.2).
#[utoipa::path(
    patch,
    path = "/admin/v1/auth/me/preferensi",
    operation_id = "updatePreferensi",
    tag = "admin",
    request_body(content = PreferensiUpdate, content_type = "application/json", description = "Tanpa id pengguna; hanya bahasa UI sendiri"),
    responses(
        (status = 200, description = "Preferensi tersimpan", body = PreferensiUpdate, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn update_preferensi(
    axum::Json(_body): axum::Json<PreferensiUpdate>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Session state; does not shift the idle window (rev 5 section 3.6f).
#[utoipa::path(
    get,
    path = "/admin/v1/auth/sesi",
    operation_id = "getSesi",
    tag = "admin",
    responses(
        (status = 200, description = "Status sesi; idle tidak digeser", body = SesiStatus, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        ),
            examples(("sesi" = (summary = "Sesi aktif; seluruh field wajib", value = json!({"idle_berakhir_pada": "2026-11-06T10:30:00Z", "absolut_berakhir_pada": "2026-11-06T18:00:00Z", "waktu_server": "2026-11-06T10:00:00Z"}))))
        ),
        (status = 401, response = Problem401Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_sesi() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Extend the session: resets idle, never shifts the absolute limit, no
/// Set-Cookie (rev 5 section 3.6f).
#[utoipa::path(
    post,
    path = "/admin/v1/auth/sesi/perpanjang",
    operation_id = "perpanjangSesi",
    tag = "admin",
    responses(
        (status = 200, description = "Idle di-reset; batas absolut tetap; tanpa Set-Cookie", body = SesiStatus, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        ),
            examples(("sesi" = (summary = "Idle digeser ke +30 menit; absolut tidak berubah", value = json!({"idle_berakhir_pada": "2026-11-06T10:30:00Z", "absolut_berakhir_pada": "2026-11-06T18:00:00Z", "waktu_server": "2026-11-06T10:00:00Z"}))))
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn perpanjang_sesi() -> (StatusCode, Json<Problem>) {
    stub()
}

/// List providers (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/providers",
    operation_id = "listProviders",
    tag = "admin",
    responses(
        (status = 200, description = "Daftar provider", body = [Provider], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_providers() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Get one provider (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/providers/{id}",
    operation_id = "getProvider",
    tag = "admin",
    params(("id" = Uuid, Path, description = "provider_id")),
    responses(
        (status = 200, description = "Detail provider", body = Provider, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_provider(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Create provider (PA). Template errors carry `posisi` (U-9); unknown
/// `{{secret.X}}` puts the missing secret name in `errors`.
#[utoipa::path(
    post,
    path = "/admin/v1/providers",
    operation_id = "createProvider",
    tag = "admin",
    request_body(content = ProviderConfig, content_type = "application/json", description = "Kunci template tersimpan persis (USER_ID, TRESHOLD, NAMA_LGKP)"),
    responses(
        (status = 201, description = "Provider dibuat; provider_config_version naik", body = Provider, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_provider(
    axum::Json(_body): axum::Json<ProviderConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Update provider (PA); old versions stay intact (V-03).
#[utoipa::path(
    put,
    path = "/admin/v1/providers/{id}",
    operation_id = "updateProvider",
    tag = "admin",
    params(("id" = Uuid, Path, description = "provider_id")),
    request_body(content = ProviderConfig, content_type = "application/json", description = "alasan wajib (10..500) untuk audit konfigurasi"),
    responses(
        (status = 200, description = "Versi baru; versi lama tetap utuh (V-03)", body = Provider, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn update_provider(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<ProviderConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List secret names (PA). Values are never returned.
#[utoipa::path(
    get,
    path = "/admin/v1/secrets",
    operation_id = "listSecrets",
    tag = "admin",
    responses(
        (status = 200, description = "Nama secret, tersamar, dan jumlah provider pemakai", body = [SecretRingkas], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_secrets() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Store a secret value (PA); write-only, never echoed (US-02).
#[utoipa::path(
    put,
    path = "/admin/v1/secrets/{nama}",
    operation_id = "putSecret",
    tag = "admin",
    params(("nama" = String, Path, description = "Nama secret; tersimpan persis")),
    request_body(content = SecretNilai, content_type = "application/json"),
    responses(
        (status = 204, description = "Secret tersimpan", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn put_secret(
    axum::extract::Path(_nama): axum::extract::Path<String>,
    axum::Json(_body): axum::Json<SecretNilai>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Delete a secret (PA). 409 while an active provider references it (US-02
/// AC4; the detail lists those providers).
#[utoipa::path(
    delete,
    path = "/admin/v1/secrets/{nama}",
    operation_id = "deleteSecret",
    tag = "admin",
    params(("nama" = String, Path, description = "Nama secret")),
    responses(
        (status = 204, description = "Secret dihapus", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn delete_secret(
    axum::extract::Path(_nama): axum::extract::Path<String>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List the secrets an upstream pool overrides (PA). Names and versions only (ADR-0014 D2).
#[utoipa::path(
    get,
    path = "/admin/v1/upstream-pools/{id}/secrets",
    operation_id = "listUpstreamPoolSecrets",
    tag = "admin",
    params(("id" = Uuid, Path, description = "upstream_pool_id")),
    responses(
        (status = 200, description = "Override akun dan nama secret yang dirujuk template providernya", body = UpstreamPoolSecretDaftar, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_upstream_pool_secrets(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Override a global provider secret for one upstream pool (PA); write-only, never echoed (ADR-0014
/// D2). The global name must exist (422 `tidak_ada` on `nama`). Needs fresh MFA for a user with TOTP.
/// Resets the account's health state.
#[utoipa::path(
    put,
    path = "/admin/v1/upstream-pools/{id}/secrets/{nama}",
    operation_id = "putUpstreamPoolSecret",
    tag = "admin",
    params(
        ("id" = Uuid, Path, description = "upstream_pool_id"),
        ("nama" = String, Path, description = "Nama secret global yang ditimpa")
    ),
    request_body(content = SecretNilai, content_type = "application/json"),
    responses(
        (status = 204, description = "Override tersimpan", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn put_upstream_pool_secret(
    axum::extract::Path((_id, _nama)): axum::extract::Path<(Uuid, String)>,
    axum::Json(_body): axum::Json<SecretNilai>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Remove an upstream pool's override (PA); the account falls back to the global value. Needs fresh
/// MFA for a user with TOTP. Resets the account's health state.
#[utoipa::path(
    delete,
    path = "/admin/v1/upstream-pools/{id}/secrets/{nama}",
    operation_id = "deleteUpstreamPoolSecret",
    tag = "admin",
    params(
        ("id" = Uuid, Path, description = "upstream_pool_id"),
        ("nama" = String, Path, description = "Nama secret global")
    ),
    responses(
        (status = 204, description = "Override dihapus", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn delete_upstream_pool_secret(
    axum::extract::Path((_id, _nama)): axum::extract::Path<(Uuid, String)>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Health of one upstream pool (PA, operator): resting, breaker open, half-open probe, or closed
/// (ADR-0014 D3). 503 while Redis is unavailable.
#[utoipa::path(
    get,
    path = "/admin/v1/upstream-pools/{id}/kesehatan",
    operation_id = "getUpstreamPoolKesehatan",
    tag = "admin",
    params(("id" = Uuid, Path, description = "upstream_pool_id")),
    responses(
        (status = 200, description = "Keadaan akun", body = KesehatanUpstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_upstream_pool_kesehatan(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List upstream pools (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/upstream-pools",
    operation_id = "listUpstreamPools",
    tag = "admin",
    responses(
        (status = 200, description = "Daftar upstream pool", body = [UpstreamPool], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_upstream_pools() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Get one upstream pool (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/upstream-pools/{id}",
    operation_id = "getUpstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "upstream_pool_id")),
    responses(
        (status = 200, description = "Detail upstream pool", body = UpstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_upstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Create upstream pool (PA). Out-of-range KP-01 values are 422; `kalender`
/// without a source of certainty in `alasan` is 422 (KP-02).
#[utoipa::path(
    post,
    path = "/admin/v1/upstream-pools",
    operation_id = "createUpstreamPool",
    tag = "admin",
    request_body(content = UpstreamPoolConfig, content_type = "application/json"),
    responses(
        (status = 201, description = "Upstream pool dibuat", body = UpstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_upstream_pool(
    axum::Json(_body): axum::Json<UpstreamPoolConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Update upstream pool (PA). `alasan` wajib; `reset_kuota_*` applies from
/// the next period (KP-02).
#[utoipa::path(
    put,
    path = "/admin/v1/upstream-pools/{id}",
    operation_id = "updateUpstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "upstream_pool_id")),
    request_body(content = UpstreamPoolConfig, content_type = "application/json", description = "alasan wajib (10..500)"),
    responses(
        (status = 200, description = "Upstream pool diperbarui", body = UpstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn update_upstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<UpstreamPoolConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List downstream pools (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/downstream-pools",
    operation_id = "listDownstreamPools",
    tag = "admin",
    responses(
        (status = 200, description = "Daftar downstream pool", body = [DownstreamPool], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_downstream_pools() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Get one downstream pool (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/downstream-pools/{id}",
    operation_id = "getDownstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "downstream_pool_id")),
    responses(
        (status = 200, description = "Detail downstream pool", body = DownstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_downstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Create downstream pool (PA; F-1: single upstream allocation).
#[utoipa::path(
    post,
    path = "/admin/v1/downstream-pools",
    operation_id = "createDownstreamPool",
    tag = "admin",
    request_body(content = DownstreamPoolConfig, content_type = "application/json"),
    responses(
        (status = 201, description = "Downstream pool dibuat", body = DownstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_downstream_pool(
    axum::Json(_body): axum::Json<DownstreamPoolConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Update downstream pool (PA; F-1: `prioritas` read-only, tidak di body).
#[utoipa::path(
    put,
    path = "/admin/v1/downstream-pools/{id}",
    operation_id = "updateDownstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "downstream_pool_id")),
    request_body(content = DownstreamPoolConfig, content_type = "application/json", description = "alasan wajib (10..500)"),
    responses(
        (status = 200, description = "Downstream pool diperbarui", body = DownstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn update_downstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<DownstreamPoolConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List clients (PA; CO sees only its own client).
#[utoipa::path(
    get,
    path = "/admin/v1/clients",
    operation_id = "listClients",
    tag = "admin",
    responses(
        (status = 200, description = "Daftar client (CO hanya clientnya)", body = [Client], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_clients() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Get one client (PA; CO only its own).
#[utoipa::path(
    get,
    path = "/admin/v1/clients/{id}",
    operation_id = "getClient",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    responses(
        (status = 200, description = "Detail client", body = Client, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_client(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Create client (PA; L-04 limiter ranges).
#[utoipa::path(
    post,
    path = "/admin/v1/clients",
    operation_id = "createClient",
    tag = "admin",
    request_body(content = ClientConfig, content_type = "application/json"),
    responses(
        (status = 201, description = "Client dibuat", body = Client, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_client(axum::Json(_body): axum::Json<ClientConfig>) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Update client (PA). `alasan` wajib saat mengubah limiter.
#[utoipa::path(
    put,
    path = "/admin/v1/clients/{id}",
    operation_id = "updateClient",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    request_body(content = ClientConfig, content_type = "application/json", description = "alasan wajib saat ubah limiter"),
    responses(
        (status = 200, description = "Client diperbarui", body = Client, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn update_client(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<ClientConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Read the client-endpoint assignment (PA; U-7 shape). Ids sorted ascending.
#[utoipa::path(
    get,
    path = "/admin/v1/clients/{id}/endpoints",
    operation_id = "getClientEndpoints",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    responses(
        (status = 200, description = "Penugasan saat ini; kosong bila client tidak punya penugasan", body = ClientEndpoints, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_client_endpoints(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Replace the client-endpoint assignment (PA; U-7 shape).
#[utoipa::path(
    put,
    path = "/admin/v1/clients/{id}/endpoints",
    operation_id = "setClientEndpoints",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    request_body(content = ClientEndpoints, content_type = "application/json", description = "Penugasan lengkap menggantikan penugasan sebelumnya (U-7)"),
    responses(
        (status = 200, description = "Penugasan tersimpan", body = Client, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn set_client_endpoints(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<ClientEndpoints>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List client credentials (PA; CO its own client). No hashes.
#[utoipa::path(
    get,
    path = "/admin/v1/clients/{id}/credentials",
    operation_id = "listCredentials",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    responses(
        (status = 200, description = "Kredensial client tanpa hash", body = [Credential], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_credentials(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Create a client credential (PA; CO its own client). Secret returned
/// exactly once, 256-bit base64url; max two active per client.
#[utoipa::path(
    post,
    path = "/admin/v1/clients/{id}/credentials",
    operation_id = "createCredential",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    request_body(content = CredentialCreate, content_type = "application/json", description = "Default dan maksimum kedaluwarsa 365 hari"),
    responses(
        (status = 201, description = "Kredensial dibuat; secret tampil sekali", body = CredentialSecret, headers(
            ("Cache-Control" = String, description = "no-store; secret tidak boleh tersimpan (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_credential(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<CredentialCreate>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Webhook configuration of one client (PA; CO its own client). 404 when
/// never configured.
#[utoipa::path(
    get,
    path = "/admin/v1/clients/{id}/webhook",
    operation_id = "getWebhookConfig",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    responses(
        (status = 200, description = "Konfigurasi webhook; secret tidak pernah dikembalikan", body = WebhookConfig, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_webhook_config(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Save webhook configuration (US-06). URL must be http or https. Saving with `aktif: true`
/// also requires its host in the allowlist (checked on save and on send); saving
/// with `aktif: false` skips the allowlist so a webhook can always be turned off.
#[utoipa::path(
    put,
    path = "/admin/v1/clients/{id}/webhook",
    operation_id = "putWebhookConfig",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    request_body(content = WebhookConfigPut, content_type = "application/json"),
    responses(
        (status = 200, description = "Konfigurasi tersimpan", body = WebhookConfig, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn put_webhook_config(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<WebhookConfigPut>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Rotate the webhook secret (US-06; F-5). Old secret stays active only as
/// long as needed for in-flight deliveries; rotation history is stored. Creates
/// the config row (no address, inactive) when none exists yet (rotate-first,
/// owner decision 2026-11-24).
#[utoipa::path(
    post,
    path = "/admin/v1/clients/{id}/webhook/rotasi-secret",
    operation_id = "rotateWebhookSecret",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    responses(
        (status = 200, description = "Secret baru; `whsec_` + 32-byte base64, tampil sekali", body = WebhookSecret, headers(
            ("Cache-Control" = String, description = "no-store; secret tidak boleh tersimpan (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn rotate_webhook_secret(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Webhook delivery log (US-06): time range, result filter, kursor.
#[utoipa::path(
    get,
    path = "/admin/v1/clients/{id}/webhook/log",
    operation_id = "listWebhookLog",
    tag = "admin",
    params(
        ("id" = Uuid, Path, description = "client_id"),
        ("dari" = Option<String>, Query, description = "ISO 8601 UTC, inklusif"),
        ("sampai" = Option<String>, Query, description = "ISO 8601 UTC, inklusif"),
        ("hasil" = Option<String>, Query, description = "terkirim | gagal"),
        ("kursor" = Option<String>, Query, description = "Kursor halaman berikutnya")
    ),
    responses(
        (status = 200, description = "Riwayat pengiriman", body = [WebhookLog], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_webhook_log(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List webhook allowlist entries (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/webhook-allowlist",
    operation_id = "listWebhookAllowlist",
    tag = "admin",
    responses(
        (status = 200, description = "Domain diizinkan dan statusnya", body = [AllowlistEntry], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_webhook_allowlist() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Add or update an allowlist entry (PA).
#[utoipa::path(
    put,
    path = "/admin/v1/webhook-allowlist/{domain}",
    operation_id = "putWebhookAllowlistEntry",
    tag = "admin",
    params(("domain" = String, Path, description = "Domain, misal mpm.example.go.id")),
    request_body(content = AllowlistPut, content_type = "application/json"),
    responses(
        (status = 200, description = "Entri tersimpan", body = AllowlistEntry, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn put_webhook_allowlist_entry(
    axum::extract::Path(_domain): axum::extract::Path<String>,
    axum::Json(_body): axum::Json<AllowlistPut>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Remove an allowlist entry (PA).
#[utoipa::path(
    delete,
    path = "/admin/v1/webhook-allowlist/{domain}",
    operation_id = "deleteWebhookAllowlistEntry",
    tag = "admin",
    params(("domain" = String, Path, description = "Domain")),
    responses(
        (status = 204, description = "Entri dihapus", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn delete_webhook_allowlist_entry(
    axum::extract::Path(_domain): axum::extract::Path<String>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// List endpoints (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/endpoints",
    operation_id = "listEndpoints",
    tag = "admin",
    responses(
        (status = 200, description = "Daftar endpoint", body = [Endpoint], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_endpoints() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Get one endpoint (PA).
#[utoipa::path(
    get,
    path = "/admin/v1/endpoints/{id}",
    operation_id = "getEndpoint",
    tag = "admin",
    params(("id" = Uuid, Path, description = "endpoint_id")),
    responses(
        (status = 200, description = "Detail endpoint", body = Endpoint, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_endpoint(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Create endpoint (PA; US-15, M-R1: Dukcapil endpoints must include
/// `status_penerima_manfaat` in metadata_fields).
#[utoipa::path(
    post,
    path = "/admin/v1/endpoints",
    operation_id = "createEndpoint",
    tag = "admin",
    request_body(content = EndpointConfig, content_type = "application/json"),
    responses(
        (status = 201, description = "Endpoint dibuat; endpoint_config_version = 1", body = Endpoint, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_endpoint(
    axum::Json(_body): axum::Json<EndpointConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Update endpoint (PA; M-R1).
#[utoipa::path(
    put,
    path = "/admin/v1/endpoints/{id}",
    operation_id = "updateEndpoint",
    tag = "admin",
    params(("id" = Uuid, Path, description = "endpoint_id")),
    request_body(content = EndpointConfig, content_type = "application/json", description = "alasan wajib (10..500)"),
    responses(
        (status = 200, description = "Versi baru; versi lama tetap utuh (V-03)", body = Endpoint, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn update_endpoint(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<EndpointConfig>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

// ---------------------------------------------------------------------------
// K-20: preview, deactivate, activate for six entities (section 3a)
// ---------------------------------------------------------------------------

/// Preview client deactivation: cancels `queued`/`processing` requests of the
/// client, fails the rest (waiting for retry with attempt_count > 0, expired
/// with remaining TTL). No request_id, NIK or payload.
#[utoipa::path(
    get,
    path = "/admin/v1/clients/{id}/pratinjau-nonaktif",
    operation_id = "pratinjauNonaktifkanClient",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    responses(
        (status = 200, description = "Pratinjau dampak per status", body = PratinjauK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn pratinjau_nonaktifkan_client(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Deactivate a client (K-20): cancel queued, fail waiting for retry; in-flight
/// requests are left untouched and expire by TTL. Same numbers go to the config audit.
#[utoipa::path(
    post,
    path = "/admin/v1/clients/{id}/nonaktifkan",
    operation_id = "nonaktifkanClient",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    request_body(content = AlasanK20, content_type = "application/json"),
    responses(
        (status = 200, description = "Eksekusi selesai; jumlah cancel/fail dicatat di audit konfigurasi", body = HasilK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn nonaktifkan_client(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<AlasanK20>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Activate a client (section 3a.1). No re-verification required. Applies to
/// requests submitted after this call, needs no K-20 dialog, and is recorded in
/// the configuration audit log.
#[utoipa::path(
    post,
    path = "/admin/v1/clients/{id}/aktifkan",
    operation_id = "aktifkanClient",
    tag = "admin",
    params(("id" = Uuid, Path, description = "client_id")),
    responses(
        (status = 200, description = "Client aktif", body = Client, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn aktifkan_client(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Preview credential revocation (K-20): cancels queued, fails waiting for
/// retry, expires the rest of that client.
#[utoipa::path(
    get,
    path = "/admin/v1/credentials/{id}/pratinjau-cabut",
    operation_id = "pratinjauCabutCredential",
    tag = "admin",
    params(("id" = Uuid, Path, description = "credential_id")),
    responses(
        (status = 200, description = "Pratinjau dampak per status", body = PratinjauK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn pratinjau_cabut_credential(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Revoke a credential (K-20): cancel queued, fail waiting for retry; in-flight
/// requests are left untouched and expire by TTL.
#[utoipa::path(
    post,
    path = "/admin/v1/credentials/{id}/cabut",
    operation_id = "cabutCredential",
    tag = "admin",
    params(("id" = Uuid, Path, description = "credential_id")),
    request_body(content = AlasanK20, content_type = "application/json"),
    responses(
        (status = 200, description = "Eksekusi selesai; status kredensial jadi dicabut", body = Credential, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn cabut_credential(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<AlasanK20>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Re-activate a credential: always 409 for revoked credentials (U-54b).
#[utoipa::path(
    post,
    path = "/admin/v1/credentials/{id}/aktifkan",
    operation_id = "aktifkanCredential",
    tag = "admin",
    params(("id" = Uuid, Path, description = "credential_id")),
    responses(
        (status = 409, response = Problem409Admin),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn aktifkan_credential(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Preview endpoint deactivation (K-20).
#[utoipa::path(
    get,
    path = "/admin/v1/endpoints/{id}/pratinjau-nonaktif",
    operation_id = "pratinjauNonaktifkanEndpoint",
    tag = "admin",
    params(("id" = Uuid, Path, description = "endpoint_id")),
    responses(
        (status = 200, description = "Pratinjau dampak per status", body = PratinjauK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn pratinjau_nonaktifkan_endpoint(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Deactivate an endpoint (K-20).
#[utoipa::path(
    post,
    path = "/admin/v1/endpoints/{id}/nonaktifkan",
    operation_id = "nonaktifkanEndpoint",
    tag = "admin",
    params(("id" = Uuid, Path, description = "endpoint_id")),
    request_body(content = AlasanK20, content_type = "application/json"),
    responses(
        (status = 200, description = "Eksekusi selesai", body = HasilK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn nonaktifkan_endpoint(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<AlasanK20>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Activate an endpoint (section 3a.1). Applies to requests submitted after
/// this call, needs no K-20 dialog, and is recorded in the configuration
/// audit log.
#[utoipa::path(
    post,
    path = "/admin/v1/endpoints/{id}/aktifkan",
    operation_id = "aktifkanEndpoint",
    tag = "admin",
    params(("id" = Uuid, Path, description = "endpoint_id")),
    responses(
        (status = 200, description = "Endpoint aktif", body = Endpoint, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn aktifkan_endpoint(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Preview downstream pool deactivation (K-20).
#[utoipa::path(
    get,
    path = "/admin/v1/downstream-pools/{id}/pratinjau-nonaktif",
    operation_id = "pratinjauNonaktifkanDownstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "downstream_pool_id")),
    responses(
        (status = 200, description = "Pratinjau dampak per status", body = PratinjauK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn pratinjau_nonaktifkan_downstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Deactivate a downstream pool (K-20).
#[utoipa::path(
    post,
    path = "/admin/v1/downstream-pools/{id}/nonaktifkan",
    operation_id = "nonaktifkanDownstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "downstream_pool_id")),
    request_body(content = AlasanK20, content_type = "application/json"),
    responses(
        (status = 200, description = "Eksekusi selesai", body = HasilK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn nonaktifkan_downstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<AlasanK20>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Activate a downstream pool (section 3a.1). Applies to requests submitted after
/// this call, needs no K-20 dialog, and is recorded in the configuration
/// audit log.
#[utoipa::path(
    post,
    path = "/admin/v1/downstream-pools/{id}/aktifkan",
    operation_id = "aktifkanDownstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "downstream_pool_id")),
    responses(
        (status = 200, description = "Downstream pool aktif", body = DownstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn aktifkan_downstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Preview upstream pool deactivation (K-20; section 3a.10): cancels/fails
/// requests across allocated pools, and shows where this pool is the last
/// active upstream.
#[utoipa::path(
    get,
    path = "/admin/v1/upstream-pools/{id}/pratinjau-nonaktif",
    operation_id = "pratinjauNonaktifkanUpstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "upstream_pool_id")),
    responses(
        (status = 200, description = "Pratinjau plus upstream_aktif_terakhir_untuk dan dipakai_oleh_downstream_pool_count", body = PratinjauK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn pratinjau_nonaktifkan_upstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Deactivate an upstream pool (K-20; section 3a.7 and 3a.10). Only requests
/// whose `upstream_pool_id` is this pool are affected: `akan_cancelled` for
/// `attempt_count = 0`, `akan_failed` for those waiting for a retry. Requests
/// not yet dispatched (`attempt_count = 0` with no `upstream_pool_id` set) are
/// unchanged and stay `queued` until an active upstream pool picks them up or
/// the TTL expires. If this pool is the last active upstream for a downstream
/// pool, see `upstream_aktif_terakhir_untuk`.
#[utoipa::path(
    post,
    path = "/admin/v1/upstream-pools/{id}/nonaktifkan",
    operation_id = "nonaktifkanUpstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "upstream_pool_id")),
    request_body(content = AlasanK20, content_type = "application/json"),
    responses(
        (status = 200, description = "Eksekusi selesai", body = HasilK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn nonaktifkan_upstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<AlasanK20>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Activate an upstream pool (section 3a.1). Applies to requests submitted after
/// this call, needs no K-20 dialog, and is recorded in the configuration
/// audit log.
#[utoipa::path(
    post,
    path = "/admin/v1/upstream-pools/{id}/aktifkan",
    operation_id = "aktifkanUpstreamPool",
    tag = "admin",
    params(("id" = Uuid, Path, description = "upstream_pool_id")),
    responses(
        (status = 200, description = "Upstream pool aktif", body = UpstreamPool, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn aktifkan_upstream_pool(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Preview provider deactivation (K-20).
#[utoipa::path(
    get,
    path = "/admin/v1/providers/{id}/pratinjau-nonaktif",
    operation_id = "pratinjauNonaktifkanProvider",
    tag = "admin",
    params(("id" = Uuid, Path, description = "provider_id")),
    responses(
        (status = 200, description = "Pratinjau dampak per status", body = PratinjauK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn pratinjau_nonaktifkan_provider(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Deactivate a provider (K-20).
#[utoipa::path(
    post,
    path = "/admin/v1/providers/{id}/nonaktifkan",
    operation_id = "nonaktifkanProvider",
    tag = "admin",
    params(("id" = Uuid, Path, description = "provider_id")),
    request_body(content = AlasanK20, content_type = "application/json"),
    responses(
        (status = 200, description = "Eksekusi selesai", body = HasilK20, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn nonaktifkan_provider(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<AlasanK20>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Activate a provider (section 3a.1). Applies to requests submitted after
/// this call, needs no K-20 dialog, and is recorded in the configuration
/// audit log.
#[utoipa::path(
    post,
    path = "/admin/v1/providers/{id}/aktifkan",
    operation_id = "aktifkanProvider",
    tag = "admin",
    params(("id" = Uuid, Path, description = "provider_id")),
    responses(
        (status = 200, description = "Provider aktif", body = Provider, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn aktifkan_provider(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Quota tracker (US-12; KP-07): numbers from the DB, not Redis. Read-only;
/// available to `platform_admin` and `operator`.
#[utoipa::path(
    get,
    path = "/admin/v1/kuota",
    operation_id = "getQuotaTracker",
    tag = "admin",
    params(("upstream_pool_id" = Option<Uuid>, Query, description = "Filter satu upstream pool")),
    responses(
        (status = 200, description = "Baris pelacak kuota per pool/periode; read-only (PA, OP)", body = [KuotaTracker], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_quota_tracker() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Dashboard lalu lintas dan isu (bergaya 9router). Membaca agregat transaksi,
/// antrean, webhook, dan data balikan dari PostgreSQL (`v_transaction_log_tersamar`
/// dan `v_request_tersamar`), serta status kesehatan akun langsung dari Redis.
/// Ketidaktersediaan Redis hanya membuat kolom kesehatan akun bernilai `null`
/// (`redis_tersedia = false`). Tersedia untuk `platform_admin` dan `operator`.
#[utoipa::path(
    get,
    path = "/admin/v1/dashboard",
    operation_id = "getDashboard",
    tag = "admin",
    params(
        ("rentang" = Option<RentangDashboard>, Query, description = "Jendela hitung: 15m, 1h (default), 6h, 24h, atau 7d"),
        ("client_id" = Option<Uuid>, Query, description = "Filter opsional per client"),
        ("upstream_pool_id" = Option<Uuid>, Query, description = "Filter opsional per upstream pool"),
        ("endpoint_id" = Option<Uuid>, Query, description = "Filter opsional per endpoint")
    ),
    responses(
        (status = 200, description = "Agregat lalu lintas PostgreSQL dan kesehatan akun Redis", body = Dashboard, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_dashboard() -> (StatusCode, Json<Problem>) {
    stub()
}

/// List the alert thresholds (ADR-0006 section 7 item 3), in a fixed order.
/// Available to `platform_admin` and `operator`. 503 `service_unavailable` when
/// the database cannot be read.
#[utoipa::path(
    get,
    path = "/admin/v1/alert/ambang",
    operation_id = "listAlertThresholds",
    tag = "admin",
    responses(
        (status = 200, description = "Lima ambang alert dengan nilai, satuan, dan rentang sah", body = [AmbangAlert], headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_alert_thresholds() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Change one alert threshold (PA, MFA guard). The change and one
/// `audit_konfigurasi` row (old value to new value, reason) commit in the same
/// transaction (a failed audit write is 503 and leaves the old value). The value
/// reaches the Prometheus rules only through the controller leader: it exports the
/// thresholds on its next cycle (every 10 s), and the rules read them only from the
/// instance that reports `poolrouter_controller_leader` 1, so the rules see the new
/// value after that cycle and their next evaluation, not at the moment of the PUT.
#[utoipa::path(
    put,
    path = "/admin/v1/alert/ambang/{nama}",
    operation_id = "updateAlertThreshold",
    tag = "admin",
    params(("nama" = AmbangAlertNama, Path, description = "Nama ambang")),
    request_body(content = AmbangAlertPut, content_type = "application/json"),
    responses(
        (status = 200, description = "Ambang tersimpan", body = AmbangAlert, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn update_alert_threshold(
    axum::extract::Path(_nama): axum::extract::Path<AmbangAlertNama>,
    axum::Json(_body): axum::Json<AmbangAlertPut>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

// ---------------------------------------------------------------------------
// Log, audit akses, ekspor (US-14, 16; R-18)
// ---------------------------------------------------------------------------

/// Search the request log (US-14). Every parameter is checked for NIK or NIK
/// fragments (403 `nik_search_forbidden`); the search itself is logged.
#[utoipa::path(
    post,
    path = "/admin/v1/log/cari",
    operation_id = "searchLog",
    tag = "admin",
    request_body(content = LogCariRequest, content_type = "application/json", description = "Rentang waktu wajib; POST agar filter tidak masuk log akses"),
    responses(
        (status = 200, description = "Halaman baris log; nik tersamar untuk OP", body = LogPage, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn search_log(axum::Json(body): axum::Json<LogCariRequest>) -> (StatusCode, Json<Problem>) {
    // Keep S11's closed interval invariant at the trust boundary as well as in
    // the UI; callers cannot bypass the date-range check with a raw request.
    if body.dari > body.sampai {
        let mut problem = Problem::stub();
        problem.status = 422;
        problem.detail = "The time range is not valid.".into();
        return (StatusCode::UNPROCESSABLE_ENTITY, Json(problem));
    }
    stub()
}

/// Ekspor log transaksi operasional ke CSV UTF-8 ter-streaming (`operator` dan
/// `auditor`). NIK selalu tersamar (`************1234`), tanpa payload, batas
/// maksimal 31 hari dan 100.000 baris (`422 export_too_large`), serta menulis
/// satu baris `audit_akses` (`aksi = 'ekspor_log'`).
#[utoipa::path(
    post,
    path = "/admin/v1/log/ekspor",
    operation_id = "exportLog",
    tag = "admin",
    request_body(content = LogCariRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "CSV UTF-8 (18 kolom diagnostik, NIK tersamar, timestamp WIB +07:00)", content_type = "text/csv", body = String, headers(
            ("Content-Disposition" = String, description = "attachment; filename=\"transaction-log-*.csv\""),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn export_log(axum::Json(_body): axum::Json<LogCariRequest>) -> (StatusCode, Json<Problem>) {
    stub()
}

/// One log row by transaction code (US-14); masked for OP.
#[utoipa::path(
    get,
    path = "/admin/v1/log/{kode_transaksi}",
    operation_id = "getLogEntry",
    tag = "admin",
    params(("kode_transaksi" = String, Path, description = "Kode transaksi poolrouter")),
    responses(
        (status = 200, description = "Baris log lengkap; tersamar untuk OP", body = LogEntry, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_log_entry(
    axum::extract::Path(_kode): axum::extract::Path<String>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Auditor-only NIK search (exact 16 digits; no wildcard, prefix or partial
/// NIK). Every call gets an `audit_akses` `cari_nik` row, including page
/// turns and empty results.
#[utoipa::path(
    post,
    path = "/admin/v1/auditor/log/cari-nik",
    operation_id = "searchLogByNik",
    tag = "admin",
    request_body(content = NikCariRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "Baris log dengan NIK utuh", body = LogPage, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn search_log_by_nik(
    axum::Json(_body): axum::Json<NikCariRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Ask for archived rows to be restored for searching (auditor only, fresh MFA). One `minta_restore` audit row is
/// written in the same transaction as the request; the restore itself runs in the background and the caller follows
/// it with `listArsipRestore`. The NIK, if any, never leaves the request in clear text. An auditor may have at most 5
/// requests that are `antre`, `berjalan` or `siap` at once (409 `active_restore_limit_reached` beyond that).
#[utoipa::path(
    post,
    path = "/admin/v1/auditor/arsip/restore",
    operation_id = "createArsipRestore",
    tag = "admin",
    request_body(content = ArsipRestoreRequest, content_type = "application/json"),
    responses(
        (status = 202, description = "Permintaan diterima dan antre", body = ArsipRestoreDiterima, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_arsip_restore(
    axum::Json(_body): axum::Json<ArsipRestoreRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// The restore requests of the caller, newest first (auditor only; no step-up, it only reads the caller's own requests and
/// shows a masked NIK). Other auditors' requests are never listed, and neither the NIK nor its HMAC is ever returned.
#[utoipa::path(
    get,
    path = "/admin/v1/auditor/arsip/restore",
    operation_id = "listArsipRestore",
    tag = "admin",
    params(
        ("status" = Option<StatusRestore>, Query, description = "Hanya permintaan dengan status ini"),
        ("kursor" = Option<String>, Query, description = "Kursor halaman berikutnya (dari jawaban sebelumnya)")
    ),
    responses(
        (status = 200, description = "Permintaan restore milik pemanggil", body = ArsipRestorePage, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_arsip_restore() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Every provider's id and name, for the auditor's archive restore form (auditor only; no step-up: nothing here is
/// personal or secret). The auditor has no other way to learn a provider id, since the provider list of the console
/// belongs to the other roles.
#[utoipa::path(
    get,
    path = "/admin/v1/auditor/providers",
    operation_id = "listProvidersAuditor",
    tag = "admin",
    responses(
        (status = 200, description = "Provider, urut nama; hanya id dan nama", body = ProviderAuditorPage, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_providers_auditor() -> (StatusCode, Json<Problem>) {
    stub()
}

/// Open a payload view (auditor only). One `audit_akses` `lihat_payload` row
/// per opening.
#[utoipa::path(
    post,
    path = "/admin/v1/auditor/payload",
    operation_id = "openPayload",
    tag = "admin",
    request_body(content = PayloadOpenRequest, content_type = "application/json", description = "Tepat satu dari request_id atau kode_transaksi; alasan wajib"),
    responses(
        (status = 200, description = "Payload permintaan (tanpa rahasia)", body = PayloadView, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn open_payload(
    axum::Json(_body): axum::Json<PayloadOpenRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Auditor CSV export (R-18): `Content-Disposition: attachment`,
/// `Cache-Control: no-store`, `Repr-Digest: sha-256=...`,
/// `Accept-Ranges: none`. Above 10,000 rows: 422 `export_too_large`,
/// no file, `ditolak` audit row.
#[utoipa::path(
    post,
    path = "/admin/v1/auditor/log/ekspor",
    operation_id = "exportLogAuditor",
    tag = "admin",
    request_body(content = EksporRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "Berkas CSV", body = String, content_type = "text/csv", headers(
            ("Content-Disposition" = String, description = "attachment; filename=..."),
            ("Cache-Control" = String, description = "Selalu no-store (R-16)"),
            ("Repr-Digest" = String, description = "sha-256=<digest base64>"),
            ("Accept-Ranges" = String, description = "Selalu none")
        ),
            examples(("csv" = (summary = "Dua baris contoh", value = json!("nik,requested_at,status_akses,kode_transaksi,queue_id,client_id\n3175000000000001,2026-11-03T01:02:03Z,diizinkan,PRQ-20261103-000001,0b19c3b4-7c5f-4e2f-9b3a-1a2b3c4d5e6f,c1d2e3f4-0000-0000-0000-000000000001\n"))))
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn export_log_auditor(
    axum::Json(_body): axum::Json<EksporRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Auditor search of `audit_akses` (who did what, when, how long; without
/// `nik_hmac`). Range max 31 days.
#[utoipa::path(
    post,
    path = "/admin/v1/auditor/audit-akses/cari",
    operation_id = "searchAuditAkses",
    tag = "admin",
    request_body(content = AuditCariRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "Halaman baris audit akses", body = AuditAksesPage, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn search_audit_akses(
    axum::Json(_body): axum::Json<AuditCariRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

// ---------------------------------------------------------------------------
// User management (docs/superpowers/specs/2026-11-18-user-management-design.md)
// ---------------------------------------------------------------------------

/// List every admin account with its roles in force, MFA status and SSO link, ordered by username.
/// Platform admin only. No pagination: there are tens of users.
#[utoipa::path(
    get,
    path = "/admin/v1/users",
    operation_id = "listUsers",
    tag = "admin",
    responses(
        (status = 200, description = "Semua pengguna admin, urut username", body = Vec<PenggunaAdmin>, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn list_users() -> (StatusCode, Json<Problem>) {
    stub()
}

/// One admin account. Platform admin only.
#[utoipa::path(
    get,
    path = "/admin/v1/users/{id}",
    operation_id = "getUser",
    tag = "admin",
    params(("id" = Uuid, Path, description = "pengguna_id")),
    responses(
        (status = 200, description = "Pengguna admin", body = PenggunaAdmin, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 400, response = Problem400Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn get_user(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Create an admin account, with the roles in `peran` when given. The server generates a temporary
/// password and returns it once; the user must replace it at the first login (`ganti_password_wajib`).
/// Without `peran` the account holds no role; roles can also be granted later with `grantUserRole`.
/// Account and roles are written in one transaction, and the audit trail is that of creating the user
/// and granting each role in turn. A refused role is 422 with `field` pointing at the item:
/// `peran/{i}/peran` (`butuh_client` for `client_owner` without `client_id`, `sudah_dipakai` for a role
/// listed twice, reported on the later item) or `peran/{i}/berlaku_sampai` (`wajib`, `lewat`,
/// `tidak_diizinkan`, as in `grantUserRole`); only the first refused item is reported and nothing is
/// created. Platform admin only; needs a fresh MFA step-up for a user who has TOTP.
/// When password login is switched off (`POOLROUTER_ADMIN_LOGIN_PASSWORD=mati`) the temporary
/// password would be unusable, so the creation is 409 `user_state_conflict` with `detail`
/// `kata_sandi_dimatikan`. In `platform_admin` mode it is refused too, whatever `peran` holds: without
/// `peran` the new user holds no role yet, so the password could never be used (intended).
#[utoipa::path(
    post,
    path = "/admin/v1/users",
    operation_id = "createUser",
    tag = "admin",
    request_body(content = PenggunaBuatRequest, content_type = "application/json"),
    responses(
        (status = 201, description = "Pengguna dibuat; kata sandi sementara hanya tampil di sini", body = PenggunaBuatHasil, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn create_user(
    axum::Json(_body): axum::Json<PenggunaBuatRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Replace the user's password with a new temporary one, shown once. The user must change it at the
/// next login and every session of the user is ended. An admin cannot reset their own password here
/// (409 `self_action_forbidden`; use `gantiPasswordMandiri`). Refused with 409
/// `user_state_conflict` (`detail` `kata_sandi_dimatikan`) when password login is off for the
/// target (`POOLROUTER_ADMIN_LOGIN_PASSWORD=mati`, or `platform_admin` and the target holds no such
/// role): the temporary password would be unusable.
#[utoipa::path(
    post,
    path = "/admin/v1/users/{id}/password/reset",
    operation_id = "resetUserPassword",
    tag = "admin",
    params(("id" = Uuid, Path, description = "pengguna_id")),
    request_body(content = PenggunaAlasan, content_type = "application/json"),
    responses(
        (status = 200, description = "Kata sandi sementara baru; hanya tampil di sini", body = PasswordSementara, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn reset_user_password(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<PenggunaAlasan>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Grant a role. One platform admin may grant any role to any user, themselves included (ADR-0012).
/// `client_owner` needs a user created with a `client_id`; `auditor` in the `poc` environment needs
/// `berlaku_sampai`. The target's other sessions are ended; the caller's own is kept when the target
/// is the caller. 409 `user_state_conflict` when the role is already held. `platform_admin`
/// takes no `berlaku_sampai` (422 `berlaku_sampai` `tidak_diizinkan`): the last-admin guard counts only
/// grants that do not expire.
#[utoipa::path(
    post,
    path = "/admin/v1/users/{id}/peran",
    operation_id = "grantUserRole",
    tag = "admin",
    params(("id" = Uuid, Path, description = "pengguna_id")),
    request_body(content = PenggunaBeriPeranRequest, content_type = "application/json"),
    responses(
        (status = 200, description = "Pengguna sesudah perubahan", body = PenggunaAdmin, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn grant_user_role(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<PenggunaBeriPeranRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Revoke a role. An admin cannot revoke their own `platform_admin` here (409
/// `self_action_forbidden`), and the last active `platform_admin` cannot lose the role (409
/// `last_admin`). The target's other sessions are ended.
#[utoipa::path(
    post,
    path = "/admin/v1/users/{id}/peran/{peran}/cabut",
    operation_id = "revokeUserRole",
    tag = "admin",
    params(
        ("id" = Uuid, Path, description = "pengguna_id"),
        ("peran" = Peran, Path, description = "Peran yang dicabut")
    ),
    request_body(content = PenggunaAlasan, content_type = "application/json"),
    responses(
        (status = 200, description = "Pengguna sesudah perubahan", body = PenggunaAdmin, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn revoke_user_role(
    axum::extract::Path(_p): axum::extract::Path<(Uuid, String)>,
    axum::Json(_body): axum::Json<PenggunaAlasan>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Deactivate a user: the account cannot log in and every session ends at once. An admin cannot
/// deactivate themselves (409 `self_action_forbidden`), and the last active `platform_admin`
/// cannot be deactivated (409 `last_admin`).
#[utoipa::path(
    post,
    path = "/admin/v1/users/{id}/nonaktifkan",
    operation_id = "nonaktifkanUser",
    tag = "admin",
    params(("id" = Uuid, Path, description = "pengguna_id")),
    request_body(content = PenggunaAlasan, content_type = "application/json"),
    responses(
        (status = 200, description = "Pengguna sesudah perubahan", body = PenggunaAdmin, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn nonaktifkan_user(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<PenggunaAlasan>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Reactivate a user. 409 `user_state_conflict` when the user is already active.
#[utoipa::path(
    post,
    path = "/admin/v1/users/{id}/aktifkan",
    operation_id = "aktifkanUser",
    tag = "admin",
    params(("id" = Uuid, Path, description = "pengguna_id")),
    request_body(content = PenggunaAlasan, content_type = "application/json"),
    responses(
        (status = 200, description = "Pengguna sesudah perubahan", body = PenggunaAdmin, headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn aktifkan_user(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<PenggunaAlasan>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Remove the user's TOTP enrolment (active or pending), the recovery codes and every session. The
/// user logs in with the password alone and may enrol again from their account settings. An admin
/// cannot reset their own MFA (409 `self_action_forbidden`; use `nonaktifkanMfaMandiri`).
#[utoipa::path(
    post,
    path = "/admin/v1/users/{id}/mfa/reset",
    operation_id = "resetUserMfa",
    tag = "admin",
    params(("id" = Uuid, Path, description = "pengguna_id")),
    request_body(content = PenggunaAlasan, content_type = "application/json"),
    responses(
        (status = 204, description = "MFA, kode pemulihan dan sesi pengguna dihapus", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn reset_user_mfa(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<PenggunaAlasan>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Remove the user's SSO link and end every session of the user (unlinking answers a compromised IdP
/// identity). Refused with 409 `user_state_conflict` (`detail` `kata_sandi_dimatikan`) when
/// password login is off for the user: the unlink would leave no way in. An admin cannot unlink their
/// own account here (409 `self_action_forbidden`; use `lepasSsoMandiri`). Linking another user's
/// SSO identity is not an operation yet.
#[utoipa::path(
    post,
    path = "/admin/v1/users/{id}/sso/lepas",
    operation_id = "unlinkUserSso",
    tag = "admin",
    params(("id" = Uuid, Path, description = "pengguna_id")),
    request_body(content = PenggunaAlasan, content_type = "application/json"),
    responses(
        (status = 204, description = "Tautan SSO dilepas", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 404, response = Problem404Admin),
        (status = 409, response = Problem409Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn unlink_user_sso(
    axum::extract::Path(_id): axum::extract::Path<Uuid>,
    axum::Json(_body): axum::Json<PenggunaAlasan>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

/// Change the caller's own password. Every role may call it, and so may a user who holds no role. It
/// is the one operation a session with a temporary password may call besides the session operations.
/// The current password is typed again in the same request and counts against the per-username
/// limiter (a wrong one is 403 `reauthentication_failed`, never 401). On success every other session of
/// the account is ended and this one stays. 409 `user_state_conflict` (`detail`
/// `password_berubah`) when the account's password changed (an admin reset) between the check of the
/// current password and the write: nothing is written and the caller signs in again.
#[utoipa::path(
    post,
    path = "/admin/v1/auth/me/password",
    operation_id = "gantiPasswordMandiri",
    tag = "admin",
    request_body(content = GantiPasswordRequest, content_type = "application/json"),
    responses(
        (status = 204, description = "Kata sandi diganti; sesi lain dihapus, sesi ini tetap", headers(
            ("Cache-Control" = String, description = "Selalu no-store (R-16)")
        )
        ),
        (status = 401, response = Problem401Admin),
        (status = 403, response = Problem403Admin),
        (status = 409, response = Problem409Admin),
        (status = 429, response = Problem429Admin),
        (status = 422, response = Problem422Admin),
        (status = 400, response = Problem400Admin),
        (status = 415, response = Problem415Admin),
        (status = 503, response = Problem503Admin)
    ),
    security(("sessionCookie" = []))
)]
async fn ganti_password_mandiri(
    axum::Json(_body): axum::Json<GantiPasswordRequest>,
) -> (StatusCode, Json<Problem>) {
    stub()
}

// ---------------------------------------------------------------------------
// Document assembly
// ---------------------------------------------------------------------------

/// Adds the admin session-cookie security scheme to the document components.
pub struct SecurityAddon;

impl utoipa::Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
        // Generated code samples need a base URL; the host is a variable with a placeholder
        // default, never a real domain.
        openapi.servers = Some(vec![
            utoipa::openapi::server::ServerBuilder::new()
                .url("https://{host}")
                .description(Some(
                    "PoolRouter admin API; replace host with the deployed hostname",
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
            "sessionCookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::with_description(
                "__Host-pr_session",
                "Cookie sesi admin; HttpOnly, Secure, SameSite=Strict (ADR-0003 section 3.6)",
            ))),
        );
    }
}

#[derive(OpenApi)]
#[openapi(
    info(title = "PoolRouter Admin API", description = "Kontrak admin PoolRouter F0 (SHAA-175): sesi cookie, konfigurasi, K-20, kuota, log/audit. Errors use RFC 9457 problem+json with a closed list of `code` values (Addendum A). There is no `type` member (absent means `about:blank`), `title` is the HTTP reason phrase of `status`, `detail` is an English sentence, and `errors[]` items have `loc`, `type`, `msg` and optional `ctx`; `code` identifies the problem, and the meaning of each `code` is in the API documentation. Tulis hanya dari Origin yang sah; setiap tulis tercatat di audit konfigurasi."),
    paths(
        login, logout, get_me, update_preferensi, get_sesi, perpanjang_sesi,
        mfa_verifikasi, get_metode_auth, mulai_daftar_mfa_mandiri, konfirmasi_daftar_mfa_mandiri,
        nonaktifkan_mfa_mandiri, ganti_kode_pemulihan, verifikasi_mfa_sesi,
        mulai_oidc, callback_oidc, tautkan_sso_mandiri, lepas_sso_mandiri,
        list_providers, get_provider, create_provider, update_provider,
        list_secrets, put_secret, delete_secret,
        list_upstream_pools, get_upstream_pool, create_upstream_pool, update_upstream_pool,
        list_upstream_pool_secrets, put_upstream_pool_secret, delete_upstream_pool_secret,
        get_upstream_pool_kesehatan,
        list_downstream_pools, get_downstream_pool, create_downstream_pool, update_downstream_pool,
        list_clients, get_client, create_client, update_client, get_client_endpoints, set_client_endpoints,
        list_credentials, create_credential,
        get_webhook_config, put_webhook_config, rotate_webhook_secret, list_webhook_log,
        list_webhook_allowlist, put_webhook_allowlist_entry, delete_webhook_allowlist_entry,
        list_endpoints, get_endpoint, create_endpoint, update_endpoint,
        pratinjau_nonaktifkan_client, nonaktifkan_client, aktifkan_client,
        pratinjau_cabut_credential, cabut_credential, aktifkan_credential,
        pratinjau_nonaktifkan_endpoint, nonaktifkan_endpoint, aktifkan_endpoint,
        pratinjau_nonaktifkan_downstream_pool, nonaktifkan_downstream_pool, aktifkan_downstream_pool,
        pratinjau_nonaktifkan_upstream_pool, nonaktifkan_upstream_pool, aktifkan_upstream_pool,
        pratinjau_nonaktifkan_provider, nonaktifkan_provider, aktifkan_provider,
        get_quota_tracker,
        get_dashboard, list_alert_thresholds, update_alert_threshold,
        search_log, export_log, get_log_entry, search_log_by_nik, open_payload, export_log_auditor, search_audit_akses,
        create_arsip_restore, list_arsip_restore, list_providers_auditor,
        list_users, get_user, create_user, reset_user_password, grant_user_role, revoke_user_role,
        nonaktifkan_user, aktifkan_user, reset_user_mfa, unlink_user_sso, ganti_password_mandiri
    ),
    components(schemas(
        LoginRequest, Langkah, LangkahLogin, Me, PreferensiUpdate, SesiStatus,
        KodeMfaRequest, MfaMulaiRequest, KonfirmasiMfaRequest, MfaNonaktifRequest, MfaKodePemulihanRequest,
        MfaDaftar, MfaKonfirmasi, MeMfa, MeSso, MetodeAuth, MetodeLogin, ModePassword,
        SsoMandiriRequest, SsoTautkanUrl,
        PenggunaAdmin, PenggunaPeran, PenggunaMfa, PenggunaSso, StatusMfaPengguna,
        PenggunaBuatRequest, PenggunaBuatPeran, PenggunaBuatHasil, PasswordSementara, PenggunaBeriPeranRequest,
        PenggunaAlasan, GantiPasswordRequest,
        ProviderConfig, ParameterRule, RuleValidasi, Provider,
        SecretRingkas, SecretNilai,
        UpstreamPoolConfig, UpstreamPool,
        DownstreamPoolConfig, DownstreamPool, RuteConfig, Rute, StrategiRute,
        ClientConfig, Client, ClientEndpoints,
        Credential, CredentialCreate, CredentialSecret,
        WebhookConfig, WebhookConfigPut, WebhookSecret, WebhookLog,
        AllowlistEntry, AllowlistPut,
        Endpoint, EndpointConfig, MetadataFieldDef,
        PratinjauK20, UpstreamAktifTerakhir, HasilK20, AlasanK20,
        KuotaTracker,
        Dashboard, DashboardOpsiItem, DashboardFilterOpsi, DashboardRingkasan,
        DashboardTitikWaktu, DashboardUpstreamPool, DashboardRincianMasalah,
        DashboardMasalahClient, DashboardMasalahHttp, DashboardMasalahTolak,
        DashboardMasalahItem, DashboardGalat, DashboardAntrean, DashboardWebhook,
        DashboardDataBalikan, AmbangAlert, AmbangAlertPut,
        JenisMasalahDashboard,
        LogCariRequest, LogBaris, LogPage, LogEntry,
        NikCariRequest, PayloadOpenRequest, PayloadView, EksporRequest,
        ArsipRestoreRequest, ArsipRestoreDiterima, ArsipRestoreItem, ArsipRestorePage, StatusRestore, SumberLog,
        ProviderAuditor, ProviderAuditorPage,
        AuditCariRequest, AuditAksesBaris, AuditAksesPage,
        BahasaUi, JendelaKuota, JenisKredensial, RuleJenis,
        LogMode, MetodeProvider, TlsTrust,
        AlokasiJenis, SifatAlokasi, KlasifikasiMetadata, TipeMetadata,
        RentangDashboard, KelasErrorUpstream, AmbangAlertNama, SatuanAmbang,
        super::problem::ProblemKodeAdmin, super::problem_admin::ProblemAdmin,
        super::problem::ValidasiErrorAdmin, super::problem::LocSegment,
        super::problem::WithheldNameCount, super::enums::ObjectKind
    ), responses(
        Problem401Admin, Problem403Admin, Problem400Admin, Problem404Admin,
        Problem422Admin, Problem429Admin, Problem409Admin, Problem415Admin, Problem503Admin
    )),
    modifiers(&SecurityAddon),
    tags(
        (name = "admin", description = "Backend Web UI admin (kontrak review SHAA-175)")
    )
)]
pub struct AdminDoc;

pub fn yaml() -> Result<String, Box<dyn std::error::Error>> {
    Ok(AdminDoc::openapi().to_yaml()?)
}

/// Router with the admin operation stubs (utoipa-axum keeps annotations and
/// routes from the same functions).
#[allow(clippy::too_many_lines)]
pub fn router() -> OpenApiRouter {
    OpenApiRouter::new()
        .routes(routes!(login))
        .routes(routes!(mfa_verifikasi))
        .routes(routes!(get_metode_auth))
        .routes(routes!(mulai_daftar_mfa_mandiri))
        .routes(routes!(konfirmasi_daftar_mfa_mandiri))
        .routes(routes!(nonaktifkan_mfa_mandiri))
        .routes(routes!(ganti_kode_pemulihan))
        .routes(routes!(verifikasi_mfa_sesi))
        .routes(routes!(mulai_oidc))
        .routes(routes!(callback_oidc))
        .routes(routes!(tautkan_sso_mandiri))
        .routes(routes!(lepas_sso_mandiri))
        .routes(routes!(logout))
        .routes(routes!(get_me))
        .routes(routes!(update_preferensi))
        .routes(routes!(get_sesi))
        .routes(routes!(perpanjang_sesi))
        .routes(routes!(list_providers))
        .routes(routes!(get_provider))
        .routes(routes!(create_provider))
        .routes(routes!(update_provider))
        .routes(routes!(list_secrets))
        .routes(routes!(put_secret))
        .routes(routes!(delete_secret))
        .routes(routes!(list_upstream_pools))
        .routes(routes!(get_upstream_pool))
        .routes(routes!(create_upstream_pool))
        .routes(routes!(update_upstream_pool))
        .routes(routes!(list_upstream_pool_secrets))
        .routes(routes!(put_upstream_pool_secret))
        .routes(routes!(delete_upstream_pool_secret))
        .routes(routes!(get_upstream_pool_kesehatan))
        .routes(routes!(list_downstream_pools))
        .routes(routes!(get_downstream_pool))
        .routes(routes!(create_downstream_pool))
        .routes(routes!(update_downstream_pool))
        .routes(routes!(list_clients))
        .routes(routes!(get_client))
        .routes(routes!(create_client))
        .routes(routes!(update_client))
        .routes(routes!(get_client_endpoints))
        .routes(routes!(set_client_endpoints))
        .routes(routes!(list_credentials))
        .routes(routes!(create_credential))
        .routes(routes!(get_webhook_config))
        .routes(routes!(put_webhook_config))
        .routes(routes!(rotate_webhook_secret))
        .routes(routes!(list_webhook_log))
        .routes(routes!(list_webhook_allowlist))
        .routes(routes!(put_webhook_allowlist_entry))
        .routes(routes!(delete_webhook_allowlist_entry))
        .routes(routes!(list_endpoints))
        .routes(routes!(get_endpoint))
        .routes(routes!(create_endpoint))
        .routes(routes!(update_endpoint))
        .routes(routes!(pratinjau_nonaktifkan_client))
        .routes(routes!(nonaktifkan_client))
        .routes(routes!(aktifkan_client))
        .routes(routes!(pratinjau_cabut_credential))
        .routes(routes!(cabut_credential))
        .routes(routes!(aktifkan_credential))
        .routes(routes!(pratinjau_nonaktifkan_endpoint))
        .routes(routes!(nonaktifkan_endpoint))
        .routes(routes!(aktifkan_endpoint))
        .routes(routes!(pratinjau_nonaktifkan_downstream_pool))
        .routes(routes!(nonaktifkan_downstream_pool))
        .routes(routes!(aktifkan_downstream_pool))
        .routes(routes!(pratinjau_nonaktifkan_upstream_pool))
        .routes(routes!(nonaktifkan_upstream_pool))
        .routes(routes!(aktifkan_upstream_pool))
        .routes(routes!(pratinjau_nonaktifkan_provider))
        .routes(routes!(nonaktifkan_provider))
        .routes(routes!(aktifkan_provider))
        .routes(routes!(get_quota_tracker))
        .routes(routes!(get_dashboard))
        .routes(routes!(list_alert_thresholds))
        .routes(routes!(update_alert_threshold))
        .routes(routes!(search_log))
        .routes(routes!(export_log))
        .routes(routes!(get_log_entry))
        .routes(routes!(search_log_by_nik))
        .routes(routes!(open_payload))
        .routes(routes!(export_log_auditor))
        .routes(routes!(search_audit_akses))
        .routes(routes!(create_arsip_restore))
        .routes(routes!(list_arsip_restore))
        .routes(routes!(list_providers_auditor))
        .routes(routes!(list_users))
        .routes(routes!(get_user))
        .routes(routes!(create_user))
        .routes(routes!(reset_user_password))
        .routes(routes!(grant_user_role))
        .routes(routes!(revoke_user_role))
        .routes(routes!(nonaktifkan_user))
        .routes(routes!(aktifkan_user))
        .routes(routes!(reset_user_mfa))
        .routes(routes!(unlink_user_sso))
        .routes(routes!(ganti_password_mandiri))
}
