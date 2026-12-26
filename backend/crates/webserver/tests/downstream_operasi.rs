//! Uji router operasi downstream dengan penyimpan dan kuota di memori
//! (ARC-63, ARC-65, ARC-66). Tidak ada PostgreSQL atau Redis: yang diuji adalah
//! urutan gerbang, pemetaan HTTP, baris yang ditulis, dan panggilan kuota.
//! Perilaku PostgreSQL/Redis sungguhan ada di `downstream_permintaan_pg.rs`.
//!
//! Jalur sync juga diuji dengan pemanggil produksi `PemanggilHttp` terhadap
//! provider tiruan wiremock (render, panggilan HTTP, parser `status_skor`,
//! pemetaan 200/502/504), dengan dokumen dan secret dari memori (ARC-66).
//!
//! NIK di sini sintetis dan berawalan `00`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::Utc;
use poolrouter_core::kuota::store::{HasilIntake, HasilToken};
use poolrouter_core::retry::ErrorClass;
use poolrouter_core::rute::{AcakRuteAwsLc, KursorRute, StrategiRute};
use poolrouter_core::status_api::{StatusInternal, failure_reason_api};
use serde_json::{Value, json};
use tower::ServiceExt;
use tracing_subscriber::fmt::MakeWriter;
use uuid::Uuid;

use poolrouter_adapter_provider::dokumen::DokumenProvider;
use poolrouter_webserver::api::downstream_sesi::{
    DownstreamState, KunciIdempoten, OperasiDownstream, TUNGGU_TOKEN_SYNC, router,
};
use poolrouter_webserver::api::enums::ObjectKind;
use poolrouter_webserver::downstream::downstream_sesi::SesiKlien;
use poolrouter_webserver::downstream::downstream_sesi::fake::FakeSession;
use poolrouter_webserver::downstream::downstream_sesi::{Fut as DFut, GalatDownstream, Hasil};
use poolrouter_webserver::downstream::intake::{FieldInputKontrak, FieldMetadataKontrak};
use poolrouter_webserver::downstream::kuota_gerbang::fake::{FakeKuota, SkripAkun, status_token};
use poolrouter_webserver::downstream::pemanggil::{
    HasilProvider, Kirim, KlienProvider, PanggilanProvider, PanggilanSiap, PemanggilHttp,
    PemanggilProvider, SumberPanggilan, Transport,
};
use poolrouter_webserver::downstream::pengenal::{Fut, GalatPengenal, PengenalDownstream};
use poolrouter_webserver::downstream::permintaan::fake::{FakePermintaan, baris_kosong};
use poolrouter_webserver::downstream::permintaan::{
    HasilPanggilan, Mode, PoolRute, RantaiEndpoint, ResponsPassthrough,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NIK: &str = "0012345678901234";

struct PengenalTetap(SesiKlien);

impl PengenalDownstream for PengenalTetap {
    fn kenali<'a>(&'a self, _headers: &'a HeaderMap) -> Fut<'a, Result<SesiKlien, GalatPengenal>> {
        let k = self.0;
        Box::pin(async move { Ok(k) })
    }
}

struct PemanggilTetap {
    hasil: HasilPanggilan,
    /// Jumlah panggilan yang benar-benar dikirim (bukan yang hanya disiapkan).
    jumlah: Arc<Mutex<u32>>,
    /// Latensi tiruan provider.
    tunda: Duration,
    /// Timeout total yang diterima `kirim` pada panggilan terakhir.
    batas: Arc<Mutex<Option<Duration>>>,
}

impl PemanggilProvider for PemanggilTetap {
    fn siapkan(&self, _p: PanggilanProvider) -> DFut<'_, Hasil<PanggilanSiap>> {
        let hasil = self.hasil.clone();
        let jumlah = self.jumlah.clone();
        let tunda = self.tunda;
        let rekam = self.batas.clone();
        Box::pin(async move {
            let kirim: Kirim = Box::new(move |batas| -> DFut<'static, HasilProvider> {
                Box::pin(async move {
                    *rekam.lock().unwrap() = Some(batas);
                    *jumlah.lock().unwrap() += 1;
                    if !tunda.is_zero() {
                        tokio::time::sleep(tunda).await;
                    }
                    HasilProvider {
                        hasil,
                        response_payload: None,
                        retry_after: None,
                    }
                })
            });
            Ok(PanggilanSiap {
                request_payload: None,
                kirim,
            })
        })
    }
}

fn rantai(endpoint: Uuid) -> RantaiEndpoint {
    RantaiEndpoint {
        endpoint_id: endpoint,
        provider_id: Uuid::now_v7(),
        downstream_pool_id: Uuid::now_v7(),
        prioritas: 1,
        ttl_antrean_detik: 86_400,
        provider_config_version: 1,
        endpoint_config_version: 1,
        log_mode: "metadata_only".to_owned(),
        wajib_log_nik: true,
        field_input: ["NIK", "NAMA_LGKP"]
            .into_iter()
            .map(|n| FieldInputKontrak {
                nama: n.to_owned(),
                tipe: "string".to_owned(),
                wajib: false,
                aturan: None,
            })
            .collect(),
        field_metadata: vec![
            FieldMetadataKontrak {
                nama_field: "status_penerima_manfaat".to_owned(),
                wajib: true,
                nilai_diizinkan: Some(vec!["sesuai".to_owned(), "tidak_sesuai".to_owned()]),
            },
            FieldMetadataKontrak {
                nama_field: "catatan_rahasia".to_owned(),
                wajib: false,
                nilai_diizinkan: None,
            },
        ],
        metadata_rahasia: vec!["catatan_rahasia".to_owned()],
        nonaktif: None,
        rute: vec![PoolRute {
            upstream_pool_id: Uuid::now_v7(),
            kuota_harian: 1000,
            margin_kuota: 0.01,
            kalender: false,
            periode_mulai: Utc::now(),
            periode_selesai: Utc::now(),
            porsi_sync_maks: 0.2,
            retry_rasio: 0.1,
            retry_min_per_jam: 20,
            parameter_dispatch: json!({}),
            prioritas_rute: 1,
            bobot: 1,
        }],
        strategi_rute: StrategiRute::Urutan,
        limiter_burst: 20,
        limiter_isi_ulang_mikro: 1_000_000,
    }
}

struct Uji {
    app: Router,
    klien: SesiKlien,
    endpoint: Uuid,
    permintaan: Arc<FakePermintaan>,
    kuota: Arc<FakeKuota>,
    pemanggil: Option<Arc<PemanggilTetap>>,
}

impl Uji {
    fn baru() -> Self {
        Self::dengan(None)
    }

    fn dengan(hasil: Option<HasilPanggilan>) -> Self {
        Self::dengan_tunda(hasil, Duration::ZERO)
    }

