//! Panggilan provider untuk jalur sync (ARC-66, ADR-0001 rev 15 §4, §5a.4;
//! ADR-0002 D1–D5).
//!
//! Dua tahap, dan alasannya:
//!
//! 1. [`PemanggilProvider::siapkan`]: semua langkah yang bisa gagal karena
//!    konfigurasi (dokumen provider/endpoint pada versi aktif, secret, render
//!    template, klien TLS, allowlist) dijalankan **setelah** kuota intake dan
//!    token sync (ADR-0001 bagian 4: validasi, cek kuota, token, render) dan
//!    **sebelum** baris apa pun ditulis. Request yang ditolak 429 tidak membaca
//!    secret, dan kuota habis dijawab 429 walau konfigurasinya rusak. Gagal di
//!    sini = 503 tanpa baris dan tanpa INCR `attempts`; handler mengembalikan
//!    slot dari token. Sama dengan worker yang menolak sebelum CAS (M-03: tidak
//!    ada baris log untuk panggilan yang tidak pernah keluar).
//! 2. [`PanggilanSiap::kirim`]: satu panggilan HTTP, dijalankan handler di
//!    dalam `tokio::spawn` setelah log percobaan ter-commit (AC-27, AC-29).
//!
//! Implementasi produksi [`PemanggilHttp`] memakai kode yang sama dengan worker
//! (`poolrouter_adapter_provider::dokumen` untuk render dan penyamaran secret,
//! `::hasil` untuk pemetaan HTTP/transport ke `error_class`) dan klien TLS per
//! versi provider dari `::client`.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use poolrouter_adapter_provider::client::{
    Allowlist, ProviderClientConfig, build_provider_client_with_config, kirim,
};
use poolrouter_adapter_provider::dokumen::{self, DokumenProvider};
use poolrouter_adapter_provider::hasil::{Akhir, nilai_hasil};
use poolrouter_core::retry::ErrorClass;
use poolrouter_core::secret::Brankas;
use poolrouter_core::secret_akun::buka_secret_akun;
use serde_json::Value;
use sqlx::PgPool;
use sqlx::types::Json;
use uuid::Uuid;

use super::downstream_sesi::{Fut, GalatDownstream, Hasil};
use super::permintaan::{HasilPanggilan, ResponsPassthrough};

/// Satu percobaan sync. `input` hanya hidup di memori proses; implementasi
/// tidak boleh mencatatnya di log.
#[derive(Clone)]
pub struct PanggilanProvider {
    pub request_id: Uuid,
    /// `transactionId` untuk provider (K-25, ADR-0002 D2), UUIDv7 per panggilan.
    pub kode_transaksi: Uuid,
    pub provider_id: Uuid,
    /// Akun yang dipanggil: pemilik override secret (ADR-0014 D2).
    pub upstream_pool_id: Uuid,
    pub endpoint_id: Uuid,
    pub provider_config_version: i32,
    pub endpoint_config_version: i32,
    /// `log_mode` efektif `full_payload`: `request_payload`/`response_payload`
    /// diisi keluaran log (secret sebagai penanda), selain itu NULL (R-05).
    pub full_payload: bool,
    pub input: Value,
}

impl std::fmt::Debug for PanggilanProvider {
    // `input` memuat NIK; `Debug` tidak pernah mencetaknya (AC-4).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PanggilanProvider")
            .field("request_id", &self.request_id)
            .field("kode_transaksi", &self.kode_transaksi)
            .field("provider_id", &self.provider_id)
            .field("upstream_pool_id", &self.upstream_pool_id)
            .finish_non_exhaustive()
    }
}

/// Hasil satu panggilan beserta `transaction_log.response_payload`.
#[derive(Debug, Clone)]
pub struct HasilProvider {
    pub hasil: HasilPanggilan,
    /// Hanya pada `full_payload` dan bila provider menjawab; nilai secret yang
    /// digemakan provider sudah diganti penanda.
    pub response_payload: Option<Value>,
    /// `Retry-After` dari respons provider (429/503) bila terbaca (ADR-0014 D3): kesehatan akun beristirahat selama itu.
    /// Bukan bagian [`HasilPanggilan`], karena yang menulis baris tidak membutuhkannya.
    pub retry_after: Option<Duration>,
}

/// Panggilan yang tertunda: menerima timeout total upstream pool terpilih.
pub type Kirim = Box<dyn FnOnce(Duration) -> Fut<'static, HasilProvider> + Send>;

