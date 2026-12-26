//! HTTP client ke provider (ADR-0002 D5, ADR-0004 §4.2).
//!
//! Satu-satunya pemakai `rustls`/`aws-lc-rs` di crate ini: [`build_provider_client`]
//! merakit `rustls::ClientConfig` sesuai mode trust per provider dan memasangnya ke
//! reqwest lewat `tls_backend_preconfigured`. Mode `tanpa_verifikasi` (keputusan
//! pemilik 2026-11-20, amandemen D5) tetap memakai TLS tetapi tidak memeriksa
//! rantai maupun nama sertifikat.
//!
//! - `system`: root store sistem (rustls-native-certs). Root kosong = gagal, bukan
//!   fallback diam-diam.
//! - `ca_kustom`: CA kustom per provider (rantai dan nama tetap diverifikasi).
//! - `pin_spki`: pin SHA-256 SPKI; masa berlaku sertifikat tidak memblokir.
//! - `tanpa_verifikasi`: sertifikat apa pun diterima (hanya tanda tangan
//!   handshake yang diperiksa). Untuk jaringan privat; dicatat WARN saat klien
//!   dirakit.
//!
//! Redirect tidak diikuti (`Policy::none()`), timeout connect 5 s / total 20 s
//! (ADR-0001 §5a.4, R-04). [`Allowlist`] membatasi tujuan egress ke host:port
//! provider (D4); pemanggil memeriksanya sebelum mengirim request.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use poolrouter_core::kuota::sumber_pg::TIMEOUT_UPSTREAM_BAWAAN_DETIK;
use reqwest::{Client, Url};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls_native_certs::load_native_certs;

/// Mode trust TLS per provider (ADR-0002 D5). `Hash` supaya worker bisa
/// men-cache satu klien per bahan trust (ARC-239).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TlsTrust {
    /// Root store sistem.
    System,
    /// CA kustom per provider (PEM, satu atau lebih sertifikat CA).
    CaKustom { ca_pem: Vec<u8> },
    /// Pin SHA-256 SPKI (satu atau lebih). Masa berlaku sertifikat tidak memblokir.
    PinSpki { pins: Vec<[u8; 32]> },
    /// TLS dipakai, tetapi rantai sertifikat dan nama host TIDAK diverifikasi
    /// (amandemen D5, 2026-11-20). Tidak membawa bahan.
    TanpaVerifikasi,
}

impl TlsTrust {
    /// Nama mode dari konfigurasi provider. `None` for an unknown name: the
    /// caller must reject it rather than fall back to `system`.
    pub fn dari_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "system" | "sistem" => Some(Self::System),
            "ca_kustom" | "ca_custom" | "ca-custom" => Some(Self::CaKustom { ca_pem: Vec::new() }),
            "pin_spki" | "pin-spki" | "pin" => Some(Self::PinSpki { pins: Vec::new() }),
            "tanpa_verifikasi" | "tanpa-verifikasi" => Some(Self::TanpaVerifikasi),
            _ => None,
        }
    }
}

/// Galat saat merakit klien.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GalatKlien {
    #[error("CA kustom tidak valid: {0}")]
    CaTidakValid(String),
    #[error("pin SPKI harus 32 byte SHA-256")]
    PinTidakValid,
    #[error("gagal memuat root store sistem: {0}")]
    RootSistem(String),
    #[error("base URL provider tidak valid: {0}")]
    BaseUrlTidakValid(String),
    #[error("gagal merakit ClientConfig: {0}")]
    Config(String),
    #[error("gagal membangun klien HTTP: {0}")]
    Klien(String),
}

/// Batas waktu default (ADR-0001 §5a.4, R-04).
pub const BATAS_CONNECT: Duration = Duration::from_secs(5);
/// Total = bawaan `core` (`TIMEOUT_UPSTREAM_BAWAAN_DETIK`, 20 s) supaya klien dan
/// TTL slot tidak bisa berbeda (ARC-241).
pub const BATAS_TOTAL: Duration =
    Duration::from_secs(TIMEOUT_UPSTREAM_BAWAAN_DETIK.cast_unsigned());

/// Batas ukuran body respons provider, dalam byte (ARC-241). Respons Dukcapil
/// berupa JSON beberapa KB; 1 MiB memberi ruang lebar tetapi menutup respons
/// tak terbatas dari provider yang rusak atau disusupi.
pub const BATAS_BODY_RESPONS: usize = 1 << 20;

/// Konfigurasi optional untuk klien adapter provider.
pub struct ProviderClientConfig {
    pub connect_timeout: Duration,
    pub total_timeout: Duration,
    /// Izinkan skema `http` (base URL provider `http://`). Bawaan `false`:
    /// klien `https_only`.
    pub izinkan_http: bool,
}