    fn dengan_tunda(hasil: Option<HasilPanggilan>, tunda: Duration) -> Self {
        let pemanggil = hasil.map(|h| {
            Arc::new(PemanggilTetap {
                hasil: h,
                jumlah: Arc::new(Mutex::new(0)),
                tunda,
                batas: Arc::new(Mutex::new(None)),
            })
        });
        let mut u = Self::rakit(
            pemanggil.clone().map(|p| p as Arc<dyn PemanggilProvider>),
            |_| {},
        );
        u.pemanggil = pemanggil;
        u
    }

    /// Router dengan pemanggil apa pun; `ubah` menyesuaikan rantai endpoint.
    fn rakit(
        pemanggil: Option<Arc<dyn PemanggilProvider>>,
        ubah: impl FnOnce(&mut RantaiEndpoint),
    ) -> Self {
        let klien = SesiKlien {
            client_id: Uuid::now_v7(),
            credential_id: Uuid::now_v7(),
        };
        let endpoint = Uuid::now_v7();
        let permintaan = FakePermintaan::baru();
        let mut r = rantai(endpoint);
        ubah(&mut r);
        permintaan.atur_rantai(r);
        let kuota = FakeKuota::baru();
        let operasi = Arc::new(OperasiDownstream {
            permintaan: permintaan.clone(),
            kuota: kuota.clone(),
            pemanggil,
            kunci_idempoten: KunciIdempoten::baru(b"kunci-hmac-sintetis"),
            tunggu_token_sync: TUNGGU_TOKEN_SYNC,
            acak: Arc::new(AcakRuteAwsLc),
            kursor: KursorRute::baru(),
        });
        let app = router(Arc::new(DownstreamState {
            pengenal: Arc::new(PengenalTetap(klien)),
            sesi: FakeSession::baru(),
            operasi,
        }));
        Self {
            app,
            klien,
            endpoint,
            permintaan,
            kuota,
            pemanggil: None,
        }
    }

    async fn kirim(
        &self,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
        kunci: Option<&str>,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(k) = kunci {
            req = req.header("idempotency-key", k);
        }
        let body = match body {
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(b)
            }
            None => Body::empty(),
        };
        let res = self
            .app
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn asinkron(&self, body: &Value, kunci: Option<&str>) -> (StatusCode, HeaderMap, Value) {
        let path = format!("/v1/endpoints/{}/async", self.endpoint);
        self.kirim(
            Method::POST,
            &path,
            Some(serde_json::to_vec(body).unwrap()),
            kunci,
        )
        .await
    }

    async fn sinkron(&self, body: &Value, kunci: Option<&str>) -> (StatusCode, HeaderMap, Value) {
        let path = format!("/v1/endpoints/{}/sync", self.endpoint);
        self.kirim(
            Method::POST,
            &path,
            Some(serde_json::to_vec(body).unwrap()),
            kunci,
        )
        .await
    }

    fn jumlah_baris(&self) -> usize {
        self.permintaan.semua().len()
    }
}

fn body_sah() -> Value {
    json!({
        "input": {"NIK": NIK, "NAMA_LGKP": "Budi Sintetis"},
        "metadata": {"status_penerima_manfaat": "sesuai", "catatan_rahasia": "rahasia-sintetis"}
    })
}

fn no_store(h: &HeaderMap) {
    assert_eq!(h.get(header::CACHE_CONTROL).unwrap(), "no-store");
}

// ------------------------------------------------------------------ async

