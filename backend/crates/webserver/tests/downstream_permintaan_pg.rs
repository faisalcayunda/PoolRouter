//! Uji integrasi operasi downstream terhadap PostgreSQL dan Redis sungguhan
//! (ARC-63, ARC-65, ARC-66). Penyimpan berjalan sebagai `pr_api`, jadi grant
//! kolom ikut teruji; fixture dan pemeriksaan memakai superuser. Redis disiapkan
//! dengan `pr:siap` untuk `run_id`-nya.
//!
//! `#[ignore]`: hanya jalan lewat `make -C backend uji-pg` (target
//! `uji-pg-cargo`). Variabel lingkungan yang hilang membuat uji panic, bukan
//! lulus diam-diam. NIK sintetis berawalan `00`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, Utc};
use poolrouter_core::kuota::pemulihan::{
    GalatPemulihan, KUNCI_SIAP, KeadaanPool, SumberRebuild, baca_run_id, bangun_ulang, kunci_antre,
};
use poolrouter_core::kuota::store::{
    Bacaan, HasilIntake, HasilPenolakan, HasilTambah, HasilToken, HasilTokenRute, KonteksKuota,
    KuotaRedis, KuotaStore, PermintaanToken,
};
use poolrouter_core::kuota::sumber_pg::SumberPostgres;
use poolrouter_core::retry::ErrorClass;
use poolrouter_core::rute::sehat::{HasilSehat, KeadaanAkun, KonfigurasiSehat, StatusSehat};
use poolrouter_core::rute::{AcakRuteAwsLc, KursorRute};
use redis::aio::MultiplexedConnection;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};
use tower::ServiceExt;
use uuid::Uuid;

use poolrouter_adapter_provider::dokumen::DokumenProvider;
use poolrouter_core::admin::NilaiAman;
use poolrouter_core::secret::{Brankas, aad_upstream_pool};
use poolrouter_webserver::api::downstream_sesi::{
    DownstreamState, KunciIdempoten, OperasiDownstream, TUNGGU_TOKEN_SYNC, router,
};
use poolrouter_webserver::downstream::downstream_sesi::SesiKlien;
use poolrouter_webserver::downstream::downstream_sesi::fake::FakeSession;
use poolrouter_webserver::downstream::downstream_sesi::{
    Fut as DFut, Hasil, PgSessionDownstream, SessionDownstream,
};
use poolrouter_webserver::downstream::kuota_gerbang::{GerbangKuota, HasilKuota, KuotaRedisMalas};
use poolrouter_webserver::downstream::pemanggil::{
    HasilProvider, Kirim, KlienProvider, PanggilanProvider, PanggilanSiap, PemanggilHttp,
    PemanggilProvider, SumberPg, Transport,
};
use poolrouter_webserver::downstream::pengenal::{Fut, GalatPengenal, PengenalDownstream};
use poolrouter_webserver::downstream::permintaan::{
    HasilPanggilan, PgPermintaan, ResponsPassthrough,
};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const NIK: &str = "0012345678901234";

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

async fn kolam(url: &str) -> PgPool {
    PgPoolOptions::new()
        .max_connections(8)
        .connect(url)
        .await
        .unwrap()
}

struct Kosong;

impl SumberRebuild for Kosong {
    async fn keadaan(&self, _: DateTime<Utc>) -> Result<Vec<KeadaanPool>, GalatPemulihan> {
        Ok(vec![])
    }
}

async fn redis_koneksi() -> MultiplexedConnection {
    redis::Client::open(env("POOLROUTER_TEST_REDIS"))
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap()
}

/// Redis kosong yang ditandai siap untuk `run_id`-nya (§5a.2).
async fn redis_siap() -> MultiplexedConnection {
    let mut c = redis_koneksi().await;
    redis::cmd("FLUSHALL")
        .query_async::<()>(&mut c)
        .await
        .unwrap();
    let run_id = baca_run_id(&mut c).await.unwrap();
    bangun_ulang(&mut c, &run_id, &Kosong, Utc::now())
        .await
        .unwrap();
    c
}

struct PengenalTetap(SesiKlien);

impl PengenalDownstream for PengenalTetap {
    fn kenali<'a>(&'a self, _h: &'a HeaderMap) -> Fut<'a, Result<SesiKlien, GalatPengenal>> {
        let k = self.0;
        Box::pin(async move { Ok(k) })
    }
}

struct MockProvider {
    hasil: HasilPanggilan,
    /// Jumlah panggilan yang benar-benar dikirim.
    jumlah: Arc<Mutex<u32>>,
    /// Latensi tetap mock dan latensi yang terukur di dalam mock (AC-32).
    tunda: Duration,
    latensi: Arc<Mutex<Vec<Duration>>>,
    /// Jawaban lain untuk akun tertentu (menimpa `hasil`), mis. akun A menjawab 429 dan akun B berhasil.
    hasil_akun: Mutex<std::collections::HashMap<Uuid, HasilPanggilan>>,
    /// `Retry-After` yang dibawa jawaban provider (hanya berarti untuk 429).
    retry_after: Mutex<Option<Duration>>,
    /// Akun setiap panggilan yang dikirim, sesuai urutan datangnya.
    dipanggil: Arc<Mutex<Vec<Uuid>>>,
    /// Panggilan ke akun ini tertahan sampai `Notify`-nya dilepas (uji probe half-open serentak).
    tahan: Mutex<Option<(Uuid, Arc<tokio::sync::Notify>)>>,
    /// Batas waktu yang diterima setiap panggilan, sesuai urutan datangnya (tenggat pindah akun).
    batas_diterima: Arc<Mutex<Vec<Duration>>>,
    /// `siapkan` (render) untuk akun ini lambat selama itu (uji sisa tenggat sebelum `lanjut_sync`).
    tunda_siapkan: Mutex<Option<(Uuid, Duration)>>,
}

impl MockProvider {
    fn baru(hasil: HasilPanggilan, tunda: Duration) -> Arc<Self> {
        Arc::new(Self {
            hasil,
            jumlah: Arc::new(Mutex::new(0)),
            tunda,
            latensi: Arc::new(Mutex::new(Vec::new())),
            hasil_akun: Mutex::new(std::collections::HashMap::new()),
            retry_after: Mutex::new(None),
            dipanggil: Arc::new(Mutex::new(Vec::new())),
            tahan: Mutex::new(None),
            batas_diterima: Arc::new(Mutex::new(Vec::new())),
            tunda_siapkan: Mutex::new(None),
        })
    }

    /// Berapa panggilan yang dikirim ke `akun`.
    fn panggilan_ke(&self, akun: Uuid) -> usize {
        self.dipanggil
            .lock()
            .unwrap()
            .iter()
            .filter(|a| **a == akun)
            .count()
    }
}

