//! Handler worker terhadap PostgreSQL, Redis, dan mock Dukcapil sungguhan
//! (ARC-71, AC-12..AC-18; seam CW10).
//!
//! Dijalankan oleh `make -C backend uji-pg` (dan `uji-pg-worker`). Fixture
//! ditulis sebagai superuser; handler berjalan di pool `pr_worker` sehingga
//! grant kolom ikut teruji. `KuotaStore` dan skrip Lua tidak di-mock: slot
//! dipesan lewat `ambil_token` seperti dispatcher. Provider diganti wiremock.
//! Data sintetis saja: NIK berawalan `00`, secret sintetis.
//!
//! Variabel lingkungan wajib ada; uji gagal (bukan dilewati) bila tidak diset,
//! supaya gate tidak hijau tanpa uji ini berjalan.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, Utc};
use poolrouter_core::admin::NilaiAman;
use poolrouter_core::kuota::SumberDana;
use poolrouter_core::kuota::pemulihan::{
    GalatPemulihan, JendelaRate, KeadaanPool, SumberRebuild, baca_run_id, bangun_ulang,
    kunci_antre, kunci_slot, member_slot,
};
use poolrouter_core::kuota::store::{
    AsalLepas, Bacaan, GalatStore, HasilIntake, HasilKlaim, HasilPenolakan, HasilTambah,
    HasilToken, HasilTokenRute, IntakeAlokasi, KonteksKuota, KuotaRedis, KuotaStore, ModeJendela,
    PermintaanToken,
};
use poolrouter_core::queue::{JobConsumer, QueueError};
use poolrouter_core::retry::AcakBatasAtas;
use poolrouter_core::rute::sehat::{
    HasilSehat, KeadaanAkun, KonfigurasiSehat, StatusSehat, TransisiSehat,
};
use poolrouter_core::secret::{Brankas, aad_upstream_pool};
use poolrouter_worker::handler::{Handler, Hasil};
use poolrouter_worker::konsumen;
use poolrouter_worker::upstream::PemanggilReqwest;
use redis::aio::MultiplexedConnection;
use serde_json::{Value, json};
use sqlx::{PgPool, Row};
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

mod tls_uji;

const KEK_UJI: &str = "a2VrLXVqaS1hcmM3My1wcm9kdWtzaS1qYW5nYW4tZGk=";
const NIK: &str = "0012345678901234";
const SECRET: &str = "rahasia-sintetis-arc71";

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

async fn pool(url: &str) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(12)
        .connect(url)
        .await
        .expect("koneksi PostgreSQL uji")
}

fn brankas() -> Brankas {
    Brankas::dari_isi_kek(KEK_UJI).expect("KEK uji")
}

struct Kosong;

impl SumberRebuild for Kosong {
    async fn keadaan(&self, _: DateTime<Utc>) -> Result<Vec<KeadaanPool>, GalatPemulihan> {
        Ok(vec![])
    }
}

/// Redis dikosongkan lalu ditandai siap untuk `run_id`-nya (`pr:siap`).
async fn redis_siap() -> (MultiplexedConnection, KuotaRedis<MultiplexedConnection>) {
    let mut c = redis::Client::open(env("POOLROUTER_TEST_REDIS"))
        .expect("URL Redis")
        .get_multiplexed_async_connection()
        .await
        .expect("Redis uji");
    redis::cmd("FLUSHALL")
        .query_async::<()>(&mut c)
        .await
        .unwrap();
    let store = KuotaRedis::baru(c.clone()).await.unwrap();
    let run_id = baca_run_id(&mut c).await.unwrap();
    bangun_ulang(&mut c, &run_id, &Kosong, Utc::now())
        .await
        .unwrap();
    (c, store)
}

struct Lingkungan {
    su: PgPool,
    worker: PgPool,
    redis: MultiplexedConnection,
    store: KuotaRedis<MultiplexedConnection>,
    mock: MockServer,
}

async fn lingkungan() -> Lingkungan {
    let su = pool(&env("POOLROUTER_TEST_DATABASE_URL_SU")).await;
    let worker = pool(&env("POOLROUTER_TEST_DATABASE_URL_WORKER")).await;
    let (redis, store) = redis_siap().await;
    let mock = MockServer::start().await;
    Lingkungan {
        su,
        worker,
        redis,
        store,
        mock,
    }
}

impl Lingkungan {
    fn handler<K: KuotaStore>(&self, kuota: K) -> Handler<PemanggilReqwest, K> {
        Handler::baru(
            self.worker.clone(),
            kuota,
            PemanggilReqwest::baru().expect("klien reqwest"),
            brankas(),
            Box::new(AcakBatasAtas),
            "worker-uji-arc71",
        )
    }

    async fn panggilan(&self) -> Vec<wiremock::Request> {
        self.mock.received_requests().await.unwrap_or_default()
    }

    async fn pasang(&self, kode: u16, body: Value, prioritas: u8, kali: Option<u64>) {
        let mut m = Mock::given(method("POST"))
            .and(path("/kesesuaian"))
            .respond_with(ResponseTemplate::new(kode).set_body_json(body))
            .with_priority(prioritas);
        if let Some(n) = kali {
            m = m.up_to_n_times(n);
        }
        m.mount(&self.mock).await;
    }
}

fn respons_sukses() -> Value {
    json!({"content": [{
        "NAMA_LGKP": "Sesuai (90)",
        "TMPT_LHR": "Tidak Sesuai",
        "NIK": "Sesuai",
        "UID": SECRET
    }]})
}

struct Fixture {
    su: PgPool,
    admin_id: Uuid,
    client_id: Uuid,
    kredensial_id: Uuid,
    provider_id: Uuid,
    downstream_pool_id: Uuid,
    upstream_pool_id: Uuid,
    endpoint_id: Uuid,
    /// Nama secret global yang dirujuk template (dan yang ditimpa per akun).
    nama_secret: String,
}

impl Fixture {
    async fn baru(l: &Lingkungan, timeout_detik: i64) -> Self {
        Self::baru_dengan(l, timeout_detik, |_| {}).await
    }