impl Default for ProviderClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: BATAS_CONNECT,
            total_timeout: BATAS_TOTAL,
            izinkan_http: false,
        }
    }
}

/// Allowlist host:port untuk egress provider (ADR-0002 D4).
///
/// `http` atau `https` diterima, dan skema itu ikut terkunci: base URL `http`
/// hanya mengizinkan `http` ke host:port itu, base URL `https` hanya `https`.
/// `Client` tetap `https_only` kecuali [`ProviderClientConfig::izinkan_http`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowlist {
    https: bool,
    host: String,
    port: u16,
}

impl Allowlist {
    pub fn dari_base_url(base_url: &str) -> Result<Self, GalatKlien> {
        let url = Url::parse(base_url).map_err(|e| GalatKlien::BaseUrlTidakValid(e.to_string()))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(GalatKlien::BaseUrlTidakValid(
                "skema harus http atau https".to_owned(),
            ));
        }
        let host = url
            .host_str()
            .ok_or_else(|| GalatKlien::BaseUrlTidakValid("host kosong".to_owned()))?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| GalatKlien::BaseUrlTidakValid("port tidak diketahui".to_owned()))?;
        Ok(Self {
            https: url.scheme() == "https",
            host: host.to_ascii_lowercase(),
            port,
        })
    }

    /// Base URL-nya `http` (tanpa TLS): klien harus dirakit dengan `izinkan_http`.
    pub fn menerima_http(&self) -> bool {
        !self.https
    }

    pub fn izinkan(&self, url: &Url) -> bool {
        (url.scheme() == "https") == self.https
            && url
                .host_str()
                .is_some_and(|h| h.eq_ignore_ascii_case(&self.host))
            && url.port_or_known_default() == Some(self.port)
    }
}

/// Rakit `reqwest::Client` dengan trust TLS per provider (timeout default).
pub fn build_provider_client(trust: TlsTrust) -> Result<Client, GalatKlien> {
    build_provider_client_with_config(trust, ProviderClientConfig::default())
}

/// Rakit `reqwest::Client` dengan trust TLS per provider dan konfigurasi custom.
pub fn build_provider_client_with_config(
    trust: TlsTrust,
    cfg: ProviderClientConfig,
) -> Result<Client, GalatKlien> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    // Pesan tanpa URL, host, atau bahan: hanya mode yang dilonggarkan.
    if matches!(trust, TlsTrust::TanpaVerifikasi) {
        tracing::warn!(
            "provider client: tls_trust = tanpa_verifikasi, the server certificate chain and name are NOT verified"
        );
    }
    if cfg.izinkan_http {
        tracing::warn!("provider client: plain http allowed, traffic is not encrypted");
    }
    let config = match trust {
        TlsTrust::System => {
            let hasil = load_native_certs();
            let mut roots = rustls::RootCertStore::empty();
            for cert in hasil.certs {
                let _ = roots.add(cert);
            }
            if roots.is_empty() {
                return Err(GalatKlien::RootSistem(format!(
                    "root store sistem kosong ({} galat baca)",
                    hasil.errors.len()
                )));
            }
            builder(Arc::clone(&provider))?
                .with_root_certificates(roots)
                .with_no_client_auth()
        }
        TlsTrust::CaKustom { ca_pem } => {
            let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(&ca_pem)
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| GalatKlien::CaTidakValid(e.to_string()))?;
            if certs.is_empty() {
                return Err(GalatKlien::CaTidakValid(
                    "tidak ada sertifikat CA di PEM".to_owned(),
                ));
            }
            let mut roots = rustls::RootCertStore::empty();
            for c in certs {
                roots
                    .add(c)
                    .map_err(|e| GalatKlien::CaTidakValid(e.to_string()))?;
            }
            builder(Arc::clone(&provider))?
                .with_root_certificates(roots)
                .with_no_client_auth()
        }
        TlsTrust::PinSpki { pins } => {
            if pins.is_empty() {
                return Err(GalatKlien::PinTidakValid);
            }
            let verifier = PinSpkiVerifier::new(pins, Arc::clone(&provider));
            builder(Arc::clone(&provider))?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(verifier))
                .with_no_client_auth()
        }
        TlsTrust::TanpaVerifikasi => {
            let verifier = TanpaVerifikasiVerifier {
                provider: Arc::clone(&provider),
            };
            builder(Arc::clone(&provider))?
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(verifier))
                .with_no_client_auth()
        }
    };

    Client::builder()
        .https_only(!cfg.izinkan_http)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(cfg.connect_timeout)
        .timeout(cfg.total_timeout)
        .tls_backend_preconfigured(config)
        .build()
        .map_err(|e| GalatKlien::Klien(e.to_string()))
}

fn builder(
    provider: Arc<rustls::crypto::CryptoProvider>,
) -> Result<rustls::ConfigBuilder<rustls::ClientConfig, rustls::WantsVerifier>, GalatKlien> {
    rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| GalatKlien::Config(e.to_string()))
}