impl PemanggilProvider for MockProvider {
    fn siapkan(&self, p: PanggilanProvider) -> DFut<'_, Hasil<PanggilanSiap>> {
        let akun = p.upstream_pool_id;
        let hasil = self
            .hasil_akun
            .lock()
            .unwrap()
            .get(&akun)
            .cloned()
            .unwrap_or_else(|| self.hasil.clone());
        let retry_after = *self.retry_after.lock().unwrap();
        let tahan = self
            .tahan
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(a, _)| *a == akun)
            .map(|(_, n)| n.clone());
        let jumlah = self.jumlah.clone();
        let latensi = self.latensi.clone();
        let dipanggil = self.dipanggil.clone();
        let batas_diterima = self.batas_diterima.clone();
        let tunda = self.tunda;
        let tunda_siapkan = self
            .tunda_siapkan
            .lock()
            .unwrap()
            .filter(|(a, _)| *a == akun)
            .map(|(_, d)| d);
        Box::pin(async move {
            if let Some(d) = tunda_siapkan {
                tokio::time::sleep(d).await;
            }
            let kirim: Kirim = Box::new(move |batas| -> DFut<'static, HasilProvider> {
                Box::pin(async move {
                    batas_diterima.lock().unwrap().push(batas);
                    *jumlah.lock().unwrap() += 1;
                    dipanggil.lock().unwrap().push(akun);
                    if let Some(n) = tahan {
                        n.notified().await;
                    }
                    if !tunda.is_zero() {
                        let t = Instant::now();
                        tokio::time::sleep(tunda).await;
                        latensi.lock().unwrap().push(t.elapsed());
                    }
                    HasilProvider {
                        hasil,
                        response_payload: None,
                        retry_after,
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

/// KEK sintetis uji dalam bentuk 32 byte mentah (bukan KEK lingkungan mana pun).
const KEK_UJI: &str = "kek-uji-arc66-sync-jangan-dipake";

/// wiremock berjalan di http biasa; produksi memakai `TransportTls`.
struct TransportUji;

impl Transport for TransportUji {
    fn klien(&self, _dok: &DokumenProvider) -> Result<KlienProvider, String> {
        Ok(KlienProvider::tanpa_tls_untuk_uji(reqwest::Client::new()))
    }
}

fn hasil_sesuai() -> HasilPanggilan {
    let body = json!({"NAMA_LGKP": "Sesuai (90)"});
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

struct Uji {
    app: Router,
    su: PgPool,
    api: PgPool,
    endpoint: Uuid,
    upstream: Uuid,
    /// Provider dan downstream pool fixture, untuk menambah akun (`tambah_akun`).
    provider: Uuid,
    dpool: Uuid,
    client_id: Uuid,
    kred: Uuid,
    admin: Uuid,
    mock: Arc<MockProvider>,
}

impl Uji {
    async fn baru(kuota_harian: i32, hasil: HasilPanggilan) -> Self {
        Self::baru_tunda(kuota_harian, hasil, Duration::ZERO).await
    }

    async fn baru_tunda(kuota_harian: i32, hasil: HasilPanggilan, tunda: Duration) -> Self {
        let template = r#"{\"NIK\":\"{{input.NIK}}\",\"NAMA_LGKP\":\"{{input.NAMA_LGKP}}\",\"TRESHOLD\":\"{{endpoint.TRESHOLD}}\"}"#;
        let dokumen = format!("{{\"body_template\": \"{template}\"}}");
        let mock = MockProvider::baru(hasil, tunda);
        let m = mock.clone();
        Self::bangun(
            kuota_harian,
            "metadata_only",
            &dokumen,
            move |_| m as Arc<dyn PemanggilProvider>,
            mock,
        )
        .await
    }

    /// Fixture rantai lengkap; `pemanggil` menerima pool `pr_api`.
    async fn bangun(
        kuota_harian: i32,
        log_mode: &str,
        dokumen: &str,
        pemanggil: impl FnOnce(PgPool) -> Arc<dyn PemanggilProvider>,
        mock: Arc<MockProvider>,
    ) -> Self {
        Self::bangun_dengan_kuota(kuota_harian, log_mode, dokumen, pemanggil, mock, |k, _| k).await
    }

    /// Seperti [`Self::bangun`], tetapi gerbang kuota dibungkus (`bungkus` menerima gerbang Redis dan pool superuser),
    /// mis. pengamat yang memeriksa keadaan saat slot dilepas.
    async fn bangun_dengan_kuota(
        kuota_harian: i32,
        log_mode: &str,
        dokumen: &str,
        pemanggil: impl FnOnce(PgPool) -> Arc<dyn PemanggilProvider>,
        mock: Arc<MockProvider>,
        bungkus: impl FnOnce(Arc<KuotaRedisMalas>, PgPool) -> Arc<dyn GerbangKuota>,
    ) -> Self {
        let su = kolam(&env("POOLROUTER_TEST_DATABASE_URL_SU")).await;
        let api = kolam(&env("POOLROUTER_TEST_DATABASE_URL_API")).await;
        let uid = Uuid::now_v7().simple().to_string();
        let admin = Uuid::now_v7();
        let client_id = Uuid::now_v7();
        let kred = Uuid::now_v7();
        let provider = Uuid::now_v7();
        let upstream = Uuid::now_v7();
        let pool = Uuid::now_v7();
        let endpoint = Uuid::now_v7();
        let dokumen = dokumen.replace('\'', "''");
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "INSERT INTO admin_user (pengguna_id, username, password_hash) \
               VALUES ('{admin}', 'arc63-{uid}', 'x');
             INSERT INTO client (client_id, nama) VALUES ('{client_id}', 'klien-{uid}');
             INSERT INTO provider (provider_id, nama, config_versi_aktif) \
               VALUES ('{provider}', 'provider-{uid}', 1);
             INSERT INTO provider_config_versi \
               (provider_id, versi, config_schema_version, log_mode, dokumen, dibuat_oleh) \
               VALUES ('{provider}', 1, 1, '{log_mode}', '{dokumen}'::jsonb, '{admin}');
             INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian, \
                                        margin_kuota, parameter_dispatch) \
               VALUES ('{upstream}', '{provider}', 'upstream-{uid}', {kuota_harian}, 0.001, \
                       '{{\"rate\": {{\"tps\": {{\"t_mikro\": 1000, \"burst\": 1000}}}}}}'::jsonb);
             INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) \
               VALUES ('{pool}', 'pool-{uid}', 1);
             INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) \
               VALUES ('{pool}', '{upstream}');
             INSERT INTO downstream_endpoint \
               (downstream_endpoint_id, nama, provider_id, downstream_pool_id, config_versi_aktif) \
               VALUES ('{endpoint}', 'endpoint-{uid}', '{provider}', '{pool}', 1);
             INSERT INTO endpoint_config_versi \
               (downstream_endpoint_id, versi, config_schema_version, dokumen, dibuat_oleh) \
               VALUES ('{endpoint}', 1, 1, \
                       '{{\"parameter_literal\": {{\"TRESHOLD\": \"80\"}}}}', '{admin}');
             INSERT INTO endpoint_metadata_field \
               (downstream_endpoint_id, nama_field, tipe, wajib, nilai_diizinkan, klasifikasi, \
                kirim_ke_data_balikan, deskripsi, versi) \
               VALUES ('{endpoint}', 'status_penerima_manfaat', 'enum', true, \
                       '[\"sesuai\",\"tidak_sesuai\"]'::jsonb, 'Internal', false, 'Sintetis.', 1), \
                      ('{endpoint}', 'catatan', 'string', false, NULL, 'Rahasia', false, \
                       'Sintetis.', 1);
             INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh) \
               VALUES ('{kred}', '{client_id}', 'api_key', '\\x00'::bytea, '{admin}');
             INSERT INTO client_endpoint (client_id, downstream_endpoint_id) \
               VALUES ('{client_id}', '{endpoint}');"
        )))
        .execute(&su)
        .await
        .unwrap();

        let operasi = Arc::new(OperasiDownstream {
            permintaan: PgPermintaan::baru(api.clone()),
            kuota: bungkus(
                KuotaRedisMalas::baru(redis::Client::open(env("POOLROUTER_TEST_REDIS")).unwrap()),
                su.clone(),
            ),
            pemanggil: Some(pemanggil(api.clone())),
            kunci_idempoten: KunciIdempoten::baru(b"kunci-hmac-sintetis-pg"),
            tunggu_token_sync: TUNGGU_TOKEN_SYNC,
            acak: Arc::new(AcakRuteAwsLc),
            kursor: KursorRute::baru(),
        });
        let app = router(Arc::new(DownstreamState {
            pengenal: Arc::new(PengenalTetap(SesiKlien {
                client_id,
                credential_id: kred,
            })),
            sesi: FakeSession::baru(),
            operasi,
        }));
        Self {
            app,
            su,
            api,
            endpoint,
            upstream,
            provider,
            dpool: pool,
            client_id,
            kred,
            admin,
            mock,
        }
    }

    /// Akun kedua di bawah provider yang sama dan downstream pool yang sama (multi rute lewat SQL; admin API masih satu
    /// rute). Id-nya lebih besar dari akun pertama, jadi `urutan` menanyakan akun pertama dulu.
    async fn tambah_akun(&self, kuota_harian: i32) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian, margin_kuota, \
                                        parameter_dispatch) \
             VALUES ($1, $2, $3, $4, 0.001, \
                     '{\"rate\": {\"tps\": {\"t_mikro\": 1000, \"burst\": 1000}}}'::jsonb)",
        )
        .bind(id)
        .bind(self.provider)
        .bind(format!("akun-{}", id.simple()))
        .bind(kuota_harian)
        .execute(&self.su)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ($1, $2)",
        )
        .bind(self.dpool)
        .bind(id)
        .execute(&self.su)
        .await
        .unwrap();
        id
    }

    /// Akun yang tercatat di baris log percobaan dan di `request.upstream_pool_id`.
    async fn akun_request(&self, request_id: Uuid) -> (Vec<Uuid>, Option<Uuid>) {
        let log: Vec<Uuid> = sqlx::query_scalar(
            "SELECT upstream_pool_id FROM transaction_log WHERE request_id = $1 ORDER BY attempt_no",
        )
        .bind(request_id)
        .fetch_all(&self.su)
        .await
        .unwrap();
        let req: Option<Uuid> =
            sqlx::query_scalar("SELECT upstream_pool_id FROM request WHERE request_id = $1")
                .bind(request_id)
                .fetch_one(&self.su)
                .await
                .unwrap();
        (log, req)
    }

    async fn kirim(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        kunci: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(k) = kunci {
            req = req.header("idempotency-key", k);
        }
        let body = match body {
            Some(b) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(serde_json::to_vec(b).unwrap())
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
        let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn asinkron(&self, body: &Value, kunci: Option<&str>) -> (StatusCode, Value) {
        let path = format!("/v1/endpoints/{}/async", self.endpoint);
        self.kirim(Method::POST, &path, Some(body), kunci).await
    }

    async fn sinkron_header(&self, body: &Value) -> (StatusCode, HeaderMap, Value) {
        let path = format!("/v1/endpoints/{}/sync", self.endpoint);
        let req = Request::builder()
            .method(Method::POST)
            .uri(&path)
            .header(header::AUTHORIZATION, "Bearer token-uji")
            .header(header::CONTENT_TYPE, "application/json");
        let res = self
            .app
            .clone()
            .oneshot(
                req.body(Body::from(serde_json::to_vec(body).unwrap()))
                    .unwrap(),
            )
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

    async fn sinkron(&self, body: &Value) -> (StatusCode, Value) {
        let path = format!("/v1/endpoints/{}/sync", self.endpoint);
        self.kirim(Method::POST, &path, Some(body), None).await
    }

    async fn skalar_i64(&self, sql: &'static str, id: Uuid) -> i64 {
        sqlx::query_scalar::<_, i64>(sql)
            .bind(id)
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    async fn jumlah_request(&self) -> i64 {
        self.skalar_i64(
            "SELECT count(*) FROM request WHERE client_id = $1",
            self.client_id,
        )
        .await
    }
}

fn body_sah() -> Value {
    json!({
        "input": {"NIK": NIK, "NAMA_LGKP": "Budi Sintetis"},
        "metadata": {"status_penerima_manfaat": "sesuai", "catatan": "rahasia-sintetis"}
    })
}

fn uuid_dari(v: &Value, kunci: &str) -> Uuid {
    serde_json::from_value(v[kunci].clone()).unwrap()
}

fn req_id_dari(h: &HeaderMap) -> Uuid {
    h.get("x-poolrouter-request-id")
        .expect("X-PoolRouter-Request-Id")
        .to_str()
        .unwrap()
        .parse()
        .unwrap()
}

/// AC-10: satu transaksi, satu baris `queued` dan satu baris history.
#[tokio::test]
#[ignore]
async fn async_queued_satu_baris_dan_history() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let (s, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let id = uuid_dari(&v, "queue_id");
    assert_eq!(id.get_version_num(), 7, "queue_id UUIDv7");
    let r = sqlx::query(
        "SELECT status, mode, attempt_count, dispatch_key IS NOT NULL AS ada_kunci, \
                extract(epoch FROM ttl_expires_at - received_at)::int8 AS ttl, \
                input_payload IS NOT NULL AS ada_input \
           FROM request WHERE request_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(r.get::<String, _>("status"), "queued");
    assert_eq!(r.get::<String, _>("mode"), "async");
    assert_eq!(r.get::<i32, _>("attempt_count"), 0);
    assert!(r.get::<bool, _>("ada_kunci"));
    assert!(r.get::<bool, _>("ada_input"));
    assert_eq!(r.get::<i64, _>("ttl"), 86_400);
    let h = u
        .skalar_i64(
            "SELECT count(*) FROM request_status_history WHERE request_id = $1",
            id,
        )
        .await;
    assert_eq!(h, 1);
}

/// AC-11 dan AC-12: replay tidak menulis dan tidak menyentuh counter intake;
/// sidik beda 422; dua request bersamaan dengan kunci sama, satu baris.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn idempoten_replay_konflik_dan_balapan() {
    let mut r = redis_siap().await;
    let u = Uji::baru(100_000, hasil_sesuai()).await;
    let (s1, v1) = u.asinkron(&body_sah(), Some("kunci-replay")).await;
    assert_eq!(s1, StatusCode::ACCEPTED);
    let antre_awal: Option<i64> = redis::cmd("GET")
        .arg(kunci_antre(&u.upstream.to_string()))
        .query_async(&mut r)
        .await
        .unwrap();
    let (s2, v2) = u.asinkron(&body_sah(), Some("kunci-replay")).await;
    assert_eq!(s2, StatusCode::OK);
    assert_eq!(v2["queue_id"], v1["queue_id"]);
    let antre_akhir: Option<i64> = redis::cmd("GET")
        .arg(kunci_antre(&u.upstream.to_string()))
        .query_async(&mut r)
        .await
        .unwrap();
    assert_eq!(
        antre_awal, antre_akhir,
        "replay tidak menyentuh counter intake"
    );

    let mut beda = body_sah();
    beda["input"]["NAMA_LGKP"] = json!("Nama Lain Sintetis");
    let (s3, v3) = u.asinkron(&beda, Some("kunci-replay")).await;
    assert_eq!(s3, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(v3["code"], "idempotency_key_conflict");
    assert_eq!(u.jumlah_request().await, 1);

    for i in 0..50 {
        let kunci = format!("kunci-balap-{i}");
        let b = body_sah();
        let (a, c) = tokio::join!(u.asinkron(&b, Some(&kunci)), u.asinkron(&b, Some(&kunci)));
        assert!(a.0.is_success() && c.0.is_success(), "{a:?} {c:?}");
        assert_eq!(a.1["queue_id"], c.1["queue_id"], "iterasi {i}");
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM request WHERE client_id = $1 AND idempotency_key = $2",
        )
        .bind(u.client_id)
        .bind(&kunci)
        .fetch_one(&u.su)
        .await
        .unwrap();
        assert_eq!(n, 1, "iterasi {i}");
    }
}

/// AC-13: baris `rejected` tanpa payload, tanpa metadata Rahasia, tanpa kunci.
#[tokio::test]
#[ignore]
async fn penolakan_menulis_baris_rejected_tanpa_payload() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let mut b = body_sah();
    b["input"]["TRESHOLD"] = json!(10);
    let (s, v) = u.asinkron(&b, Some("kunci-tolak")).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    let r = sqlx::query(
        "SELECT status, reject_reason, reject_http_status, input_payload IS NULL AS tanpa_input, \
                idempotency_key IS NULL AS tanpa_kunci, metadata ? 'catatan' AS ada_rahasia, \
                metadata ->> 'status_penerima_manfaat' AS status_meta \
           FROM request WHERE client_id = $1",
    )
    .bind(u.client_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(r.get::<String, _>("status"), "rejected");
    assert_eq!(r.get::<String, _>("reject_reason"), "validasi_gagal");
    assert_eq!(r.get::<i32, _>("reject_http_status"), 422);
    assert!(r.get::<bool, _>("tanpa_input"));
    assert!(r.get::<bool, _>("tanpa_kunci"));
    assert!(!r.get::<bool, _>("ada_rahasia"));
    assert_eq!(r.get::<String, _>("status_meta"), "sesuai");

    // Body bukan JSON: 400 dengan metadata `{}`.
    let path = format!("/v1/endpoints/{}/async", u.endpoint);
    let req = Request::builder()
        .method(Method::POST)
        .uri(&path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from("{\"input\": {\"NIK\": \"1\", \"NIK\": \"2\"}}"))
        .unwrap();
    let res = u.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(u.jumlah_request().await, 2);
}

/// AC-16 sampai AC-19: polling, pembatalan dengan purge P-02, dan dua
/// pembatalan bersamaan yang menghasilkan tepat satu transisi.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn polling_cancel_dan_cancel_bersamaan() {
    redis_siap().await;
    let u = Uji::baru(100_000, hasil_sesuai()).await;
    for i in 0..20 {
        let (_, v) = u.asinkron(&body_sah(), None).await;
        let id = uuid_dari(&v, "queue_id");
        let (s, p) = u
            .kirim(Method::GET, &format!("/v1/requests/{id}"), None, None)
            .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(p["status"], "queued");

        let path = format!("/v1/requests/{id}/cancel");
        let (a, b) = tokio::join!(
            u.kirim(Method::POST, &path, None, None),
            u.kirim(Method::POST, &path, None, None)
        );
        let mut kode = [a.0, b.0];
        kode.sort();
        assert_eq!(kode, [StatusCode::OK, StatusCode::CONFLICT], "iterasi {i}");
        let r = sqlx::query(
            "SELECT status, cancel_reason, cancelled_by, webhook_status, \
                    input_payload IS NULL AS terhapus, payload_purged_at IS NOT NULL AS dipurge, \
                    (SELECT count(*) FROM request_status_history h WHERE h.request_id = r.request_id) \
                      AS history \
               FROM request r WHERE request_id = $1",
        )
        .bind(id)
        .fetch_one(&u.su)
        .await
        .unwrap();
        assert_eq!(r.get::<String, _>("status"), "cancelled");
        assert_eq!(r.get::<String, _>("cancel_reason"), "dibatalkan_client");
        assert_eq!(r.get::<String, _>("cancelled_by"), "client");
        assert_eq!(r.get::<String, _>("webhook_status"), "tidak_dikirim");
        assert!(r.get::<bool, _>("terhapus"));
        assert!(r.get::<bool, _>("dipurge"));
        assert_eq!(r.get::<i64, _>("history"), 2, "iterasi {i}");
    }

    // Request rejected tidak bisa dipolling: 404 sama dengan id yang tidak ada.
    let mut b = body_sah();
    b["input"]["PASSWORD"] = json!("x");
    u.asinkron(&b, None).await;
    let ditolak: Uuid = sqlx::query_scalar(
        "SELECT request_id FROM request WHERE client_id = $1 AND status = 'rejected'",
    )
    .bind(u.client_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    let (s1, b1) = u
        .kirim(Method::GET, &format!("/v1/requests/{ditolak}"), None, None)
        .await;
    let (s2, b2) = u
        .kirim(
            Method::GET,
            &format!("/v1/requests/{}", Uuid::now_v7()),
            None,
            None,
        )
        .await;
    assert_eq!((s1, s2), (StatusCode::NOT_FOUND, StatusCode::NOT_FOUND));
    assert_eq!(b1, b2);
}

/// AC-27, AC-28: log percobaan sebelum panggilan, lalu satu transaksi untuk
/// log dan status akhir.
#[tokio::test]
#[ignore]
async fn sync_done_dan_timeout_menulis_log_lengkap() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "provider");
    assert_eq!(v["NAMA_LGKP"], "Sesuai (90)", "{v}");
    let id: Uuid = h
        .get("x-poolrouter-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let disimpan: sqlx::types::Json<Value> =
        sqlx::query_scalar("SELECT output_payload FROM request WHERE request_id = $1")
            .bind(id)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(disimpan.0["http_status"], 200);
    assert_eq!(disimpan.0["body"]["NAMA_LGKP"], "Sesuai (90)");
    let r = sqlx::query(
        "SELECT r.status, r.attempt_count, r.final_kode_transaksi = l.kode_transaksi AS final_cocok, \
                l.status_akses, l.nik = $2 AS nik_tercatat, \
                (SELECT count(*) FROM request_status_history h WHERE h.request_id = r.request_id) \
                  AS history \
           FROM request r JOIN transaction_log l ON l.request_id = r.request_id \
          WHERE r.request_id = $1",
    )
    .bind(id)
    .bind(NIK)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(r.get::<String, _>("status"), "done");
    assert_eq!(r.get::<i32, _>("attempt_count"), 1);
    assert!(r.get::<bool, _>("final_cocok"));
    assert_eq!(r.get::<String, _>("status_akses"), "berhasil");
    assert!(r.get::<bool, _>("nik_tercatat"));
    assert_eq!(r.get::<i64, _>("history"), 2);

    let u = Uji::baru(
        1000,
        HasilPanggilan::Gagal {
            kelas: ErrorClass::Timeout,
            respons: None,
        },
    )
    .await;
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT, "{v}");
    let id = uuid_dari(&v, "request_id");
    let r = sqlx::query(
        "SELECT r.status, r.failure_reason, l.status_akses, l.error_class \
           FROM request r JOIN transaction_log l ON l.request_id = r.request_id \
          WHERE r.request_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(r.get::<String, _>("status"), "failed");
    assert_eq!(r.get::<String, _>("failure_reason"), "timeout_sync");
    assert_eq!(r.get::<String, _>("status_akses"), "gagal_jaringan");
    assert_eq!(r.get::<String, _>("error_class"), "timeout");
}

/// Store kuota di atas Redis uji, untuk menyiapkan keadaan kesehatan akun lewat skrip yang sama dengan produksi.
async fn store_uji() -> KuotaRedis<MultiplexedConnection> {
    KuotaRedis::baru(redis_koneksi().await).await.unwrap()
}

/// Akun masuk `istirahat` selama `detik` (jawaban 429 dengan `Retry-After`), lewat `sehat_catat.lua`.
async fn istirahatkan(akun: Uuid, detik: u64) {
    store_uji()
        .await
        .catat_sehat(
            &akun.to_string(),
            &format!("{}:1", Uuid::now_v7()),
            &HasilSehat::RateLimit {
                retry_after: Some(Duration::from_secs(detik)),
            },
            &KonfigurasiSehat::bawaan(),
            1000,
        )
        .await
        .unwrap();
}

/// Akun langsung `terbuka` (401/403 dari provider), lewat `sehat_catat.lua`.
async fn bukakan(akun: Uuid) {
    store_uji()
        .await
        .catat_sehat(
            &akun.to_string(),
            &format!("{}:1", Uuid::now_v7()),
            &HasilSehat::Auth,
            &KonfigurasiSehat::bawaan(),
            1000,
        )
        .await
        .unwrap();
}

/// Anggota semaphore slot akun di Redis.
async fn jumlah_slot(akun: Uuid) -> i64 {
    redis::cmd("ZCARD")
        .arg(format!("pr:slot:{{{akun}}}"))
        .query_async(&mut redis_koneksi().await)
        .await
        .unwrap()
}

/// ADR-0014 D6: akun pertama `terbuka` (breaker), jadi sync dilayani akun kedua. Baris log dan `request` menyebut B,
/// A tidak memegang slot dan tidak dihitung (I-2). Di HEAD kesehatan tidak dibaca dan A dipanggil.
#[tokio::test]
#[ignore]
async fn sync_dua_akun_a_terbuka_dilayani_b_dan_tercatat_di_b() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let b = u.tambah_akun(1000).await;
    bukakan(u.upstream).await;

    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = req_id_dari(&h);
    let (log, req) = u.akun_request(id).await;
    assert_eq!(log, vec![b], "tepat satu percobaan, di B");
    assert_eq!(req, Some(b));
    assert_eq!(*u.mock.jumlah.lock().unwrap(), 1);
    assert_eq!(
        jumlah_slot(u.upstream).await,
        0,
        "A tidak pernah memegang slot"
    );
    assert_eq!(
        jumlah_slot(b).await,
        0,
        "slot B dilepas sesudah log lengkap"
    );
    assert_eq!(
        percobaan_upstream(u.upstream, r#"status_akses="berhasil""#),
        0
    );
    assert_eq!(percobaan_upstream(b, r#"status_akses="berhasil""#), 1);
}

/// Kuota A habis pada intake: request berikutnya pindah ke B, dengan kuota nyata dan skrip nyata.
#[tokio::test]
#[ignore]
async fn sync_dua_akun_kuota_a_habis_request_berikutnya_ke_b() {
    redis_siap().await;
    // kuota 1, margin 0,001: kuota efektif 1.
    let u = Uji::baru(1, hasil_sesuai()).await;
    let b = u.tambah_akun(1000).await;

    let (s1, h1, v1) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s1, StatusCode::OK, "{v1}");
    let (s2, h2, v2) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s2, StatusCode::OK, "{v2}");
    assert_eq!(u.akun_request(req_id_dari(&h1)).await.0, vec![u.upstream]);
    assert_eq!(
        u.akun_request(req_id_dari(&h2)).await.0,
        vec![b],
        "A sudah memakai kuota efektifnya"
    );
}

/// Keputusan pemilik: semua akun istirahat (bukan kuota): 503 `service_unavailable` dengan waktu pulih tercepat,
/// tanpa baris `request`, tanpa panggilan provider, tanpa slot.
#[tokio::test]
#[ignore]
async fn sync_semua_akun_istirahat_503_retry_after_pulih_tercepat_tanpa_baris() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let b = u.tambah_akun(1000).await;
    istirahatkan(u.upstream, 40).await;
    istirahatkan(b, 9).await;

    let path = format!("/v1/endpoints/{}/sync", u.endpoint);
    let res = u
        .app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri(&path)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(serde_json::to_vec(&body_sah()).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    let retry: u64 = res.headers()[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        (8..=9).contains(&retry),
        "Retry-After {retry}: pulih tercepat adalah B (9 s)"
    );
    let body: Value =
        serde_json::from_slice(&to_bytes(res.into_body(), 1 << 20).await.unwrap()).unwrap();
    assert_eq!(body["code"], "service_unavailable");
    assert_eq!(u.jumlah_request().await, 0, "tanpa baris request");
    assert_eq!(*u.mock.jumlah.lock().unwrap(), 0);
    assert_eq!(
        (jumlah_slot(u.upstream).await, jumlah_slot(b).await),
        (0, 0),
        "tidak ada slot tertahan"
    );
}

/// Counter `antre` satu akun langsung dari Redis (0 bila belum ada).
async fn antre_akun(akun: Uuid) -> i64 {
    let n: Option<i64> = redis::cmd("GET")
        .arg(kunci_antre(&akun.to_string()))
        .query_async(&mut redis_koneksi().await)
        .await
        .unwrap();
    n.unwrap_or(0)
}

impl Uji {
    /// Akun yang memegang booking `antre` request async (`request.antre_upstream_pool_id`).
    async fn booking(&self, request_id: Uuid) -> Option<Uuid> {
        sqlx::query_scalar("SELECT antre_upstream_pool_id FROM request WHERE request_id = $1")
            .bind(request_id)
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    /// Menulis ulang counter Redis dari PostgreSQL (rebuild nyata) seperti saat failover.
    async fn rebuild_redis(&self) {
        let mut c = redis_koneksi().await;
        redis::cmd("DEL")
            .arg(KUNCI_SIAP)
            .query_async::<()>(&mut c)
            .await
            .unwrap();
        let run_id = baca_run_id(&mut c).await.unwrap();
        bangun_ulang(
            &mut c,
            &run_id,
            &SumberPostgres::baru(self.su.clone()),
            Utc::now(),
        )
        .await
        .unwrap();
    }
}

/// F-10 (ADR-0014): A penuh, B terbuka. Request async dibooking di B dan `antre` B yang naik. Rebuild dari PostgreSQL
/// menulis counter yang sama dengan counter hidup. Di HEAD booking tidak tercatat, jadi rebuild mengatribusikan request
/// itu ke A.
#[tokio::test]
#[ignore]
async fn async_dua_akun_a_penuh_dibooking_di_b_dan_rebuild_setuju() {
    redis_siap().await;
    // Kuota efektif 1: satu request menunggu memenuhi A (`terpakai + antre >= kuota`).
    let u = Uji::baru(1, hasil_sesuai()).await;
    let b = u.tambah_akun(1000).await;

    let (s1, v1) = u.asinkron(&body_sah(), None).await;
    let (s2, v2) = u.asinkron(&body_sah(), None).await;
    assert_eq!(
        (s1, s2),
        (StatusCode::ACCEPTED, StatusCode::ACCEPTED),
        "{v1} {v2}"
    );
    let (r1, r2) = (uuid_dari(&v1, "queue_id"), uuid_dari(&v2, "queue_id"));
    assert_eq!(u.booking(r1).await, Some(u.upstream));
    assert_eq!(
        u.booking(r2).await,
        Some(b),
        "A penuh, jadi B yang dibooking"
    );
    assert_eq!(
        (antre_akun(u.upstream).await, antre_akun(b).await),
        (1, 1),
        "tepat satu `antre` naik per request, tidak ada yang ganda"
    );

    u.rebuild_redis().await;
    assert_eq!(
        (antre_akun(u.upstream).await, antre_akun(b).await),
        (1, 1),
        "rebuild sama dengan counter hidup"
    );
}

#[tokio::test]
#[ignore]
async fn async_a_terbuka_dibooking_di_b_yang_punya_kuota() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let b = u.tambah_akun(1000).await;
    bukakan(u.upstream).await;

    let (s, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let id = uuid_dari(&v, "queue_id");
    assert_eq!(u.booking(id).await, Some(b));
    assert_eq!((antre_akun(u.upstream).await, antre_akun(b).await), (0, 1));
}

/// Async tidak pernah menolak karena kesehatan (ADR-0014 D7 butir 1): semua akun terbuka tetap 202, dibooking di akun
/// pertama lewat putaran kedua (skrip F0), dan antrean menyerap gangguan provider.
#[tokio::test]
#[ignore]
async fn async_semua_akun_terbuka_tetap_202_dibooking_di_akun_pertama() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let b = u.tambah_akun(1000).await;
    bukakan(u.upstream).await;
    bukakan(b).await;

    let (s, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let id = uuid_dari(&v, "queue_id");
    assert_eq!(u.booking(id).await, Some(u.upstream));
    assert_eq!((antre_akun(u.upstream).await, antre_akun(b).await), (1, 0));
    u.rebuild_redis().await;
    assert_eq!((antre_akun(u.upstream).await, antre_akun(b).await), (1, 0));
}

/// Hanya bila setiap akun menolak karena kuota: 429 `quota_exhausted`, tanpa booking pada baris `rejected`.
#[tokio::test]
#[ignore]
async fn async_semua_akun_penuh_429_dan_baris_rejected_tanpa_booking() {
    redis_siap().await;
    let u = Uji::baru(1, hasil_sesuai()).await;
    let b = u.tambah_akun(1).await;

    for _ in 0..2 {
        let (s, v) = u.asinkron(&body_sah(), None).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    }
    let (s, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(v["code"], "quota_exhausted");
    let rejected: Vec<Option<Uuid>> = sqlx::query_scalar(
        "SELECT antre_upstream_pool_id FROM request WHERE client_id = $1 AND status = 'rejected'",
    )
    .bind(u.client_id)
    .fetch_all(&u.su)
    .await
    .unwrap();
    assert_eq!(rejected, vec![None]);
    assert_eq!((antre_akun(u.upstream).await, antre_akun(b).await), (1, 1));
}

/// R-1: satu rute membooking satu-satunya rute, dan `antre` sama dengan HEAD.
#[tokio::test]
#[ignore]
async fn async_satu_rute_membooking_satu_satunya_rute() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let (s, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let id = uuid_dari(&v, "queue_id");
    assert_eq!(u.booking(id).await, Some(u.upstream));
    assert_eq!(antre_akun(u.upstream).await, 1);
    u.rebuild_redis().await;
    assert_eq!(antre_akun(u.upstream).await, 1);
}

/// Counter `poolrouter_upstream_attempts_total` satu pool di recorder global proses.
fn percobaan_upstream(pool: Uuid, label: &str) -> u64 {
    let awalan =
        format!(r#"poolrouter_upstream_attempts_total{{upstream_pool_id="{pool}",{label}}} "#);
    poolrouter_core::runtime::handle_metrik()
        .render()
        .lines()
        .find_map(|b| b.strip_prefix(&awalan).map(|n| n.trim().parse().unwrap()))
        .unwrap_or(0)
}

/// BE-1: jalur sync menaikkan `poolrouter_upstream_attempts_total` sekali per
/// panggilan upstream, dengan `status_akses` dan `error_class` dari himpunan tertutup.
#[tokio::test]
#[ignore]
async fn be1_sync_menghitung_satu_percobaan_per_panggilan() {
    let _ = poolrouter_core::runtime::handle_metrik();
    redis_siap().await;
    let berhasil = r#"status_akses="berhasil""#;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    assert_eq!(percobaan_upstream(u.upstream, berhasil), 0);
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(percobaan_upstream(u.upstream, berhasil), 1);
    let (s, _) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(percobaan_upstream(u.upstream, berhasil), 2);

    let u = Uji::baru(
        1000,
        HasilPanggilan::Gagal {
            kelas: ErrorClass::Timeout,
            respons: None,
        },
    )
    .await;
    let (s, _) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(
        percobaan_upstream(
            u.upstream,
            r#"status_akses="gagal_jaringan",error_class="timeout""#
        ),
        1
    );
    assert_eq!(percobaan_upstream(u.upstream, berhasil), 0);
}

/// AC-30 (M-02, M-03): `kuota_efektif = N`, N + 5 sync berturut-turut, paling
/// banyak N panggilan, dan baris log sama dengan jumlah panggilan.
#[tokio::test]
#[ignore]
async fn sync_tidak_melewati_kuota_efektif() {
    redis_siap().await;
    // floor(5 * (1 - 0,001)) = 4.
    let n = 4;
    let u = Uji::baru(5, hasil_sesuai()).await;
    for _ in 0..(n + 5) {
        let (s, v) = u.sinkron(&body_sah()).await;
        assert!(
            s == StatusCode::OK || s == StatusCode::TOO_MANY_REQUESTS,
            "{s} {v}"
        );
    }
    let panggilan = i64::from(*u.mock.jumlah.lock().unwrap());
    assert!(panggilan <= n, "{panggilan} panggilan untuk kuota {n}");
    let log = u
        .skalar_i64(
            "SELECT count(*) FROM transaction_log WHERE client_id = $1",
            u.client_id,
        )
        .await;
    assert_eq!(log, panggilan, "M-03: satu baris log per panggilan");
}

/// AC-5: `pr:siap` tidak ada → 503 `layanan_tidak_tersedia`, tanpa baris.
#[tokio::test]
#[ignore]
async fn redis_belum_siap_503_tanpa_baris() {
    let mut c = redis_koneksi().await;
    redis::cmd("FLUSHALL")
        .query_async::<()>(&mut c)
        .await
        .unwrap();
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let (s, v) = u.asinkron(&body_sah(), None).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_eq!(v["code"], "service_unavailable");
    let (s, _) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(u.jumlah_request().await, 0);
    assert_eq!(*u.mock.jumlah.lock().unwrap(), 0);
}

/// AC-31 (NFR-02, smoke/relatif): 1.000 enqueue valid, p95 dilaporkan.
#[tokio::test]
#[ignore]
async fn smoke_p95_enqueue_async() {
    redis_siap().await;
    let u = Uji::baru(1_000_000, hasil_sesuai()).await;
    let mut durasi: Vec<Duration> = Vec::with_capacity(1000);
    for _ in 0..1000 {
        let t = Instant::now();
        let (s, _) = u.asinkron(&body_sah(), None).await;
        durasi.push(t.elapsed());
        assert_eq!(s, StatusCode::ACCEPTED);
    }
    durasi.sort();
    let p95 = durasi[949];
    println!(
        "ARC-63 AC-31 smoke/relatif: 1000 enqueue async, p95 = {:.1} ms, p50 = {:.1} ms",
        p95.as_secs_f64() * 1000.0,
        durasi[499].as_secs_f64() * 1000.0
    );
}

/// AC-32 (NFR-01, smoke/relatif): overhead sync = p95 end-to-end dikurangi
/// rata-rata latensi mock (metode `docs/perf/rencana-uji-beban.md`).
#[tokio::test]
#[ignore]
async fn smoke_overhead_sync() {
    redis_siap().await;
    let u = Uji::baru_tunda(1_000_000, hasil_sesuai(), Duration::from_millis(20)).await;
    let mut durasi: Vec<Duration> = Vec::with_capacity(200);
    for _ in 0..200 {
        let t = Instant::now();
        let (s, v) = u.sinkron(&body_sah()).await;
        durasi.push(t.elapsed());
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    durasi.sort();
    let p95 = durasi[189].as_secs_f64() * 1000.0;
    let latensi = u.mock.latensi.lock().unwrap().clone();
    let rata = latensi.iter().map(Duration::as_secs_f64).sum::<f64>() * 1000.0
        / latensi.len().max(1) as f64;
    println!(
        "ARC-66 AC-32 smoke/relatif: 200 sync, p95 end-to-end = {p95:.1} ms, \
         rata-rata mock = {rata:.1} ms, overhead = {:.1} ms",
        p95 - rata
    );
}

// ------------------------------------------- ARC-66: jalur sync dengan PemanggilHttp

const SECRET_PG: &str = "rahasia-provider-sintetis-pg";

fn respons_dukcapil() -> Value {
    json!({"content": [{
        "NAMA_LGKP": "Sesuai (90)",
        "TMPT_LHR": "Tidak Sesuai",
        "UID": SECRET_PG
    }]})
}

/// Fixture `full_payload` dengan pemanggil produksi (`PemanggilHttp` +
/// `SumberPg` sebagai `pr_api`) ke wiremock, plus secret terenkripsi KEK uji.
/// Mengembalikan penanda `{{secret.<nama>}}` yang diharapkan di payload log.
async fn uji_http(server: &MockServer, kuota_harian: i32) -> (Uji, String) {
    uji_http_dengan(server, kuota_harian, |_, _| {}).await
}

/// `ubah_dokumen` menyesuaikan dokumen provider (menerima penanda secret) sebelum ditulis.
async fn uji_http_dengan(
    server: &MockServer,
    kuota_harian: i32,
    ubah_dokumen: impl FnOnce(&mut Value, &str),
) -> (Uji, String) {
    let nama = format!("USER_ID_{}", Uuid::now_v7().simple());
    let penanda = format!("{{{{secret.{nama}}}}}");
    let template = r#"{"NIK":"{{input.NIK}}","NAMA_LGKP":"{{input.NAMA_LGKP}}","USER_ID":"SECRET","transactionId":"{{system.kode_transaksi}}","TRESHOLD":"{{endpoint.TRESHOLD}}"}"#
        .replace("SECRET", &penanda);
    let mut dokumen = json!({
        "metode": "POST",
        "base_url": format!("{}/api", server.uri()),
        "body_template": template,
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
    });
    ubah_dokumen(&mut dokumen, &penanda);
    let dokumen = dokumen.to_string();
    let cadangan = MockProvider::baru(hasil_sesuai(), Duration::ZERO);
    let u = Uji::bangun(
        kuota_harian,
        "full_payload",
        &dokumen,
        |api| {
            Arc::new(PemanggilHttp::baru(
                SumberPg::baru(api, Brankas::dari_isi_kek(KEK_UJI).unwrap()),
                TransportUji,
            )) as Arc<dyn PemanggilProvider>
        },
        cadangan,
    )
    .await;
    let amplop = Brankas::dari_isi_kek(KEK_UJI)
        .unwrap()
        .enkripsi(&nama, &NilaiAman::baru(SECRET_PG.to_owned()))
        .unwrap();
    sqlx::query(
        "INSERT INTO provider_secret (nama_secret, secret_ciphertext, secret_dek_terbungkus, \
                secret_nonce, kek_id, diubah_oleh) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&nama)
    .bind(amplop.ciphertext.clone())
    .bind(amplop.dek_terbungkus.clone())
    .bind(amplop.nonce.to_vec())
    .bind(amplop.kek_id.clone())
    .bind(u.admin)
    .execute(&u.su)
    .await
    .unwrap();
    (u, penanda)
}

/// AC-27, AC-28 end-to-end: render dengan secret dari `provider_secret`,
/// `request_payload`/`response_payload` mengikuti `full_payload` dengan secret
/// sebagai penanda, `transactionId` = `kode_transaksi` log, dan kontrak
/// endpoint memuat field input dari template (ADR-0002 D6).
#[tokio::test]
#[ignore]
async fn sync_http_done_menulis_payload_log_tersamar() {
    redis_siap().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let (u, penanda) = uji_http(&server, 1000).await;
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(h.get("x-poolrouter-source").unwrap(), "provider");
    assert_eq!(v["content"][0]["NAMA_LGKP"], "Sesuai (90)", "{v}");
    let id: Uuid = h
        .get("x-poolrouter-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();

    let r = sqlx::query(
        "SELECT r.status, r.final_kode_transaksi = l.kode_transaksi AS final_cocok, \
                l.kode_transaksi, l.log_mode, l.status_akses, l.provider_http_status, \
                l.responded_at IS NOT NULL AS ada_respons, l.request_payload, l.response_payload \
           FROM request r JOIN transaction_log l ON l.request_id = r.request_id \
          WHERE r.request_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(r.get::<String, _>("status"), "done");
    assert!(r.get::<bool, _>("final_cocok"));
    assert_eq!(r.get::<String, _>("log_mode"), "full_payload");
    assert_eq!(r.get::<String, _>("status_akses"), "berhasil");
    assert_eq!(r.get::<Option<i32>, _>("provider_http_status"), Some(200));
    assert!(r.get::<bool, _>("ada_respons"));
    let kode: Uuid = r.get("kode_transaksi");
    assert_eq!(kode.get_version_num(), 7);
    let rp = r
        .get::<Option<sqlx::types::Json<Value>>, _>("request_payload")
        .unwrap()
        .0;
    assert_eq!(rp["body"]["USER_ID"], penanda.as_str());
    assert_eq!(rp["body"]["transactionId"], kode.to_string());
    assert!(!rp.to_string().contains(SECRET_PG), "{rp}");
    let resp = r
        .get::<Option<sqlx::types::Json<Value>>, _>("response_payload")
        .unwrap()
        .0;
    assert_eq!(resp["content"][0]["UID"], penanda.as_str());
    assert!(!resp.to_string().contains(SECRET_PG), "{resp}");

    let diterima = server.received_requests().await.unwrap();
    assert_eq!(diterima.len(), 1);
    let body: Value = serde_json::from_slice(&diterima[0].body).unwrap();
    assert_eq!(body["USER_ID"], SECRET_PG);
    assert_eq!(body["transactionId"], kode.to_string());
    assert_eq!(body["TRESHOLD"], "80");

    let k = PgSessionDownstream::baru(u.api.clone())
        .kontrak(
            SesiKlien {
                client_id: u.client_id,
                credential_id: u.kred,
            },
            u.endpoint,
        )
        .await
        .unwrap();
    let nama: Vec<&str> = k.field_input.iter().map(|f| f.nama.as_str()).collect();
    assert_eq!(nama, ["NIK", "NAMA_LGKP"]);
}

/// Dokumen dengan elemen input tambahan di template: NIK wajib (regex), tiga
/// elemen opsional dengan rule (panjang, enum, tanggal). Hanya NIK yang wajib.
fn tambah_elemen_beraturan(d: &mut Value, _penanda: &str) {
    let template = d["body_template"].as_str().unwrap().replace(
        "\"NIK\"",
        "\"TMPT_LHR\":\"{{input.TMPT_LHR}}\",\"JK\":\"{{input.JK}}\",\
         \"TGL_LHR\":\"{{input.TGL_LHR}}\",\"NIK\"",
    );
    d["body_template"] = json!(template);
    d["parameters"] = json!([
        {"nama": "NIK", "wajib": true, "rule": {"jenis": "regex", "pola": "\\d{16}"}},
        {"nama": "NAMA_LGKP"},
        {"nama": "TMPT_LHR", "rule": {"jenis": "panjang", "panjang_min": 2, "panjang_maks": 20}},
        {"nama": "JK", "rule": {"jenis": "enum", "nilai_diizinkan": ["L", "P"]}},
        {"nama": "TGL_LHR", "rule": {"jenis": "format_tanggal", "format_tanggal": "dd/MM/yyyy"}},
        {"nama": "TRESHOLD"}
    ]);
}

/// ADR-0002 D6 (amandemen 2026-11-20), jalur sync end-to-end: hanya NIK dan
/// NAMA_LGKP yang dikirim ke template dengan elemen lain; provider menerima ""
/// untuk elemen yang tidak dikirim, NIK yang dicatat tetap sama, dan kontrak
/// endpoint menandai hanya NIK wajib.
#[tokio::test]
#[ignore]
async fn sync_elemen_opsional_tidak_dikirim_sampai_ke_provider_sebagai_kosong() {
    redis_siap().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let (u, _) = uji_http_dengan(&server, 1000, tambah_elemen_beraturan).await;
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id: Uuid = h
        .get("x-poolrouter-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .parse()
        .unwrap();

    let diterima = server.received_requests().await.unwrap();
    assert_eq!(diterima.len(), 1);
    let body: Value = serde_json::from_slice(&diterima[0].body).unwrap();
    assert_eq!(body["NIK"], NIK);
    assert_eq!(body["NAMA_LGKP"], "Budi Sintetis");
    for kosong in ["TMPT_LHR", "JK", "TGL_LHR"] {
        assert_eq!(body[kosong], "", "{kosong}: {body}");
    }

    // Yang tersimpan tentang input tidak ditambah kunci: NIK di log sama, dan
    // `input_payload` hanya memuat yang dikirim client.
    let baris = sqlx::query(
        "SELECT l.nik, r.input_payload FROM request r \
           JOIN transaction_log l ON l.request_id = r.request_id WHERE r.request_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(baris.get::<Option<String>, _>("nik").as_deref(), Some(NIK));
    let payload = baris
        .get::<Option<sqlx::types::Json<Value>>, _>("input_payload")
        .expect("input_payload sync tersimpan")
        .0;
    let mut kunci: Vec<&String> = payload.as_object().unwrap().keys().collect();
    kunci.sort();
    assert_eq!(kunci, ["NAMA_LGKP", "NIK"]);

    let k = PgSessionDownstream::baru(u.api.clone())
        .kontrak(
            SesiKlien {
                client_id: u.client_id,
                credential_id: u.kred,
            },
            u.endpoint,
        )
        .await
        .unwrap();
    let wajib: Vec<(&str, bool)> = k
        .field_input
        .iter()
        .map(|f| (f.nama.as_str(), f.wajib))
        .collect();
    assert_eq!(
        wajib,
        [
            ("TMPT_LHR", false),
            ("JK", false),
            ("TGL_LHR", false),
            ("NIK", true),
            ("NAMA_LGKP", false)
        ]
    );
}

/// Aturan dan `wajib` berlaku di intake, sebelum kuota dan antrean: tidak ada
/// panggilan ke provider, tidak ada log, dan jalur async menolak dengan kode
/// yang sama tanpa baris `queued`.
#[tokio::test]
#[ignore]
async fn intake_menolak_wajib_hilang_dan_rule_dilanggar_sebelum_kuota() {
    redis_siap().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let (u, _) = uji_http_dengan(&server, 1000, tambah_elemen_beraturan).await;
    let metadata = json!({"status_penerima_manfaat": "sesuai"});

    let kasus = [
        (json!({"NAMA_LGKP": "Budi"}), "NIK", "missing"),
        (json!({"NIK": "", "NAMA_LGKP": "Budi"}), "NIK", "missing"),
        (json!({"NIK": "123"}), "NIK", "string_pattern_mismatch"),
        (json!({"NIK": NIK, "JK": "X"}), "JK", "enum"),
        (
            json!({"NIK": NIK, "TMPT_LHR": "A"}),
            "TMPT_LHR",
            "string_too_short",
        ),
        (
            json!({"NIK": NIK, "TGL_LHR": "2024-01-05"}),
            "TGL_LHR",
            "date_format",
        ),
    ];
    for (input, field, kode) in kasus {
        let body = json!({"input": input, "metadata": metadata});
        for (jalur, (s, v)) in [
            ("sync", u.sinkron(&body).await),
            (
                "async",
                u.asinkron(&body, Some("kunci-intake-aturan")).await,
            ),
        ] {
            assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{jalur} {input}: {v}");
            assert_eq!(v["code"], "validation_error", "{jalur}: {v}");
            assert!(
                v["errors"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["loc"] == json!(["input", field]) && e["type"] == kode),
                "{jalur} {field} {kode}: {v}"
            );
            assert!(!v.to_string().contains(NIK), "{jalur}: nilai bocor: {v}");
        }
    }
    assert!(server.received_requests().await.unwrap().is_empty());
    let antre = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM request WHERE client_id = $1 AND status IN ('queued', 'done')",
    )
    .bind(u.client_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(antre, 0);

    // Nilai sah untuk semua rule lolos.
    let sah = json!({"input": {
        "NIK": NIK, "NAMA_LGKP": "Budi", "TMPT_LHR": "Bandung", "JK": "L", "TGL_LHR": "29/02/2024"
    }, "metadata": metadata});
    let (s, v) = u.sinkron(&sah).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

/// AC-30 dengan pemanggil produksi: `kuota_efektif = N`, N + 5 sync, paling
/// banyak N panggilan yang diterima mock dan baris log = panggilan.
#[tokio::test]
#[ignore]
async fn sync_http_tidak_melewati_kuota_efektif() {
    redis_siap().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let n = 4;
    let (u, _) = uji_http(&server, 5).await;
    for _ in 0..(n + 5) {
        let (s, v) = u.sinkron(&body_sah()).await;
        assert!(
            s == StatusCode::OK || s == StatusCode::TOO_MANY_REQUESTS,
            "{s} {v}"
        );
    }
    let panggilan = i64::try_from(server.received_requests().await.unwrap().len()).unwrap();
    assert!(panggilan <= n, "{panggilan} panggilan untuk kuota {n}");
    let log = u
        .skalar_i64(
            "SELECT count(*) FROM transaction_log WHERE client_id = $1",
            u.client_id,
        )
        .await;
    assert_eq!(log, panggilan, "M-03: satu baris log per panggilan");
}

/// R-07 (`chk_tls`): kegagalan TLS tanpa respons HTTP menulis `responded_at`
/// NULL. Sebelum ARC-66 kolom itu selalu diisi, sehingga constraint menolak
/// transaksi kedua dan sync menjawab 503 alih-alih 502.
#[tokio::test]
#[ignore]
async fn sync_tls_502_responded_at_null() {
    redis_siap().await;
    let u = Uji::baru(
        1000,
        HasilPanggilan::Gagal {
            kelas: ErrorClass::Tls,
            respons: None,
        },
    )
    .await;
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY, "{v}");
    assert_eq!(v["code"], "provider_error");
    let id = uuid_dari(&v, "request_id");
    let r = sqlx::query(
        "SELECT r.status, l.status_akses, l.error_class, l.responded_at IS NULL AS tanpa_respons \
           FROM request r JOIN transaction_log l ON l.request_id = r.request_id \
          WHERE r.request_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(r.get::<String, _>("status"), "failed");
    assert_eq!(r.get::<String, _>("status_akses"), "gagal_jaringan");
    assert_eq!(r.get::<String, _>("error_class"), "tls");
    assert!(r.get::<bool, _>("tanpa_respons"));
}

/// AC-32 (NFR-01, smoke/relatif) dengan pemanggil produksi: overhead sync =
/// p95 end-to-end dikurangi latensi tetap wiremock (20 ms). Dicatat, bukan
/// target NFR.
#[tokio::test]
#[ignore]
async fn smoke_overhead_sync_http() {
    redis_siap().await;
    let server = MockServer::start().await;
    let tunda = Duration::from_millis(20);
    Mock::given(method("POST"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(respons_dukcapil())
                .set_delay(tunda),
        )
        .mount(&server)
        .await;
    let (u, _) = uji_http(&server, 1_000_000).await;
    let mut durasi: Vec<Duration> = Vec::with_capacity(200);
    for _ in 0..200 {
        let t = Instant::now();
        let (s, v) = u.sinkron(&body_sah()).await;
        durasi.push(t.elapsed());
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    durasi.sort();
    let p95 = durasi[189].as_secs_f64() * 1000.0;
    let mock = tunda.as_secs_f64() * 1000.0;
    println!(
        "ARC-66 AC-32 smoke/relatif (PemanggilHttp + wiremock): 200 sync, \
         p95 end-to-end = {p95:.1} ms, latensi mock = {mock:.1} ms, overhead = {:.1} ms",
        p95 - mock
    );
}

// ------------------------------------------- ADR-0014 D2: secret per akun, jalur sync

const OVERRIDE_A: &str = "kunci-akun-a-sintetis";
const OVERRIDE_B: &str = "kunci-akun-b-sintetis";

/// Kunci provider di query URL, seperti Google Maps `key=` dan Mapbox `access_token=`.
fn kunci_di_query_url(dokumen: &mut Value, penanda: &str) {
    let dasar = dokumen["base_url"].as_str().expect("base_url").to_owned();
    dokumen["base_url"] = json!(format!("{dasar}?key={penanda}"));
}

fn nama_dari_penanda(penanda: &str) -> &str {
    penanda
        .trim_start_matches("{{secret.")
        .trim_end_matches("}}")
}

impl Uji {
    /// Upstream pool lain di provider yang sama; bukan rute downstream pool ini.
    async fn akun_lain(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian, margin_kuota)
             SELECT $1, provider_id, nama || '-b', kuota_harian, margin_kuota
               FROM upstream_pool WHERE upstream_pool_id = $2",
        )
        .bind(id)
        .bind(self.upstream)
        .execute(&self.su)
        .await
        .unwrap();
        id
    }

    /// Timpa secret `nama` untuk satu akun, disegel dengan AAD akun itu.
    async fn pasang_override(&self, upstream_pool_id: Uuid, nama: &str, nilai: &str) {
        let amplop = Brankas::dari_isi_kek(KEK_UJI)
            .unwrap()
            .enkripsi(
                &aad_upstream_pool(upstream_pool_id, nama),
                &NilaiAman::baru(nilai.to_owned()),
            )
            .unwrap();
        sqlx::query(
            "INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext, \
                    secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(upstream_pool_id)
        .bind(nama)
        .bind(amplop.ciphertext)
        .bind(amplop.dek_terbungkus)
        .bind(amplop.nonce.to_vec())
        .bind(amplop.kek_id)
        .bind(self.admin)
        .execute(&self.su)
        .await
        .unwrap();
    }
}

#[derive(Clone, Default)]
struct Tangkap(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Tangkap {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Tangkap {
    fn teks(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

/// Tangkap log aplikasi webserver dan pustaka yang menyentuh URL (reqwest, hyper, sqlx).
fn tangkap_log() -> (tracing::subscriber::DefaultGuard, Tangkap) {
    // reqwest mencatat lewat crate `log`; produksi menjembataninya (`tracing_subscriber::fmt().init()`).
    let _ = tracing_log::LogTracer::init();
    let buffer = Tangkap::default();
    let penulis = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "poolrouter_webserver=trace,poolrouter_core=trace,poolrouter_adapter_provider=trace,\
             reqwest=trace,hyper_util=trace,hyper=trace,sqlx=trace",
        ))
        .with_ansi(false)
        .with_writer(move || penulis.clone())
        .finish();
    (tracing::subscriber::set_default(subscriber), buffer)
}

/// Tanpa override akun memakai nilai global; override akun lain tidak berlaku; setelah akun
/// ini menimpa, URL kabel memakai nilai override. Log memuat penanda saja, provider yang
/// menggemakan nilai override disamarkan lewat peta gabungan, dan log aplikasi bersih.
#[tokio::test]
#[ignore]
async fn sync_secret_akun_override_dipakai_dan_disamarkan() {
    let (_jaga, log) = tangkap_log();
    redis_siap().await;
    let server = MockServer::start().await;
    let mut gema = respons_dukcapil();
    gema["content"][0]["UID"] = json!(OVERRIDE_A);
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(gema))
        .with_priority(2)
        .mount(&server)
        .await;
    let (u, penanda) = uji_http_dengan(&server, 1000, kunci_di_query_url).await;
    let nama = nama_dari_penanda(&penanda).to_owned();

    // Override milik akun lain di provider yang sama tidak berlaku.
    let lain = u.akun_lain().await;
    u.pasang_override(lain, &nama, OVERRIDE_B).await;
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");

    u.pasang_override(u.upstream, &nama, OVERRIDE_A).await;
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let id = req_id_dari(&h);

    let diterima = server.received_requests().await.unwrap();
    assert_eq!(diterima.len(), 2);
    assert_eq!(
        diterima[0].url.query(),
        Some(format!("key={SECRET_PG}").as_str())
    );
    assert_eq!(
        diterima[1].url.query(),
        Some(format!("key={OVERRIDE_A}").as_str())
    );

    let r = sqlx::query(
        "SELECT request_payload, response_payload FROM transaction_log WHERE request_id = $1",
    )
    .bind(id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    let rq = r
        .get::<Option<sqlx::types::Json<Value>>, _>("request_payload")
        .unwrap()
        .0
        .to_string();
    let rs = r
        .get::<Option<sqlx::types::Json<Value>>, _>("response_payload")
        .unwrap()
        .0
        .to_string();
    assert!(rq.contains(&format!("?key={penanda}")), "{rq}");
    assert!(rs.contains(&penanda), "gema override disamarkan: {rs}");
    for payload in [&rq, &rs] {
        for nilai in [OVERRIDE_A, OVERRIDE_B, SECRET_PG] {
            assert!(!payload.contains(nilai), "{nilai} bocor: {payload}");
        }
    }
    let teks = log.teks();
    assert!(
        teks.contains("reqwest"),
        "rekaman reqwest ikut tertangkap lewat jembatan log"
    );
    for nilai in [OVERRIDE_A, OVERRIDE_B, SECRET_PG] {
        assert!(!teks.contains(nilai), "{nilai} di log aplikasi");
    }
    // Fixture SQL yang ditangkap sqlx memuat `api?key={{secret.X}}` (penanda); yang tidak boleh
    // ada adalah URL dengan nilai.
    let bocor = teks
        .match_indices("api?key=")
        .filter(|(i, m)| !teks[i + m.len()..].starts_with("{{"))
        .count();
    assert_eq!(bocor, 0, "URL hasil render di log aplikasi");
}

/// Ciphertext override yang disalin dari akun lain tidak terbuka: 503 tanpa baris `request`,
/// tanpa panggilan, tanpa jatuh ke nilai global; log hanya menyebut nama secret.
#[tokio::test]
#[ignore]
async fn sync_secret_akun_ciphertext_tertukar_503_tanpa_baris() {
    let (_jaga, log) = tangkap_log();
    redis_siap().await;
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .mount(&server)
        .await;
    let (u, penanda) = uji_http_dengan(&server, 1000, kunci_di_query_url).await;
    let nama = nama_dari_penanda(&penanda).to_owned();
    let lain = u.akun_lain().await;
    u.pasang_override(u.upstream, &nama, OVERRIDE_A).await;
    u.pasang_override(lain, &nama, OVERRIDE_B).await;
    sqlx::query(
        "UPDATE upstream_pool_secret t SET secret_ciphertext = a.secret_ciphertext, \
                secret_dek_terbungkus = a.secret_dek_terbungkus, secret_nonce = a.secret_nonce \
           FROM upstream_pool_secret a WHERE t.upstream_pool_id = $1 AND a.upstream_pool_id = $2",
    )
    .bind(u.upstream)
    .bind(lain)
    .execute(&u.su)
    .await
    .unwrap();

    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    assert_eq!(u.jumlah_request().await, 0);
    assert!(server.received_requests().await.unwrap().is_empty());
    let teks = log.teks();
    assert!(teks.contains(&nama), "log menyebut nama secret: {teks}");
    for nilai in [OVERRIDE_A, OVERRIDE_B, SECRET_PG] {
        assert!(!teks.contains(nilai), "{nilai} di log aplikasi");
    }
}

// ------------------------------------------------------------------ ADR-0014 D3: kesehatan akun dari panggilan sync yang kembali

async fn status_sehat(akun: Uuid) -> StatusSehat {
    store_uji()
        .await
        .baca_sehat(&akun.to_string())
        .await
        .unwrap()
}

async fn kunci_sehat_ada(akun: Uuid) -> bool {
    let n: i64 = redis::cmd("EXISTS")
        .arg(format!("pr:sehat:{{{akun}}}"))
        .query_async(&mut redis_koneksi().await)
        .await
        .unwrap();
    n == 1
}

/// Provider yang menjawab `kode` dengan header `Retry-After` (bila ada), sebanyak `kali` (prioritas 1).
async fn pasang_penolak(server: &MockServer, kode: u16, retry_after: Option<&str>, kali: u64) {
    pasang_penolak_prioritas(server, kode, retry_after, kali, 1).await;
}

async fn pasang_penolak_prioritas(
    server: &MockServer,
    kode: u16,
    retry_after: Option<&str>,
    kali: u64,
    prioritas: u8,
) {
    let mut jawab = ResponseTemplate::new(kode).set_body_json(json!({"error": "ditolak"}));
    if let Some(r) = retry_after {
        jawab = jawab.insert_header("Retry-After", r);
    }
    Mock::given(method("POST"))
        .respond_with(jawab)
        .up_to_n_times(kali)
        .with_priority(prioritas)
        .mount(server)
        .await;
}

/// 429 dengan `Retry-After: 5` dari provider sungguhan (lewat `PemanggilHttp`): akun istirahat sekitar 5 detik, bukan 30
/// detik bawaan. Jawaban ke client tetap seperti HEAD (satu rute: gagal, tanpa pindah akun).
#[tokio::test]
#[ignore]
async fn sync_sehat_429_retry_after_mengistirahatkan_akun_selama_header() {
    redis_siap().await;
    let server = MockServer::start().await;
    pasang_penolak(&server, 429, Some("5"), 1).await;
    let (u, _) = uji_http(&server, 1000).await;

    let sebelum = Utc::now();
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    let st = status_sehat(u.upstream).await;
    assert_eq!(st.keadaan, KeadaanAkun::Istirahat);
    assert_eq!(st.alasan, Some("rate_limit"));
    let lama = (st.sampai.expect("sampai") - sebelum).num_seconds();
    assert!(
        (3..=8).contains(&lama),
        "istirahat {lama} s, bukan sekitar 5 s"
    );
}

#[tokio::test]
#[ignore]
async fn sync_sehat_401_membuka_akun_dan_jawaban_tetap_seperti_head() {
    redis_siap().await;
    let server = MockServer::start().await;
    pasang_penolak(&server, 401, None, 1).await;
    let (u, _) = uji_http(&server, 1000).await;

    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "{v}");
    assert_eq!(
        h.get("x-poolrouter-source").and_then(|x| x.to_str().ok()),
        Some("provider")
    );
    assert_eq!(v["error"], "ditolak");
    let st = status_sehat(u.upstream).await;
    assert_eq!(st.keadaan, KeadaanAkun::Terbuka);
    assert_eq!(st.alasan, Some("auth"));
}

/// Empat 503 beruntun: masih tertutup, hitungan 4; yang kelima membuka akun. Satu keberhasilan di akun lain mengembalikan
/// hitungannya ke nol dan menghapus kuncinya.
#[tokio::test]
#[ignore]
async fn sync_sehat_lima_503_membuka_akun_dan_keberhasilan_mengembalikan_hitungan() {
    redis_siap().await;
    let server = MockServer::start().await;
    pasang_penolak(&server, 503, None, 5).await;
    let (u, _) = uji_http(&server, 1000).await;
    for ke in 1..=4u32 {
        let (s, _) = u.sinkron(&body_sah()).await;
        assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
        let st = status_sehat(u.upstream).await;
        assert_eq!(st.keadaan, KeadaanAkun::Tertutup, "503 ke-{ke}");
        assert_eq!(st.gagal_beruntun, ke);
    }
    u.sinkron(&body_sah()).await;
    let st = status_sehat(u.upstream).await;
    assert_eq!(st.keadaan, KeadaanAkun::Terbuka);
    assert_eq!(st.alasan, Some("gagal_sementara"));

    let ok = MockServer::start().await;
    pasang_penolak(&ok, 503, None, 3).await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_dukcapil()))
        .with_priority(2)
        .mount(&ok)
        .await;
    let (g, _) = uji_http(&ok, 1000).await;
    for _ in 0..3 {
        u_sinkron_tanpa_hasil(&g).await;
    }
    assert_eq!(status_sehat(g.upstream).await.gagal_beruntun, 3);
    let (s, v) = g.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    let st = status_sehat(g.upstream).await;
    assert_eq!((st.keadaan, st.gagal_beruntun), (KeadaanAkun::Tertutup, 0));
    assert!(!kunci_sehat_ada(g.upstream).await);
}

async fn u_sinkron_tanpa_hasil(u: &Uji) {
    let (s, _) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE);
}

/// R-1: akun satu rute memberi jawaban dan baris yang sama bila kunci kesehatannya `terbuka`.
#[tokio::test]
#[ignore]
async fn sync_sehat_satu_rute_hasil_sama_dengan_dan_tanpa_kunci_terbuka() {
    async fn jalan(
        benihkan: bool,
    ) -> (
        StatusCode,
        Value,
        String,
        i32,
        Option<String>,
        Option<String>,
    ) {
        redis_siap().await;
        let server = MockServer::start().await;
        pasang_penolak(&server, 503, None, 1).await;
        let (u, _) = uji_http(&server, 1000).await;
        if benihkan {
            bukakan(u.upstream).await;
            assert_eq!(status_sehat(u.upstream).await.keadaan, KeadaanAkun::Terbuka);
        }
        let (s, h, v) = u.sinkron_header(&body_sah()).await;
        let id = req_id_dari(&h);
        let r = sqlx::query(
            "SELECT r.status, r.attempt_count, l.status_akses, l.error_class \
               FROM request r JOIN transaction_log l ON l.request_id = r.request_id \
              WHERE r.request_id = $1",
        )
        .bind(id)
        .fetch_one(&u.su)
        .await
        .unwrap();
        if benihkan {
            assert_eq!(
                status_sehat(u.upstream).await.keadaan,
                KeadaanAkun::Terbuka,
                "503 pada akun terbuka tidak mengubah apa pun"
            );
        }
        (
            s,
            v,
            r.get("status"),
            r.get("attempt_count"),
            r.get("status_akses"),
            r.get("error_class"),
        )
    }
    let tanpa = jalan(false).await;
    let dengan = jalan(true).await;
    assert_eq!(tanpa, dengan);
    assert_eq!(tanpa.0, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(tanpa.2, "failed");
}

/// Log aplikasi tanpa nilai secret dan tanpa URL hasil render (`?key=<nilai>`) pada jalur 429 dan 401, dengan override.
#[tokio::test]
#[ignore]
async fn sync_sehat_log_tanpa_nilai_dan_url() {
    let (_jaga, log) = tangkap_log();
    redis_siap().await;
    let server = MockServer::start().await;
    pasang_penolak(&server, 429, Some("5"), 1).await;
    pasang_penolak_prioritas(&server, 401, None, 1, 2).await;
    let (u, penanda) = uji_http_dengan(&server, 1000, kunci_di_query_url).await;
    let nama = nama_dari_penanda(&penanda).to_owned();
    u.pasang_override(u.upstream, &nama, OVERRIDE_A).await;

    u.sinkron(&body_sah()).await;
    assert_eq!(
        status_sehat(u.upstream).await.keadaan,
        KeadaanAkun::Istirahat
    );
    u.sinkron(&body_sah()).await;
    assert_eq!(status_sehat(u.upstream).await.keadaan, KeadaanAkun::Terbuka);

    let teks = log.teks();
    assert!(teks.contains("reqwest"), "rekaman reqwest ikut tertangkap");
    for nilai in [OVERRIDE_A, SECRET_PG] {
        assert!(!teks.contains(nilai), "{nilai} di log aplikasi");
    }
    let bocor = teks
        .match_indices("api?key=")
        .filter(|(i, m)| !teks[i + m.len()..].starts_with("{{"))
        .count();
    assert_eq!(bocor, 0, "URL hasil render di log aplikasi");
}

/// Thundering herd di half-open: akun A `terbuka` dengan `s` sudah lewat. Delapan request sync serentak: tepat satu
/// menjadi probe dan memanggil A (ditahan di provider sampai yang lain selesai); tujuh lainnya dijawab `akun_istirahat`
/// oleh A dan dilayani B. Probe yang berhasil menghapus kunci.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn sync_sehat_half_open_serentak_tepat_satu_probe() {
    redis_siap().await;
    let u = Uji::baru(1000, hasil_sesuai()).await;
    let b = u.tambah_akun(1000).await;
    let lepas = Arc::new(tokio::sync::Notify::new());
    *u.mock.tahan.lock().unwrap() = Some((u.upstream, lepas.clone()));
    let lalu_us = Utc::now().timestamp_micros() - 1_000_000;
    let mut c = redis_koneksi().await;
    redis::cmd("HSET")
        .arg(format!("pr:sehat:{{{}}}", u.upstream))
        .arg("k")
        .arg("terbuka")
        .arg("g")
        .arg(0)
        .arg("b")
        .arg(1)
        .arg("a")
        .arg("auth")
        .arg("s")
        .arg(lalu_us)
        .query_async::<()>(&mut c)
        .await
        .unwrap();
    redis::cmd("EXPIRE")
        .arg(format!("pr:sehat:{{{}}}", u.upstream))
        .arg(3600)
        .query_async::<()>(&mut c)
        .await
        .unwrap();

    let u = Arc::new(u);
    let mut kerja = tokio::task::JoinSet::new();
    for _ in 0..8 {
        let u = Arc::clone(&u);
        kerja.spawn(async move { u.sinkron(&body_sah()).await });
    }
    // Probe tertahan di A; tujuh lainnya selesai lewat B. Menunggu kondisi itu (dibatasi), bukan tidur tetap.
    let mut siap = false;
    for _ in 0..1000 {
        if u.mock.panggilan_ke(b) == 7 && u.mock.panggilan_ke(u.upstream) == 1 {
            siap = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        siap,
        "A: {}, B: {}",
        u.mock.panggilan_ke(u.upstream),
        u.mock.panggilan_ke(b)
    );
    assert!(
        kunci_sehat_ada(u.upstream).await,
        "selama probe berjalan akun belum pulih"
    );
    assert_eq!(
        status_sehat(u.upstream).await.keadaan,
        KeadaanAkun::SetengahTerbuka
    );
    lepas.notify_one();
    let mut ok = 0;
    while let Some(h) = kerja.join_next().await {
        let (s, v) = h.expect("task");
        assert_eq!(s, StatusCode::OK, "{v}");
        ok += 1;
    }
    assert_eq!(ok, 8);
    assert_eq!(u.mock.panggilan_ke(u.upstream), 1, "tepat satu probe");
    assert_eq!(u.mock.panggilan_ke(b), 7);
    assert!(
        !kunci_sehat_ada(u.upstream).await,
        "probe yang berhasil menghapus kunci"
    );
}

// ------------------------------------------------------------------ ADR-0014 D8 butir 2: sync pindah akun sekali

/// Satu pelepasan slot yang diamati, dengan keadaan dunia saat itu.
#[derive(Debug, Clone, PartialEq)]
struct LepasTercatat {
    akun: String,
    nomor: i64,
    /// Log percobaan itu sudah lengkap (`status_akses` terisi) pada saat slot dilepas.
    log_lengkap: bool,
    /// Slot akun B (`<id>:2`) masih hidup pada saat itu.
    slot_b_hidup: bool,
}

/// Gerbang kuota sungguhan yang mengamati `lepas` (keadaan log dan slot B saat itu) dan, bila diminta, menelan pencatatan
/// kesehatan (supaya akun A tetap memberi token sesudah 429-nya).
struct GerbangPengamat {
    dalam: Arc<KuotaRedisMalas>,
    su: PgPool,
    tanpa_sehat: bool,
    akun_b: Mutex<Option<Uuid>>,
    lepas: Mutex<Vec<LepasTercatat>>,
    /// `(akun, nomor)` setiap permintaan token skrip `_rute`, sesuai urutan datangnya.
    token_rute_dipanggil: Mutex<Vec<(String, i64)>>,
    /// Gangguan yang disisipkan pada percobaan 2.
    gangguan: Mutex<Gangguan>,
    su_gangguan: PgPool,
}

/// Apa yang terjadi di dunia pada percobaan 2, supaya jalur kalah dan gagal dapat diuji deterministik.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Gangguan {
    Tidak,
    /// Reconciler menutup percobaan 1 (dan request) tepat sesudah token B diberikan, sebelum `lanjut_sync`.
    ReconcilerMenutup,
    /// INCR `attempts` B gagal (Redis tidak menjawab).
    TambahBGagal,
}

impl GerbangKuota for GerbangPengamat {
    fn intake(
        &self,
        ctx: KonteksKuota,
        sync: bool,
        client_id: String,
    ) -> DFut<'_, HasilKuota<HasilIntake>> {
        self.dalam.intake(ctx, sync, client_id)
    }
    fn penolakan(
        &self,
        client_id: String,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> DFut<'_, HasilKuota<HasilPenolakan>> {
        self.dalam.penolakan(client_id, isi_ulang_mikro, burst)
    }
    fn token(&self, ctx: KonteksKuota, p: PermintaanToken) -> DFut<'_, HasilKuota<HasilToken>> {
        self.dalam.token(ctx, p)
    }
    fn intake_rute(
        &self,
        ctx: KonteksKuota,
        sync: bool,
        client_id: String,
    ) -> DFut<'_, HasilKuota<HasilIntake>> {
        self.dalam.intake_rute(ctx, sync, client_id)
    }
    fn token_rute(
        &self,
        ctx: KonteksKuota,
        p: PermintaanToken,
    ) -> DFut<'_, HasilKuota<HasilTokenRute>> {
        Box::pin(async move {
            self.token_rute_dipanggil
                .lock()
                .unwrap()
                .push((ctx.pool_id.clone(), p.nomor_percobaan));
            let nomor = p.nomor_percobaan;
            let id: Uuid = p.request_id.parse().unwrap();
            let hasil = self.dalam.token_rute(ctx, p).await;
            if nomor == 2 && *self.gangguan.lock().unwrap() == Gangguan::ReconcilerMenutup {
                let mut tx = self.su_gangguan.begin().await.unwrap();
                let kode: Uuid = sqlx::query_scalar(
                    "UPDATE transaction_log SET status_akses = 'tidak_diketahui' \
                      WHERE request_id = $1 AND attempt_no = 1 AND status_akses IS NULL RETURNING kode_transaksi",
                )
                .bind(id)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
                sqlx::query(
                    "UPDATE request SET status = 'failed', failure_reason = 'timeout_sync', completed_at = now(), \
                            final_kode_transaksi = $2 WHERE request_id = $1 AND status = 'in_flight'",
                )
                .bind(id)
                .bind(kode)
                .execute(&mut *tx)
                .await
                .unwrap();
                sqlx::query(
                    "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, alasan, aktor) \
                     SELECT $1, max(seq) + 1, 'in_flight', 'failed', 'timeout_sync', 'controller' \
                       FROM request_status_history WHERE request_id = $1",
                )
                .bind(id)
                .execute(&mut *tx)
                .await
                .unwrap();
                tx.commit().await.unwrap();
            }
            hasil
        })
    }
    fn tambah(
        &self,
        ctx: KonteksKuota,
        request_id: String,
        nomor: i64,
    ) -> DFut<'_, HasilKuota<HasilTambah>> {
        if nomor == 2 && *self.gangguan.lock().unwrap() == Gangguan::TambahBGagal {
            return Box::pin(async {
                Err(poolrouter_webserver::downstream::kuota_gerbang::RedisTidakSiap)
            });
        }
        self.dalam.tambah(ctx, request_id, nomor)
    }
    fn lepas(&self, pool_id: String, request_id: String, nomor: i64) -> DFut<'_, HasilKuota<bool>> {
        Box::pin(async move {
            let id: Uuid = request_id.parse().unwrap();
            let lengkap: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM transaction_log \
                  WHERE request_id = $1 AND attempt_no = $2 AND status_akses IS NOT NULL",
            )
            .bind(id)
            .bind(i32::try_from(nomor).unwrap())
            .fetch_one(&self.su)
            .await
            .unwrap();
            let b = *self.akun_b.lock().unwrap();
            let slot_b_hidup = match b {
                Some(b) => {
                    let skor: Option<f64> = redis::cmd("ZSCORE")
                        .arg(format!("pr:slot:{{{b}}}"))
                        .arg(format!("{request_id}:2"))
                        .query_async(&mut redis_koneksi().await)
                        .await
                        .unwrap();
                    skor.is_some()
                }
                None => false,
            };
            self.lepas.lock().unwrap().push(LepasTercatat {
                akun: pool_id.clone(),
                nomor,
                log_lengkap: lengkap == 1,
                slot_b_hidup,
            });
            self.dalam.lepas(pool_id, request_id, nomor).await
        })
    }
    fn baca(&self, ctx: KonteksKuota) -> DFut<'_, HasilKuota<Bacaan>> {
        self.dalam.baca(ctx)
    }
    fn catat_sehat(
        &self,
        pool_id: String,
        member: String,
        hasil: HasilSehat,
        konf: KonfigurasiSehat,
        jitter_permil: u32,
    ) -> DFut<'_, HasilKuota<Option<poolrouter_core::rute::sehat::TransisiSehat>>> {
        if self.tanpa_sehat {
            return Box::pin(async { Ok(None) });
        }
        self.dalam
            .catat_sehat(pool_id, member, hasil, konf, jitter_permil)
    }
}

impl Uji {
    /// Fixture dengan pengamat di depan gerbang kuota Redis.
    async fn baru_pengamat(
        kuota_harian: i32,
        hasil: HasilPanggilan,
        tunda: Duration,
        tanpa_sehat: bool,
    ) -> (Self, Arc<GerbangPengamat>) {
        let template = r#"{\"NIK\":\"{{input.NIK}}\",\"NAMA_LGKP\":\"{{input.NAMA_LGKP}}\",\"TRESHOLD\":\"{{endpoint.TRESHOLD}}\"}"#;
        let dokumen = format!("{{\"body_template\": \"{template}\"}}");
        let mock = MockProvider::baru(hasil, tunda);
        let m = mock.clone();
        let dipegang: Arc<Mutex<Option<Arc<GerbangPengamat>>>> = Arc::new(Mutex::new(None));
        let d = dipegang.clone();
        let u = Self::bangun_dengan_kuota(
            kuota_harian,
            "metadata_only",
            &dokumen,
            move |_| m as Arc<dyn PemanggilProvider>,
            mock,
            move |dalam, su| {
                let g = Arc::new(GerbangPengamat {
                    dalam,
                    su: su.clone(),
                    tanpa_sehat,
                    akun_b: Mutex::new(None),
                    lepas: Mutex::new(Vec::new()),
                    token_rute_dipanggil: Mutex::new(Vec::new()),
                    gangguan: Mutex::new(Gangguan::Tidak),
                    su_gangguan: su,
                });
                *d.lock().unwrap() = Some(g.clone());
                g as Arc<dyn GerbangKuota>
            },
        )
        .await;
        let g = dipegang.lock().unwrap().take().unwrap();
        (u, g)
    }

    /// Baris log percobaan: `(attempt_no, akun, status_akses, error_class)`.
    async fn log_percobaan(
        &self,
        request_id: Uuid,
    ) -> Vec<(i32, Uuid, Option<String>, Option<String>)> {
        sqlx::query(
            "SELECT attempt_no, upstream_pool_id, status_akses, error_class FROM transaction_log \
              WHERE request_id = $1 ORDER BY attempt_no",
        )
        .bind(request_id)
        .fetch_all(&self.su)
        .await
        .unwrap()
        .iter()
        .map(|r| {
            (
                r.get("attempt_no"),
                r.get("upstream_pool_id"),
                r.get("status_akses"),
                r.get("error_class"),
            )
        })
        .collect()
    }

    async fn baris(&self, request_id: Uuid) -> (String, i32, Option<Uuid>, Option<Uuid>) {
        let r = sqlx::query(
            "SELECT status, attempt_count, upstream_pool_id, final_kode_transaksi FROM request WHERE request_id = $1",
        )
        .bind(request_id)
        .fetch_one(&self.su)
        .await
        .unwrap();
        (
            r.get("status"),
            r.get("attempt_count"),
            r.get("upstream_pool_id"),
            r.get("final_kode_transaksi"),
        )
    }
}

fn gagal_kelas(kelas: ErrorClass, http: Option<u16>) -> HasilPanggilan {
    HasilPanggilan::Gagal {
        kelas,
        respons: http.map(|status| ResponsPassthrough {
            http_status: status,
            content_type: Some("application/json".to_owned()),
            raw_body: json!({"http_status": status}).to_string().into_bytes(),
            output: json!({"http_status": status, "content_type": "application/json", "body": {"http_status": status}}),
        }),
    }
}

/// Counter `attempts` satu akun (jumlah semua periodenya; di uji hanya satu periode yang hidup).
async fn attempts_akun(akun: Uuid) -> i64 {
    let mut c = redis_koneksi().await;
    let kunci: Vec<String> = redis::cmd("KEYS")
        .arg(format!("pr:attempts:{{{akun}}}:*"))
        .query_async(&mut c)
        .await
        .unwrap();
    let mut jumlah = 0;
    for k in kunci {
        let n: i64 = redis::cmd("GET").arg(&k).query_async(&mut c).await.unwrap();
        jumlah += n;
    }
    jumlah
}

/// A menolak (429, 401, atau kuota provider habis) dan B berhasil: satu request, dua baris log (A lalu B), dua percobaan
/// yang dihitung di akun masing-masing (I-2), `request` menunjuk B, dan HTTP 200. Slot A dilepas sesudah log 1 lengkap,
/// ketika slot B (token B diambil lebih dulu) masih hidup; sesudahnya tidak ada slot tertahan.
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_sesudah_penolakan_eksplisit_a_lalu_b_berhasil() {
    redis_siap().await;
    for (kelas, http) in [
        (ErrorClass::RateLimitProvider, Some(429)),
        (ErrorClass::AuthDitolak, Some(401)),
        (ErrorClass::KuotaProviderHabis, Some(402)),
    ] {
        let (u, pengamat) =
            Uji::baru_pengamat(1000, hasil_sesuai(), Duration::from_millis(300), false).await;
        let b = u.tambah_akun(1000).await;
        *pengamat.akun_b.lock().unwrap() = Some(b);
        u.mock
            .hasil_akun
            .lock()
            .unwrap()
            .insert(u.upstream, gagal_kelas(kelas, http));

        let (s, h, v) = u.sinkron_header(&body_sah()).await;
        assert_eq!(s, StatusCode::OK, "{kelas:?}: {v}");
        let id = req_id_dari(&h);
        let log = u.log_percobaan(id).await;
        assert_eq!(
            log.iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(),
            vec![(1, u.upstream), (2, b)],
            "{kelas:?}: A lalu B"
        );
        assert_eq!(log[0].2.as_deref(), Some("gagal_provider"));
        assert_eq!(log[0].3.as_deref(), Some(kelas.as_str()));
        assert_eq!(log[1].2.as_deref(), Some("berhasil"));
        let (status, attempt_count, akun, final_kode) = u.baris(id).await;
        assert_eq!((status.as_str(), attempt_count, akun), ("done", 2, Some(b)));
        let kode_2: Uuid = sqlx::query_scalar(
            "SELECT kode_transaksi FROM transaction_log WHERE request_id = $1 AND attempt_no = 2",
        )
        .bind(id)
        .fetch_one(&u.su)
        .await
        .unwrap();
        assert_eq!(final_kode, Some(kode_2));
        assert_eq!(
            (attempts_akun(u.upstream).await, attempts_akun(b).await),
            (1, 1),
            "tiap akun menghitung percobaannya sendiri"
        );
        assert_eq!(
            (u.mock.panggilan_ke(u.upstream), u.mock.panggilan_ke(b)),
            (1, 1)
        );
        // Urutan slot: B dulu (hidup saat A dilepas), A dilepas sesudah log 1 lengkap, B dilepas sesudah log 2.
        let lepas = pengamat.lepas.lock().unwrap().clone();
        assert_eq!(
            lepas,
            vec![
                LepasTercatat {
                    akun: u.upstream.to_string(),
                    nomor: 1,
                    log_lengkap: true,
                    slot_b_hidup: true
                },
                LepasTercatat {
                    akun: b.to_string(),
                    nomor: 2,
                    log_lengkap: true,
                    slot_b_hidup: true
                },
            ],
            "{kelas:?}"
        );
        assert_eq!(
            (jumlah_slot(u.upstream).await, jumlah_slot(b).await),
            (0, 0)
        );
        // Tenggat: panggilan kedua memakai sisa timeout total akun pertama (20 s bawaan), bukan timeout penuh lagi.
        let batas = u.mock.batas_diterima.lock().unwrap().clone();
        assert_eq!(batas.len(), 2);
        assert!(
            batas[1] < batas[0],
            "sisa tenggat {:?} < {:?}",
            batas[1],
            batas[0]
        );
    }
}

/// A timeout: tidak ada percobaan kedua (hasil tidak diketahui), jawabannya 504 dan satu baris log.
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_tidak_terjadi_sesudah_timeout() {
    redis_siap().await;
    let (u, _) = Uji::baru_pengamat(1000, hasil_sesuai(), Duration::ZERO, false).await;
    let b = u.tambah_akun(1000).await;
    u.mock
        .hasil_akun
        .lock()
        .unwrap()
        .insert(u.upstream, gagal_kelas(ErrorClass::Timeout, None));
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT, "{v}");
    let id = uuid_dari(&v, "request_id");
    assert_eq!(u.log_percobaan(id).await.len(), 1);
    assert_eq!(u.baris(id).await.1, 1);
    assert_eq!(u.mock.panggilan_ke(b), 0);
    assert_eq!(attempts_akun(b).await, 0);
}

/// R-1: satu rute dengan 429 memberi persis jawaban HEAD: satu percobaan, `failed`, 502 `retries_exhausted`.
#[tokio::test]
#[ignore]
async fn sync_satu_rute_429_tetap_satu_percobaan_seperti_head() {
    redis_siap().await;
    let (u, pengamat) = Uji::baru_pengamat(
        1000,
        gagal_kelas(ErrorClass::RateLimitProvider, Some(429)),
        Duration::ZERO,
        false,
    )
    .await;
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(
        h.get("x-poolrouter-source").and_then(|x| x.to_str().ok()),
        Some("provider")
    );
    let id = req_id_dari(&h);
    assert_eq!(u.log_percobaan(id).await.len(), 1);
    let (status, attempt_count, akun, _) = u.baris(id).await;
    assert_eq!(
        (status.as_str(), attempt_count, akun),
        ("failed", 1, Some(u.upstream))
    );
    assert_eq!(
        pengamat.lepas.lock().unwrap().len(),
        1,
        "hanya slot percobaan 1"
    );
}

/// B tidak memberi token (istirahat): hasil sama dengan HEAD untuk percobaan 1, satu baris log, dan B tidak memegang slot.
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_b_menolak_token_selesai_dengan_percobaan_satu() {
    redis_siap().await;
    let (u, _) = Uji::baru_pengamat(1000, hasil_sesuai(), Duration::ZERO, false).await;
    let b = u.tambah_akun(1000).await;
    istirahatkan(b, 60).await;
    u.mock.hasil_akun.lock().unwrap().insert(
        u.upstream,
        gagal_kelas(ErrorClass::RateLimitProvider, Some(429)),
    );
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    assert_eq!(
        h.get("x-poolrouter-source").and_then(|x| x.to_str().ok()),
        Some("provider")
    );
    let id = req_id_dari(&h);
    assert_eq!(u.log_percobaan(id).await.len(), 1);
    let (status, attempt_count, akun, _) = u.baris(id).await;
    assert_eq!(
        (status.as_str(), attempt_count, akun),
        ("failed", 1, Some(u.upstream))
    );
    assert_eq!(u.mock.panggilan_ke(b), 0);
    assert_eq!(
        (jumlah_slot(u.upstream).await, jumlah_slot(b).await),
        (0, 0)
    );
}

/// Pencatatan kesehatan hanya sebisanya: bila 429 A tidak tercatat dan B menolak, A tidak ditanya lagi untuk percobaan 2
/// (ADR-0014 D8 butir 2: "tanpa A"). Percobaan 1 diselesaikan seperti HEAD; tidak ada permintaan token A untuk nomor 2, jadi
/// jendela rate dan retry budget A tidak terpakai untuk panggilan yang tidak pernah terjadi (dibuktikan lewat tidak adanya
/// permintaan token A untuk nomor 2).
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_tidak_menanyakan_a_lagi_walau_kesehatannya_tidak_tercatat() {
    redis_siap().await;
    let (u, pengamat) = Uji::baru_pengamat(1000, hasil_sesuai(), Duration::ZERO, true).await;
    let b = u.tambah_akun(1000).await;
    istirahatkan(b, 60).await;
    u.mock.hasil_akun.lock().unwrap().insert(
        u.upstream,
        gagal_kelas(ErrorClass::RateLimitProvider, Some(429)),
    );
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    let id = req_id_dari(&h);
    assert_eq!(u.log_percobaan(id).await.len(), 1);
    assert_eq!(u.baris(id).await.1, 1);
    assert_eq!(u.mock.panggilan_ke(u.upstream), 1);
    assert_eq!(attempts_akun(u.upstream).await, 1);
    assert_eq!(jumlah_slot(u.upstream).await, 0);
    let token = pengamat.token_rute_dipanggil.lock().unwrap().clone();
    assert!(
        token
            .iter()
            .all(|(akun, nomor)| !(*nomor == 2 && *akun == u.upstream.to_string())),
        "A tidak diminta token untuk percobaan 2: {token:?}"
    );
    assert!(
        token
            .iter()
            .any(|(akun, nomor)| *nomor == 2 && *akun == b.to_string()),
        "B ditanya: {token:?}"
    );
}

/// Mengatur `timeout_total_upstream_detik` akun (tenggat pindah akun sync).
async fn atur_timeout_akun(su: &PgPool, akun: Uuid, detik: i64) {
    sqlx::query(
        "UPDATE upstream_pool SET parameter_dispatch = parameter_dispatch || jsonb_build_object('timeout_total_upstream_detik', $2::int) \
          WHERE upstream_pool_id = $1",
    )
    .bind(akun)
    .bind(detik)
    .execute(su)
    .await
    .unwrap();
}

/// W2: sisa tenggat habis sebelum pindah akun dimulai. A timeout total 2 s dan jawabannya baru kembali sesudah 1,5 s: sisa
/// 0,5 s kurang dari batas minimum satu detik, jadi B tidak diminta token, tidak ada log 2, dan jawabannya jawaban A.
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_tidak_dimulai_bila_sisa_tenggat_kurang_dari_minimum() {
    redis_siap().await;
    let (u, pengamat) =
        Uji::baru_pengamat(1000, hasil_sesuai(), Duration::from_millis(1_500), false).await;
    let b = u.tambah_akun(1000).await;
    atur_timeout_akun(&u.su, u.upstream, 2).await;
    u.mock.hasil_akun.lock().unwrap().insert(
        u.upstream,
        gagal_kelas(ErrorClass::RateLimitProvider, Some(429)),
    );
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    let id = req_id_dari(&h);
    assert_eq!(u.log_percobaan(id).await.len(), 1);
    assert_eq!(u.baris(id).await.1, 1);
    assert_eq!(u.mock.panggilan_ke(b), 0);
    assert!(
        pengamat
            .token_rute_dipanggil
            .lock()
            .unwrap()
            .iter()
            .all(|(_, n)| *n == 1),
        "tidak ada permintaan token untuk percobaan 2"
    );
}

/// W2: sisa tenggat cukup di awal tetapi habis selagi B disiapkan (render lambat 1,5 s dari 2 s): token B sudah diambil,
/// jadi dikembalikan, log 2 tidak ditulis, dan jawabannya jawaban A.
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_batal_dan_melepas_b_bila_sisa_tenggat_habis_sebelum_lanjut_sync() {
    redis_siap().await;
    let (u, pengamat) = Uji::baru_pengamat(1000, hasil_sesuai(), Duration::ZERO, false).await;
    let b = u.tambah_akun(1000).await;
    atur_timeout_akun(&u.su, u.upstream, 2).await;
    *u.mock.tunda_siapkan.lock().unwrap() = Some((b, Duration::from_millis(1_500)));
    u.mock.hasil_akun.lock().unwrap().insert(
        u.upstream,
        gagal_kelas(ErrorClass::RateLimitProvider, Some(429)),
    );
    let (s, h, v) = u.sinkron_header(&body_sah()).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS, "{v}");
    let id = req_id_dari(&h);
    assert_eq!(u.log_percobaan(id).await.len(), 1, "log 2 tidak ditulis");
    assert_eq!(u.baris(id).await.1, 1);
    assert_eq!(u.mock.panggilan_ke(b), 0);
    let lepas = pengamat.lepas.lock().unwrap().clone();
    assert!(
        lepas
            .iter()
            .any(|l| l.nomor == 2 && l.akun == b.to_string()),
        "token B dikembalikan: {lepas:?}"
    );
    assert_eq!(
        (jumlah_slot(u.upstream).await, jumlah_slot(b).await),
        (0, 0)
    );
}