    /// `ubah_dokumen` menyesuaikan dokumen provider versi 1 sebelum ditulis
    /// (bahan TLS, `base_url`).
    async fn baru_dengan(
        l: &Lingkungan,
        timeout_detik: i64,
        ubah_dokumen: impl FnOnce(&mut Value),
    ) -> Self {
        let su = l.su.clone();
        let admin_id = Uuid::now_v7();
        let client_id = Uuid::now_v7();
        let kredensial_id = Uuid::now_v7();
        let provider_id = Uuid::now_v7();
        let downstream_pool_id = Uuid::now_v7();
        let upstream_pool_id = Uuid::now_v7();
        let endpoint_id = Uuid::now_v7();
        let akhiran = client_id.simple().to_string();
        let nama = format!("arc71-{akhiran}");
        let nama_secret = format!("U{}", &akhiran[..24]);

        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, bahasa_ui)
             VALUES ($1, $2, 'x', 'id')",
        )
        .bind(admin_id)
        .bind(&nama)
        .execute(&su)
        .await
        .expect("admin_user");
        sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
            .bind(client_id)
            .bind(&nama)
            .execute(&su)
            .await
            .expect("client");
        sqlx::query(
            "INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh)
             VALUES ($1, $2, 'api_key', $3, $4)",
        )
        .bind(kredensial_id)
        .bind(client_id)
        .bind(vec![0u8; 32])
        .bind(admin_id)
        .execute(&su)
        .await
        .expect("client_kredensial");
        sqlx::query("INSERT INTO provider (provider_id, nama) VALUES ($1, $2)")
            .bind(provider_id)
            .bind(&nama)
            .execute(&su)
            .await
            .expect("provider");
        let body_template = format!(
            "{{\"NIK\":\"{{{{input.NIK}}}}\",\"NAMA_LGKP\":\"{{{{input.NAMA_LGKP}}}}\",\
             \"USER_ID\":\"{{{{secret.{nama_secret}}}}}\",\"TRESHOLD\":\"{{{{endpoint.TRESHOLD}}}}\",\
             \"transactionId\":\"{{{{system.kode_transaksi}}}}\"}}"
        );
        let mut dokumen = json!({
            "metode": "POST",
            "base_url": format!("{}/kesesuaian", l.mock.uri()),
            "body_template": body_template,
            "parameters": [],
            "respons_skema": {
                "parser": "status_skor",
                "literal": [
                    {"teks": "Sesuai", "status": "sesuai"},
                    {"teks": "Tidak Sesuai", "status": "tidak_sesuai"}
                ],
                "parameter_output": [{"nama": "NAMA_LGKP"}, {"nama": "TMPT_LHR"}]
            },
            "tls_trust": "system",
            "log_mode": "full_payload"
        });
        ubah_dokumen(&mut dokumen);
        sqlx::query(
            "INSERT INTO provider_config_versi
                    (provider_id, versi, config_schema_version, log_mode, dokumen, dibuat_oleh)
             VALUES ($1, 1, 1, 'full_payload', $2, $3)",
        )
        .bind(provider_id)
        .bind(sqlx::types::Json(dokumen))
        .bind(admin_id)
        .execute(&su)
        .await
        .expect("provider_config_versi");
        sqlx::query("UPDATE provider SET config_versi_aktif = 1 WHERE provider_id = $1")
            .bind(provider_id)
            .execute(&su)
            .await
            .expect("provider versi aktif");

        let amplop = brankas()
            .enkripsi(&nama_secret, &NilaiAman::baru(SECRET.to_owned()))
            .expect("enkripsi secret");
        sqlx::query(
            "INSERT INTO provider_secret (nama_secret, secret_ciphertext, secret_dek_terbungkus,
                     secret_nonce, kek_id, diubah_oleh)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(&nama_secret)
        .bind(amplop.ciphertext.clone())
        .bind(amplop.dek_terbungkus.clone())
        .bind(amplop.nonce.to_vec())
        .bind(amplop.kek_id.clone())
        .bind(admin_id)
        .execute(&su)
        .await
        .expect("provider_secret");

        sqlx::query(
            "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ($1, $2, 1)",
        )
        .bind(downstream_pool_id)
        .bind(&nama)
        .execute(&su)
        .await
        .expect("downstream_pool");
        sqlx::query(
            "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian,
                     parameter_dispatch, reset_kuota_jam, reset_kuota_zona)
             VALUES ($1, $2, $3, 1000, $4, '00:00', 'Asia/Jakarta')",
        )
        .bind(upstream_pool_id)
        .bind(provider_id)
        .bind(&nama)
        .bind(sqlx::types::Json(
            json!({"timeout_total_upstream_detik": timeout_detik}),
        ))
        .execute(&su)
        .await
        .expect("upstream_pool");
        sqlx::query(
            "INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ($1, $2)",
        )
        .bind(downstream_pool_id)
        .bind(upstream_pool_id)
        .execute(&su)
        .await
        .expect("downstream_pool_rute");
        sqlx::query(
            "INSERT INTO downstream_endpoint (downstream_endpoint_id, nama, provider_id, downstream_pool_id)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(endpoint_id)
        .bind(&nama)
        .bind(provider_id)
        .bind(downstream_pool_id)
        .execute(&su)
        .await
        .expect("downstream_endpoint");
        sqlx::query(
            "INSERT INTO endpoint_config_versi
                    (downstream_endpoint_id, versi, config_schema_version, dokumen, dibuat_oleh)
             VALUES ($1, 1, 1, $2, $3)",
        )
        .bind(endpoint_id)
        .bind(sqlx::types::Json(
            json!({"parameter_literal": {"TRESHOLD": "80"}}),
        ))
        .bind(admin_id)
        .execute(&su)
        .await
        .expect("endpoint_config_versi");
        sqlx::query(
            "UPDATE downstream_endpoint SET config_versi_aktif = 1 WHERE downstream_endpoint_id = $1",
        )
        .bind(endpoint_id)
        .execute(&su)
        .await
        .expect("endpoint versi aktif");

        Self {
            su,
            admin_id,
            client_id,
            kredensial_id,
            provider_id,
            downstream_pool_id,
            upstream_pool_id,
            endpoint_id,
            nama_secret,
        }
    }

    fn pool_redis(&self) -> String {
        self.upstream_pool_id.to_string()
    }

    /// Request async `dispatched` dengan `attempt_awal` percobaan sebelumnya
    /// (baris log lengkap `timeout`), seperti hasil dispatcher.
    async fn request(&self, attempt_awal: i32, ttl: StdDuration) -> Uuid {
        self.request_pada(self.upstream_pool_id, attempt_awal, ttl)
            .await
    }

    /// Seperti [`Self::request`], tetapi request ditujukan ke akun (upstream pool) tertentu.
    async fn request_pada(
        &self,
        upstream_pool_id: Uuid,
        attempt_awal: i32,
        ttl: StdDuration,
    ) -> Uuid {
        let request_id = Uuid::now_v7();
        let mut tx = self.su.begin().await.expect("tx fixture");
        sqlx::query(
            "INSERT INTO request
                    (request_id, client_id, credential_id, downstream_endpoint_id,
                     downstream_pool_id, provider_id, upstream_pool_id,
                     provider_config_version, endpoint_config_version, mode,
                     prioritas, prioritas_efektif, status, input_payload, metadata, received_at,
                     ttl_expires_at, attempt_count, dispatch_key)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 'async', 1, 1, 'queued', $8, '{}'::jsonb,
                     now(), $9, $10, $11)",
        )
        .bind(request_id)
        .bind(self.client_id)
        .bind(self.kredensial_id)
        .bind(self.endpoint_id)
        .bind(self.downstream_pool_id)
        .bind(self.provider_id)
        .bind(upstream_pool_id)
        .bind(sqlx::types::Json(json!({"NIK": NIK, "NAMA_LGKP": "BUDI"})))
        .bind(Utc::now() + Duration::from_std(ttl).unwrap())
        .bind(attempt_awal)
        .bind(Uuid::now_v7())
        .execute(&mut *tx)
        .await
        .expect("request");
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor)
             VALUES ($1, 1, NULL, 'queued', 'webserver')",
        )
        .bind(request_id)
        .execute(&mut *tx)
        .await
        .expect("history queued");
        for no in 1..=attempt_awal {
            sqlx::query(
                "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id,
                         upstream_pool_id, client_id, downstream_endpoint_id, provider_config_version,
                         endpoint_config_version, nik, requested_at, responded_at, status_akses,
                         error_class, log_mode, worker_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, $8, now() - interval '1 minute', NULL,
                         'gagal_jaringan', 'timeout', 'metadata_only', 'uji')",
            )
            .bind(Uuid::now_v7())
            .bind(request_id)
            .bind(no)
            .bind(self.provider_id)
            .bind(upstream_pool_id)
            .bind(self.client_id)
            .bind(self.endpoint_id)
            .bind(NIK)
            .execute(&mut *tx)
            .await
            .expect("log percobaan sebelumnya");
        }
        tx.commit().await.expect("commit fixture");
        self.dispatch(request_id).await;
        request_id
    }

    /// `queued → dispatched` seperti dispatcher (tanpa slot).
    async fn dispatch(&self, request_id: Uuid) {
        let mut tx = self.su.begin().await.expect("tx dispatch");
        sqlx::query(
            "UPDATE request SET status = 'dispatched', not_before = NULL WHERE request_id = $1",
        )
        .bind(request_id)
        .execute(&mut *tx)
        .await
        .expect("queued -> dispatched");
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor)
             SELECT $1, max(seq) + 1, 'queued', 'dispatched', 'controller'
               FROM request_status_history WHERE request_id = $1",
        )
        .bind(request_id)
        .execute(&mut *tx)
        .await
        .expect("history dispatched");
        tx.commit().await.expect("commit dispatch");
    }

    async fn nonaktifkan(&self, jenis: &str) {
        let sql = match jenis {
            "client" => "UPDATE client SET aktif = false WHERE client_id = $1",
            "kredensial" => {
                "UPDATE client_kredensial SET status = 'dicabut', dicabut_at = now(), dicabut_oleh = $2
                  WHERE credential_id = $1"
            }
            "endpoint" => "UPDATE downstream_endpoint SET aktif = false WHERE downstream_endpoint_id = $1",
            "downstream_pool" => "UPDATE downstream_pool SET aktif = false WHERE downstream_pool_id = $1",
            "upstream_pool" => "UPDATE upstream_pool SET aktif = false WHERE upstream_pool_id = $1",
            "provider" => "UPDATE provider SET aktif = false WHERE provider_id = $1",
            lain => panic!("jenis tidak dikenal {lain}"),
        };
        let id = match jenis {
            "client" => self.client_id,
            "kredensial" => self.kredensial_id,
            "endpoint" => self.endpoint_id,
            "downstream_pool" => self.downstream_pool_id,
            "upstream_pool" => self.upstream_pool_id,
            _ => self.provider_id,
        };
        let q = sqlx::query(sql).bind(id);
        let q = if jenis == "kredensial" {
            q.bind(self.admin_id)
        } else {
            q
        };
        q.execute(&self.su).await.expect("nonaktifkan entitas");
    }

    /// Akun kedua: upstream pool lain di provider yang sama, menjadi rute kedua downstream pool
    /// (fixture SQL; API admin masih satu rute).
    async fn akun_lain(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian,
                     parameter_dispatch, reset_kuota_jam, reset_kuota_zona)
             SELECT $1, provider_id, nama || '-b', 1000, parameter_dispatch, '00:00', 'Asia/Jakarta'
               FROM upstream_pool WHERE upstream_pool_id = $2",
        )
        .bind(id)
        .bind(self.upstream_pool_id)
        .execute(&self.su)
        .await
        .expect("upstream_pool kedua");
        sqlx::query(
            "INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id, prioritas_rute)
             VALUES ($1, $2, 2)",
        )
        .bind(self.downstream_pool_id)
        .bind(id)
        .execute(&self.su)
        .await
        .expect("rute kedua");
        id
    }

    /// Timpa secret global `nama_secret` untuk satu akun, disegel dengan AAD akun itu.
    async fn pasang_override(&self, upstream_pool_id: Uuid, nilai: &str) {
        let amplop = brankas()
            .enkripsi(
                &aad_upstream_pool(upstream_pool_id, &self.nama_secret),
                &NilaiAman::baru(nilai.to_owned()),
            )
            .expect("enkripsi override");
        sqlx::query(
            "INSERT INTO upstream_pool_secret (upstream_pool_id, nama_secret, secret_ciphertext,
                     secret_dek_terbungkus, secret_nonce, kek_id, diubah_oleh)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(upstream_pool_id)
        .bind(&self.nama_secret)
        .bind(amplop.ciphertext)
        .bind(amplop.dek_terbungkus)
        .bind(amplop.nonce.to_vec())
        .bind(amplop.kek_id)
        .bind(self.admin_id)
        .execute(&self.su)
        .await
        .expect("upstream_pool_secret");
    }

    async fn webhook_aktif(&self) {
        sqlx::query(
            "INSERT INTO client_webhook (client_id, webhook_url, aktif, diubah_oleh)
             VALUES ($1, 'https://hook.contoh.test/h', true, $2)",
        )
        .bind(self.client_id)
        .bind(self.admin_id)
        .execute(&self.su)
        .await
        .expect("client_webhook");
    }
}

/// Pesan slot percobaan `nomor` lewat skrip token sungguhan (seperti dispatcher).
async fn pesan_slot(store: &KuotaRedis<MultiplexedConnection>, f: &Fixture, id: Uuid, nomor: i64) {
    pesan_slot_pada(store, f.pool_redis(), id, nomor).await;
}

async fn pesan_slot_pada(
    store: &KuotaRedis<MultiplexedConnection>,
    pool_redis: String,
    id: Uuid,
    nomor: i64,
) {
    let sekarang = Utc::now();
    let ctx = KonteksKuota {
        pool_id: pool_redis,
        periode_mulai: sekarang - Duration::hours(1),
        requested_at: sekarang,
        mode: ModeJendela::Bergulir,
        kuota_efektif: 990,
    };
    let token = store
        .ambil_token(
            &ctx,
            &PermintaanToken {
                request_id: id.to_string(),
                nomor_percobaan: nomor,
                sync: false,
                maks_konkurensi: 50,
                ttl_slot_mikro: 120_000_000,
                rasio_retry: 0.1,
                retry_min: 20,
                porsi_sync: 0.2,
                jendela_rate: vec![JendelaRate {
                    jenis: "tps".into(),
                    t_mikro: 1_000,
                    burst: 10_000,
                }],
            },
        )
        .await
        .expect("ambil_token");
    assert!(token.diberikan(), "{token:?}");
}

struct Baris {
    status: String,
    attempt_count: i32,
    final_kode: Option<Uuid>,
    output: Option<Value>,
    webhook_status: Option<String>,
    failure_reason: Option<String>,
    cancel_reason: Option<String>,
    cancelled_by: Option<String>,
    not_before: Option<DateTime<Utc>>,
    purged: bool,
}

async fn baris_request(su: &PgPool, id: Uuid) -> Baris {
    let b = sqlx::query(
        "SELECT status, attempt_count, final_kode_transaksi, output_payload, webhook_status,
                failure_reason, cancel_reason, cancelled_by, not_before,
                payload_purged_at IS NOT NULL AS purged
           FROM request WHERE request_id = $1",
    )
    .bind(id)
    .fetch_one(su)
    .await
    .expect("baca request");
    Baris {
        status: b.get("status"),
        attempt_count: b.get("attempt_count"),
        final_kode: b.get("final_kode_transaksi"),
        output: b
            .get::<Option<sqlx::types::Json<Value>>, _>("output_payload")
            .map(|j| j.0),
        webhook_status: b.get("webhook_status"),
        failure_reason: b.get("failure_reason"),
        cancel_reason: b.get("cancel_reason"),
        cancelled_by: b.get("cancelled_by"),
        not_before: b.get("not_before"),
        purged: b.get("purged"),
    }
}

struct BarisLog {
    kode: Uuid,
    status_akses: Option<String>,
    error_class: Option<String>,
    http: Option<i32>,
    responded: bool,
    request_payload: Option<String>,
    response_payload: Option<String>,
    nik: Option<String>,
    response_hash: Option<String>,
    provider_response_code: Option<String>,
}

async fn log_request(su: &PgPool, id: Uuid) -> Vec<BarisLog> {
    sqlx::query(
        "SELECT kode_transaksi, status_akses, error_class, provider_http_status,
                responded_at IS NOT NULL AS responded, request_payload::text AS rq,
                response_payload::text AS rs, nik::text AS nik,
                response_hash, provider_response_code
           FROM transaction_log WHERE request_id = $1 ORDER BY attempt_no",
    )
    .bind(id)
    .fetch_all(su)
    .await
    .expect("baca log")
    .into_iter()
    .map(|b| BarisLog {
        kode: b.get("kode_transaksi"),
        status_akses: b.get("status_akses"),
        error_class: b.get("error_class"),
        http: b.get("provider_http_status"),
        responded: b.get("responded"),
        request_payload: b.get("rq"),
        response_payload: b.get("rs"),
        nik: b.get("nik"),
        response_hash: b.get("response_hash"),
        provider_response_code: b.get("provider_response_code"),
    })
    .collect()
}

async fn slot_ada(c: &MultiplexedConnection, f: &Fixture, id: Uuid, nomor: i64) -> bool {
    let mut c = c.clone();
    let skor: Option<f64> = redis::cmd("ZSCORE")
        .arg(kunci_slot(&f.pool_redis()))
        .arg(member_slot(&id.to_string(), nomor))
        .query_async(&mut c)
        .await
        .expect("ZSCORE");
    skor.is_some()
}