#[tokio::test]
async fn async_valid_202_queued_dan_satu_baris() {
    // AC-10.
    let u = Uji::baru();
    let (s, h, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    no_store(&h);
    assert_eq!(v["status"], "queued");
    let id: Uuid = serde_json::from_value(v["queue_id"].clone()).unwrap();
    let semua = u.permintaan.semua();
    assert_eq!(semua.len(), 1);
    assert_eq!(semua[0].0, id);
    assert_eq!(semua[0].1.status, StatusInternal::Queued);
    assert_eq!(semua[0].1.mode, Mode::Async);
    assert_eq!(u.kuota.hitung.lock().unwrap().intake, 1);
    assert_eq!(
        u.kuota.hitung.lock().unwrap().penolakan,
        0,
        "request diterima tidak memakai limiter penolakan"
    );
}

#[tokio::test]
async fn idempoten_sama_200_tanpa_baris_dan_tanpa_kuota_beda_422() {
    // AC-11.
    let u = Uji::baru();
    let (s1, _, v1) = u.asinkron(&body_sah(), Some("kunci-001")).await;
    assert_eq!(s1, StatusCode::ACCEPTED);
    let (s2, h2, v2) = u.asinkron(&body_sah(), Some("kunci-001")).await;
    assert_eq!(s2, StatusCode::OK);
    no_store(&h2);
    assert_eq!(v2["queue_id"], v1["queue_id"]);
    assert_eq!(v2["status"], "queued");
    assert_eq!(u.jumlah_baris(), 1);
    assert_eq!(
        u.kuota.hitung.lock().unwrap().intake,
        1,
        "replay tanpa cek kuota"
    );

    let mut beda = body_sah();
    beda["input"]["NAMA_LGKP"] = json!("Nama Lain Sintetis");
    let (s3, _, v3) = u.asinkron(&beda, Some("kunci-001")).await;
    assert_eq!(s3, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(v3["code"], "idempotency_key_conflict");
    assert_eq!(u.jumlah_baris(), 1, "konflik tanpa baris");
    assert_eq!(u.kuota.hitung.lock().unwrap().penolakan, 1);
}

#[tokio::test]
async fn idempotency_key_tidak_sah_400_tanpa_baris() {
    let u = Uji::baru();
    let (s, _, v) = u.asinkron(&body_sah(), Some("ada spasi")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["code"], "validation_error");
    assert_eq!(u.jumlah_baris(), 0);
}

#[tokio::test]
async fn field_tak_dikenal_422_baris_rejected_tanpa_input_dan_tanpa_kuota() {
    // AC-13, ADR-0002 D6.
    let u = Uji::baru();
    let mut b = body_sah();
    b["input"]["TRESHOLD"] = json!(90);
    let (s, h, v) = u.asinkron(&b, Some("kunci-002")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    no_store(&h);
    assert_eq!(v["code"], "validation_error");
    assert!(v.get("kode").is_none() && v.get("type").is_none(), "{v}");
    assert_eq!(v["detail"], "The request has 1 validation error.");
    assert_eq!(v["errors"][0]["loc"], json!(["input", "TRESHOLD"]));
    assert_eq!(v["errors"][0]["type"], "extra_forbidden");
    assert_eq!(
        v["errors"][0]["msg"],
        "TRESHOLD is not an input element of this endpoint"
    );
    for terlarang in ["kode", "code", "field", "message", "input"] {
        assert!(v["errors"][0].get(terlarang).is_none(), "{v}");
    }
    assert!(!v.to_string().contains(NIK), "NIK tidak ada di body error");
    let semua = u.permintaan.semua();
    assert_eq!(semua.len(), 1);
    let r = &semua[0].1;
    assert_eq!(r.status, StatusInternal::Rejected);
    assert_eq!(r.reject_reason, Some("validasi_gagal"));
    assert_eq!(r.reject_http, Some(422));
    assert!(r.input.is_none());
    assert!(r.idempoten.is_none(), "baris rejected tidak memegang kunci");
    assert!(
        r.metadata.get("catatan_rahasia").is_none(),
        "metadata Rahasia tidak disimpan"
    );
    assert_eq!(u.kuota.hitung.lock().unwrap().intake, 0);
}

#[tokio::test]
async fn body_bukan_json_400_baris_dengan_metadata_kosong() {
    let u = Uji::baru();
    let path = format!("/v1/endpoints/{}/async", u.endpoint);
    let (s, _, v) = u
        .kirim(Method::POST, &path, Some(b"{\"input\": ".to_vec()), None)
        .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["code"], "validation_error");
    let semua = u.permintaan.semua();
    assert_eq!(semua[0].1.reject_http, Some(400));
    assert_eq!(semua[0].1.metadata, json!({}));
}

#[tokio::test]
async fn limiter_habis_429_penolakan_berlebih_tanpa_baris() {
    // AC-13.
    let u = Uji::baru();
    *u.kuota.token_penolakan.lock().unwrap() = 0;
    let mut b = body_sah();
    b["input"]["PASSWORD"] = json!("x");
    let (s, h, v) = u.asinkron(&b, None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(v["code"], "too_many_rejections");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "2");
    let kunci: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(
        kunci.len(),
        4,
        "body hanya status, title, code, detail: {v}"
    );
    assert_eq!(u.jumlah_baris(), 0);
}

#[tokio::test]
async fn kuota_habis_429_dengan_retry_after_dan_baris() {
    // AC-14.
    let u = Uji::baru();
    *u.kuota.kuota.lock().unwrap() = 0;
    let (s, h, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(v["code"], "quota_exhausted");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "42");
    let semua = u.permintaan.semua();
    assert_eq!(semua[0].1.reject_reason, Some("kuota_habis"));
    assert_eq!(semua[0].1.reject_http, Some(429));
}

#[tokio::test]
async fn endpoint_nonaktif_403_pool_dan_provider_503_tanpa_retry_after() {
    // AC-15.
    for (jenis, http, teks) in [
        (ObjectKind::Endpoint, StatusCode::FORBIDDEN, "endpoint"),
        (
            ObjectKind::DownstreamPool,
            StatusCode::SERVICE_UNAVAILABLE,
            "downstream_pool",
        ),
        (
            ObjectKind::UpstreamPool,
            StatusCode::SERVICE_UNAVAILABLE,
            "upstream_pool",
        ),
        (
            ObjectKind::Provider,
            StatusCode::SERVICE_UNAVAILABLE,
            "provider",
        ),
    ] {
        let u = Uji::baru();
        u.permintaan.ubah_rantai(|r| r.nonaktif = Some(jenis));
        let (s, h, v) = u.asinkron(&body_sah(), None).await;
        assert_eq!(s, http, "{teks}");
        assert_eq!(v["code"], "object_inactive");
        assert_eq!(v["object_kind"], teks);
        assert!(v.get("jenis_objek").is_none(), "{v}");
        assert!(h.get(header::RETRY_AFTER).is_none(), "{teks}");
        let semua = u.permintaan.semua();
        assert_eq!(semua[0].1.reject_reason, Some("objek_nonaktif"));
        assert_eq!(u.kuota.hitung.lock().unwrap().intake, 0);
    }
}

#[tokio::test]
async fn redis_mati_503_retry_after_5_tanpa_baris() {
    // AC-5.
    let u = Uji::baru();
    *u.kuota.mati.lock().unwrap() = true;
    let (s, h, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(v["code"], "service_unavailable");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "5");
    assert_eq!(u.jumlah_baris(), 0);
}

#[tokio::test]
async fn endpoint_tidak_ditugaskan_404() {
    let u = Uji::baru();
    let path = format!("/v1/endpoints/{}/async", Uuid::now_v7());
    let (s, _, v) = u
        .kirim(
            Method::POST,
            &path,
            Some(serde_json::to_vec(&body_sah()).unwrap()),
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(v["code"], "not_found");
    assert_eq!(u.jumlah_baris(), 0);
}

// ------------------------------------------------------------------ polling dan cancel

#[tokio::test]
async fn polling_mengikuti_pemetaan_status_dan_tidak_menyentuh_kuota() {
    // AC-16, AC-17.
    let u = Uji::baru();
    let c = u.klien.client_id;
    let mut cases: Vec<(Uuid, &str)> = Vec::new();

    let id = Uuid::now_v7();
    let mut b = baris_kosong(c, Mode::Async, StatusInternal::Queued);
    b.attempt_count = 1;
    u.permintaan.sisipkan(id, b);
    cases.push((id, "processing"));

    let id = Uuid::now_v7();
    let mut b = baris_kosong(c, Mode::Async, StatusInternal::Done);
    b.attempt_count = 1;
    b.output = Some(json!({
        "http_status": 200,
        "content_type": "application/json",
        "body": {"NAMA_LGKP": "Sesuai (90)"}
    }));
    u.permintaan.sisipkan(id, b);
    cases.push((id, "done"));

    let id = Uuid::now_v7();
    let mut b = baris_kosong(c, Mode::Async, StatusInternal::Failed);
    b.attempt_count = 1;
    b.failure_reason = Some("provider_error_permanen".to_owned());
    b.output = Some(json!({
        "http_status": 400,
        "content_type": "application/json",
        "body": {"error": "invalid_request"}
    }));
    u.permintaan.sisipkan(id, b);
    cases.push((id, "failed"));

    for (id, harap) in &cases {
        let (s, h, v) = u
            .kirim(Method::GET, &format!("/v1/requests/{id}"), None, None)
            .await;
        assert_eq!(s, StatusCode::OK);
        no_store(&h);
        assert_eq!(v["status"], *harap);
        assert_eq!(
            v.get("provider_response").is_some(),
            *harap == "done" || *harap == "failed",
            "{v}"
        );
        assert!(v.get("result").is_none() && v.get("hasil").is_none(), "{v}");
        if *harap == "done" {
            assert_eq!(
                v["provider_response"],
                json!({
                    "http_status": 200,
                    "content_type": "application/json",
                    "body": {"NAMA_LGKP": "Sesuai (90)"}
                }),
                "{v}"
            );
        } else if *harap == "failed" {
            assert_eq!(
                v["provider_response"],
                json!({
                    "http_status": 400,
                    "content_type": "application/json",
                    "body": {"error": "invalid_request"}
                }),
                "{v}"
            );
        }
        assert_eq!(v.get("failure_reason").is_some(), *harap == "failed", "{v}");
        assert!(v.get("cancel_reason").is_none());
    }

    // rejected, milik client lain, dan tidak ada: 404 yang byte-sama.
    let ditolak = Uuid::now_v7();
    u.permintaan.sisipkan(
        ditolak,
        baris_kosong(c, Mode::Async, StatusInternal::Rejected),
    );
    let asing = Uuid::now_v7();
    u.permintaan.sisipkan(
        asing,
        baris_kosong(Uuid::now_v7(), Mode::Async, StatusInternal::Queued),
    );
    let mut badan = Vec::new();
    for id in [ditolak, asing, Uuid::now_v7()] {
        let (s, _, v) = u
            .kirim(Method::GET, &format!("/v1/requests/{id}"), None, None)
            .await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        badan.push(v);
    }
    assert!(badan.windows(2).all(|w| w[0] == w[1]));
    let h = u.kuota.hitung.lock().unwrap();
    assert_eq!(
        h.intake + h.penolakan + h.token,
        0,
        "polling tidak menyentuh Redis"
    );
}

#[tokio::test]
async fn cancel_queued_200_lalu_409_dan_processing_409() {
    // AC-18, AC-19.
    let u = Uji::baru();
    let (_, _, v) = u.asinkron(&body_sah(), None).await;
    let id = v["queue_id"].as_str().unwrap().to_owned();
    let (s, h, v) = u
        .kirim(
            Method::POST,
            &format!("/v1/requests/{id}/cancel"),
            None,
            None,
        )
        .await;
    assert_eq!(s, StatusCode::OK);
    no_store(&h);
    assert_eq!(v["status"], "cancelled");
    assert_eq!(v["cancel_reason"], "cancelled_by_client");
    let semua = u.permintaan.semua();
    assert!(semua[0].1.input.is_none(), "P-02 menghapus input");

    let (s, _, v) = u
        .kirim(
            Method::POST,
            &format!("/v1/requests/{id}/cancel"),
            None,
            None,
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["code"], "cannot_cancel");
    assert_eq!(v["current_status"], "cancelled");
    assert!(v.get("status_api").is_none(), "{v}");

    // Menunggu retry (attempt_count > 0) adalah processing, tidak bisa dibatalkan.
    let retry = Uuid::now_v7();
    let mut b = baris_kosong(u.klien.client_id, Mode::Async, StatusInternal::Queued);
    b.attempt_count = 1;
    u.permintaan.sisipkan(retry, b);
    let (s, _, v) = u
        .kirim(
            Method::POST,
            &format!("/v1/requests/{retry}/cancel"),
            None,
            None,
        )
        .await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["current_status"], "processing");
    assert!(v.get("status_api").is_none(), "{v}");

    let (s, _, v) = u
        .kirim(
            Method::POST,
            &format!("/v1/requests/{}/cancel", Uuid::now_v7()),
            None,
            None,
        )
        .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert_eq!(v["code"], "not_found");
}

// ------------------------------------------------------------------ sync

fn hasil_sesuai() -> HasilPanggilan {
    let body = json!({
        "NAMA_LGKP": "Sesuai (90)",
        "TGL_LHR": "Sesuai",
    });
    HasilPanggilan::Berhasil(ResponsPassthrough {
        http_status: 200,
        content_type: Some("application/json".to_owned()),
        raw_body: body.to_string().into_bytes(),
        output: json!({
            "http_status": 200,
            "content_type": "application/json",
            "body": body,
        }),
    })
}

#[tokio::test]
async fn sync_meneruskan_respons_200_dan_non_2xx_provider_apa_adanya() {
    let u = Uji::dengan(Some(hasil_sesuai()));
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    no_store(&h);
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "provider");
    assert!(h.contains_key("x-poolrouter-request-id"));
    assert_eq!(v["NAMA_LGKP"], "Sesuai (90)");
    assert_eq!(v["TGL_LHR"], "Sesuai");
    let semua = u.permintaan.semua();
    assert_eq!(semua.len(), 1);
    let r = &semua[0].1;
    assert_eq!(r.status, StatusInternal::Done);
    assert_eq!(r.log[0].1, Some("berhasil"));
}

#[tokio::test]
async fn sync_tanpa_klien_provider_503_tanpa_baris_dan_tanpa_kuota() {
    let u = Uji::baru();
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(v["code"], "service_unavailable");
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "gateway");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "5");
    assert_eq!(u.jumlah_baris(), 0);
    let hit = u.kuota.hitung.lock().unwrap();
    assert_eq!(hit.intake + hit.token + hit.tambah, 0);
}