/// Panggilan yang sudah dirender dan siap dikirim.
pub struct PanggilanSiap {
    /// `transaction_log.request_payload` (keluaran log), `None` pada
    /// `metadata_only`.
    pub request_payload: Option<Value>,
    pub kirim: Kirim,
}

pub trait PemanggilProvider: Send + Sync + 'static {
    /// Tahap 1. `Err` hanya `Layanan` (503) dan tidak pernah memuat detail.
    fn siapkan(&self, p: PanggilanProvider) -> Fut<'_, Hasil<PanggilanSiap>>;
}

// ------------------------------------------------------------------ port

/// Dokumen konfigurasi dan secret provider. Produksi: [`SumberPg`] (`pr_api`).
pub trait SumberPanggilan: Send + Sync + 'static {
    /// `provider_config_versi.dokumen` pada versi itu.
    fn dokumen_provider(&self, provider_id: Uuid, versi: i32) -> Fut<'_, Hasil<Value>>;
    /// `endpoint_config_versi.dokumen` pada versi itu (sumber `parameter_literal`).
    fn dokumen_endpoint(&self, endpoint_id: Uuid, versi: i32) -> Fut<'_, Hasil<Option<Value>>>;
    /// Nilai setiap secret yang disebut untuk akun `upstream_pool_id` (override akun dulu, lalu
    /// global); satu yang hilang atau tidak terbuka = galat. Peta ini juga dipakai menyamarkan
    /// respons, jadi harus peta gabungan, bukan peta global.
    fn secret(
        &self,
        upstream_pool_id: Uuid,
        nama: Vec<String>,
    ) -> Fut<'_, Hasil<BTreeMap<String, String>>>;
}

/// Klien HTTP satu versi provider beserta allowlist tujuan (ADR-0002 D4, D5).
pub struct KlienProvider {
    http: reqwest::Client,
    allowlist: Option<Allowlist>,
}

impl KlienProvider {
    /// Produksi: trust TLS dari dokumen provider, `https_only` (kecuali base URL
    /// `http://`), tanpa redirect, dan allowlist host:port dari `base_url`.
    ///
    /// Trust dirakit dari mode dan bahannya (`tls_ca_pem`, `tls_pin_spki`) oleh
    /// [`DokumenProvider::trust`]. Mode tanpa bahan, atau bahan yang tidak cocok
    /// dengan mode, ditolak di sini (fail-closed, tanpa koneksi keluar).
    pub fn tls(dok: &DokumenProvider) -> Result<Self, String> {
        let trust = dok.trust().map_err(|e| e.to_string())?;
        let allowlist = Allowlist::dari_base_url(&dok.base_url).map_err(|e| e.to_string())?;
        // Base URL `http://` membuka klien untuk skema itu saja; allowlist tetap
        // mengunci skema, host, dan port.
        let cfg = ProviderClientConfig {
            izinkan_http: allowlist.menerima_http(),
            ..ProviderClientConfig::default()
        };
        let http = build_provider_client_with_config(trust, cfg).map_err(|e| e.to_string())?;
        Ok(Self {
            http,
            allowlist: Some(allowlist),
        })
    }

    /// Klien tanpa TLS dan tanpa allowlist, khusus uji terhadap mock HTTP
    /// lokal. Produksi selalu lewat [`KlienProvider::tls`] ([`TransportTls`]).
    pub fn tanpa_tls_untuk_uji(http: reqwest::Client) -> Self {
        Self {
            http,
            allowlist: None,
        }
    }

    fn izinkan(&self, url: &str) -> bool {
        match &self.allowlist {
            None => true,
            Some(a) => reqwest::Url::parse(url).is_ok_and(|u| a.izinkan(&u)),
        }
    }
}

/// Cara membangun [`KlienProvider`] untuk satu versi dokumen provider.
pub trait Transport: Send + Sync + 'static {
    fn klien(&self, dok: &DokumenProvider) -> Result<KlienProvider, String>;
}

/// Transport produksi: [`KlienProvider::tls`].
pub struct TransportTls;

impl Transport for TransportTls {
    fn klien(&self, dok: &DokumenProvider) -> Result<KlienProvider, String> {
        KlienProvider::tls(dok)
    }
}

// ------------------------------------------------------------------ produksi

struct ProviderSiap {
    dok: DokumenProvider,
    klien: KlienProvider,
}