/// AC-14 + AC-16: jalur sukses lengkap, urutan dibuktikan dari baris DB,
/// counter Redis, dan panggilan mock; secret tidak pernah sampai ke log.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sukses_log_sebelum_panggilan_lalu_done() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;

    let hasil = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(hasil, Hasil::Done);

    let r = baris_request(&l.su, id).await;
    assert_eq!(r.status, "done");
    assert_eq!(r.attempt_count, 1);
    let out = r.output.as_ref().expect("output passthrough");
    assert_eq!(out["http_status"], 200);
    assert_eq!(out["content_type"], "application/json");
    assert_eq!(out["body"]["content"][0]["NAMA_LGKP"], "Sesuai (90)");
    assert!(
        out["body"]["content"][0]["UID"]
            .as_str()
            .is_some_and(|s| s.starts_with("{{secret."))
    );
    assert!(
        !out.to_string().contains(SECRET),
        "secret mentah harus disamarkan di output_payload"
    );
    assert_eq!(r.webhook_status.as_deref(), Some("tidak_dikirim"));

    let log = log_request(&l.su, id).await;
    assert_eq!(log.len(), 1);
    assert_eq!(r.final_kode, Some(log[0].kode));
    assert_eq!(log[0].kode.get_version_num(), 7, "kode_transaksi UUIDv7");
    assert_eq!(log[0].status_akses.as_deref(), Some("berhasil"));
    assert_eq!(log[0].http, Some(200));
    assert_eq!(log[0].nik.as_deref(), Some(NIK));
    let rq = log[0].request_payload.clone().expect("full_payload");
    let rs = log[0].response_payload.clone().expect("full_payload");
    assert!(
        !rq.contains(SECRET) && !rs.contains(SECRET),
        "secret bocor ke log"
    );
    assert!(rq.contains("{{secret."));
    assert!(rs.contains("{{secret."));
    assert!(rq.contains(&log[0].kode.to_string()));

    let panggilan = l.panggilan().await;
    assert_eq!(panggilan.len(), 1);
    let body = String::from_utf8(panggilan[0].body.clone()).unwrap();
    assert!(body.contains(SECRET), "kabel memakai nilai secret asli");
    assert!(body.contains(&format!("\"transactionId\":\"{}\"", log[0].kode)));
    assert!(body.contains("\"TRESHOLD\":\"80\""));

    // INCR attempts sekali, lalu slot dilepas.
    let mut c = l.redis.clone();
    let kunci: Vec<String> = redis::cmd("KEYS")
        .arg(format!("pr:attempts:{{{}}}:*", f.pool_redis()))
        .query_async(&mut c)
        .await
        .unwrap();
    assert_eq!(kunci.len(), 1);
    let attempts: i64 = redis::cmd("GET")
        .arg(&kunci[0])
        .query_async(&mut c)
        .await
        .unwrap();
    assert_eq!(attempts, 1);
    assert!(!slot_ada(&l.redis, &f, id, 1).await);
}

/// ADR-0002 D6 (amandemen 2026-11-20): elemen terdeklarasi yang tidak ada di
/// `input_payload` tersimpan dirender `""` oleh worker, sama dengan jalur sync.
/// NIK yang dicatat di log tidak berubah.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn elemen_opsional_tidak_dikirim_dirender_kosong() {
    let l = lingkungan().await;
    let f = Fixture::baru_dengan(&l, 5, |d| {
        let template = d["body_template"]
            .as_str()
            .unwrap()
            .replace("\"NIK\"", "\"TMPT_LHR\":\"{{input.TMPT_LHR}}\",\"NIK\"");
        d["body_template"] = json!(template);
        d["parameters"] = json!([
            {"nama": "NIK", "wajib": true},
            {"nama": "NAMA_LGKP"},
            {"nama": "TMPT_LHR"}
        ]);
    })
    .await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;

    let hasil = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(hasil, Hasil::Done);

    let panggilan = l.panggilan().await;
    assert_eq!(panggilan.len(), 1);
    let body: Value = serde_json::from_slice(&panggilan[0].body).unwrap();
    assert_eq!(body["NIK"], NIK);
    assert_eq!(body["NAMA_LGKP"], "BUDI");
    assert_eq!(body["TMPT_LHR"], "", "{body}");

    let log = log_request(&l.su, id).await;
    assert_eq!(log[0].nik.as_deref(), Some(NIK));
    let rq: Value =
        serde_json::from_str(&log[0].request_payload.clone().expect("full_payload")).unwrap();
    assert_eq!(rq["body"]["TMPT_LHR"], "");
    let r = baris_request(&l.su, id).await;
    let out = r.output.as_ref().expect("output passthrough");
    assert_eq!(out["http_status"], 200);
    assert_eq!(out["content_type"], "application/json");
    assert_eq!(out["body"]["content"][0]["NAMA_LGKP"], "Sesuai (90)");
    assert!(!out.to_string().contains(SECRET));
}

/// Nilai counter `poolrouter_upstream_attempts_total` untuk satu pool (recorder
/// global proses; UUID pool unik per fixture, jadi uji lain tidak mengganggu).
fn percobaan_upstream(pool: Uuid, tambahan_label: &str) -> u64 {
    let awalan = format!(
        r#"poolrouter_upstream_attempts_total{{upstream_pool_id="{pool}",{tambahan_label}}} "#
    );
    poolrouter_core::runtime::handle_metrik()
        .render()
        .lines()
        .find_map(|b| b.strip_prefix(&awalan).map(|n| n.trim().parse().unwrap()))
        .unwrap_or(0)
}

/// BE-1: satu kenaikan `poolrouter_upstream_attempts_total` per panggilan upstream
/// yang kembali. Sukses tanpa label `error_class`; timeout memakai
/// `gagal_jaringan` + `timeout`. Seri hasil duplikat yang di-ack tanpa panggilan
/// tidak menaikkan apa pun.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn be1_percobaan_upstream_dihitung_satu_per_panggilan() {
    let _ = poolrouter_core::runtime::handle_metrik();
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 1).await;
    let berhasil = r#"status_akses="berhasil""#;
    let timeout = r#"status_akses="gagal_jaringan",error_class="timeout""#;
    assert_eq!(percobaan_upstream(f.upstream_pool_id, berhasil), 0);

    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    assert_eq!(
        l.handler(l.store.clone()).proses(id).await.expect("proses"),
        Hasil::Done
    );
    assert_eq!(percobaan_upstream(f.upstream_pool_id, berhasil), 1);
    assert_eq!(percobaan_upstream(f.upstream_pool_id, timeout), 0);

    // Pesan yang sama datang lagi: request sudah `done`, tidak ada panggilan, tidak ada kenaikan.
    let _ = l.handler(l.store.clone()).proses(id).await;
    assert_eq!(percobaan_upstream(f.upstream_pool_id, berhasil), 1);

    // Timeout: percobaan kedua di pool yang sama dengan kelas galat.
    l.mock.reset().await;
    Mock::given(method("POST"))
        .and(path("/kesesuaian"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(respons_sukses())
                .set_delay(StdDuration::from_secs(3)),
        )
        .mount(&l.mock)
        .await;
    let id2 = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id2, 1).await;
    let h = l
        .handler(l.store.clone())
        .proses(id2)
        .await
        .expect("proses");
    assert!(matches!(h, Hasil::Retry(_)), "{h:?}");
    assert_eq!(percobaan_upstream(f.upstream_pool_id, timeout), 1);
    assert_eq!(percobaan_upstream(f.upstream_pool_id, berhasil), 1);
}

/// Bahan TLS dari dokumen provider (ARC-239) sampai ke panggilan upstream:
/// `ca_kustom` dan `pin_spki` terhadap mock HTTPS lokal berakhir `done`, dan
/// provider tidak lagi gagal tertutup.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn bahan_tls_dokumen_provider_dipakai_sampai_done() {
    let l = lingkungan().await;
    for mode in ["ca_kustom", "pin_spki"] {
        let s = tls_uji::sertifikat(mode);
        let mock = tls_uji::mock_https(&s, &respons_sukses().to_string()).await;
        let port = mock.alamat.port();
        let tls = if mode == "ca_kustom" {
            json!({"tls_trust": "ca_kustom", "tls_ca_pem": s.ca_pem})
        } else {
            json!({"tls_trust": "pin_spki", "tls_pin_spki": [s.pin]})
        };
        let f = Fixture::baru_dengan(&l, 5, |d| {
            d["base_url"] = json!(format!("https://127.0.0.1:{port}/kesesuaian"));
            for (k, v) in tls.as_object().unwrap() {
                d[k] = v.clone();
            }
        })
        .await;
        let id = f.request(0, StdDuration::from_secs(3600)).await;
        pesan_slot(&l.store, &f, id, 1).await;

        let hasil = l.handler(l.store.clone()).proses(id).await.expect("proses");
        assert_eq!(hasil, Hasil::Done, "{mode}");
        let r = baris_request(&l.su, id).await;
        assert_eq!(r.status, "done", "{mode}");
        let log = log_request(&l.su, id).await;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].status_akses.as_deref(), Some("berhasil"), "{mode}");
        assert!(
            !mock.data.lock().unwrap().is_empty(),
            "{mode}: mock tersentuh"
        );
    }
}

/// Bahan yang tidak cocok dengan mode, atau yang tidak bisa dibangun menjadi
/// klien, ditolak sebelum CAS (M-03): handler galat, request tetap `dispatched`
/// dengan `attempt_count` 0, tanpa baris log, tanpa satu byte ke provider.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn bahan_tls_tidak_valid_ditolak_sebelum_cas() {
    let l = lingkungan().await;
    let s = tls_uji::sertifikat("tolak");
    let mock = tls_uji::mock_https(&s, &respons_sukses().to_string()).await;
    let port = mock.alamat.port();
    let kasus = [
        // Mode tanpa bahan, dan bahan yang bukan milik modenya.
        json!({"tls_trust": "ca_kustom"}),
        json!({"tls_trust": "pin_spki"}),
        json!({"tls_trust": "system", "tls_ca_pem": s.ca_pem}),
        // Lolos `trust()`, gagal dirakit menjadi klien.
        json!({"tls_trust": "ca_kustom", "tls_ca_pem": "bukan pem"}),
    ];
    for tls in kasus {
        let f = Fixture::baru_dengan(&l, 5, |d| {
            d["base_url"] = json!(format!("https://127.0.0.1:{port}/kesesuaian"));
            for (k, v) in tls.as_object().unwrap() {
                d[k] = v.clone();
            }
        })
        .await;
        let id = f.request(0, StdDuration::from_secs(3600)).await;
        pesan_slot(&l.store, &f, id, 1).await;

        let hasil = l.handler(l.store.clone()).proses(id).await;
        assert!(hasil.is_err(), "{tls}: harus ditolak, bukan {hasil:?}");
        let r = baris_request(&l.su, id).await;
        assert_eq!(r.status, "dispatched", "{tls}");
        assert_eq!(r.attempt_count, 0, "{tls}");
        assert!(log_request(&l.su, id).await.is_empty(), "{tls}");
    }
    assert!(mock.data.lock().unwrap().is_empty());
}

/// Consumer palsu: mengirim daftar `request_id` berurutan ke handler.
struct Daftar(Vec<Uuid>);

impl JobConsumer for Daftar {
    fn run<H, F>(
        &self,
        _queue: &str,
        handler: H,
    ) -> impl Future<Output = Result<(), QueueError>> + Send
    where
        H: Fn(Uuid) -> F + Send + Sync + 'static,
        F: Future<Output = Result<(), QueueError>> + Send + 'static,
    {
        let daftar = self.0.clone();
        async move {
            for id in daftar {
                handler(id).await?;
            }
            Ok(())
        }
    }
}

/// AC-12: 2.000 pesan duplikat → 0 panggilan ganda, 0 baris log baru; pesan
/// untuk request `queued` di-ack tanpa panggilan.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn duplikat_2000_tanpa_panggilan_ganda() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;

    let handler = Arc::new(l.handler(l.store.clone()));
    konsumen::jalankan(&Daftar(vec![id; 2000]), "uji", Arc::clone(&handler))
        .await
        .expect("consumer");
    assert_eq!(l.panggilan().await.len(), 1);
    assert_eq!(log_request(&l.su, id).await.len(), 1);
    assert_eq!(baris_request(&l.su, id).await.status, "done");

    // Request yang masih `queued`: CAS nol baris, ack, tanpa log.
    let antre = f.request(0, StdDuration::from_secs(3600)).await;
    let mut tx = l.su.begin().await.expect("tx");
    sqlx::query("UPDATE request SET status = 'queued' WHERE request_id = $1")
        .bind(antre)
        .execute(&mut *tx)
        .await
        .expect("dispatched -> queued");
    sqlx::query(
        "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor)
         SELECT $1, max(seq) + 1, 'dispatched', 'queued', 'controller'
           FROM request_status_history WHERE request_id = $1",
    )
    .bind(antre)
    .execute(&mut *tx)
    .await
    .expect("history queued");
    tx.commit().await.expect("commit");
    let h = handler.proses(antre).await.expect("proses");
    assert_eq!(h, Hasil::BukanDispatched);
    assert_eq!(log_request(&l.su, antre).await.len(), 0);
    assert_eq!(l.panggilan().await.len(), 1);
}