#[tokio::test]
async fn sync_done_200_mencatat_output_dan_kuota() {
    let u = Uji::dengan(Some(hasil_sesuai()));
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    no_store(&h);
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "provider");
    let semua = u.permintaan.semua();
    assert_eq!(semua.len(), 1);
    let r = &semua[0].1;
    assert_eq!(r.status, StatusInternal::Done);
    assert!(r.output.is_some());
    assert_eq!(
        r.history,
        vec![StatusInternal::InFlight, StatusInternal::Done]
    );
    assert_eq!(r.log.len(), 1);
    assert_eq!(r.log[0].1, Some("berhasil"));
    let hit = u.kuota.hitung.lock().unwrap();
    assert_eq!((hit.intake, hit.token, hit.tambah, hit.lepas), (1, 1, 1, 1));
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 1);
}

#[tokio::test]
async fn sync_gagal_dipetakan_502_504_dengan_request_id() {
    // AC-28.
    for (kelas, http, kode) in [
        (
            ErrorClass::Timeout,
            StatusCode::GATEWAY_TIMEOUT,
            "timeout_sync",
        ),
        (ErrorClass::Koneksi, StatusCode::BAD_GATEWAY, "retry_habis"),
        (
            ErrorClass::ProviderSementara,
            StatusCode::BAD_GATEWAY,
            "retry_habis",
        ),
        (
            ErrorClass::AuthDitolak,
            StatusCode::BAD_GATEWAY,
            "provider_error_permanen",
        ),
        (
            ErrorClass::Tls,
            StatusCode::BAD_GATEWAY,
            "provider_error_permanen",
        ),
    ] {
        let u = Uji::dengan(Some(HasilPanggilan::Gagal {
            kelas,
            respons: None,
        }));
        let (s, h, v) = u.sinkron(&body_sah(), None).await;
        assert_eq!(s, http, "{kelas:?}");
        assert_eq!(h.get("x-poolrouter-source").unwrap(), "gateway");
        assert_eq!(v["code"], failure_reason_api(kode));
        assert!(v.get("kode").is_none() && v.get("type").is_none(), "{v}");
        assert!(h.get(header::RETRY_AFTER).is_none());
        let semua = u.permintaan.semua();
        assert_eq!(v["request_id"], json!(semua[0].0));
        assert_eq!(semua[0].1.status, StatusInternal::Failed);
        assert_eq!(semua[0].1.failure_reason.as_deref(), Some(kode));
    }
}

