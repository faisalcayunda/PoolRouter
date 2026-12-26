//! `getDashboard` lewat HTTP terhadap PostgreSQL & Redis asli (dashboard lalu lintas 9router).
//! Dijalankan oleh `make -C backend uji-pg`; `#[ignore]` karena butuh
//! `POOLROUTER_TEST_DATABASE_URL` dan `POOLROUTER_TEST_REDIS`.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, Duration as ChronoDuration, TimeZone, Utc};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::{AsalUi, TokenSesi};
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";
const DASBOR: &str = "/admin/v1/dashboard";
const NIK: &str = "0099887766554433";

fn env(nama: &str) -> String {
    std::env::var(nama)
        .unwrap_or_else(|_| panic!("{nama} belum diset; jalankan lewat `make -C backend uji-pg`"))
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 17, 9, 0, 0).unwrap()
}

struct Uji {
    app: Router,
    pool: PgPool,
    su: PgPool,
    redis_url: String,
}

async fn siapkan_dengan_redis(redis_url: String) -> Uji {
    let pool = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL"))
        .await
        .expect("database");
    let su = PgPool::connect(&env("POOLROUTER_TEST_DATABASE_URL_SU"))
        .await
        .expect("database su");
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis_url.clone()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(KEK_HEX).unwrap(),
        redis::Client::open(redis_url.clone()).unwrap(),
    )
    .dengan_jam(Arc::new(t0));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji {
        app,
        pool,
        su,
        redis_url,
    }
}

async fn siapkan() -> Uji {
    siapkan_dengan_redis(env("POOLROUTER_TEST_REDIS")).await
}

impl Uji {
    async fn kirim(&self, path: &str, cookie: Option<&str>) -> (StatusCode, HeaderMap, Value) {
        let mut req = Request::builder().method(Method::GET).uri(path);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let res = self
            .app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        assert_eq!(
            headers
                .get(header::CACHE_CONTROL)
                .map(|v| v.to_str().unwrap()),
            Some("no-store")
        );
        let bytes = to_bytes(res.into_body(), 1 << 20).await.unwrap();
        (
            status,
            headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn user(&self, uid: Uuid, client_id: Option<Uuid>) {
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, client_id) \
             VALUES ($1, $2, 'x', $3)",
        )
        .bind(uid)
        .bind(format!("sintetis-{}", uid.simple()))
        .bind(client_id)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn klien(&self, nama: &str) -> (Uuid, Uuid) {
        let cid = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO client (client_id, nama, limiter_penolakan_burst, \
                    limiter_penolakan_isi_ulang_per_detik) VALUES ($1, $2, 20, 1.0)",
        )
        .bind(cid)
        .bind(format!("{nama}-{}", cid.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        let pembuat = Uuid::now_v7();
        self.user(pembuat, None).await;
        let cred_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh) \
             VALUES ($1, $2, 'api_key', $3, $4)",
        )
        .bind(cred_id)
        .bind(cid)
        .bind(vec![1u8; 32])
        .bind(pembuat)
        .execute(&self.su)
        .await
        .unwrap();
        (cid, cred_id)
    }

    async fn pengguna(&self, peran: &str) -> (Uuid, String) {
        let uid = Uuid::now_v7();
        let klien = if peran == "client_owner" {
            Some(self.klien("owner").await.0)
        } else {
            None
        };
        self.user(uid, klien).await;
        let (pengaju, penyetuju) = if matches!(peran, "auditor" | "operator") {
            let a = Uuid::now_v7();
            let b = Uuid::now_v7();
            self.user(a, None).await;
            self.user(b, None).await;
            (Some(a), Some(b))
        } else {
            (None, None)
        };
        sqlx::query(
            "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) \
             VALUES ($1, $2, coalesce($3, $1), $4)",
        )
        .bind(uid)
        .bind(peran)
        .bind(pengaju)
        .bind(penyetuju)
        .execute(&self.pool)
        .await
        .unwrap();
        let token = TokenSesi::baru();
        let store = SesiStore::baru(self.pool.clone());
        store
            .terbitkan(uid, &token.hash(), Some("uji"), t0())
            .await
            .unwrap();
        (uid, format!("{COOKIE_SESI}={}", token.sebagai_b64()))
    }