/// AC-13 (U-49, U-51): gerbang dispatch untuk keenam entitas, urutan alasan
/// tetap, dan request menunggu retry → `failed`/`objek_nonaktif`.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn gerbang_dispatch_enam_entitas() {
    let l = lingkungan().await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let kasus = [
        ("client", "client_nonaktif"),
        ("kredensial", "kredensial_nonaktif"),
        ("endpoint", "endpoint_nonaktif"),
        ("downstream_pool", "pool_nonaktif"),
        ("upstream_pool", "pool_nonaktif"),
        ("provider", "provider_nonaktif"),
    ];
    for (jenis, alasan) in kasus {
        let f = Fixture::baru(&l, 5).await;
        let id = f.request(0, StdDuration::from_secs(3600)).await;
        pesan_slot(&l.store, &f, id, 1).await;
        f.nonaktifkan(jenis).await;

        let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
        assert_eq!(
            h,
            Hasil::Gerbang {
                status: "cancelled",
                alasan: alasan.to_owned()
            },
            "{jenis}"
        );
        let r = baris_request(&l.su, id).await;
        assert_eq!(r.status, "cancelled", "{jenis}");
        assert_eq!(r.cancel_reason.as_deref(), Some(alasan), "{jenis}");
        assert_eq!(r.cancelled_by.as_deref(), Some("sistem"));
        assert_eq!(r.attempt_count, 0);
        assert!(r.purged, "P-02 di transaksi yang sama ({jenis})");
        assert_eq!(log_request(&l.su, id).await.len(), 0, "{jenis}");
        let objek: Option<Uuid> = sqlx::query_scalar(
            "SELECT objek_pemicu_id FROM request_status_history
              WHERE request_id = $1 AND status_ke = 'cancelled'",
        )
        .bind(id)
        .fetch_one(&l.su)
        .await
        .expect("history gerbang");
        assert!(objek.is_some(), "{jenis}");
        assert!(
            !slot_ada(&l.redis, &f, id, 1).await,
            "slot dilepas ({jenis})"
        );
    }

    // U-51: client dan provider nonaktif → alasan client lebih dulu.
    let f = Fixture::baru(&l, 5).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    f.nonaktifkan("provider").await;
    f.nonaktifkan("client").await;
    l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(
        baris_request(&l.su, id).await.cancel_reason.as_deref(),
        Some("client_nonaktif")
    );

    // U-49 (b): menunggu retry → failed/objek_nonaktif, log tidak bertambah.
    let f = Fixture::baru(&l, 5).await;
    let id = f.request(1, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 2).await;
    f.nonaktifkan("endpoint").await;
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(
        h,
        Hasil::Gerbang {
            status: "failed",
            alasan: "objek_nonaktif".to_owned()
        }
    );
    let r = baris_request(&l.su, id).await;
    assert_eq!(r.failure_reason.as_deref(), Some("objek_nonaktif"));
    let log = log_request(&l.su, id).await;
    assert_eq!(log.len(), 1);
    assert_eq!(r.final_kode, Some(log[0].kode));

    assert_eq!(
        l.panggilan().await.len(),
        0,
        "gerbang tidak pernah memanggil provider"
    );
}

/// AC-17 (K-25): kelas yang di-retry kembali `queued` dengan `not_before` batas
/// atas; percobaan ulang memakai slot dan `kode_transaksi` baru.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn retry_lalu_percobaan_baru_dengan_kode_baru() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(503, json!({"error": "sibuk"}), 1, Some(1)).await;
    l.pasang(200, respons_sukses(), 2, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;

    let sebelum = Utc::now();
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    let sesudah = Utc::now();
    let Hasil::Retry(not_before) = h else {
        panic!("harus retry: {h:?}");
    };
    // n = 1 → batas atas min(300, 5 × 2^0) = 5 s.
    assert!(not_before >= sebelum + Duration::seconds(5));
    assert!(not_before <= sesudah + Duration::seconds(5));
    let r = baris_request(&l.su, id).await;
    assert_eq!(r.status, "queued");
    let selisih = r.not_before.expect("not_before") - not_before;
    assert!(
        selisih.num_milliseconds().abs() < 1,
        "presisi mikrodetik PostgreSQL"
    );
    assert_eq!(r.attempt_count, 1);
    assert_eq!(r.final_kode, None);
    assert_eq!(r.webhook_status, None);
    let log = log_request(&l.su, id).await;
    assert_eq!(log[0].status_akses.as_deref(), Some("gagal_provider"));
    assert_eq!(log[0].error_class.as_deref(), Some("provider_sementara"));
    assert_eq!(log[0].http, Some(503));
    assert!(!slot_ada(&l.redis, &f, id, 1).await);

    f.dispatch(id).await;
    pesan_slot(&l.store, &f, id, 2).await;
    let h = l
        .handler(l.store.clone())
        .proses(id)
        .await
        .expect("proses ulang");
    assert_eq!(h, Hasil::Done);
    let log = log_request(&l.su, id).await;
    assert_eq!(log.len(), 2);
    assert_ne!(log[0].kode, log[1].kode);
    assert_eq!(baris_request(&l.su, id).await.final_kode, Some(log[1].kode));
    assert_eq!(l.panggilan().await.len(), 2);
}

/// Nilai counter `pr:antre:{pool}` (kunci absen = 0).
async fn antre(l: &Lingkungan, f: &Fixture) -> i64 {
    let mut c = l.redis.clone();
    let nilai: Option<i64> = redis::cmd("GET")
        .arg(kunci_antre(&f.pool_redis()))
        .query_async(&mut c)
        .await
        .expect("GET antre");
    nilai.unwrap_or(0)
}

/// AC-25 (ARC-230): satu request di antrean. Klaim slot worker mengurangi
/// `antre`; retry mengembalikan request ke `queued`, jadi `antre` naik lagi.
/// Tanpa koreksi itu `antre` kurang satu per retry. Sesudah percobaan kedua
/// selesai (`done`) request keluar dari antrean dan `antre` kembali 0.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn antre_konsisten_setelah_satu_siklus_retry() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(503, json!({"error": "sibuk"}), 1, Some(1)).await;
    l.pasang(200, respons_sukses(), 2, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    // Intake sudah menaikkan `antre` untuk request ini.
    assert_eq!(l.store.ubah_antre(&f.pool_redis(), 1).await.unwrap(), 1);
    pesan_slot(&l.store, &f, id, 1).await;

    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert!(matches!(h, Hasil::Retry(_)), "{h:?}");
    assert_eq!(baris_request(&l.su, id).await.status, "queued");
    assert_eq!(antre(&l, &f).await, 1, "request queued masih terhitung");

    f.dispatch(id).await;
    pesan_slot(&l.store, &f, id, 2).await;
    let h = l
        .handler(l.store.clone())
        .proses(id)
        .await
        .expect("proses ulang");
    assert_eq!(h, Hasil::Done);
    assert_eq!(antre(&l, &f).await, 0, "request selesai keluar dari antre");
}

/// ARC-230: `response_hash` = SHA-256 byte body mentah dari provider, juga
/// untuk respons non-2xx; `provider_response_code` tetap NULL karena dokumen
/// provider F0 tidak menunjuk field kode.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn response_hash_sha256_body_mentah() {
    // sha256 dihitung di luar kode: python3 hashlib.sha256(BODY).hexdigest().
    const BODY: &str =
        r#"{"content":[{"NAMA_LGKP":"Sesuai (90)","TMPT_LHR":"Tidak Sesuai","NIK":"Sesuai"}]}"#;
    const HASH: &str = "76557b34fda4f404c144d2c341d96abbfe1d02ac102eb508dd5ea7337e686050";
    const BODY_503: &str = r#"{"error":"sibuk"}"#;
    const HASH_503: &str = "0667434f758b740f38582fd28cbd8f15c75eb0c2691113d125b4c0a558772805";
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    for (kode, body, prioritas, kali) in [(503, BODY_503, 1, Some(1)), (200, BODY, 2, None)] {
        let mut m = Mock::given(method("POST"))
            .and(path("/kesesuaian"))
            .respond_with(ResponseTemplate::new(kode).set_body_raw(body, "application/json"))
            .with_priority(prioritas);
        if let Some(n) = kali {
            m = m.up_to_n_times(n);
        }
        m.mount(&l.mock).await;
    }
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert!(matches!(h, Hasil::Retry(_)), "{h:?}");
    f.dispatch(id).await;
    pesan_slot(&l.store, &f, id, 2).await;
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(h, Hasil::Done);

    let log = log_request(&l.su, id).await;
    assert_eq!(log[0].response_hash.as_deref(), Some(HASH_503));
    assert_eq!(log[1].response_hash.as_deref(), Some(HASH));
    assert!(log.iter().all(|b| b.provider_response_code.is_none()));
}

/// AC-17: timeout upstream → `gagal_jaringan`/`timeout`, tanpa `responded_at`,
/// lalu retry.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn timeout_upstream_gagal_jaringan_lalu_retry() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 1).await;
    Mock::given(method("POST"))
        .and(path("/kesesuaian"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(respons_sukses())
                .set_delay(StdDuration::from_secs(3)),
        )
        .mount(&l.mock)
        .await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;

    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert!(matches!(h, Hasil::Retry(_)), "{h:?}");
    let log = log_request(&l.su, id).await;
    assert_eq!(log[0].status_akses.as_deref(), Some("gagal_jaringan"));
    assert_eq!(log[0].error_class.as_deref(), Some("timeout"));
    assert!(!log[0].responded);
    assert_eq!(log[0].response_payload, None);
    assert_eq!(log[0].response_hash, None, "tanpa respons, tanpa hash");
}

/// AC-18 (U-26): batas percobaan pool tercapai, atau `not_before` ≥ TTL →
/// langsung `failed`/`retry_habis`.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn retry_habis_batas_percobaan_dan_ttl() {
    let l = lingkungan().await;
    l.pasang(503, json!({}), 1, None).await;

    // Batas 3: dua percobaan sebelumnya + percobaan ini.
    let f = Fixture::baru(&l, 5).await;
    let id = f.request(2, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 3).await;
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(h, Hasil::Gagal("retry_habis"));
    let r = baris_request(&l.su, id).await;
    assert_eq!(r.status, "failed");
    assert_eq!(r.attempt_count, 3);
    assert_eq!(r.failure_reason.as_deref(), Some("retry_habis"));
    assert_eq!(r.webhook_status.as_deref(), Some("tidak_dikirim"));
    let log = log_request(&l.su, id).await;
    assert_eq!(log.len(), 3);
    assert_eq!(r.final_kode, Some(log[2].kode));

    // TTL tinggal 2 s, backoff 5 s → not_before melewati TTL.
    let f = Fixture::baru(&l, 5).await;
    let id = f.request(0, StdDuration::from_secs(2)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(h, Hasil::Gagal("retry_habis"));
    assert_eq!(baris_request(&l.su, id).await.not_before, None);
}

/// AC-16: kelas yang tidak di-retry → `failed`/`provider_error_permanen`;
/// `webhook_status` `menunggu` bila `client_webhook.aktif`.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn kelas_tidak_diretry_failed_permanen() {
    let l = lingkungan().await;
    l.pasang(401, json!({"error": "auth"}), 1, Some(1)).await;
    l.pasang(400, json!({"error": "bad_request"}), 1, None)
        .await;

    let f = Fixture::baru(&l, 5).await;
    f.webhook_aktif().await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(h, Hasil::Gagal("provider_error_permanen"));
    let r = baris_request(&l.su, id).await;
    assert_eq!(r.webhook_status.as_deref(), Some("menunggu"));
    assert_eq!(
        r.output,
        Some(json!({
            "http_status": 401,
            "content_type": "application/json",
            "body": {"error": "auth"}
        }))
    );
    let log = log_request(&l.su, id).await;
    assert_eq!(log[0].error_class.as_deref(), Some("auth_ditolak"));

    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let h = l.handler(l.store.clone()).proses(id).await.expect("proses");
    assert_eq!(h, Hasil::Gagal("provider_error_permanen"));
    let log = log_request(&l.su, id).await;
    assert_eq!(log[0].error_class.as_deref(), Some("lainnya"));
    assert_eq!(
        baris_request(&l.su, id).await.output,
        Some(json!({
            "http_status": 400,
            "content_type": "application/json",
            "body": {"error": "bad_request"}
        }))
    );
}