/// Verifier pin SPKI SHA-256. Masa berlaku sertifikat tidak memblokir (D5).
/// Handshake ditandatangani dengan verifikasi nyata, bukan diam-diam.
#[derive(Debug)]
struct PinSpkiVerifier {
    pins: Vec<[u8; 32]>,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl PinSpkiVerifier {
    fn new(pins: Vec<[u8; 32]>, provider: Arc<rustls::crypto::CryptoProvider>) -> Self {
        Self { pins, provider }
    }
}

impl ServerCertVerifier for PinSpkiVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        use sha2::{Digest, Sha256};
        let spki = spki_dari_cert(end_entity).ok_or(rustls::Error::InvalidCertificate(
            rustls::CertificateError::UnknownIssuer,
        ))?;
        let hash = Sha256::digest(&spki);
        let hash: [u8; 32] = hash.into();
        if self.pins.contains(&hash) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(
                rustls::CertificateError::UnknownIssuer,
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Verifier `tanpa_verifikasi`: rantai, nama, dan masa berlaku sertifikat tidak
/// diperiksa. Tanda tangan handshake tetap diverifikasi dengan algoritma crypto
/// provider, jadi sesi tetap terenkripsi dan terikat ke kunci sertifikat yang
/// disodorkan server (tanpa autentikasi server).
#[derive(Debug)]
struct TanpaVerifikasiVerifier {
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for TanpaVerifikasiVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Ekstrak SubjectPublicKeyInfo (DER) dari sertifikat X.509.
fn spki_dari_cert(cert: &CertificateDer<'_>) -> Option<Vec<u8>> {
    use x509_parser::prelude::*;
    let (_, parsed) = X509Certificate::from_der(cert.as_ref()).ok()?;
    Some(parsed.tbs_certificate.subject_pki.raw.to_vec())
}

/// Kirim satu request ke provider lewat klien hasil [`build_provider_client`]
/// (ARC-66). Respons HTTP apa pun kodenya adalah `Ok`; `Err` hanya untuk
/// transport. Pemanggil wajib sudah memeriksa URL dengan [`Allowlist`].
///
/// Body dikirim sebagai `String` utuh sehingga ber-`Content-Length` (D1, GET
/// dengan body). `batas_total` menimpa timeout total klien untuk request ini.
pub async fn kirim(
    klien: &Client,
    metode: &str,
    url: &str,
    body: Option<String>,
    batas_total: Duration,
) -> Result<crate::hasil::ResponsMentah, crate::GagalPanggilProvider> {
    // Metode berasal dari dokumen yang sudah divalidasi admin API (GET/POST);
    // metode lain adalah konfigurasi rusak dan dipetakan ke `lainnya`.
    let metode = reqwest::Method::from_bytes(metode.as_bytes())
        .map_err(|_| crate::GagalPanggilProvider::HttpKlien { status: 0 })?;
    let mut rb = klien.request(metode, url).timeout(batas_total);
    if let Some(body) = body {
        rb = rb.header("content-type", "application/json").body(body);
    }
    let jawab = rb.send().await.map_err(petakan_reqwest)?;
    let status = jawab.status().as_u16();
    let content_type = poolrouter_core::status_api::sanitize_content_type(
        jawab
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
    );
    // Hanya 429 dan 503 yang memakai `Retry-After` (ADR-0014 D3); status lain
    // tidak membawanya walau providernya mengirim.
    let retry_after = if matches!(status, 429 | 503) {
        baca_retry_after(
            jawab.headers().get(reqwest::header::RETRY_AFTER),
            SystemTime::now(),
        )
    } else {
        None
    };
    let body = baca_body(jawab, BATAS_BODY_RESPONS).await?;
    Ok(crate::hasil::ResponsMentah {
        status,
        content_type,
        body,
        retry_after,
    })
}

/// `Retry-After` (RFC 9110 bagian 10.2.3): detik bulat atau HTTP-date. Selain
/// itu (kosong, sampah, negatif, tanggal yang sudah lewat, tidak terbaca)
/// `None`, sehingga pemanggil memakai istirahat bawaan. Detik yang melimpah
/// dari `u64` jenuh ke `u64::MAX` (provider tetap meminta menunggu lama);
/// batas atasnya ditegakkan penerima (`rute::sehat`, sehat_catat).
pub fn baca_retry_after(
    nilai: Option<&reqwest::header::HeaderValue>,
    sekarang: SystemTime,
) -> Option<Duration> {
    let teks = nilai?.to_str().ok()?.trim();
    if !teks.is_empty() && teks.bytes().all(|b| b.is_ascii_digit()) {
        // Semua digit, jadi satu-satunya galat parse adalah melimpah.
        return Some(Duration::from_secs(teks.parse::<u64>().unwrap_or(u64::MAX)));
    }
    httpdate::parse_http_date(teks)
        .ok()?
        .duration_since(sekarang)
        .ok()
}

/// Baca body respons paling banyak `batas` byte (ARC-241). Dipakai `kirim` dan
/// worker supaya kedua jalur memakai satu batas. Ukuran yang diumumkan
/// `Content-Length` ditolak sebelum satu byte pun dibaca; tanpa itu (atau bila
/// header berbohong) pembacaan berhenti begitu jumlahnya melewati batas.
/// Melebihi batas menjadi `ResponsTidakValid` (final, tidak di-retry); status
/// HTTP-nya tidak dibawa karena tidak ada body yang bisa dinilai.
pub async fn baca_body(
    mut jawab: reqwest::Response,
    batas: usize,
) -> Result<Vec<u8>, crate::GagalPanggilProvider> {
    let melebihi =
        || crate::GagalPanggilProvider::ResponsTidakValid("body respons melebihi batas".to_owned());
    if jawab
        .content_length()
        .is_some_and(|n| n > u64::try_from(batas).unwrap_or(u64::MAX))
    {
        return Err(melebihi());
    }
    let mut body = Vec::new();
    while let Some(bagian) = jawab.chunk().await.map_err(petakan_reqwest)? {
        if bagian.len() > batas - body.len() {
            return Err(melebihi());
        }
        body.extend_from_slice(&bagian);
    }
    Ok(body)
}

/// Galat `reqwest` → [`crate::GagalPanggilProvider`], tanpa URL (URL hasil render
/// bisa memuat NIK atau secret).
///
/// Kegagalan verifikasi sertifikat (galat `rustls` di rantai `source()`)
/// menjadi `Tls`, bukan `Koneksi`: ADR-0002 D5 dan uji 6 menuntut `tls` yang
/// tidak di-retry. Galat saat merakit request (URL rusak, skema bukan https
/// pada klien `https_only`) adalah konfigurasi, jadi `HttpKlien` → `lainnya`.
///
/// PERINGATAN VERSI: deteksi ini rapuh terhadap versi. Galat `rustls` tidak
/// selalu terlihat lewat `source()`, jadi selain downcast ia memeriksa teks
/// `Debug` (`InvalidCertificate`) dan `Display` (`invalid peer certificate`).
/// Dikunci uji `kirim_pin_salah_dipetakan_tls_tanpa_data_aplikasi` dan
/// `kirim_ca_salah_dipetakan_tls_tanpa_data_aplikasi` pada reqwest 0.13.5,
/// rustls 0.23.46, hyper-rustls 0.27.10, hyper-util 0.1.21 (`Cargo.lock`). Naik
/// versi salah satunya dan uji itu merah: periksa rantai galatnya dan perbarui
/// detektor, jangan melonggarkan uji, karena `Tls` yang meleset menjadi
/// `Koneksi` yang di-retry (ADR-0002 D5 menuntut `tls` tidak di-retry).
pub fn petakan_reqwest(e: reqwest::Error) -> crate::GagalPanggilProvider {
    if e.is_timeout() {
        return crate::GagalPanggilProvider::Timeout;
    }
    if e.is_builder() {
        return crate::GagalPanggilProvider::HttpKlien { status: 0 };
    }
    // `Debug` reqwest memuat seluruh rantai `source` (termasuk
    // `InvalidCertificate`); hanya diperiksa, tidak pernah dicatat (memuat URL).
    let tls = ada_galat_tls(&e) || format!("{e:?}").contains("InvalidCertificate");
    let pesan = e.without_url().to_string();
    if tls {
        crate::GagalPanggilProvider::Tls(pesan)
    } else {
        crate::GagalPanggilProvider::Koneksi(pesan)
    }
}

fn ada_galat_tls(e: &(dyn std::error::Error + 'static)) -> bool {
    let mut kini = Some(e);
    while let Some(g) = kini {
        if galat_tls_di(g) {
            return true;
        }
        kini = g.source();
    }
    false
}

/// Satu tingkat rantai galat. Dua bungkus menyembunyikan galat `rustls` dari
/// `source()`: `io::Error` (galat dalamnya hanya lewat `get_ref`) dan konektor
/// yang hanya membawa teks. Teks `invalid peer certificate` adalah `Display`
/// milik `rustls::Error::InvalidCertificate`.
fn galat_tls_di(g: &(dyn std::error::Error + 'static)) -> bool {
    if g.downcast_ref::<rustls::Error>().is_some() {
        return true;
    }
    if let Some(dalam) = g
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::get_ref)
    {
        return galat_tls_di(dalam) || ada_galat_tls(dalam);
    }
    g.to_string().contains("invalid peer certificate")
}