#[tokio::test]
async fn sync_provider_menolak_http_diteruskan_as_is() {
    let body = json!({"RESPONSE_CODE": "08", "RESPONSE_DESC": "NIK tidak ditemukan"});
    let u = Uji::dengan(Some(HasilPanggilan::Gagal {
        kelas: ErrorClass::Lainnya,
        respons: Some(ResponsPassthrough {
            http_status: 422,
            content_type: Some("application/json".to_owned()),
            raw_body: body.to_string().into_bytes(),
            output: json!({"http_status": 422, "content_type": "application/json", "body": body}),
        }),
    }));
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "provider");
    assert_eq!(v["RESPONSE_CODE"], "08");
    assert_eq!(v["RESPONSE_DESC"], "NIK tidak ditemukan");
    assert!(h.get(header::RETRY_AFTER).is_none());
    let semua = u.permintaan.semua();
    assert_eq!(semua[0].1.status, StatusInternal::Failed);
    assert_eq!(
        semua[0].1.failure_reason.as_deref(),
        Some("provider_error_permanen")
    );
    assert!(semua[0].1.output.is_some());
}

#[tokio::test]
async fn sync_dengan_idempotency_key_400_tanpa_baris_memakai_token_limiter() {
    // AC-25 (U-45h).
    let u = Uji::dengan(Some(hasil_sesuai()));
    let (s, _, v) = u.sinkron(&body_sah(), Some("kunci-sync")).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["code"], "idempotency_key_unsupported");
    assert_eq!(u.jumlah_baris(), 0);
    assert_eq!(u.kuota.hitung.lock().unwrap().penolakan, 1);
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 0);
}

#[tokio::test]
async fn sync_porsi_habis_429_dengan_baris_dan_tanpa_panggilan() {
    // AC-26.
    let u = Uji::dengan(Some(hasil_sesuai()));
    *u.kuota.token_ditolak.lock().unwrap() =
        Some(HasilToken::PorsiSyncHabis(status_token(5_000_000)));
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(v["code"], "sync_share_exhausted");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "5");
    let semua = u.permintaan.semua();
    assert_eq!(semua[0].1.reject_reason, Some("porsi_sync_habis"));
    assert_eq!(semua[0].1.mode, Mode::Sync);
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 0);
}

#[tokio::test]
async fn sync_kuota_token_habis_429_kuota_habis() {
    let u = Uji::dengan(Some(hasil_sesuai()));
    *u.kuota.token_ditolak.lock().unwrap() = Some(HasilToken::KuotaHabis(status_token(0)));
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(v["code"], "quota_exhausted");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "42");
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 0);
}

/// Router dengan dua akun (dua rute) pada downstream pool endpoint; mengembalikan id akun A < B.
fn uji_dua_rute(hasil: HasilPanggilan) -> (Uji, Uuid, Uuid) {
    let pemanggil = Arc::new(PemanggilTetap {
        hasil,
        jumlah: Arc::new(Mutex::new(0)),
        tunda: Duration::ZERO,
        batas: Arc::new(Mutex::new(None)),
    });
    let mut akun = (Uuid::nil(), Uuid::nil());
    let mut u = Uji::rakit(Some(pemanggil.clone() as Arc<dyn PemanggilProvider>), |r| {
        let mut b = r.rute[0].clone();
        b.upstream_pool_id = Uuid::now_v7();
        r.rute.push(b);
        akun = (r.rute[0].upstream_pool_id, r.rute[1].upstream_pool_id);
    });
    u.pemanggil = Some(pemanggil);
    (u, akun.0, akun.1)
}

fn habis_kuota(retry_after: u64) -> SkripAkun {
    SkripAkun {
        intake: vec![HasilIntake::KuotaHabis {
            terpakai: 0,
            antre: 0,
        }],
        retry_after_kuota: Some(retry_after),
        ..SkripAkun::default()
    }
}

#[tokio::test]
async fn async_satu_rute_membooking_satu_satunya_rute_dengan_satu_intake_f0() {
    // R-1: satu rute, satu intake F0, booking di rute itu.
    let u = Uji::baru();
    let (s, _, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let id: Uuid = serde_json::from_value(v["queue_id"].clone()).unwrap();
    let akun = u.permintaan.rantai.lock().unwrap().as_ref().unwrap().rute[0].upstream_pool_id;
    let semua = u.permintaan.semua();
    let baris = semua.iter().find(|(i, _)| *i == id).unwrap();
    assert_eq!(baris.1.antre_upstream_pool_id, Some(akun));
    let h = u.kuota.hitung.lock().unwrap();
    assert_eq!((h.intake, h.intake_rute), (1, 0));
}

/// ADR-0014 D7 butir 1: async tidak pernah menolak karena kesehatan. Semua akun terbuka tetap 202, dibooking di akun
/// pertama lewat putaran kedua.
#[tokio::test]
async fn async_dua_rute_semua_terbuka_202_dibooking_di_akun_pertama() {
    let (u, a, b) = uji_dua_rute(hasil_sesuai());
    let lolos = HasilIntake::Lolos {
        terpakai: 0,
        antre: 0,
    };
    for (akun, detik) in [(a, 30), (b, 10)] {
        u.kuota.atur(
            akun,
            SkripAkun {
                intake: vec![
                    HasilIntake::AkunTerbuka {
                        tunggu_mikro: detik * 1_000_000,
                    },
                    lolos.clone(),
                ],
                ..SkripAkun::default()
            },
        );
    }
    let (s, _, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let id: Uuid = serde_json::from_value(v["queue_id"].clone()).unwrap();
    let semua = u.permintaan.semua();
    let baris = semua.iter().find(|(i, _)| *i == id).unwrap();
    assert_eq!(baris.1.antre_upstream_pool_id, Some(a));
    assert_eq!(u.kuota.hitung.lock().unwrap().penolakan, 0);
}

#[tokio::test]
async fn async_dua_rute_semua_habis_kuota_429_retry_after_terkecil_dengan_baris() {
    let (u, a, b) = uji_dua_rute(hasil_sesuai());
    u.kuota.atur(a, habis_kuota(90));
    u.kuota.atur(b, habis_kuota(30));
    let (s, h, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(v["code"], "quota_exhausted");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "30");
    let semua = u.permintaan.semua();
    assert_eq!(semua[0].1.reject_reason, Some("kuota_habis"));
    assert_eq!(semua[0].1.antre_upstream_pool_id, None);
}

#[tokio::test]
async fn sync_satu_rute_tidak_menyentuh_skrip_rute() {
    // R-1: downstream pool dengan satu rute aktif menjalankan skrip F0 apa adanya.
    let u = Uji::dengan(Some(hasil_sesuai()));
    let (s, _, _) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK);
    let h = u.kuota.hitung.lock().unwrap();
    assert_eq!((h.intake, h.token), (1, 1));
    assert_eq!((h.intake_rute, h.token_rute), (0, 0));
}

#[tokio::test]
async fn sync_dua_rute_a_kuota_habis_dipanggil_b_dengan_satu_slot() {
    let (u, a, b) = uji_dua_rute(hasil_sesuai());
    u.kuota.atur(a, habis_kuota(90));
    let (s, _, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 1);
    let urutan = u.kuota.urutan_panggilan();
    assert_eq!(
        urutan.last(),
        Some(&(b.to_string(), "token_rute")),
        "token diambil di B"
    );
    assert!(
        urutan
            .iter()
            .all(|(p, j)| *j != "token_rute" || *p == b.to_string()),
        "A tidak pernah diminta token: {urutan:?}"
    );
    let h = u.kuota.hitung.lock().unwrap();
    assert_eq!((h.tambah, h.lepas), (1, 1), "satu percobaan, satu slot");
}

/// Keputusan pemilik: semua akun tidak sehat menjawab 503 dengan waktu pulih tercepat, tanpa baris `request` dan tanpa
/// memakai token limiter penolakan, seperti 503 Redis.
#[tokio::test]
async fn sync_dua_rute_semua_tidak_sehat_503_retry_after_tercepat_tanpa_baris() {
    let (u, a, b) = uji_dua_rute(hasil_sesuai());
    u.kuota.atur(
        a,
        SkripAkun {
            token: vec![HasilToken::AkunIstirahat(status_token(30_000_000))],
            ..SkripAkun::default()
        },
    );
    u.kuota.atur(
        b,
        SkripAkun {
            intake: vec![HasilIntake::AkunTerbuka {
                tunggu_mikro: 10_000_000,
            }],
            ..SkripAkun::default()
        },
    );
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_eq!(v["code"], "service_unavailable");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "10");
    no_store(&h);
    assert_eq!(u.jumlah_baris(), 0, "tanpa baris request");
    assert_eq!(
        u.kuota.hitung.lock().unwrap().penolakan,
        0,
        "tanpa token limiter"
    );
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 0);
}