/// `KuotaStore` sungguhan dengan `attempts_tambah` yang melambat melewati
/// 250 ms; seluruh skrip lain tetap ke Redis (AC-15).
struct Lambat<K>(K);

impl<K: KuotaStore> KuotaStore for Lambat<K> {
    async fn intake(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        self.0.intake(ctx, sync, client_id).await
    }

    async fn intake_rute(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        self.0.intake_rute(ctx, sync, client_id).await
    }

    async fn intake_alokasi(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
        alokasi: &IntakeAlokasi,
    ) -> Result<HasilIntake, GalatStore> {
        self.0.intake_alokasi(ctx, sync, client_id, alokasi).await
    }

    async fn ambil_token(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> Result<HasilToken, GalatStore> {
        self.0.ambil_token(ctx, permintaan).await
    }

    async fn ambil_token_rute(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> Result<HasilTokenRute, GalatStore> {
        self.0.ambil_token_rute(ctx, permintaan).await
    }

    async fn ambil_token_alokasi(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
        urutan: &[SumberDana],
        downstream_pool_id: i64,
    ) -> Result<HasilToken, GalatStore> {
        self.0
            .ambil_token_alokasi(ctx, permintaan, urutan, downstream_pool_id)
            .await
    }

    async fn ubah_antre(&self, pool_id: &str, delta: i64) -> Result<i64, GalatStore> {
        self.0.ubah_antre(pool_id, delta).await
    }

    async fn klaim_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        ttl_slot_mikro: i64,
        dari_antre: bool,
    ) -> Result<HasilKlaim, GalatStore> {
        self.0
            .klaim_slot(
                pool_id,
                request_id,
                nomor_percobaan,
                ttl_slot_mikro,
                dari_antre,
            )
            .await
    }

    async fn tambah_attempts(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        tokio::time::sleep(StdDuration::from_millis(600)).await;
        self.0
            .tambah_attempts(ctx, request_id, nomor_percobaan)
            .await
    }

    async fn tambah_attempts_alokasi(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        self.0
            .tambah_attempts_alokasi(ctx, request_id, nomor_percobaan)
            .await
    }

    async fn lepas_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        asal: AsalLepas,
    ) -> Result<bool, GalatStore> {
        self.0
            .lepas_slot(pool_id, request_id, nomor_percobaan, asal)
            .await
    }

    async fn baca(&self, ctx: &KonteksKuota) -> Result<Bacaan, GalatStore> {
        self.0.baca(ctx).await
    }

    async fn ambil_token_penolakan(
        &self,
        client_id: &str,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> Result<HasilPenolakan, GalatStore> {
        self.0
            .ambil_token_penolakan(client_id, isi_ulang_mikro, burst)
            .await
    }

    async fn catat_sehat(
        &self,
        pool_id: &str,
        member: &str,
        hasil: &HasilSehat,
        konf: &KonfigurasiSehat,
        jitter_permil: u32,
    ) -> Result<Option<TransisiSehat>, GalatStore> {
        self.0
            .catat_sehat(pool_id, member, hasil, konf, jitter_permil)
            .await
    }

    async fn baca_sehat(&self, pool_id: &str) -> Result<StatusSehat, GalatStore> {
        self.0.baca_sehat(pool_id).await
    }

    async fn hapus_sehat(&self, pool_id: &str) -> Result<(), GalatStore> {
        self.0.hapus_sehat(pool_id).await
    }
}

/// AC-15: INCR `attempts` melewati 250 ms setelah log commit → upstream tidak
/// dipanggil, pesan di-ack, baris log dibiarkan untuk reconciler.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn redis_lambat_setelah_log_tanpa_panggilan() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;

    let h = l
        .handler(Lambat(l.store.clone()))
        .proses(id)
        .await
        .expect("ack, bukan error");
    assert_eq!(h, Hasil::TanpaPanggilan);
    assert_eq!(l.panggilan().await.len(), 0);
    let r = baris_request(&l.su, id).await;
    assert_eq!(r.status, "in_flight");
    assert_eq!(r.attempt_count, 1);
    let log = log_request(&l.su, id).await;
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].status_akses, None, "log dibiarkan untuk reconciler");
}

/// AC-12 (S4): pesan duplikat yang diproses bersamaan. Penengahnya CAS
/// PostgreSQL: tepat satu `Done`, sisanya ack tanpa panggilan dan tanpa log.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn duplikat_bersamaan_tepat_satu_panggilan() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;

    let handler = Arc::new(l.handler(l.store.clone()));
    let mut kerja = tokio::task::JoinSet::new();
    for _ in 0..50 {
        let h = Arc::clone(&handler);
        kerja.spawn(async move { h.proses(id).await });
    }
    let mut done = 0;
    while let Some(hasil) = kerja.join_next().await {
        let hasil = hasil.expect("task").expect("ack, bukan error");
        match hasil {
            Hasil::Done => done += 1,
            Hasil::BukanDispatched | Hasil::KalahCas | Hasil::SlotTidakTersedia => {}
            lain => panic!("hasil tak terduga: {lain:?}"),
        }
    }
    assert_eq!(done, 1);
    assert_eq!(l.panggilan().await.len(), 1);
    assert_eq!(log_request(&l.su, id).await.len(), 1);
}

/// Penulis log bersama untuk uji tangkap `tracing`.
#[derive(Clone, Default)]
struct Tangkap(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Tangkap {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("kunci buffer").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Tangkap {
    fn teks(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().expect("kunci buffer")).into_owned()
    }
}

/// AC-16 (R1 AC-4, AC-23): secret provider dan NIK tidak muncul di log
/// aplikasi pada jalur sukses, kelas yang tidak di-retry, dan secret hilang.
/// Secret hilang juga ditolak sebelum efek samping: slot dan status utuh.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn log_aplikasi_tanpa_secret_dan_nik() {
    let buffer = Tangkap::default();
    let penulis = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        // Log aplikasi worker; log pustaka (sqlx, hyper, wiremock) di luar cakupan uji ini.
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "poolrouter_worker=debug",
        ))
        .with_ansi(false)
        .with_writer(move || penulis.clone())
        .finish();
    let _jaga = tracing::subscriber::set_default(subscriber);

    let l = lingkungan().await;
    l.pasang(401, json!({"error": SECRET}), 1, Some(1)).await;
    l.pasang(200, respons_sukses(), 2, None).await;
    let f = Fixture::baru(&l, 5).await;
    let handler = l.handler(l.store.clone());

    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    assert_eq!(
        handler.proses(id).await.expect("proses"),
        Hasil::Gagal("provider_error_permanen")
    );
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    assert_eq!(handler.proses(id).await.expect("proses"), Hasil::Done);

    // Secret dihapus: pesan ditolak sebelum klaim slot dan sebelum CAS.
    sqlx::query(
        "DELETE FROM provider_secret WHERE nama_secret IN
           (SELECT substring(dokumen->>'body_template' FROM 'secret\\.([A-Za-z0-9_]+)')
              FROM provider_config_versi WHERE provider_id = $1)",
    )
    .bind(f.provider_id)
    .execute(&l.su)
    .await
    .expect("hapus secret");
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let galat = handler.proses(id).await.expect_err("secret hilang ditolak");
    assert!(!galat.to_string().contains(SECRET));
    assert_eq!(baris_request(&l.su, id).await.status, "dispatched");
    assert!(slot_ada(&l.redis, &f, id, 1).await);
    assert_eq!(log_request(&l.su, id).await.len(), 0);

    let log = buffer.teks();
    assert!(log.contains("worker:"), "log worker tertangkap");
    assert!(!log.contains(SECRET), "secret muncul di log aplikasi");
    assert!(!log.contains(NIK), "NIK muncul di log aplikasi");
}

// ------------------------------------------------------------------ ADR-0014 D2: secret per akun

const OVERRIDE_A: &str = "kunci-akun-a-sintetis";
const OVERRIDE_B: &str = "kunci-akun-b-sintetis";

/// Template memuat kunci provider di query URL, seperti Google Maps `key=` dan
/// Mapbox `access_token=`. `ke_alamat` mengganti host (mis. port yang menolak koneksi).
fn kunci_di_query_url(dokumen: &mut Value, ke_alamat: Option<&str>) {
    let template = dokumen["body_template"].as_str().expect("body_template");
    let nama = template
        .split("secret.")
        .nth(1)
        .and_then(|t| t.split("}}").next())
        .expect("nama secret di template")
        .to_owned();
    let dasar = ke_alamat
        .map(str::to_owned)
        .unwrap_or_else(|| dokumen["base_url"].as_str().expect("base_url").to_owned());
    dokumen["base_url"] = json!(format!("{dasar}?key={{{{secret.{nama}}}}}"));
}

fn query_kabel(r: &wiremock::Request) -> String {
    r.url.query().unwrap_or_default().to_owned()
}

/// Akun dengan override memakai nilai override di query URL kabel; akun lain di provider
/// yang sama, tanpa override, memakai nilai global. Penanda `{{secret.X}}` tetap yang tampil
/// di log, dan provider yang menggemakan nilai override disamarkan lewat peta gabungan.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn secret_akun_override_dipakai_di_url_dan_akun_tanpa_override_memakai_global() {
    let l = lingkungan().await;
    let f = Fixture::baru_dengan(&l, 5, |d| kunci_di_query_url(d, None)).await;
    let b = f.akun_lain().await;
    f.pasang_override(f.upstream_pool_id, OVERRIDE_A).await;
    // Akun A: provider menggemakan nilai override-nya.
    let mut gema = respons_sukses();
    gema["content"][0]["UID"] = json!(OVERRIDE_A);
    l.pasang(200, gema, 1, Some(1)).await;
    l.pasang(200, respons_sukses(), 2, None).await;
    let handler = l.handler(l.store.clone());

    let id_a = f
        .request_pada(f.upstream_pool_id, 0, StdDuration::from_secs(3600))
        .await;
    pesan_slot_pada(&l.store, f.pool_redis(), id_a, 1).await;
    assert_eq!(handler.proses(id_a).await.expect("proses A"), Hasil::Done);
    let id_b = f.request_pada(b, 0, StdDuration::from_secs(3600)).await;
    pesan_slot_pada(&l.store, b.to_string(), id_b, 1).await;
    assert_eq!(handler.proses(id_b).await.expect("proses B"), Hasil::Done);

    let panggilan = l.panggilan().await;
    assert_eq!(panggilan.len(), 2);
    assert_eq!(query_kabel(&panggilan[0]), format!("key={OVERRIDE_A}"));
    assert_eq!(query_kabel(&panggilan[1]), format!("key={SECRET}"));
    let body_a = String::from_utf8(panggilan[0].body.clone()).unwrap();
    assert!(
        body_a.contains(OVERRIDE_A),
        "badan juga memakai nilai override"
    );

    let penanda = format!("{{{{secret.{}}}}}", f.nama_secret);
    let log_a = log_request(&l.su, id_a).await;
    let rq = log_a[0].request_payload.clone().expect("full_payload");
    let rs = log_a[0].response_payload.clone().expect("full_payload");
    assert!(rq.contains(&format!("?key={penanda}")), "url log: {rq}");
    for payload in [&rq, &rs] {
        assert!(
            !payload.contains(OVERRIDE_A) && !payload.contains(SECRET),
            "nilai bocor ke log: {payload}"
        );
    }
    assert!(rs.contains(&penanda), "gema override disamarkan: {rs}");
}