type KunciVersi = (Uuid, i32);
type CacheProvider = Mutex<HashMap<KunciVersi, Arc<ProviderSiap>>>;
type CacheLiteral = Mutex<HashMap<KunciVersi, Arc<BTreeMap<String, String>>>>;

/// [`PemanggilProvider`] di atas adapter provider.
///
/// Dokumen versi konfigurasi tidak pernah berubah setelah ditulis, jadi dokumen
/// yang sudah dibaca dan klien HTTP-nya di-cache per `(id, versi)`: satu klien
/// dan connection pool per versi provider, dibangun ulang saat versi berganti
/// (ADR-0002 D5). Secret dibaca ulang setiap panggilan supaya rotasi langsung
/// berlaku.
pub struct PemanggilHttp<S, T> {
    sumber: S,
    transport: T,
    provider: CacheProvider,
    literal: CacheLiteral,
}

impl<S: SumberPanggilan, T: Transport> PemanggilHttp<S, T> {
    pub fn baru(sumber: S, transport: T) -> Self {
        Self {
            sumber,
            transport,
            provider: Mutex::new(HashMap::new()),
            literal: Mutex::new(HashMap::new()),
        }
    }

    async fn provider(&self, id: Uuid, versi: i32) -> Hasil<Arc<ProviderSiap>> {
        let ada = self
            .provider
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(id, versi))
            .cloned();
        if let Some(p) = ada {
            return Ok(p);
        }
        let mentah = self.sumber.dokumen_provider(id, versi).await?;
        let dok = dokumen::baca_dokumen_provider(&mentah).map_err(|e| {
            // Pesan hanya menyebut kunci yang bermasalah, tidak pernah nilai.
            tracing::error!(provider_id = %id, versi, error = %e,
                "sync: dokumen provider tidak bisa dipakai");
            GalatDownstream::Layanan
        })?;
        let klien = self.transport.klien(&dok).map_err(|e| {
            tracing::error!(provider_id = %id, versi, error = %e,
                "sync: klien provider tidak bisa dibangun");
            GalatDownstream::Layanan
        })?;
        let siap = Arc::new(ProviderSiap { dok, klien });
        self.provider
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((id, versi), Arc::clone(&siap));
        Ok(siap)
    }

    async fn literal(&self, id: Uuid, versi: i32) -> Hasil<Arc<BTreeMap<String, String>>> {
        let ada = self
            .literal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(id, versi))
            .cloned();
        if let Some(l) = ada {
            return Ok(l);
        }
        let dok = self.sumber.dokumen_endpoint(id, versi).await?;
        let literal = Arc::new(dokumen::parameter_literal(dok.as_ref()));
        self.literal
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((id, versi), Arc::clone(&literal));
        Ok(literal)
    }

    async fn siapkan_dalam(&self, p: PanggilanProvider) -> Hasil<PanggilanSiap> {
        let prov = self
            .provider(p.provider_id, p.provider_config_version)
            .await?;
        let literal = self
            .literal(p.endpoint_id, p.endpoint_config_version)
            .await?;
        let input = dokumen::nilai_input(Some(&p.input));
        let nama =
            dokumen::nama_secret(&[prov.dok.base_url.as_str(), prov.dok.body_template.as_str()]);
        let secret = self.sumber.secret(p.upstream_pool_id, nama).await?;
        let rakitan = dokumen::rakit(&prov.dok, &input, &literal, &secret, p.kode_transaksi)
            .map_err(|e| {
                // `RenderError` hanya menyebut nama placeholder, bukan nilai.
                tracing::error!(provider_id = %p.provider_id, error = %e,
                    "sync: render template provider gagal");
                GalatDownstream::Layanan
            })?;
        if !prov.klien.izinkan(&rakitan.kabel_url) {
            tracing::error!(provider_id = %p.provider_id,
                "sync: URL hasil render di luar allowlist provider");
            return Err(GalatDownstream::Layanan);
        }
        let request_payload = p
            .full_payload
            .then(|| dokumen::payload_permintaan(&prov.dok.metode, &rakitan));
        let full = p.full_payload;
        let url = rakitan.kabel_url.clone();
        let body = rakitan.kabel_body.clone();
        let kirim_ini: Kirim = Box::new(move |batas: Duration| -> Fut<'static, HasilProvider> {
            Box::pin(async move {
                let hasil = kirim(&prov.klien.http, &prov.dok.metode, &url, body, batas).await;
                let akhir = nilai_hasil(&hasil, &secret);
                let retry_after = akhir.retry_after;
                let response_payload = if full {
                    hasil
                        .as_ref()
                        .ok()
                        .map(|r| dokumen::payload_respons(&r.body, &secret))
                } else {
                    None
                };
                HasilProvider {
                    hasil: hasil_panggilan(akhir),
                    response_payload,
                    retry_after,
                }
            })
        });
        Ok(PanggilanSiap {
            request_payload,
            kirim: kirim_ini,
        })
    }
}