#[tokio::test]
async fn sync_dua_rute_semua_habis_kuota_429_retry_after_terkecil_dengan_baris() {
    let (u, a, b) = uji_dua_rute(hasil_sesuai());
    u.kuota.atur(a, habis_kuota(90));
    u.kuota.atur(b, habis_kuota(30));
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(v["code"], "quota_exhausted");
    assert_eq!(h.get(header::RETRY_AFTER).unwrap(), "30");
    let semua = u.permintaan.semua();
    assert_eq!(semua.len(), 1);
    assert_eq!(semua[0].1.reject_reason, Some("kuota_habis"));
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 0);
}

#[tokio::test]
async fn sync_client_putus_tidak_membatalkan_panggilan() {
    // AC-29: client memutus koneksi sebelum jawaban; panggilan upstream dan
    // transaksi kedua tetap selesai, slot dilepas.
    let u = Uji::dengan_tunda(Some(hasil_sesuai()), Duration::from_millis(100));
    let putus = tokio::time::timeout(Duration::from_millis(20), u.sinkron(&body_sah(), None)).await;
    assert!(putus.is_err(), "client harus memutus sebelum jawaban");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let semua = u.permintaan.semua();
    assert_eq!(semua.len(), 1);
    let r = &semua[0].1;
    assert_eq!(r.status, StatusInternal::Done);
    assert_eq!(r.log.len(), 1);
    assert_eq!(r.log[0].1, Some("berhasil"));
    assert_eq!(u.kuota.hitung.lock().unwrap().lepas, 1);
    assert_eq!(*u.pemanggil.as_ref().unwrap().jumlah.lock().unwrap(), 1);
}

// ------------------------------------------------------------------ AC-4

#[derive(Clone, Default)]
struct Penyangga(Arc<Mutex<Vec<u8>>>);

impl<'a> MakeWriter<'a> for Penyangga {
    type Writer = Penulis;
    fn make_writer(&'a self) -> Self::Writer {
        Penulis(self.0.clone())
    }
}

struct Penulis(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Penulis {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn nik_dan_nilai_input_tidak_masuk_log() {
    // AC-4: satu skenario sukses dan tiap jenis penolakan.
    let tulis = Penyangga::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(tulis.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let u = Uji::dengan(Some(hasil_sesuai()));
    u.asinkron(&body_sah(), Some("kunci-log")).await;
    u.sinkron(&body_sah(), None).await;
    let mut b = body_sah();
    b["input"]["TRESHOLD"] = json!(1);
    u.asinkron(&b, None).await;
    u.permintaan
        .ubah_rantai(|r| r.nonaktif = Some(ObjectKind::Provider));
    u.asinkron(&body_sah(), None).await;
    *u.kuota.token_penolakan.lock().unwrap() = 0;
    u.asinkron(&b, None).await;

    let log = String::from_utf8(tulis.0.lock().unwrap().clone()).unwrap();
    for rahasia in [NIK, "Budi Sintetis", "rahasia-sintetis"] {
        assert!(!log.contains(rahasia), "{rahasia} bocor ke log");
    }
}

// ------------------------------------------------- ARC-66: PemanggilHttp + wiremock

const SECRET: &str = "rahasia-provider-sintetis";

/// Dokumen dan secret dari memori; produksi memakai `SumberPg` (`pr_api`).
struct SumberUji {
    dokumen: Value,
    secret: BTreeMap<String, String>,
    /// Berapa kali `secret` dipanggil (ARC-241: penolakan tidak membacanya).
    pembacaan_secret: Arc<Mutex<u32>>,
}

impl SumberPanggilan for SumberUji {
    fn dokumen_provider(&self, _id: Uuid, _versi: i32) -> DFut<'_, Hasil<Value>> {
        let d = self.dokumen.clone();
        Box::pin(async move { Ok(d) })
    }

    fn dokumen_endpoint(&self, _id: Uuid, _versi: i32) -> DFut<'_, Hasil<Option<Value>>> {
        Box::pin(async { Ok(Some(json!({"parameter_literal": {"TRESHOLD": "80"}}))) })
    }

    fn secret(
        &self,
        _upstream_pool_id: Uuid,
        nama: Vec<String>,
    ) -> DFut<'_, Hasil<BTreeMap<String, String>>> {
        let peta = self.secret.clone();
        *self.pembacaan_secret.lock().unwrap() += 1;
        Box::pin(async move {
            nama.iter()
                .map(|n| {
                    peta.get(n)
                        .map(|v| (n.clone(), v.clone()))
                        .ok_or(GalatDownstream::Layanan)
                })
                .collect()
        })
    }
}