/// Ciphertext override yang disalin ke baris akun lain tidak terbuka (AAD terikat ke akun):
/// pesan ditolak sebagai galat konfigurasi sebelum efek samping, tanpa baris log, tanpa
/// INCR `attempts`, tanpa panggilan, dan tanpa jatuh ke nilai global.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn secret_akun_ciphertext_tertukar_ditolak_tanpa_efek() {
    let l = lingkungan().await;
    let f = Fixture::baru_dengan(&l, 5, |d| kunci_di_query_url(d, None)).await;
    let b = f.akun_lain().await;
    f.pasang_override(f.upstream_pool_id, OVERRIDE_A).await;
    f.pasang_override(b, OVERRIDE_B).await;
    sqlx::query(
        "UPDATE upstream_pool_secret t
            SET secret_ciphertext = a.secret_ciphertext, secret_dek_terbungkus = a.secret_dek_terbungkus,
                secret_nonce = a.secret_nonce
           FROM upstream_pool_secret a
          WHERE t.upstream_pool_id = $1 AND a.upstream_pool_id = $2",
    )
    .bind(b)
    .bind(f.upstream_pool_id)
    .execute(&l.su)
    .await
    .expect("tukar ciphertext");
    l.pasang(200, respons_sukses(), 1, None).await;
    let handler = l.handler(l.store.clone());

    let id = f.request_pada(b, 0, StdDuration::from_secs(3600)).await;
    pesan_slot_pada(&l.store, b.to_string(), id, 1).await;
    let galat = handler
        .proses(id)
        .await
        .expect_err("amplop tertukar ditolak");
    let pesan = galat.to_string();
    assert!(
        pesan.contains(&f.nama_secret) && pesan.contains(&b.to_string()),
        "{pesan}"
    );
    for nilai in [OVERRIDE_A, OVERRIDE_B, SECRET] {
        assert!(!pesan.contains(nilai), "nilai di pesan galat: {pesan}");
    }
    let r = baris_request(&l.su, id).await;
    assert_eq!((r.status.as_str(), r.attempt_count), ("dispatched", 0));
    assert_eq!(log_request(&l.su, id).await.len(), 0);
    assert!(
        l.panggilan().await.is_empty(),
        "tidak ada panggilan, juga bukan dengan nilai global"
    );
    let mut c = l.redis.clone();
    let attempts: Vec<String> = redis::cmd("KEYS")
        .arg(format!("pr:attempts:{{{b}}}:*"))
        .query_async(&mut c)
        .await
        .unwrap();
    assert!(attempts.is_empty(), "tidak ada INCR attempts: {attempts:?}");
}

/// Secret di userinfo URL (`http://{{secret.X}}@host/`) yang nilainya memuat `@host-lain/` menggeser
/// host hasil render. URL hasil render di luar allowlist base URL ditolak sebagai galat konfigurasi
/// sebelum CAS dan slot (sama dengan jalur sync): tanpa baris log, tanpa panggilan ke host lain
/// maupun ke provider, dan nilai secret tidak ada di pesan galat. Nilai biasa tetap sampai ke provider.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn url_hasil_render_di_luar_allowlist_ditolak_tanpa_panggilan() {
    let l = lingkungan().await;
    let asing = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(respons_sukses()))
        .mount(&asing)
        .await;
    let alamat = l.mock.uri().trim_start_matches("http://").to_owned();
    let f = Fixture::baru_dengan(&l, 5, |d| {
        let nama = d["body_template"]
            .as_str()
            .and_then(|t| t.split("secret.").nth(1))
            .and_then(|t| t.split("}}").next())
            .expect("nama secret di template")
            .to_owned();
        d["base_url"] = json!(format!("http://{{{{secret.{nama}}}}}@{alamat}/kesesuaian"));
    })
    .await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let handler = l.handler(l.store.clone());

    // Nilai jahat: host sama, port mock asing. Allowlist membandingkan host:port.
    let jahat = format!("a@127.0.0.1:{}/", asing.address().port());
    f.pasang_override(f.upstream_pool_id, &jahat).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let galat = handler.proses(id).await.expect_err("URL di luar allowlist");
    let pesan = galat.to_string();
    assert!(
        !pesan.contains(&jahat) && !pesan.contains("127.0.0.1"),
        "nilai atau URL di pesan galat: {pesan}"
    );
    let r = baris_request(&l.su, id).await;
    assert_eq!((r.status.as_str(), r.attempt_count), ("dispatched", 0));
    assert!(log_request(&l.su, id).await.is_empty());
    assert!(slot_ada(&l.redis, &f, id, 1).await, "slot tidak disentuh");
    assert!(asing.received_requests().await.unwrap().is_empty());
    assert!(l.panggilan().await.is_empty());

    // Nilai biasa di template yang sama: lolos allowlist dan sampai ke provider.
    sqlx::query("DELETE FROM upstream_pool_secret WHERE upstream_pool_id = $1")
        .bind(f.upstream_pool_id)
        .execute(&l.su)
        .await
        .expect("hapus override");
    f.pasang_override(f.upstream_pool_id, "kunci-biasa").await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    assert_eq!(handler.proses(id).await.expect("proses"), Hasil::Done);
    assert_eq!(l.panggilan().await.len(), 1);
    assert!(asing.received_requests().await.unwrap().is_empty());
}

/// Seluruh alur (sukses dengan override, koneksi ditolak, amplop tertukar) tidak menuliskan
/// nilai override atau URL hasil render (yang memuat `?key=`) ke log aplikasi. Penyaring
/// memasukkan crate pustaka yang menyentuh URL (reqwest, hyper, sqlx).
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn secret_akun_log_tracing_tanpa_nilai_dan_url_termasuk_koneksi_ditolak() {
    // reqwest mencatat lewat crate `log`; produksi menjembataninya (`tracing_subscriber::fmt().init()`).
    let _ = tracing_log::LogTracer::init();
    let buffer = Tangkap::default();
    let penulis = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "poolrouter_worker=trace,poolrouter_core=trace,poolrouter_adapter_provider=trace,\
             reqwest=trace,hyper_util=trace,hyper=trace,sqlx=trace",
        ))
        .with_ansi(false)
        .with_writer(move || penulis.clone())
        .finish();
    let _jaga = tracing::subscriber::set_default(subscriber);

    let l = lingkungan().await;
    l.pasang(200, respons_sukses(), 1, None).await;
    // Akun yang berhasil.
    let f = Fixture::baru_dengan(&l, 5, |d| kunci_di_query_url(d, None)).await;
    f.pasang_override(f.upstream_pool_id, OVERRIDE_A).await;
    let handler = l.handler(l.store.clone());
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    assert_eq!(handler.proses(id).await.expect("proses"), Hasil::Done);
    // Akun yang upstream-nya menolak koneksi (port 1).
    let tertolak = Fixture::baru_dengan(&l, 5, |d| {
        kunci_di_query_url(d, Some("http://127.0.0.1:1/kesesuaian"))
    })
    .await;
    tertolak
        .pasang_override(tertolak.upstream_pool_id, OVERRIDE_B)
        .await;
    let id = tertolak.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &tertolak, id, 1).await;
    let hasil = handler.proses(id).await.expect("proses koneksi ditolak");
    assert!(matches!(hasil, Hasil::Retry(_)), "{hasil:?}");
    assert_eq!(
        log_request(&l.su, id).await[0].error_class.as_deref(),
        Some("koneksi")
    );
    // Amplop tertukar.
    let b = f.akun_lain().await;
    f.pasang_override(b, OVERRIDE_B).await;
    sqlx::query(
        "UPDATE upstream_pool_secret t SET secret_ciphertext = a.secret_ciphertext,
                secret_dek_terbungkus = a.secret_dek_terbungkus, secret_nonce = a.secret_nonce
           FROM upstream_pool_secret a WHERE t.upstream_pool_id = $1 AND a.upstream_pool_id = $2",
    )
    .bind(b)
    .bind(f.upstream_pool_id)
    .execute(&l.su)
    .await
    .expect("tukar ciphertext");
    let id = f.request_pada(b, 0, StdDuration::from_secs(3600)).await;
    pesan_slot_pada(&l.store, b.to_string(), id, 1).await;
    handler
        .proses(id)
        .await
        .expect_err("amplop tertukar ditolak");

    let log = buffer.teks();
    assert!(log.contains("worker:"), "log worker tertangkap");
    for nilai in [OVERRIDE_A, OVERRIDE_B, SECRET] {
        assert!(
            !log.contains(nilai),
            "nilai secret di log aplikasi: {nilai}"
        );
    }
    assert!(
        !log.contains("kesesuaian?key"),
        "URL hasil render di log aplikasi"
    );
}

// ------------------------------------------------------------------ ADR-0014 D3: kesehatan akun dari panggilan yang kembali

impl Lingkungan {
    /// Provider yang menjawab `kode` dengan header `Retry-After`, `kali` kali (prioritas 1).
    async fn pasang_retry_after(&self, kode: u16, retry_after: &str, kali: u64) {
        Mock::given(method("POST"))
            .and(path("/kesesuaian"))
            .respond_with(
                ResponseTemplate::new(kode)
                    .insert_header("Retry-After", retry_after)
                    .set_body_json(json!({"error": "ditolak"})),
            )
            .up_to_n_times(kali)
            .with_priority(1)
            .mount(&self.mock)
            .await;
    }

    async fn sehat(&self, pool: &str) -> StatusSehat {
        self.store.baca_sehat(pool).await.expect("baca_sehat")
    }

    /// Satu request async baru pada akun fixture, diproses sampai selesai.
    async fn proses_baru<K: KuotaStore>(
        &self,
        f: &Fixture,
        handler: &Handler<PemanggilReqwest, K>,
    ) -> Hasil {
        let id = f.request(0, StdDuration::from_secs(3600)).await;
        pesan_slot(&self.store, f, id, 1).await;
        handler.proses(id).await.expect("proses")
    }

    async fn kunci_sehat_ada(&self, pool: &str) -> bool {
        let mut c = self.redis.clone();
        let n: i64 = redis::cmd("EXISTS")
            .arg(format!("pr:sehat:{{{pool}}}"))
            .query_async(&mut c)
            .await
            .expect("EXISTS");
        n == 1
    }
}

/// 429 dengan `Retry-After: 5` mengistirahatkan akun selama 5 detik (bukan 30 detik bawaan): header dari provider sampai ke
/// `sehat_catat.lua` lewat `Akhir.retry_after`.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sehat_429_dengan_retry_after_mengistirahatkan_akun_selama_header() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang_retry_after(429, "5", 1).await;
    let handler = l.handler(l.store.clone());

    let sebelum = Utc::now();
    let h = l.proses_baru(&f, &handler).await;
    assert!(matches!(h, Hasil::Retry(_)), "{h:?}");

    let st = l.sehat(&f.pool_redis()).await;
    assert_eq!(st.keadaan, KeadaanAkun::Istirahat);
    assert_eq!(st.alasan, Some("rate_limit"));
    let lama = (st.sampai.expect("sampai") - sebelum).num_seconds();
    assert!(
        (3..=8).contains(&lama),
        "istirahat {lama} s, bukan sekitar 5 s"
    );
}

/// 401 membuka breaker akun seketika; request itu sendiri tetap final seperti di HEAD (tanpa rute lain).
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sehat_401_membuka_akun_dan_request_tetap_final() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(401, json!({"error": "auth"}), 1, Some(1)).await;
    let handler = l.handler(l.store.clone());

    let h = l.proses_baru(&f, &handler).await;
    assert_eq!(h, Hasil::Gagal("provider_error_permanen"));
    let st = l.sehat(&f.pool_redis()).await;
    assert_eq!(st.keadaan, KeadaanAkun::Terbuka);
    assert_eq!(st.alasan, Some("auth"));
}

/// Empat 503 beruntun: breaker masih tertutup dengan hitungan 4; yang kelima membukanya (ambang bawaan 5 dari
/// `konfigurasi_platform`). Satu keberhasilan lalu mengembalikan hitungan ke nol di akun lain.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sehat_lima_503_membuka_akun_dan_keberhasilan_mengembalikan_hitungan() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(503, json!({"error": "sibuk"}), 1, Some(5)).await;
    let handler = l.handler(l.store.clone());
    for ke in 1..=4u32 {
        l.proses_baru(&f, &handler).await;
        let st = l.sehat(&f.pool_redis()).await;
        assert_eq!(st.keadaan, KeadaanAkun::Tertutup, "503 ke-{ke}");
        assert_eq!(st.gagal_beruntun, ke);
    }
    l.proses_baru(&f, &handler).await;
    let st = l.sehat(&f.pool_redis()).await;
    assert_eq!(st.keadaan, KeadaanAkun::Terbuka);
    assert_eq!(st.alasan, Some("gagal_sementara"));

    // Akun lain: tiga 503, lalu sukses. Hitungan kembali ke nol dan kunci hilang.
    let g = Fixture::baru(&l, 5).await;
    l.pasang(503, json!({"error": "sibuk"}), 3, Some(3)).await;
    l.pasang(200, respons_sukses(), 4, None).await;
    for _ in 0..3 {
        l.proses_baru(&g, &handler).await;
    }
    assert_eq!(l.sehat(&g.pool_redis()).await.gagal_beruntun, 3);
    assert_eq!(l.proses_baru(&g, &handler).await, Hasil::Done);
    let st = l.sehat(&g.pool_redis()).await;
    assert_eq!((st.keadaan, st.gagal_beruntun), (KeadaanAkun::Tertutup, 0));
    assert!(!l.kunci_sehat_ada(&g.pool_redis()).await);
}