impl<S: SumberPanggilan, T: Transport> PemanggilProvider for PemanggilHttp<S, T> {
    fn siapkan(&self, p: PanggilanProvider) -> Fut<'_, Hasil<PanggilanSiap>> {
        Box::pin(async move { self.siapkan_dalam(p).await })
    }
}

/// [`Akhir`] (bentuk worker) → [`HasilPanggilan`] (bentuk handler).
pub fn hasil_panggilan(akhir: Akhir) -> HasilPanggilan {
    let Akhir {
        error_class,
        http_status,
        content_type,
        raw_body,
        output,
        ..
    } = akhir;
    let respons = match (http_status, raw_body, output) {
        (Some(http_status), Some(raw_body), Some(output)) => Some(ResponsPassthrough {
            http_status,
            content_type,
            raw_body,
            output,
        }),
        _ => None,
    };
    match (error_class, respons) {
        (None, Some(r)) => HasilPanggilan::Berhasil(r),
        (kelas, r) => HasilPanggilan::Gagal {
            kelas: kelas.unwrap_or(ErrorClass::Lainnya),
            respons: r,
        },
    }
}

/// [`SumberPanggilan`] di PostgreSQL sebagai `pr_api` (grant SELECT
/// `provider_config_versi`, `endpoint_config_versi`, `provider_secret`,
/// `upstream_pool_secret`). Secret dibuka di proses dengan KEK (`POOLROUTER_KEK`), seperti worker.
pub struct SumberPg {
    pool: PgPool,
    brankas: Brankas,
}

impl SumberPg {
    pub fn baru(pool: PgPool, brankas: Brankas) -> Self {
        Self { pool, brankas }
    }

    async fn dokumen_provider_dalam(&self, id: Uuid, versi: i32) -> Hasil<Value> {
        let dok: Option<Json<Value>> = sqlx::query_scalar(
            "SELECT dokumen FROM provider_config_versi WHERE provider_id = $1 AND versi = $2",
        )
        .bind(id)
        .bind(versi)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| GalatDownstream::Layanan)?;
        dok.map(|j| j.0).ok_or(GalatDownstream::Layanan)
    }

    async fn dokumen_endpoint_dalam(&self, id: Uuid, versi: i32) -> Hasil<Option<Value>> {
        let dok: Option<Json<Value>> = sqlx::query_scalar(
            "SELECT dokumen FROM endpoint_config_versi \
              WHERE downstream_endpoint_id = $1 AND versi = $2",
        )
        .bind(id)
        .bind(versi)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| GalatDownstream::Layanan)?;
        Ok(dok.map(|j| j.0))
    }

    async fn secret_dalam(
        &self,
        upstream_pool_id: Uuid,
        nama: Vec<String>,
    ) -> Hasil<BTreeMap<String, String>> {
        buka_secret_akun(&self.pool, &self.brankas, upstream_pool_id, &nama)
            .await
            .map_err(|e| {
                // `Display` hanya menyebut nama secret dan akun, tidak pernah nilai.
                tracing::error!(error = %e, "sync: secret provider tidak bisa dipakai");
                GalatDownstream::Layanan
            })
    }
}