/// W4: reconciler menutup percobaan 1 antara token B dan `lanjut_sync`. Tidak ada yang ditulis oleh `lanjut_sync`, B tidak
/// dipanggil dan slotnya dikembalikan, slot A dilepas, dan jawaban mengikuti PostgreSQL (504 `sync_timeout`).
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_kalah_dari_reconciler_b_dilepas_dan_jawaban_mengikuti_postgresql() {
    redis_siap().await;
    let (u, pengamat) = Uji::baru_pengamat(1000, hasil_sesuai(), Duration::ZERO, false).await;
    let b = u.tambah_akun(1000).await;
    *pengamat.gangguan.lock().unwrap() = Gangguan::ReconcilerMenutup;
    u.mock.hasil_akun.lock().unwrap().insert(
        u.upstream,
        gagal_kelas(ErrorClass::RateLimitProvider, Some(429)),
    );
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::GATEWAY_TIMEOUT, "{v}");
    assert_eq!(v["code"], "sync_timeout");
    let id = uuid_dari(&v, "request_id");
    let log = u.log_percobaan(id).await;
    assert_eq!(log.len(), 1, "tidak ada log 2");
    assert_eq!(
        log[0].2.as_deref(),
        Some("tidak_diketahui"),
        "log reconciler tidak ditimpa"
    );
    let (status, attempt_count, akun, _) = u.baris(id).await;
    assert_eq!(
        (status.as_str(), attempt_count, akun),
        ("failed", 1, Some(u.upstream))
    );
    assert_eq!(u.mock.panggilan_ke(b), 0);
    let lepas = pengamat.lepas.lock().unwrap().clone();
    assert!(
        lepas
            .iter()
            .any(|l| l.nomor == 2 && l.akun == b.to_string()),
        "B dilepas: {lepas:?}"
    );
    assert_eq!(
        (jumlah_slot(u.upstream).await, jumlah_slot(b).await),
        (0, 0)
    );
}