/// wiremock berjalan di http biasa, jadi uji memakai klien tanpa TLS. Produksi
/// selalu `TransportTls` (https_only + allowlist; diuji di unit test modul).
struct TransportUji;

impl Transport for TransportUji {
    fn klien(&self, _dok: &DokumenProvider) -> Result<KlienProvider, String> {
        Ok(KlienProvider::tanpa_tls_untuk_uji(reqwest::Client::new()))
    }
}

fn dokumen_provider(base: &str) -> Value {
    json!({
        "metode": "POST",
        "base_url": format!("{base}/api"),
        "body_template": "{\"NIK\":\"{{input.NIK}}\",\"NAMA_LGKP\":\"{{input.NAMA_LGKP}}\",\
                          \"USER_ID\":\"{{secret.USER_ID}}\",\
                          \"transactionId\":\"{{system.kode_transaksi}}\",\
                          \"TRESHOLD\":\"{{endpoint.TRESHOLD}}\"}",
        "tls_trust": "system",
        "respons_skema": {
            "parser": "status_skor",
            "literal": [
                {"teks": "Sesuai", "status": "sesuai"},
                {"teks": "Tidak Sesuai", "status": "tidak_sesuai"}
            ],
            "parameter_output": [{"nama": "NAMA_LGKP"}, {"nama": "TMPT_LHR"}]
        },
        "parameters": [],
        "log_mode": "full_payload"
    })
}

fn respons_dukcapil() -> Value {
    json!({"content": [{
        "NAMA_LGKP": "Sesuai (90)",
        "TMPT_LHR": "Tidak Sesuai",
        "UID": SECRET
    }]})
}

fn pemanggil_http(server: &MockServer, secret: bool) -> PemanggilHttp<SumberUji, TransportUji> {
    pemanggil_http_hitung(server, secret).0
}

/// Seperti [`pemanggil_http`], dengan penghitung pembacaan secret.
fn pemanggil_http_hitung(
    server: &MockServer,
    secret: bool,
) -> (PemanggilHttp<SumberUji, TransportUji>, Arc<Mutex<u32>>) {
    let mut peta = BTreeMap::new();
    if secret {
        peta.insert("USER_ID".to_owned(), SECRET.to_owned());
    }
    let pembacaan_secret = Arc::new(Mutex::new(0));
    let p = PemanggilHttp::baru(
        SumberUji {
            dokumen: dokumen_provider(&server.uri()),
            secret: peta,
            pembacaan_secret: pembacaan_secret.clone(),
        },
        TransportUji,
    );
    (p, pembacaan_secret)
}

fn uji_http(server: &MockServer, ubah: impl FnOnce(&mut RantaiEndpoint)) -> Uji {
    Uji::rakit(Some(Arc::new(pemanggil_http(server, true))), ubah)
}

#[tokio::test]
async fn sync_http_done_merender_template_dan_membaca_status_skor() {
    // AC-27, AC-28 end-to-end di atas adapter provider: template dirender dengan
    // secret, literal endpoint, dan `kode_transaksi` yang sama dengan baris log.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .expect(1)
        .mount(&server)
        .await;
    let u = uji_http(&server, |_| {});
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    no_store(&h);
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "provider");
    assert_eq!(v["content"][0]["NAMA_LGKP"], "Sesuai (90)");
    assert!(!v.to_string().contains(SECRET));

    let diterima = server.received_requests().await.unwrap();
    assert_eq!(diterima.len(), 1);
    let body: Value = serde_json::from_slice(&diterima[0].body).unwrap();
    assert_eq!(body["NIK"], NIK);
    assert_eq!(body["USER_ID"], SECRET);
    assert_eq!(body["TRESHOLD"], "80");
    let kode: Uuid = body["transactionId"].as_str().unwrap().parse().unwrap();
    assert_eq!(kode.get_version_num(), 7, "kode_transaksi UUIDv7");

    let semua = u.permintaan.semua();
    assert_eq!(semua.len(), 1);
    let r = &semua[0].1;
    assert_eq!(r.status, StatusInternal::Done);
    assert_eq!(r.log.len(), 1);
    assert_eq!(r.log[0].0, kode, "transactionId = kode_transaksi baris log");
    assert_eq!(r.log[0].1, Some("berhasil"));
    let hit = u.kuota.hitung.lock().unwrap();
    assert_eq!((hit.intake, hit.token, hit.tambah, hit.lepas), (1, 1, 1, 1));
}

#[tokio::test]
async fn sync_http_gagal_dipetakan_502_504_tanpa_retry_after() {
    // Passthrough: 503/401 diteruskan as-is (`source: provider`), 200 non-JSON
    // diteruskan as-is, dan timeout menjadi 504 `sync_timeout` (`source: gateway`).
    let kasus_provider = [
        (
            ResponseTemplate::new(503),
            StatusCode::SERVICE_UNAVAILABLE,
            "retry_habis",
        ),
        (
            ResponseTemplate::new(401),
            StatusCode::UNAUTHORIZED,
            "provider_error_permanen",
        ),
    ];
    for (respons, http, kode) in kasus_provider {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(respons)
            .mount(&server)
            .await;
        let u = uji_http(&server, |r| {
            r.rute[0].parameter_dispatch = json!({"timeout_total_upstream_detik": 1});
        });
        let (s, h, v) = u.sinkron(&body_sah(), None).await;
        assert_eq!(s, http, "{kode} {v}");
        assert_eq!(h.get("x-poolrouter-source").unwrap(), "provider");
        assert!(h.get(header::RETRY_AFTER).is_none());
        let semua = u.permintaan.semua();
        assert_eq!(semua[0].1.status, StatusInternal::Failed);
        assert_eq!(semua[0].1.failure_reason.as_deref(), Some(kode));
        assert_eq!(u.kuota.hitung.lock().unwrap().lepas, 1);
    }

    // Timeout -> 504 gateway
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(respons_dukcapil())
                .set_delay(Duration::from_secs(3)),
        )
        .mount(&server)
        .await;
    let u = uji_http(&server, |r| {
        r.rute[0].parameter_dispatch = json!({"timeout_total_upstream_detik": 1});
    });
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT, "{v}");
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "gateway");
    assert_eq!(v["code"], failure_reason_api("timeout_sync"));
    assert!(v.get("kode").is_none() && v.get("type").is_none(), "{v}");
    assert!(h.get(header::RETRY_AFTER).is_none());
    let semua = u.permintaan.semua();
    assert_eq!(v["request_id"], json!(semua[0].0));
    assert_eq!(semua[0].1.status, StatusInternal::Failed);
    assert_eq!(semua[0].1.failure_reason.as_deref(), Some("timeout_sync"));
    assert_eq!(u.kuota.hitung.lock().unwrap().lepas, 1);
}