impl SumberPanggilan for SumberPg {
    fn dokumen_provider(&self, provider_id: Uuid, versi: i32) -> Fut<'_, Hasil<Value>> {
        Box::pin(async move { self.dokumen_provider_dalam(provider_id, versi).await })
    }

    fn dokumen_endpoint(&self, endpoint_id: Uuid, versi: i32) -> Fut<'_, Hasil<Option<Value>>> {
        Box::pin(async move { self.dokumen_endpoint_dalam(endpoint_id, versi).await })
    }

    fn secret(
        &self,
        upstream_pool_id: Uuid,
        nama: Vec<String>,
    ) -> Fut<'_, Hasil<BTreeMap<String, String>>> {
        Box::pin(async move { self.secret_dalam(upstream_pool_id, nama).await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn dok(base_url: &str, tls: &str) -> DokumenProvider {
        dokumen::baca_dokumen_provider(&json!({
            "metode": "POST",
            "base_url": base_url,
            "body_template": "{}",
            "tls_trust": tls,
            "respons_skema": {"parser": "status_skor", "literal": [], "parameter_output": []}
        }))
        .unwrap()
    }

    #[test]
    fn output_worker_menjadi_respons_passthrough() {
        let akhir = Akhir {
            status_akses: "berhasil",
            error_class: None,
            http_status: Some(200),
            content_type: Some("application/json".to_owned()),
            raw_body: Some(br#"{"NAMA_LGKP":"Sesuai"}"#.to_vec()),
            ada_respons: true,
            retry_after: None,
            output: Some(json!({
                "http_status": 200,
                "content_type": "application/json",
                "body": {"NAMA_LGKP": "Sesuai"}
            })),
        };
        let HasilPanggilan::Berhasil(r) = hasil_panggilan(akhir) else {
            panic!("harus berhasil");
        };
        assert_eq!(r.http_status, 200);
        assert_eq!(r.content_type.as_deref(), Some("application/json"));
        assert_eq!(r.raw_body, br#"{"NAMA_LGKP":"Sesuai"}"#);
    }

    #[test]
    fn gagal_membawa_kelas_dan_respons_http_terakhir() {
        let akhir = Akhir {
            status_akses: "gagal_provider",
            error_class: Some(ErrorClass::ProviderSementara),
            http_status: Some(503),
            content_type: Some("application/json".to_owned()),
            raw_body: Some(br#"{"err":503}"#.to_vec()),
            ada_respons: true,
            output: Some(json!({
                "http_status": 503,
                "content_type": "application/json",
                "body": {"err": 503}
            })),
            retry_after: None,
        };
        let HasilPanggilan::Gagal { kelas, respons } = hasil_panggilan(akhir) else {
            panic!("harus gagal");
        };
        assert_eq!(kelas, ErrorClass::ProviderSementara);
        let r = respons.expect("respons HTTP tetap terbawa");
        assert_eq!(r.http_status, 503);
        assert_eq!(r.raw_body, br#"{"err":503}"#);
    }

    #[test]
    fn transport_produksi_http_hanya_system_dan_skema_terkunci() {
        // Amandemen D5 (2026-11-20): `http://` hanya dengan `system`; allowlist
        // mengunci skema, host, dan port base_url.
        for mode in ["tanpa_verifikasi", "ca_kustom", "pin_spki"] {
            assert!(
                KlienProvider::tls(&dok("http://127.0.0.1:8000/api", mode)).is_err(),
                "{mode}"
            );
        }
        // Root store sistem bisa kosong di kontainer uji (galat merakit, bukan skema).
        if let Ok(k) = KlienProvider::tls(&dok("http://127.0.0.1:8000/api", "system")) {
            assert!(k.izinkan("http://127.0.0.1:8000/api/x"));
            assert!(!k.izinkan("https://127.0.0.1:8000/api/x"));
            assert!(!k.izinkan("http://127.0.0.2:8000/api/x"));
        }
        let k = KlienProvider::tls(&dok("https://127.0.0.1:8000/api", "tanpa_verifikasi")).unwrap();
        assert!(k.izinkan("https://127.0.0.1:8000/api/x"));
        assert!(!k.izinkan("http://127.0.0.1:8000/api/x"));
    }

    #[test]
    fn transport_produksi_menolak_mode_tanpa_bahan() {
        for mode in ["ca_kustom", "pin_spki", "matikan"] {
            assert!(
                KlienProvider::tls(&dok("https://127.0.0.1:8000/api", mode)).is_err(),
                "{mode}"
            );
        }
    }

    #[test]
    fn allowlist_menolak_url_render_ke_host_lain() {
        let k = KlienProvider {
            http: reqwest::Client::new(),
            allowlist: Some(Allowlist::dari_base_url("https://10.0.0.1:8000/api").unwrap()),
        };
        assert!(k.izinkan("https://10.0.0.1:8000/api/x"));
        assert!(!k.izinkan("https://10.0.0.2:8000/api/x"));
        assert!(!k.izinkan("http://10.0.0.1:8000/api/x"));
        assert!(!k.izinkan("bukan url"));
    }
}