    async fn provider(&self, pembuat: Uuid) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO provider (provider_id, nama, wajib_log_nik, config_versi_aktif) \
             VALUES ($1, $2, false, 1)",
        )
        .bind(id)
        .bind(format!("dasbor-prov-{}", id.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO provider_config_versi (provider_id, versi, config_schema_version, \
             log_mode, dokumen, dibuat_oleh) VALUES ($1, 1, 1, 'metadata_only', $2, $3)",
        )
        .bind(id)
        .bind(json!({"metode":"POST","base_url":"https://e.test/x","body_template":"{}","parameters":[],"tls_trust":"system","log_mode":"metadata_only"}))
        .bind(pembuat)
        .execute(&self.su)
        .await
        .unwrap();
        id
    }

    async fn upstream_pool(&self, provider_id: Uuid, nama: &str) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) \
             VALUES ($1, $2, $3, 1000)",
        )
        .bind(id)
        .bind(provider_id)
        .bind(format!("{nama}-{}", id.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        id
    }

    async fn downstream_pool(&self, upstream_pool_id: Uuid, nama: &str) -> Uuid {
        let dpid = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ($1, $2, 1)",
        )
        .bind(dpid)
        .bind(format!("{nama}-{}", dpid.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ($1, $2)",
        )
        .bind(dpid)
        .bind(upstream_pool_id)
        .execute(&self.su)
        .await
        .unwrap();
        dpid
    }

    async fn endpoint(&self, provider_id: Uuid, dpid: Uuid, pembuat: Uuid, nama: &str) -> Uuid {
        let eid = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO downstream_endpoint (downstream_endpoint_id, provider_id, downstream_pool_id, nama, config_versi_aktif) \
             VALUES ($1, $2, $3, $4, 1)",
        )
        .bind(eid)
        .bind(provider_id)
        .bind(dpid)
        .bind(format!("{nama}-{}", eid.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO endpoint_config_versi (downstream_endpoint_id, versi, config_schema_version, dokumen, dibuat_oleh) \
             VALUES ($1, 1, 1, $2, $3)",
        )
        .bind(eid)
        .bind(json!({"field_input":["NIK"],"parameter_literal":{},"field_metadata":[]}))
        .bind(pembuat)
        .execute(&self.su)
        .await
        .unwrap();
        eid
    }
}

