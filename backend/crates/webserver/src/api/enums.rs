//! Closed value sets shared by downstream and admin APIs. Names and values
//! follow data contract v0.7.10 (see `backend/openapi/DESIGN.md`).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Status permintaan yang tampil di polling dan webhook. Tidak pernah mundur ke
/// status sebelumnya.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ApiStatus {
    Queued,
    Processing,
    Done,
    Failed,
    Expired,
    Cancelled,
}

/// `failure_reason` sebuah permintaan berstatus `failed`. Daftar nilai tertutup
/// dan tampil ke klien; `code` pada body 502/504 sinkron sama dengan nilai ini.
/// `sync_timeout` hanya muncul pada permintaan sinkron; permintaan asinkron yang
/// gagal sementara, termasuk karena batas waktu, berakhir `retries_exhausted`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FailureReason {
    /// Percobaan terakhir gagal pada kelas gangguan sementara dan tidak ada
    /// percobaan tersisa, atau jendela retry sudah habis. Berlaku juga untuk
    /// pengiriman sinkron (hanya ada satu percobaan efektif).
    #[serde(rename = "retries_exhausted")]
    RetryHabis,
    /// Percobaan gagal pada kelas yang tidak diulang (autentikasi, kuota provider,
    /// kode yang tidak dikenal, respons tidak sah, TLS).
    #[serde(rename = "provider_error")]
    ProviderErrorPermanen,
    /// Panggilan provider sinkron tidak selesai dalam batas waktu.
    #[serde(rename = "sync_timeout")]
    TimeoutSync,
    /// Objek penyedia dinonaktifkan saat permintaan sedang menunggu retry
    /// (`attempt_count > 0`).
    #[serde(rename = "object_inactive")]
    ObjekNonaktif,
}

/// `cancel_reason` sebuah permintaan berstatus `cancelled`. Satu nilai untuk tiap
/// jenis objek; kedua jenis pool memakai `pool_inactive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CancelReason {
    #[serde(rename = "cancelled_by_client")]
    DibatalkanClient,
    #[serde(rename = "client_inactive")]
    ClientNonaktif,
    #[serde(rename = "credential_inactive")]
    KredensialNonaktif,
    #[serde(rename = "endpoint_inactive")]
    EndpointNonaktif,
    #[serde(rename = "pool_inactive")]
    PoolNonaktif,
    #[serde(rename = "provider_inactive")]
    ProviderNonaktif,
}

/// `code` sebuah respons 429. Setiap nilainya disertai `Retry-After`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RateLimitKode {
    #[serde(rename = "quota_exhausted")]
    KuotaHabis,
    #[serde(rename = "sync_share_exhausted")]
    PorsiSyncHabis,
    #[serde(rename = "too_many_rejections")]
    PenolakanBerlebih,
}

/// Interface language (ADR-0003 Addendum A).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum BahasaUi {
    Id,
    En,
}

/// How the session's first factor was proven.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetodeLogin {
    Password,
    Sso,
}

/// Who may log in with a password (`POOLROUTER_ADMIN_LOGIN_PASSWORD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModePassword {
    /// Every active account.
    Semua,
    /// Accounts holding `platform_admin` only (the break-glass path).
    PlatformAdmin,
    /// No password login.
    Mati,
}

/// Jenis objek yang bisa dinonaktifkan. Dikirim di `jenis_objek` pada 403/503
/// `object_inactive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    Endpoint,
    DownstreamPool,
    UpstreamPool,
    Provider,
}

/// Jenis rule validasi pada konfigurasi provider (BRD US-03). F0 tidak
/// menyediakan rule kustom; nilai di luar enum ini ditolak 422.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuleJenis {
    Regex,
    Enum,
    Panjang,
    FormatTanggal,
}

/// HTTP method for the provider call (ADR-0002 D1). Only these two appear in
/// the contract; `GET` may still carry a JSON body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum MetodeProvider {
    Get,
    Post,
}

/// TLS trust for the provider host (ADR-0002 D5, amended 2026-11-20). Four
/// modes. `tanpa_verifikasi` turns certificate verification off on purpose
/// (owner decision, private-network providers); the other three verify.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TlsTrust {
    /// System trust store.
    System,
    /// Operator-supplied CA for this provider; chain and name are still verified
    /// in full (including IP SAN).
    CaKustom,
    /// SPKI pin for this provider, for a self-signed certificate without IP SAN.
    PinSpki,
    /// TLS is used but the certificate chain and host name are NOT verified, so
    /// the provider is not authenticated (a man in the middle can read NIK and
    /// credentials). Takes no CA bundle and no pins. Private networks only.
    TanpaVerifikasi,
}