/// Percobaan yang tidak pernah memanggil provider (INCR `attempts` terlalu lambat, log dibiarkan untuk reconciler) bukan
/// masukan kesehatan: kunci tidak ada.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sehat_tanpa_panggilan_tidak_mencatat_apa_pun() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    l.pasang(401, json!({"error": "auth"}), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let h = l
        .handler(Lambat(l.store.clone()))
        .proses(id)
        .await
        .expect("ack");
    assert_eq!(h, Hasil::TanpaPanggilan);
    assert!(l.panggilan().await.is_empty());
    assert!(!l.kunci_sehat_ada(&f.pool_redis()).await);
}

/// Hasil terlambat (reconciler menutup log selagi panggilan berjalan) tetap percobaan yang dilihat provider: 401-nya
/// membuka akun, walau penulisan basis datanya dibuang (`HasilTerlambat`).
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sehat_hasil_terlambat_tetap_dicatat() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    Mock::given(method("POST"))
        .and(path("/kesesuaian"))
        .respond_with(
            ResponseTemplate::new(401)
                .set_delay(StdDuration::from_millis(600))
                .set_body_json(json!({"error": "auth"})),
        )
        .mount(&l.mock)
        .await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let handler = Arc::new(l.handler(l.store.clone()));
    let tugas = {
        let h = Arc::clone(&handler);
        tokio::spawn(async move { h.proses(id).await })
    };
    // Tunggu sampai log percobaan terbuka (panggilan dimulai), lalu tutup seperti reconciler.
    let mut tertutup = false;
    for _ in 0..200 {
        let n = sqlx::query(
            "UPDATE transaction_log SET status_akses = 'tidak_diketahui', duration_ms = 0
              WHERE request_id = $1 AND status_akses IS NULL",
        )
        .bind(id)
        .execute(&l.su)
        .await
        .expect("tutup log")
        .rows_affected();
        if n == 1 {
            tertutup = true;
            break;
        }
        tokio::time::sleep(StdDuration::from_millis(10)).await;
    }
    assert!(tertutup, "log percobaan tidak pernah terbuka");
    let h = tugas.await.expect("task").expect("ack");
    assert_eq!(h, Hasil::HasilTerlambat);
    assert_eq!(l.sehat(&f.pool_redis()).await.keadaan, KeadaanAkun::Terbuka);
}

/// R-1: akun satu rute berperilaku sama bila kunci kesehatannya `terbuka`. Status, percobaan, baris log, dan counter
/// `antre` sama, karena jalur worker tidak pernah membaca kesehatan.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sehat_satu_rute_hasil_sama_dengan_dan_tanpa_kunci_terbuka() {
    async fn jalan(
        l: &Lingkungan,
        benihkan: bool,
    ) -> (
        String,
        i32,
        Vec<(Option<String>, Option<String>, Option<i32>)>,
        i64,
    ) {
        let f = Fixture::baru(l, 5).await;
        if benihkan {
            l.store
                .catat_sehat(
                    &f.pool_redis(),
                    "benih:1",
                    &HasilSehat::Auth,
                    &KonfigurasiSehat::bawaan(),
                    1000,
                )
                .await
                .expect("benih");
            assert_eq!(l.sehat(&f.pool_redis()).await.keadaan, KeadaanAkun::Terbuka);
        }
        l.pasang(503, json!({"error": "sibuk"}), 1, Some(1)).await;
        let handler = l.handler(l.store.clone());
        let id = f.request(0, StdDuration::from_secs(3600)).await;
        pesan_slot(&l.store, &f, id, 1).await;
        let h = handler.proses(id).await.expect("proses");
        assert!(matches!(h, Hasil::Retry(_)), "{h:?}");
        let r = baris_request(&l.su, id).await;
        let log = log_request(&l.su, id)
            .await
            .into_iter()
            .map(|b| (b.status_akses, b.error_class, b.http))
            .collect();
        let antre = antre(l, &f).await;
        if benihkan {
            assert_eq!(
                l.sehat(&f.pool_redis()).await.keadaan,
                KeadaanAkun::Terbuka,
                "503 pada akun terbuka tidak mengubah apa pun"
            );
        }
        (r.status, r.attempt_count, log, antre)
    }
    let l = lingkungan().await;
    let tanpa = jalan(&l, false).await;
    let dengan = jalan(&l, true).await;
    assert_eq!(tanpa, dengan);
    assert_eq!(tanpa.0, "queued");
}

/// Penyimpan yang pencatatan kesehatannya selalu gagal; skrip lain tetap ke Redis.
struct SehatRusak<K>(K);

impl<K: KuotaStore> KuotaStore for SehatRusak<K> {
    async fn intake(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        self.0.intake(ctx, sync, client_id).await
    }

    async fn intake_rute(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        self.0.intake_rute(ctx, sync, client_id).await
    }

    async fn intake_alokasi(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
        alokasi: &IntakeAlokasi,
    ) -> Result<HasilIntake, GalatStore> {
        self.0.intake_alokasi(ctx, sync, client_id, alokasi).await
    }

    async fn ambil_token(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> Result<HasilToken, GalatStore> {
        self.0.ambil_token(ctx, permintaan).await
    }

    async fn ambil_token_rute(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> Result<HasilTokenRute, GalatStore> {
        self.0.ambil_token_rute(ctx, permintaan).await
    }

    async fn ambil_token_alokasi(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
        urutan: &[SumberDana],
        downstream_pool_id: i64,
    ) -> Result<HasilToken, GalatStore> {
        self.0
            .ambil_token_alokasi(ctx, permintaan, urutan, downstream_pool_id)
            .await
    }

    async fn ubah_antre(&self, pool_id: &str, delta: i64) -> Result<i64, GalatStore> {
        self.0.ubah_antre(pool_id, delta).await
    }

    async fn klaim_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        ttl_slot_mikro: i64,
        dari_antre: bool,
    ) -> Result<HasilKlaim, GalatStore> {
        self.0
            .klaim_slot(
                pool_id,
                request_id,
                nomor_percobaan,
                ttl_slot_mikro,
                dari_antre,
            )
            .await
    }

    async fn tambah_attempts(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        self.0
            .tambah_attempts(ctx, request_id, nomor_percobaan)
            .await
    }

    async fn tambah_attempts_alokasi(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        self.0
            .tambah_attempts_alokasi(ctx, request_id, nomor_percobaan)
            .await
    }

    async fn lepas_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        asal: AsalLepas,
    ) -> Result<bool, GalatStore> {
        self.0
            .lepas_slot(pool_id, request_id, nomor_percobaan, asal)
            .await
    }

    async fn baca(&self, ctx: &KonteksKuota) -> Result<Bacaan, GalatStore> {
        self.0.baca(ctx).await
    }

    async fn ambil_token_penolakan(
        &self,
        client_id: &str,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> Result<HasilPenolakan, GalatStore> {
        self.0
            .ambil_token_penolakan(client_id, isi_ulang_mikro, burst)
            .await
    }

    async fn catat_sehat(
        &self,
        _pool_id: &str,
        _member: &str,
        _hasil: &HasilSehat,
        _konf: &KonfigurasiSehat,
        _jitter_permil: u32,
    ) -> Result<Option<TransisiSehat>, GalatStore> {
        Err(GalatStore::ArgumenTidakSah("sehat_catat gagal".into()))
    }

    async fn baca_sehat(&self, pool_id: &str) -> Result<StatusSehat, GalatStore> {
        self.0.baca_sehat(pool_id).await
    }

    async fn hapus_sehat(&self, pool_id: &str) -> Result<(), GalatStore> {
        self.0.hapus_sehat(pool_id).await
    }
}

/// Apa yang terjadi di dunia tepat sesudah klaim slot worker berhasil dan sebelum CAS-nya (jendela balapan ADR-0014 D14).
enum Sela {
    /// Dispatcher mengirim ulang request ke akun lain (K-20 sudah mengembalikannya ke `queued`): `upstream_pool_id` berganti.
    KirimUlangKe(Uuid),
    /// Aksi massal K-20 sungguhan (`fn_nonaktifkan_entitas`) pada akun itu oleh admin ini.
    AksiMassal { akun: Uuid, admin: Uuid },
}

/// Penyimpan Redis sungguhan yang menjalankan [`Sela`] sesudah `klaim_slot` yang berhasil.
struct SelaSetelahKlaim<K> {
    dalam: K,
    su: PgPool,
    sela: Sela,
}

impl<K: KuotaStore> KuotaStore for SelaSetelahKlaim<K> {
    async fn intake(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        self.dalam.intake(ctx, sync, client_id).await
    }

    async fn intake_rute(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
    ) -> Result<HasilIntake, GalatStore> {
        self.dalam.intake_rute(ctx, sync, client_id).await
    }

    async fn intake_alokasi(
        &self,
        ctx: &KonteksKuota,
        sync: bool,
        client_id: &str,
        alokasi: &IntakeAlokasi,
    ) -> Result<HasilIntake, GalatStore> {
        self.dalam
            .intake_alokasi(ctx, sync, client_id, alokasi)
            .await
    }

    async fn ambil_token(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> Result<HasilToken, GalatStore> {
        self.dalam.ambil_token(ctx, permintaan).await
    }

    async fn ambil_token_rute(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
    ) -> Result<HasilTokenRute, GalatStore> {
        self.dalam.ambil_token_rute(ctx, permintaan).await
    }

    async fn ambil_token_alokasi(
        &self,
        ctx: &KonteksKuota,
        permintaan: &PermintaanToken,
        urutan: &[SumberDana],
        downstream_pool_id: i64,
    ) -> Result<HasilToken, GalatStore> {
        self.dalam
            .ambil_token_alokasi(ctx, permintaan, urutan, downstream_pool_id)
            .await
    }

    async fn ubah_antre(&self, pool_id: &str, delta: i64) -> Result<i64, GalatStore> {
        self.dalam.ubah_antre(pool_id, delta).await
    }

    async fn klaim_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        ttl_slot_mikro: i64,
        dari_antre: bool,
    ) -> Result<HasilKlaim, GalatStore> {
        let hasil = self
            .dalam
            .klaim_slot(
                pool_id,
                request_id,
                nomor_percobaan,
                ttl_slot_mikro,
                dari_antre,
            )
            .await;
        let id: Uuid = request_id.parse().expect("request_id");
        match &self.sela {
            Sela::KirimUlangKe(b) => {
                sqlx::query("UPDATE request SET upstream_pool_id = $2 WHERE request_id = $1")
                    .bind(id)
                    .bind(b)
                    .execute(&self.su)
                    .await
                    .expect("kirim ulang ke B");
            }
            Sela::AksiMassal { akun, admin } => {
                sqlx::query("SELECT * FROM fn_nonaktifkan_entitas('upstream_pool', $1, $2, 'uji K-20 di tengah klaim')")
                    .bind(akun)
                    .bind(admin)
                    .execute(&self.su)
                    .await
                    .expect("aksi massal K-20");
            }
        }
        hasil
    }

    async fn tambah_attempts(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        self.dalam
            .tambah_attempts(ctx, request_id, nomor_percobaan)
            .await
    }

    async fn tambah_attempts_alokasi(
        &self,
        ctx: &KonteksKuota,
        request_id: &str,
        nomor_percobaan: i64,
    ) -> Result<HasilTambah, GalatStore> {
        self.dalam
            .tambah_attempts_alokasi(ctx, request_id, nomor_percobaan)
            .await
    }

    async fn lepas_slot(
        &self,
        pool_id: &str,
        request_id: &str,
        nomor_percobaan: i64,
        asal: AsalLepas,
    ) -> Result<bool, GalatStore> {
        self.dalam
            .lepas_slot(pool_id, request_id, nomor_percobaan, asal)
            .await
    }

    async fn baca(&self, ctx: &KonteksKuota) -> Result<Bacaan, GalatStore> {
        self.dalam.baca(ctx).await
    }