#[tokio::test]
async fn sync_http_konfigurasi_rusak_503_tanpa_baris_dan_slot_dikembalikan() {
    // Secret yang dirujuk template tidak ada. Urutan ADR-0001 bagian 4: kuota
    // intake dan token sudah lolos sebelum render, jadi gagalnya render tidak
    // menulis baris apa pun, tidak menaikkan `attempts`, dan mengembalikan slot
    // yang sudah diambil tokennya (M-03).
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let u = Uji::rakit(Some(Arc::new(pemanggil_http(&server, false))), |_| {});
    let (s, _, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_eq!(v["code"], "service_unavailable");
    assert_eq!(u.jumlah_baris(), 0);
    {
        let hit = u.kuota.hitung.lock().unwrap();
        assert_eq!(hit.tambah, 0, "tidak ada INCR attempts");
        assert_eq!(hit.token, 1);
        assert_eq!(hit.lepas, hit.token, "slot dari token dikembalikan");
    }
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn sync_kuota_habis_429_walau_konfigurasi_rusak_tanpa_baca_secret() {
    // ARC-241 butir 3: kuota intake habis dijawab 429 (K-12), bukan 503 dari
    // konfigurasi yang rusak, dan secret tidak dibaca untuk request yang akan
    // ditolak.
    let server = MockServer::start().await;
    let (p, secret_dibaca) = pemanggil_http_hitung(&server, false);
    let u = Uji::rakit(Some(Arc::new(p)), |_| {});
    *u.kuota.kuota.lock().unwrap() = 0;
    let (s, h, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(v["code"], "quota_exhausted");
    assert!(h.get(header::RETRY_AFTER).is_some());
    assert_eq!(*secret_dibaca.lock().unwrap(), 0, "secret tidak dibaca");
    let hit = u.kuota.hitung.lock().unwrap();
    assert_eq!((hit.token, hit.tambah), (0, 0));
}

#[tokio::test]
async fn sync_porsi_habis_429_walau_konfigurasi_rusak_tanpa_baca_secret() {
    // Token sync ditolak (porsi habis atau kuota habis di skrip token): 429
    // lebih dulu daripada render, dan secret tidak dibaca.
    for (ditolak, kode) in [
        (
            HasilToken::PorsiSyncHabis(status_token(5_000_000)),
            "sync_share_exhausted",
        ),
        (HasilToken::KuotaHabis(status_token(0)), "quota_exhausted"),
    ] {
        let server = MockServer::start().await;
        let (p, secret_dibaca) = pemanggil_http_hitung(&server, false);
        let u = Uji::rakit(Some(Arc::new(p)), |_| {});
        *u.kuota.token_ditolak.lock().unwrap() = Some(ditolak);
        let (s, _, v) = u.sinkron(&body_sah(), None).await;
        assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{kode}: {v}");
        assert_eq!(v["code"], kode);
        assert_eq!(*secret_dibaca.lock().unwrap(), 0, "{kode}: secret dibaca");
        assert_eq!(u.kuota.hitung.lock().unwrap().tambah, 0);
    }
}

#[tokio::test]
async fn sync_batas_upstream_bawaan_20_detik_dan_mengikuti_pool() {
    // ARC-241 butir 1: tanpa `timeout_total_upstream_detik` di pool, sync
    // memakai 20 s (ADR-0001 bagian 5a.4), sama dengan worker dan sumber_pg.
    let u = Uji::dengan(Some(hasil_sesuai()));
    let (s, _, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let batas = *u.pemanggil.as_ref().unwrap().batas.lock().unwrap();
    assert_eq!(batas, Some(Duration::from_secs(20)));

    let u = Uji::dengan(Some(hasil_sesuai()));
    u.permintaan.ubah_rantai(|r| {
        r.rute[0].parameter_dispatch = json!({"timeout_total_upstream_detik": 45});
    });
    let (s, _, v) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let batas = *u.pemanggil.as_ref().unwrap().batas.lock().unwrap();
    assert_eq!(batas, Some(Duration::from_secs(45)));
}

#[tokio::test]
async fn payload_log_mengikuti_log_mode_dan_menyamarkan_secret() {
    // ADR-0001 bagian 7: `full_payload` menyimpan keluaran log (penanda
    // `{{secret.X}}`), gema secret di respons disamarkan; `metadata_only` NULL.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let p = pemanggil_http(&server, true);
    let panggilan = |full_payload| PanggilanProvider {
        request_id: Uuid::now_v7(),
        kode_transaksi: Uuid::now_v7(),
        provider_id: Uuid::now_v7(),
        upstream_pool_id: Uuid::now_v7(),
        endpoint_id: Uuid::now_v7(),
        provider_config_version: 1,
        endpoint_config_version: 1,
        full_payload,
        input: json!({"NIK": NIK, "NAMA_LGKP": "Budi Sintetis"}),
    };

    let siap = p.siapkan(panggilan(true)).await.unwrap();
    let rp = siap.request_payload.clone().unwrap();
    assert_eq!(rp["metode"], "POST");
    assert_eq!(rp["body"]["USER_ID"], "{{secret.USER_ID}}");
    assert!(!rp.to_string().contains(SECRET), "{rp}");
    let h = (siap.kirim)(Duration::from_secs(5)).await;
    assert!(matches!(h.hasil, HasilPanggilan::Berhasil { .. }), "{h:?}");
    let resp = h.response_payload.unwrap();
    assert_eq!(resp["content"][0]["UID"], "{{secret.USER_ID}}");
    assert!(!resp.to_string().contains(SECRET));

    let siap = p.siapkan(panggilan(false)).await.unwrap();
    assert!(siap.request_payload.is_none());
    let h = (siap.kirim)(Duration::from_secs(5)).await;
    assert!(h.response_payload.is_none());
}

#[tokio::test]
async fn pemanggil_http_tidak_mencetak_secret_dan_nik_ke_log() {
    // AC-4 dengan pemanggil produksi: sukses dan konfigurasi rusak.
    let tulis = Penyangga::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_max_level(tracing::Level::TRACE)
        .with_writer(tulis.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let u = uji_http(&server, |_| {});
    let (s, _, _) = u.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::OK);
    let rusak = Uji::rakit(Some(Arc::new(pemanggil_http(&server, false))), |_| {});
    let (s, _, _) = rusak.sinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);

    let log = String::from_utf8(tulis.0.lock().unwrap().clone()).unwrap();
    for rahasia in [NIK, SECRET, "Budi Sintetis"] {
        assert!(!log.contains(rahasia), "{rahasia} bocor ke log");
    }
}