/// What the transaction log keeps for a provider call. Closed set, the same
/// values as the database `CHECK (log_mode IN ('metadata_only','full_payload'))`.
/// A free string here let the contract advertise values the database rejects
/// (AD5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogMode {
    MetadataOnly,
    FullPayload,
}

impl LogMode {
    /// Column spelling for `provider_config_versi.log_mode`, which is what the
    /// database `CHECK` compares against.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MetadataOnly => "metadata_only",
            Self::FullPayload => "full_payload",
        }
    }
}

/// Jenis kredensial downstream. Hanya dua nilai ini yang ada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JenisKredensial {
    Oauth2,
    ApiKey,
}

/// Periode kuota upstream pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JendelaKuota {
    /// Jendela bergulir 24 jam.
    #[serde(rename = "bergulir_24j")]
    Bergulir24j,
    Kalender,
}

/// Keadaan kesehatan satu akun (upstream pool), ADR-0014 D3: tertutup = sehat, istirahat = sedang
/// beristirahat setelah 429 atau kuota provider habis, terbuka = pemutus sirkuit terbuka, setengah
/// terbuka = satu probe sedang menentukan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeadaanAkunUpstream {
    Tertutup,
    Istirahat,
    Terbuka,
    SetengahTerbuka,
}

/// Jenis alokasi rute downstream pool (ADR-0006 D2): jumlah tetap per
/// periode atau persen dari kuota efektif upstream pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlokasiJenis {
    Exact,
    Persen,
}

impl AlokasiJenis {
    /// Ejaan kolom `downstream_pool_rute.alokasi_jenis`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Persen => "persen",
        }
    }
}

/// Sifat anggaran alokasi (ADR-0006 D2): `reserved` hanya dipakai pemiliknya,
/// `shareable` boleh dipinjam downstream pool lain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SifatAlokasi {
    Reserved,
    Shareable,
}

impl SifatAlokasi {
    /// Ejaan kolom `downstream_pool_rute.sifat`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserved => "reserved",
            Self::Shareable => "shareable",
        }
    }
}

/// How a downstream pool spreads requests over its routes (ADR-0014 D5):
/// `urutan` tries them by `prioritas_rute`, `round_robin` rotates, `berbobot`
/// draws by `bobot`. Spelling of `downstream_pool.strategi_rute`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrategiRute {
    Urutan,
    RoundRobin,
    Berbobot,
}

impl StrategiRute {
    /// Ejaan kolom `downstream_pool.strategi_rute`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Urutan => "urutan",
            Self::RoundRobin => "round_robin",
            Self::Berbobot => "berbobot",
        }
    }

    /// Nilai kolom ke enum; `None` untuk apa pun yang ditolak CHECK.
    pub fn dari_kolom(k: &str) -> Option<Self> {
        match k {
            "urutan" => Some(Self::Urutan),
            "round_robin" => Some(Self::RoundRobin),
            "berbobot" => Some(Self::Berbobot),
            _ => None,
        }
    }
}

/// Klasifikasi field metadata endpoint (kontrak §4). Ejaannya sama dengan
/// `CHECK` kolom `endpoint_metadata_field.klasifikasi`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum KlasifikasiMetadata {
    Internal,
    Terbatas,
    Rahasia,
}

impl KlasifikasiMetadata {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Internal => "Internal",
            Self::Terbatas => "Terbatas",
            Self::Rahasia => "Rahasia",
        }
    }
}

/// Tipe field metadata endpoint; sama dengan `CHECK` kolom
/// `endpoint_metadata_field.tipe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TipeMetadata {
    String,
    Integer,
    Boolean,
    Date,
    Enum,
}

impl TipeMetadata {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Integer => "integer",
            Self::Boolean => "boolean",
            Self::Date => "date",
            Self::Enum => "enum",
        }
    }
}

/// Peran admin. Daftar nilai tertutup; satu pengguna boleh memegang beberapa peran sekaligus
/// (ADR-0012), dan `client_id` hanya diisi untuk pengguna yang terikat client (`client_owner`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Peran {
    Auditor,
    Operator,
    PlatformAdmin,
    ClientOwner,
}

/// Credential lifecycle state (contract EN-02/EN-03, schema `status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatusKredensial {
    Aktif,
    Kedaluwarsa,
    Dicabut,
}