/// W4: INCR `attempts` B gagal sesudah `lanjut_sync` ter-commit: 503 ke client, log 2 dibiarkan terbuka untuk reconciler,
/// request menunjuk B dengan percobaan 2, slot A sudah dilepas dan slot B menunggu reconciler; B tidak dipanggil.
#[tokio::test]
#[ignore]
async fn sync_pindah_akun_tambah_b_gagal_503_dan_log_dua_dibiarkan_untuk_reconciler() {
    redis_siap().await;
    let (u, pengamat) = Uji::baru_pengamat(1000, hasil_sesuai(), Duration::ZERO, false).await;
    let b = u.tambah_akun(1000).await;
    *pengamat.gangguan.lock().unwrap() = Gangguan::TambahBGagal;
    u.mock.hasil_akun.lock().unwrap().insert(
        u.upstream,
        gagal_kelas(ErrorClass::RateLimitProvider, Some(429)),
    );
    let (s, v) = u.sinkron(&body_sah()).await;
    assert_eq!(s, StatusCode::SERVICE_UNAVAILABLE, "{v}");
    let id: Uuid = sqlx::query_scalar("SELECT request_id FROM request WHERE client_id = $1")
        .bind(u.client_id)
        .fetch_one(&u.su)
        .await
        .unwrap();
    let log = u.log_percobaan(id).await;
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].2.as_deref(), Some("gagal_provider"), "log 1 lengkap");
    assert_eq!(
        (log[1].0, log[1].1, log[1].2.clone()),
        (2, b, None),
        "log 2 terbuka di B"
    );
    let (status, attempt_count, akun, _) = u.baris(id).await;
    assert_eq!(
        (status.as_str(), attempt_count, akun),
        ("in_flight", 2, Some(b))
    );
    assert_eq!(u.mock.panggilan_ke(b), 0, "B tidak dipanggil");
    assert_eq!(
        jumlah_slot(u.upstream).await,
        0,
        "slot A dilepas sesudah log 1 lengkap"
    );
    assert_eq!(jumlah_slot(b).await, 1, "slot B menunggu reconciler");
}