#[tokio::test]
#[ignore]
async fn dashboard_rbac_dan_validasi_rentang() {
    let u = siapkan().await;
    let (_, cookie_pa) = u.pengguna("platform_admin").await;
    let (_, cookie_op) = u.pengguna("operator").await;
    let (_, cookie_au) = u.pengguna("auditor").await;
    let (_, cookie_co) = u.pengguna("client_owner").await;

    assert_eq!(u.kirim(DASBOR, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        u.kirim(DASBOR, Some(&cookie_au)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        u.kirim(DASBOR, Some(&cookie_co)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(u.kirim(DASBOR, Some(&cookie_pa)).await.0, StatusCode::OK);
    assert_eq!(u.kirim(DASBOR, Some(&cookie_op)).await.0, StatusCode::OK);

    let (s, _, v) = u
        .kirim(&format!("{DASBOR}?rentang=salah"), Some(&cookie_pa))
        .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert_eq!(v["code"], "validation_error");
}

#[tokio::test]
#[ignore]
async fn dashboard_redis_mati_tetap_200_degradasi_parsial() {
    let u = siapkan_dengan_redis("redis://127.0.0.1:63999".to_owned()).await;
    let (pa, cookie_pa) = u.pengguna("platform_admin").await;
    let prov = u.provider(pa).await;
    let up = u.upstream_pool(prov, "dasbor-redis-mati").await;

    let (s, _, v) = u.kirim(DASBOR, Some(&cookie_pa)).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["redis_tersedia"], false);
    let pool_obj = v["upstream_pools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["upstream_pool_id"] == up.to_string())
        .expect("pool ada");
    assert!(pool_obj["keadaan"].is_null());
    assert!(pool_obj["gagal_beruntun"].is_null());
}

#[tokio::test]
#[ignore]
async fn dashboard_agregat_pg_dan_redis_dan_filter_bekerja_utuh() {
    let u = siapkan().await;
    let (pa, cookie_pa) = u.pengguna("platform_admin").await;
    let prov = u.provider(pa).await;
    let up_a = u.upstream_pool(prov, "dasbor-up-a").await;
    let up_b = u.upstream_pool(prov, "dasbor-up-b").await;
    let dp_a = u.downstream_pool(up_a, "dasbor-dp-a").await;
    let dp_b = u.downstream_pool(up_b, "dasbor-dp-b").await;
    let ep_a = u.endpoint(prov, dp_a, pa, "dasbor-ep-a").await;
    let ep_b = u.endpoint(prov, dp_b, pa, "dasbor-ep-b").await;
    let (cid_a, cred_a) = u.klien("dasbor-klien-a").await;
    let (cid_b, cred_b) = u.klien("dasbor-klien-b").await;

    // Tulis status kesehatan Redis untuk up_a
    let mut con = redis::Client::open(u.redis_url.clone())
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap();
    let _: () = redis::cmd("HSET")
        .arg(format!("pr:sehat:{{{up_a}}}"))
        .arg("k")
        .arg("istirahat")
        .arg("g")
        .arg(3)
        .arg("a")
        .arg("gagal_sementara")
        .query_async(&mut con)
        .await
        .unwrap();

    let t_baru = t0() - ChronoDuration::minutes(5);
    let t_lama = t0() - ChronoDuration::hours(2);

    // 1. Request + log sukses di up_a (t_baru, client_a)
    let req_ok = Uuid::now_v7();
    let kt_ok = Uuid::now_v7();
    {
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, provider_id, upstream_pool_id, provider_config_version, endpoint_config_version, mode, prioritas, prioritas_efektif, status, attempt_count, received_at, input_payload, metadata) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 'sync', 1, 1, 'in_flight', 1, $8, '{\"NIK\":\"1\"}'::jsonb, '{}'::jsonb)",
        )
        .bind(req_ok).bind(cid_a).bind(cred_a).bind(ep_a).bind(dp_a).bind(prov).bind(up_a).bind(t_baru)
        .execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 1, NULL, 'in_flight', 'webserver')",
        ).bind(req_ok).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "UPDATE request SET status = 'done', completed_at = $2, attempt_count = 1, final_kode_transaksi = $3, output_payload = '{\"http_status\":200,\"body\":{}}'::jsonb, sumber_hasil = 'provider' WHERE request_id = $1",
        ).bind(req_ok).bind(t_baru).bind(kt_ok).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 2, 'in_flight', 'done', 'webserver')",
        ).bind(req_ok).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, requested_at, responded_at, duration_ms, status_akses, provider_http_status, log_mode, worker_id) \
             VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, $7, $8, $8, 120, 'berhasil', 200, 'metadata_only', 'w1')",
        )
        .bind(kt_ok).bind(req_ok).bind(prov).bind(up_a).bind(cid_a).bind(ep_a).bind(NIK).bind(t_baru)
        .execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    // 2. Request + log gagal HTTP 503 di up_a (t_baru, client_a)
    let req_fail = Uuid::now_v7();
    let kt_fail = Uuid::now_v7();
    {
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, provider_id, upstream_pool_id, provider_config_version, endpoint_config_version, mode, prioritas, prioritas_efektif, status, attempt_count, received_at, input_payload, metadata) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 'sync', 1, 1, 'in_flight', 1, $8, '{\"NIK\":\"1\"}'::jsonb, '{}'::jsonb)",
        )
        .bind(req_fail).bind(cid_a).bind(cred_a).bind(ep_a).bind(dp_a).bind(prov).bind(up_a).bind(t_baru)
        .execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 1, NULL, 'in_flight', 'webserver')",
        ).bind(req_fail).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "UPDATE request SET status = 'failed', failure_reason = 'provider_error_permanen', completed_at = $2, attempt_count = 1, final_kode_transaksi = $3, output_payload = '{\"http_status\":503,\"body\":{}}'::jsonb, sumber_hasil = 'provider' WHERE request_id = $1",
        ).bind(req_fail).bind(t_baru).bind(kt_fail).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 2, 'in_flight', 'failed', 'webserver')",
        ).bind(req_fail).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, requested_at, responded_at, duration_ms, status_akses, provider_http_status, error_class, log_mode, worker_id) \
             VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, $7, $8, $8, 480, 'gagal_provider', 503, 'provider_sementara', 'metadata_only', 'w1')",
        )
        .bind(kt_fail).bind(req_fail).bind(prov).bind(up_a).bind(cid_a).bind(ep_a).bind(NIK).bind(t_baru)
        .execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    // 3. Request rejected di gerbang (t_baru, client_b, dp_b)
    let req_rej = Uuid::now_v7();
    {
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, provider_id, provider_config_version, endpoint_config_version, mode, prioritas, prioritas_efektif, status, reject_reason, reject_http_status, received_at, completed_at, metadata) \
             VALUES ($1, $2, $3, $4, $5, $6, 1, 1, 'sync', 1, 1, 'rejected', 'kuota_habis', 429, $7, $7, '{}'::jsonb)",
        )
        .bind(req_rej).bind(cid_b).bind(cred_b).bind(ep_b).bind(dp_b).bind(prov).bind(t_baru)
        .execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 1, NULL, 'rejected', 'webserver')",
        ).bind(req_rej).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    // 4. Async queued request dengan upstream_pool_id = NULL (harus tidak 503)
    let req_queued = Uuid::now_v7();
    {
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, provider_id, upstream_pool_id, provider_config_version, endpoint_config_version, mode, prioritas, prioritas_efektif, status, received_at, ttl_expires_at, dispatch_key, input_payload, metadata) \
             VALUES ($1, $2, $3, $4, $5, $6, NULL, 1, 1, 'async', 1, 1, 'queued', $7, $8, $9, '{\"NIK\":\"1\"}'::jsonb, '{}'::jsonb)",
        )
        .bind(req_queued)
        .bind(cid_b)
        .bind(cred_b)
        .bind(ep_b)
        .bind(dp_b)
        .bind(prov)
        .bind(t_baru)
        .bind(t_baru + ChronoDuration::hours(1))
        .bind(Uuid::now_v7())
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 1, NULL, 'queued', 'webserver')",
        )
        .bind(req_queued)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    // 5. Request lama (t_lama = 2h lalu) tidak muncul di rentang=1h tapi muncul di rentang=6h
    let req_old = Uuid::now_v7();
    let kt_old = Uuid::now_v7();
    {
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, provider_id, upstream_pool_id, provider_config_version, endpoint_config_version, mode, prioritas, prioritas_efektif, status, attempt_count, received_at, input_payload, metadata) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 'sync', 1, 1, 'in_flight', 1, $8, '{\"NIK\":\"1\"}'::jsonb, '{}'::jsonb)",
        )
        .bind(req_old).bind(cid_b).bind(cred_b).bind(ep_b).bind(dp_b).bind(prov).bind(up_b).bind(t_lama)
        .execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 1, NULL, 'in_flight', 'webserver')",
        ).bind(req_old).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "UPDATE request SET status = 'done', completed_at = $2, attempt_count = 1, final_kode_transaksi = $3, output_payload = '{\"http_status\":200,\"body\":{}}'::jsonb, sumber_hasil = 'provider' WHERE request_id = $1",
        ).bind(req_old).bind(t_lama).bind(kt_old).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor) VALUES ($1, 2, 'in_flight', 'done', 'webserver')",
        ).bind(req_old).execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, requested_at, responded_at, duration_ms, status_akses, provider_http_status, log_mode, worker_id) \
             VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, $7, $8, $8, 90, 'berhasil', 200, 'metadata_only', 'w1')",
        )
        .bind(kt_old).bind(req_old).bind(prov).bind(up_b).bind(cid_b).bind(ep_b).bind(NIK).bind(t_lama)
        .execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    // Query dengan filter upstream_pool_id = up_a, rentang = 1h
    let (s, _, v) = u
        .kirim(
            &format!("{DASBOR}?rentang=1h&upstream_pool_id={up_a}"),
            Some(&cookie_pa),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(v["rentang"], "1h");
    assert_eq!(v["redis_tersedia"], true);
    assert_eq!(v["ringkasan"]["total_permintaan"], 2);
    assert_eq!(v["ringkasan"]["total_percobaan"], 2);
    assert_eq!(v["ringkasan"]["berhasil"], 1);
    assert_eq!(v["ringkasan"]["gagal_upstream"], 1);
    assert_eq!(v["ringkasan"]["ditolak_gerbang"], 0);
    assert_eq!(v["ringkasan"]["tingkat_berhasil_persen"], 50.0);
    assert!(v["deret_waktu"].as_array().unwrap().len() >= 30);

    let pool_a = &v["upstream_pools"][0];
    assert_eq!(pool_a["upstream_pool_id"], up_a.to_string());
    assert_eq!(pool_a["keadaan"], "istirahat");
    assert_eq!(pool_a["gagal_beruntun"], 3);
    assert_eq!(pool_a["galat_terakhir"], "gagal_sementara");
    assert_eq!(pool_a["http_2xx"], 1);
    assert_eq!(pool_a["http_5xx"], 1);

    let feed = v["masalah_terbaru"].as_array().unwrap();
    assert_eq!(feed.len(), 1);
    assert_eq!(feed[0]["jenis"], "upstream");
    assert_eq!(feed[0]["kode_transaksi"], kt_fail.to_string());
    assert!(!v.to_string().contains(NIK), "NIK mentah tidak boleh bocor");

    // Query rentang = 6h tanpa filter: melihat juga req_rej & req_old
    let (s, _, v6) = u
        .kirim(&format!("{DASBOR}?rentang=6h"), Some(&cookie_pa))
        .await;
    assert_eq!(s, StatusCode::OK, "{v6}");
    assert!(
        v6["rincian_masalah"]["per_alasan_tolak"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["reject_reason"] == "kuota_habis")
    );
    assert!(
        v6["rincian_masalah"]["per_status_http"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["provider_http_status"] == 503)
    );
    assert!(v6["antrean"]["queued"].as_i64().unwrap() >= 1);
    assert!(v6["ringkasan"]["antrean_aktif"].as_i64().unwrap() >= 1);
    assert!(
        v6["masalah_terbaru"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["jenis"] == "gerbang"
                && m["queue_id"] == req_rej.to_string()
                && m["upstream_pool_id"].is_null())
    );
}