/// Webhook delivery outcome (schema CHECK on `webhook_log.hasil`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HasilWebhook {
    /// 2xx.
    Terkirim,
    /// Non-2xx after delivery.
    GagalHttp,
    /// No usable connection.
    GagalJaringan,
    /// Destination outside the allowlist; never sent.
    DitolakAllowlist,
    /// Failure inside the sender (e.g. secret decryption).
    GagalInternal,
}

/// Failure class of a webhook delivery (contract section 3.3). `provider_sementara`
/// comes from rev 9 (contract v0.7.5 section 11 item 32c). The classes from
/// `domain_tidak_diizinkan` on are the ones the sender itself records when it
/// refuses or fails a delivery, so each value maps to exactly one cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum KelasErrorWebhook {
    Timeout,
    Koneksi,
    RateLimitProvider,
    ResponsTidakValid,
    Tls,
    ProviderSementara,
    /// Destination host is not on the webhook allowlist; never sent.
    DomainTidakDiizinkan,
    /// Destination resolves to a forbidden address (private, loopback, link-local); never sent.
    IpTerlarang,
    /// Destination answered with a redirect; redirects are never followed.
    RedirectDitolak,
    /// Destination answered with a non-2xx status that is not a redirect.
    #[serde(rename = "http_bukan_2xx")]
    HttpBukan2xx,
    /// Delivery failed before an answer: connection error or timeout on the sender side.
    GagalJaringan,
    /// A claimed delivery expired before it was sent and is retried.
    KlaimKedaluwarsa,
    /// The sender failed internally before any request was made.
    GagalInternal,
    /// The webhook signing secret could not be decrypted; nothing was sent.
    DekripsiGagal,
}

/// Where a log row of `searchLogByNik` was read from: the online table, or the temporary copy a restore made from the
/// archive (`arsip_pulih`, BE-4). `searchLog` (operator) only ever answers `online`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SumberLog {
    Online,
    Arsip,
}

impl SumberLog {
    /// The value `fn_auditor_cari_nik` returns in its `sumber` column.
    pub fn dari_kolom(teks: &str) -> Self {
        if teks == "arsip" {
            Self::Arsip
        } else {
            Self::Online
        }
    }
}

/// Status of a restore request (ADR-0006 section 8 item 3). `antre` until the restore worker takes it, `siap` while the
/// restored rows can be searched (14 days), `gagal` with a short `error_terakhir`, `kedaluwarsa` once the rows are gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StatusRestore {
    Antre,
    Berjalan,
    Siap,
    Gagal,
    Kedaluwarsa,
}

impl StatusRestore {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Antre => "antre",
            Self::Berjalan => "berjalan",
            Self::Siap => "siap",
            Self::Gagal => "gagal",
            Self::Kedaluwarsa => "kedaluwarsa",
        }
    }

    pub fn dari_kolom(teks: &str) -> Option<Self> {
        [
            Self::Antre,
            Self::Berjalan,
            Self::Siap,
            Self::Gagal,
            Self::Kedaluwarsa,
        ]
        .into_iter()
        .find(|s| s.as_str() == teks)
    }
}

/// Window of `getDashboard` (`rentang`). Default `1h`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub enum RentangDashboard {
    #[serde(rename = "15m")]
    LimaBelasMenit,
    #[serde(rename = "1h")]
    SatuJam,
    #[serde(rename = "6h")]
    EnamJam,
    #[serde(rename = "24h")]
    DuaPuluhEmpatJam,
    #[serde(rename = "7d")]
    TujuhHari,
}

/// Jenis entri pada feed masalah terbaru di dashboard lalu lintas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum JenisMasalahDashboard {
    Upstream,
    Gerbang,
}

/// `error_class` of an upstream attempt (schema CHECK on `transaction_log`, R-08).
/// The same closed set as the metric label `error_class` of
/// `poolrouter_upstream_attempts_total`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum KelasErrorUpstream {
    Timeout,
    Koneksi,
    Tls,
    ResponsTidakValid,
    AuthDitolak,
    KuotaProviderHabis,
    RateLimitProvider,
    ProviderSementara,
    Lainnya,
}

/// Name of an alert threshold (`poolrouter_ambang_alert{nama}`); a closed set.
/// Mirrors `poolrouter_core::ambang::AmbangAlertNama`; a test pins the equality.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AmbangAlertNama {
    KuotaPeringatan,
    KuotaKritis,
    DlqPesan,
    KredensialSisaHari,
    AdminMfaAktifMin,
}

/// Unit of an alert threshold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SatuanAmbang {
    /// Fraction of the effective quota, 0..1.
    Rasio,
    /// Messages in the dead-letter queues.
    Pesan,
    /// Days.
    Hari,
    /// Platform admins.
    Admin,
}