    async fn ambil_token_penolakan(
        &self,
        client_id: &str,
        isi_ulang_mikro: i64,
        burst: i64,
    ) -> Result<HasilPenolakan, GalatStore> {
        self.dalam
            .ambil_token_penolakan(client_id, isi_ulang_mikro, burst)
            .await
    }

    async fn catat_sehat(
        &self,
        pool_id: &str,
        member: &str,
        hasil: &HasilSehat,
        konf: &KonfigurasiSehat,
        jitter_permil: u32,
    ) -> Result<Option<TransisiSehat>, GalatStore> {
        self.dalam
            .catat_sehat(pool_id, member, hasil, konf, jitter_permil)
            .await
    }

    async fn baca_sehat(&self, pool_id: &str) -> Result<StatusSehat, GalatStore> {
        self.dalam.baca_sehat(pool_id).await
    }

    async fn hapus_sehat(&self, pool_id: &str) -> Result<(), GalatStore> {
        self.dalam.hapus_sehat(pool_id).await
    }
}

/// Log aplikasi tanpa nilai secret dan tanpa URL hasil render (yang memuat `?key=`) pada jalur 429, 401, dan pencatatan
/// kesehatan yang gagal. Pencatatan yang gagal tidak mengubah hasil request.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn sehat_log_tanpa_nilai_dan_url_termasuk_pencatatan_gagal() {
    let _ = tracing_log::LogTracer::init();
    let buffer = Tangkap::default();
    let penulis = buffer.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "poolrouter_worker=trace,poolrouter_core=trace,poolrouter_adapter_provider=trace,\
             reqwest=trace,hyper_util=trace,hyper=trace,sqlx=trace",
        ))
        .with_ansi(false)
        .with_writer(move || penulis.clone())
        .finish();
    let _jaga = tracing::subscriber::set_default(subscriber);

    let l = lingkungan().await;
    let f = Fixture::baru_dengan(&l, 5, |d| kunci_di_query_url(d, None)).await;
    f.pasang_override(f.upstream_pool_id, OVERRIDE_A).await;
    l.pasang_retry_after(429, "5", 1).await;
    l.pasang(401, json!({"error": OVERRIDE_A}), 2, Some(1))
        .await;
    let normal = l.handler(l.store.clone());
    let rusak = l.handler(SehatRusak(l.store.clone()));

    assert!(matches!(l.proses_baru(&f, &normal).await, Hasil::Retry(_)));
    assert_eq!(
        l.sehat(&f.pool_redis()).await.keadaan,
        KeadaanAkun::Istirahat
    );
    // Pencatatan gagal: hasil request sama dengan HEAD (401 tanpa rute lain: gagal permanen), akun tidak berubah.
    assert_eq!(
        l.proses_baru(&f, &rusak).await,
        Hasil::Gagal("provider_error_permanen")
    );

    let log = buffer.teks();
    assert!(log.contains("worker:"), "log worker tertangkap");
    assert!(
        log.contains("pencatatan kesehatan akun gagal"),
        "kegagalan pencatatan dilaporkan: {log}"
    );
    for nilai in [OVERRIDE_A, SECRET] {
        assert!(
            !log.contains(nilai),
            "nilai secret di log aplikasi: {nilai}"
        );
    }
    assert!(
        !log.contains("kesesuaian?key"),
        "URL hasil render di log aplikasi"
    );
}

// ------------------------------------------------------------------ ADR-0014 D8 butir 4: penolakan akun diantre bila ada rute lain

/// 401 pada akun A sementara downstream pool punya rute aktif lain (B): request kembali `queued` (diulang di akun lain),
/// bukan `failed`. Tanpa rute aktif lain, termasuk B yang dimatikan lewat sakelar rute atau K-20, tetap final seperti HEAD.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn penolakan_akun_401_diantre_bila_ada_rute_aktif_lain_dan_final_bila_tidak() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    let b = f.akun_lain().await;
    l.pasang(401, json!({"error": "auth"}), 1, None).await;
    let handler = l.handler(l.store.clone());

    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    let h = handler.proses(id).await.expect("proses");
    assert!(matches!(h, Hasil::Retry(_)), "{h:?}");
    let r = baris_request(&l.su, id).await;
    assert_eq!((r.status.as_str(), r.attempt_count), ("queued", 1));
    assert!(r.not_before.is_some());
    assert_eq!(r.failure_reason, None);
    let log = log_request(&l.su, id).await;
    assert_eq!(log[0].error_class.as_deref(), Some("auth_ditolak"));
    assert_eq!(
        l.sehat(&f.pool_redis()).await.keadaan,
        KeadaanAkun::Terbuka,
        "401 membuka akun A, jadi percobaan berikutnya tidak memilihnya"
    );

    // Sakelar rute B dimatikan: tidak ada rute aktif lain, 401 final.
    sqlx::query("UPDATE downstream_pool_rute SET aktif = false WHERE upstream_pool_id = $1")
        .bind(b)
        .execute(&l.su)
        .await
        .expect("sakelar rute");
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    assert_eq!(
        handler.proses(id).await.expect("proses"),
        Hasil::Gagal("provider_error_permanen")
    );

    // Rute B hidup lagi, tetapi akun B dinonaktifkan: juga final.
    sqlx::query("UPDATE downstream_pool_rute SET aktif = true WHERE upstream_pool_id = $1")
        .bind(b)
        .execute(&l.su)
        .await
        .expect("rute hidup");
    sqlx::query("UPDATE upstream_pool SET aktif = false WHERE upstream_pool_id = $1")
        .bind(b)
        .execute(&l.su)
        .await
        .expect("nonaktifkan B");
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    assert_eq!(
        handler.proses(id).await.expect("proses"),
        Hasil::Gagal("provider_error_permanen")
    );
}

// ------------------------------------------------------------------ ADR-0014 D14 butir 3: K-20 pada akun memindahkan request

/// Akun A dinonaktifkan (K-20) antara klaim worker dan CAS, dan downstream pool punya rute aktif lain (B): request kembali
/// `queued` dengan baris history (aktor worker, `pool_nonaktif`, pemicu A), tanpa baris log dan tanpa panggilan ke A; `antre`
/// A kembali ke nilai sebelum klaim, dan slot dilepas. Tanpa B, hasilnya tetap penutupan HEAD.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn k20_akun_dinonaktifkan_antara_klaim_dan_cas_request_kembali_queued_tanpa_panggilan() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    let _b = f.akun_lain().await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let handler = l.handler(l.store.clone());

    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    // Booking request ini di `antre` A, seperti intake dan dispatcher.
    l.store.ubah_antre(&f.pool_redis(), 1).await.expect("antre");
    let sebelum = antre(&l, &f).await;
    assert_eq!(sebelum, 1);
    f.nonaktifkan("upstream_pool").await;

    let h = handler.proses(id).await.expect("proses");
    assert_eq!(h, Hasil::Dipindah);
    let r = baris_request(&l.su, id).await;
    assert_eq!((r.status.as_str(), r.attempt_count), ("queued", 0));
    assert!(log_request(&l.su, id).await.is_empty(), "tanpa baris log");
    assert!(l.panggilan().await.is_empty(), "tanpa panggilan ke A");
    assert_eq!(
        antre(&l, &f).await,
        sebelum,
        "antre A kembali ke nilai sebelum klaim"
    );
    assert!(!slot_ada(&l.redis, &f, id, 1).await, "slot dilepas");
    type BarisHistory = (String, String, Option<String>, String, Option<Uuid>);
    let h: Vec<BarisHistory> = sqlx::query_as(
        "SELECT status_dari, status_ke, alasan, aktor, objek_pemicu_id FROM request_status_history
          WHERE request_id = $1 ORDER BY seq DESC LIMIT 1",
    )
    .bind(id)
    .fetch_all(&l.su)
    .await
    .expect("history");
    assert_eq!(
        h,
        vec![(
            "dispatched".to_owned(),
            "queued".to_owned(),
            Some("pool_nonaktif".to_owned()),
            "worker".to_owned(),
            Some(f.upstream_pool_id)
        )]
    );
}

/// Pesan duplikat untuk request yang sudah dipindah: bukan `dispatched` lagi, ack tanpa efek (tidak ada klaim kedua).
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn k20_request_yang_sudah_dipindah_tidak_diproses_lagi() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    let _b = f.akun_lain().await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let handler = l.handler(l.store.clone());
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    f.nonaktifkan("upstream_pool").await;
    assert_eq!(handler.proses(id).await.expect("proses"), Hasil::Dipindah);
    assert_eq!(
        handler.proses(id).await.expect("duplikat"),
        Hasil::BukanDispatched
    );
    assert!(l.panggilan().await.is_empty());
}

impl Fixture {
    /// Admin dengan peran `platform_admin`, syarat `fn_nonaktifkan_entitas`.
    async fn jadikan_admin_platform(&self) {
        sqlx::query(
            "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) VALUES ($1, 'platform_admin', $1, $1)",
        )
        .bind(self.admin_id)
        .execute(&self.su)
        .await
        .expect("peran platform_admin");
    }
}

/// B1 (review tasks 11-14): K-20 mengembalikan request ke `queued`, dispatcher mengirimnya ke B dengan `attempt_count` yang
/// sama, dan worker yang masih memegang pesan A sudah mengklaim slot A. CAS-nya terikat ke akun pesan itu, jadi ia kalah:
/// `KalahCas`, tanpa baris log, tanpa panggilan ke akun A (yang nonaktif) dengan secret A, dan request tetap milik B.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn cas_terikat_ke_akun_pesan_worker_lama_kalah_setelah_dispatch_ulang_ke_b() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    let b = f.akun_lain().await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    f.nonaktifkan("upstream_pool").await;
    let handler = l.handler(SelaSetelahKlaim {
        dalam: l.store.clone(),
        su: l.su.clone(),
        sela: Sela::KirimUlangKe(b),
    });

    let h = handler.proses(id).await.expect("proses");
    assert_eq!(h, Hasil::KalahCas);
    assert!(
        l.panggilan().await.is_empty(),
        "akun A nonaktif tidak dipanggil"
    );
    assert!(log_request(&l.su, id).await.is_empty(), "tanpa baris log");
    let (status, akun): (String, Option<Uuid>) =
        sqlx::query_as("SELECT status, upstream_pool_id FROM request WHERE request_id = $1")
            .bind(id)
            .fetch_one(&l.su)
            .await
            .expect("request");
    assert_eq!(
        (status.as_str(), akun),
        ("dispatched", Some(b)),
        "request tetap milik B"
    );
}

/// W3: aksi massal K-20 sungguhan (bukan sekadar bendera `aktif`) mengembalikan request ke `queued` antara klaim dan CAS.
/// Worker kalah (`KalahCas`), tetapi klaimnya sudah mengurangi `antre` A untuk request yang masih menunggu di A, jadi `antre`
/// dinaikkan lagi dan slot dilepas.
#[tokio::test]
#[ignore = "butuh PostgreSQL + Redis: make -C backend uji-pg"]
async fn aksi_massal_k20_antara_klaim_dan_cas_mengembalikan_antre_dan_slot() {
    let l = lingkungan().await;
    let f = Fixture::baru(&l, 5).await;
    let _b = f.akun_lain().await;
    f.jadikan_admin_platform().await;
    l.pasang(200, respons_sukses(), 1, None).await;
    let id = f.request(0, StdDuration::from_secs(3600)).await;
    pesan_slot(&l.store, &f, id, 1).await;
    l.store.ubah_antre(&f.pool_redis(), 1).await.expect("antre");
    let sebelum = antre(&l, &f).await;
    assert_eq!(sebelum, 1);
    let handler = l.handler(SelaSetelahKlaim {
        dalam: l.store.clone(),
        su: l.su.clone(),
        sela: Sela::AksiMassal {
            akun: f.upstream_pool_id,
            admin: f.admin_id,
        },
    });

    let h = handler.proses(id).await.expect("proses");
    assert_eq!(h, Hasil::KalahCas);
    let r = baris_request(&l.su, id).await;
    assert_eq!(
        (r.status.as_str(), r.attempt_count),
        ("queued", 0),
        "dipindah aksi massal"
    );
    assert!(l.panggilan().await.is_empty());
    assert!(log_request(&l.su, id).await.is_empty());
    assert_eq!(
        antre(&l, &f).await,
        sebelum,
        "antre A kembali ke nilai sebelum klaim"
    );
    assert!(!slot_ada(&l.redis, &f, id, 1).await, "slot dilepas");
}
