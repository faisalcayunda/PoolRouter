//! Log, NIK search, payload opening, export and audit reading over HTTP against
//! a real PostgreSQL (ARC-52; AC-32..AC-38). Run by `make -C backend uji-pg`;
//! `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL`.
//!
//! The audit assertions read `audit_akses` as `pr_admin_api`, which is the same
//! role the handlers use: if a row is missing there, the real trail is missing
//! too. `POOLROUTER_TEST_DATABASE_URL_SU` is only used to seed `transaction_log`,
//! whose insert the admin role deliberately cannot do. Every NIK, payload and
//! reason below is synthetic.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, TimeZone, Utc};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::token::TokenSesi;
use poolrouter_core::admin::{AsalUi, Nik};
use poolrouter_core::arsip::VersiKunciHmac;
use poolrouter_core::nik_hmac::{KunciNikHmac, nik_hmac};
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://admin.poolrouter.test";
/// The payload the fixture writes. It has to be recognisable on its own: the
/// tracing test looks for this exact string in the logs, and `transaction_log`
/// freezes a complete row (R-03), so the payload cannot be updated afterwards.
const PAYLOAD_SINTETIS: &str = "payload-sintetis-rahasia";
const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";
/// The NIK pseudonym key (BE-4): the audit rows of NIK searches and exports are keyed with it.
const KUNCI_NIK: &str = "kunci-nik-hmac-sintetis-dengan-panjang-cukup-aman";

fn hmac_diharapkan(nik: &str) -> String {
    let kunci = KunciNikHmac::dari_secret(KUNCI_NIK).unwrap();
    nik_hmac(&kunci, VersiKunciHmac::F1, &Nik::parse(nik).unwrap())
        .unwrap()
        .as_str()
        .to_owned()
}

/// A syntactically valid, entirely synthetic NIK, unique per call so tests that
/// share one database cannot see each other's `transaction_log` rows (the seed
/// prefix `00` keeps it clearly fake).
fn nik_sintetis() -> String {
    let n = Uuid::now_v7().as_u128() % 100_000_000_000_000;
    format!("00{n:014}")
}

fn redis_ujian() -> String {
    std::env::var("POOLROUTER_TEST_REDIS")
        .expect("POOLROUTER_TEST_REDIS belum diset; jalankan lewat `make -C backend uji-pg`")
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 5, 9, 0, 0).unwrap()
}

struct Uji {
    app: Router,
    pool: PgPool,
    su: PgPool,
}

impl Uji {
    async fn kirim(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        origin: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Vec<u8>) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let bytes = to_bytes(res.into_body(), 16 << 20).await.unwrap().to_vec();
        (status, headers, bytes)
    }

    /// JSON body, for the endpoints that answer JSON.
    async fn json(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
        let (st, h, b) = self.kirim(method, path, cookie, Some(ASAL), body).await;
        (st, h, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    async fn user(&self, uid: Uuid) {
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ($1, $2, 'x')",
        )
        .bind(uid)
        .bind(format!("sintetis-{}", uid.simple()))
        .execute(&self.pool)
        .await
        .unwrap();
    }

    /// A user with the given roles and one live session; returns the cookie.
    /// `auditor`/`operator` need the separation-of-duties triple the schema
    /// enforces, so those roles get two extra synthetic users.
    async fn pengguna(&self, peran: &[&str]) -> (Uuid, String) {
        let uid = Uuid::now_v7();
        self.user(uid).await;
        for p in peran {
            let (pengaju, penyetuju) = if matches!(*p, "auditor" | "operator") {
                let a = Uuid::now_v7();
                let b = Uuid::now_v7();
                self.user(a).await;
                self.user(b).await;
                (Some(a), Some(b))
            } else {
                (None, None)
            };
            sqlx::query(
                "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) \
                 VALUES ($1, $2, coalesce($3, $1), $4)",
            )
            .bind(uid)
            .bind(p)
            .bind(pengaju)
            .bind(penyetuju)
            .execute(&self.pool)
            .await
            .unwrap();
        }
        let token = TokenSesi::baru();
        SesiStore::baru(self.pool.clone())
            .terbitkan_terverifikasi_mfa(uid, &token.hash(), Some("uji"), t0())
            .await
            .unwrap();
        (uid, format!("{COOKIE_SESI}={}", token.sebagai_b64()))
    }

    /// Seeds a self-contained synthetic log fixture: client, credential, pool,
    /// provider, endpoint and two `transaction_log` rows for the synthetic NIK —
    /// one with a payload, one without. Returns `(kode_berpayload,
    /// request_id_berpayload, nik)`.
    ///
    /// It writes as superuser because the admin role deliberately cannot insert
    /// configuration or log rows; the handlers are still exercised as
    /// `pr_admin_api`. Every identifier and value is synthetic.
    async fn siapkan_log(&self) -> (Uuid, Uuid, String) {
        let nik = nik_sintetis();
        let admin = Uuid::now_v7();
        self.user(admin).await;

        let client = Uuid::now_v7();
        sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
            .bind(client)
            .bind(format!("klien-{}", client.simple()))
            .execute(&self.su)
            .await
            .unwrap();

        let kredensial = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh) \
             VALUES ($1, $2, 'api_key', '\\x01', $3)",
        )
        .bind(kredensial)
        .bind(client)
        .bind(admin)
        .execute(&self.su)
        .await
        .unwrap();

        let provider = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO provider (provider_id, nama, data_balikan_aktif) VALUES ($1, $2, false)",
        )
        .bind(provider)
        .bind(format!("prov-{}", provider.simple()))
        .execute(&self.su)
        .await
        .unwrap();

        let pool_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES ($1, $2, $3, 100)",
        )
        .bind(pool_id)
        .bind(provider)
        .bind(format!("pool-{}", pool_id.simple()))
        .execute(&self.su)
        .await
        .unwrap();

        let dpool = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ($1, $2, 1)",
        )
        .bind(dpool)
        .bind(format!("dpool-{}", dpool.simple()))
        .execute(&self.su)
        .await
        .unwrap();
        sqlx::query("INSERT INTO downstream_pool_rute VALUES ($1, $2)")
            .bind(dpool)
            .bind(pool_id)
            .execute(&self.su)
            .await
            .unwrap();

        let endpoint = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO downstream_endpoint (downstream_endpoint_id, nama, provider_id, downstream_pool_id) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(endpoint)
        .bind(format!("ep-{}", endpoint.simple()))
        .bind(provider)
        .bind(dpool)
        .execute(&self.su)
        .await
        .unwrap();

        let hasil_nik = nik.clone();
        let mut hasil = (Uuid::nil(), Uuid::nil(), hasil_nik);
        for berpayload in [true, false] {
            let rid = Uuid::now_v7();
            let kt = Uuid::now_v7();
            // T-04 is a DEFERRABLE trigger: the request row and its first history
            // row have to be in one transaction, or autocommit fires the check
            // before the history row exists.
            let mut tx = self.su.begin().await.unwrap();
            sqlx::query(
                "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, \
                    provider_id, upstream_pool_id, provider_config_version, endpoint_config_version, mode, prioritas, \
                    prioritas_efektif, status, metadata, received_at, attempt_count, dispatch_key, \
                    final_kode_transaksi) \
                 VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 'sync', 1, 1, 'in_flight', '{}', $8, 1, NULL, $9)",
            )
            .bind(rid)
            .bind(client)
            .bind(kredensial)
            .bind(endpoint)
            .bind(dpool)
            .bind(provider)
            .bind(pool_id)
            .bind(t0())
            // No kode yet: `transaction_log` references `request_id`, so the kode
            // can only be filled in after that row exists. `chk_final_log_only`
            // wants it to stay NULL while the status is not terminal, so the
            // request starts `in_flight` and is closed in a second statement.
            .bind(Option::<Uuid>::None)
            .execute(&mut *tx)
            .await
            .unwrap();
            // seq = 1, `status_dari` NULL, transaction-time timestamp.
            sqlx::query(
                "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor, terjadi_at) \
                 VALUES ($1, 1, NULL, 'in_flight', 'webserver', now())",
            )
            .bind(rid)
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
            sqlx::query(
                "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, \
                    client_id, downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, \
                    requested_at, responded_at, duration_ms, status_akses, log_mode, request_payload, response_payload, worker_id) \
                 VALUES ($1, $2, 1, $3, $4, $5, $6, 1, 1, $7, $8, $8, 120, 'berhasil', $9, $10, $11, 'worker-uji')",
            )
            .bind(kt)
            .bind(rid)
            .bind(provider)
            .bind(pool_id)
            .bind(client)
            .bind(endpoint)
            .bind(nik.as_str())
            .bind(t0())
            .bind(if berpayload { "full_payload" } else { "metadata_only" })
            .bind(if berpayload {
                Some(json!({"input": PAYLOAD_SINTETIS}))
            } else {
                None
            })
            .bind(if berpayload {
                Some(json!({"hasil": "ok"}))
            } else {
                None
            })
            .execute(&self.su)
            .await
            .unwrap();
            // Close the request: `done` + `final_kode_transaksi` is what the
            // request_id -> kode lookup reads from `v_request_tersamar`. The
            // transition trigger wants the status change plus its history row
            // in the same transaction.
            let mut tx = self.su.begin().await.unwrap();
            sqlx::query(
                "UPDATE request SET status = 'done', completed_at = $2, final_kode_transaksi = $3, \
                        output_purged_at = $2 \
                  WHERE request_id = $1",
            )
            .bind(rid)
            .bind(t0())
            .bind(kt)
            .execute(&mut *tx)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor, terjadi_at) \
                 VALUES ($1, 2, 'in_flight', 'done', 'worker', now())",
            )
            .bind(rid)
            .execute(&mut *tx)
            .await
            .unwrap();
            tx.commit().await.unwrap();
            if berpayload {
                hasil.0 = kt;
                hasil.1 = rid;
            }
        }
        hasil
    }

    /// `audit_akses` is INSERT-only for `pr_admin_api` (E-06: reading it is itself
    /// audited, so there is deliberately no SELECT grant). The trail is therefore
    /// verified as superuser; the rows are the same ones the handlers wrote.
    ///
    /// Scoped to `pengguna_id`: every test seeds its own user and they share one
    /// database, so an unscoped count would pick up a sibling test's rows.
    async fn jumlah_audit(&self, pengguna: Uuid, aksi: &str, hasil: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_akses WHERE pengguna_id = $1 AND aksi = $2 AND hasil = $3",
        )
        .bind(pengguna)
        .bind(aksi)
        .bind(hasil)
        .fetch_one(&self.su)
        .await
        .unwrap()
    }

    async fn checksum_ekspor_terakhir(&self) -> String {
        sqlx::query_scalar(
            "SELECT ekspor_checksum FROM audit_akses WHERE aksi = 'ekspor' AND hasil = 'diizinkan' \
              ORDER BY terjadi_at DESC LIMIT 1",
        )
        .fetch_one(&self.su)
        .await
        .unwrap()
    }
}

async fn siapkan() -> Uji {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL").expect(
        "POOLROUTER_TEST_DATABASE_URL belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let su_url = std::env::var("POOLROUTER_TEST_DATABASE_URL_SU").expect(
        "POOLROUTER_TEST_DATABASE_URL_SU belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let pool = PgPool::connect(&url).await.expect("database");
    let su = PgPool::connect(&su_url).await.expect("database su");
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis_ujian()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(KEK_HEX).unwrap(),
        redis::Client::open(redis_ujian()).unwrap(),
    )
    .dengan_jam(Arc::new(t0))
    .dengan_kunci_nik(KunciNikHmac::dari_secret(KUNCI_NIK).unwrap());
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji { app, pool, su }
}

fn no_store(h: &HeaderMap) {
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
}

// ---------------------------------------------------------------------------
// AC-32: searchLog
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn cari_log_menyaring_nik_dan_mencatat_satu_cari_log() {
    let u = siapkan().await;
    let (uid, op) = u.pengguna(&["operator"]).await;
    let (_, _, nik) = u.siapkan_log().await;

    let sebelum = u.jumlah_audit(uid, "cari_log", "diizinkan").await;
    let (st, h, j) = u
        .json(
            Method::POST,
            "/admin/v1/log/cari",
            Some(&op),
            Some(json!({
                "dari": t0() - chrono::Duration::hours(1),
                "sampai": t0() + chrono::Duration::hours(1),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    let baris = j["baris"].as_array().expect("baris");
    assert!(!baris.is_empty(), "baris log sintetis terlihat");
    // AC-32: OP sees the masked form, never the NIK it was stored from.
    assert!(
        baris
            .iter()
            .all(|b| b["nik"].as_str().unwrap_or("").contains("****")),
        "NIK tersamar untuk OP"
    );
    assert!(
        !j.to_string().contains(&nik),
        "NIK utuh tidak pernah keluar ke OP"
    );
    assert_eq!(
        u.jumlah_audit(uid, "cari_log", "diizinkan").await,
        sebelum + 1,
        "tepat satu baris cari_log"
    );
}

#[tokio::test]
#[ignore]
async fn pencarian_log_menolak_kode_transaksi_bukan_uuid() {
    let u = siapkan().await;
    let (_uid, op) = u.pengguna(&["operator"]).await;
    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/log/cari",
            Some(&op),
            Some(json!({
                "dari": t0() - chrono::Duration::hours(1),
                "sampai": t0() + chrono::Duration::hours(1),
                "kode_transaksi": "bukan-uuid",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["code"], "validation_error");
    assert_eq!(j["errors"][0]["loc"], json!(["kode_transaksi"]));
    assert_eq!(j["errors"][0]["type"], "string_pattern_mismatch");
}

#[tokio::test]
#[ignore]
async fn nik_dan_payload_sintetis_tidak_muncul_di_log() {
    use tracing_subscriber::fmt::MakeWriter;

    #[derive(Clone, Default)]
    struct Penyangga(Arc<Mutex<Vec<u8>>>);
    struct Penulis(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Penulis {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> MakeWriter<'a> for Penyangga {
        type Writer = Penulis;
        fn make_writer(&'a self) -> Self::Writer {
            Penulis(self.0.clone())
        }
    }

    let penyangga = Penyangga::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(penyangga.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let u = siapkan().await;
    let (_, au) = u.pengguna(&["auditor"]).await;
    let (kode, _req_id, nik) = u.siapkan_log().await;
    // The fixture already carries the payload; a complete `transaction_log` row is
    // frozen by `tg_log_update` (R-03), so it cannot be patched in afterwards.
    let payload = PAYLOAD_SINTETIS;
    let (st, _, response) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/payload",
            Some(&au),
            Some(json!({"kode_transaksi": kode.to_string(), "alasan": "uji payload sintetis"})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        response.to_string().contains(payload),
        "uji memastikan payload fixture nyata"
    );
    let log = String::from_utf8(penyangga.0.lock().unwrap().clone()).unwrap();
    assert!(!log.is_empty(), "penangkap tracing dipasang");
    assert!(!log.contains(&nik), "NIK tidak muncul di tracing");
    assert!(
        !log.contains(payload),
        "payload sintetis tidak muncul di tracing"
    );
}

#[tokio::test]
#[ignore]
async fn cari_log_dengan_potongan_nik_403_dan_akses_ditolak() {
    let u = siapkan().await;
    let (uid, op) = u.pengguna(&["operator"]).await;

    let sebelum = u.jumlah_audit(uid, "akses_ditolak", "ditolak").await;
    // Six consecutive digits anywhere in any free-text parameter.
    for badan in [
        json!({"dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "kode_transaksi": "3201234567890001"}),
        json!({"dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "status_akses": "klien 3201234567890001"}),
        json!({"dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "kursor": "000123"}),
    ] {
        let (st, h, j) = u
            .json(Method::POST, "/admin/v1/log/cari", Some(&op), Some(badan))
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        no_store(&h);
        assert_eq!(j["code"], "nik_search_forbidden");
    }
    assert_eq!(
        u.jumlah_audit(uid, "akses_ditolak", "ditolak").await,
        sebelum + 3,
        "satu akses_ditolak per pencarian NIK"
    );
}

#[tokio::test]
#[ignore]
async fn origin_asing_ditolak_pada_pencarian_log() {
    let u = siapkan().await;
    let (_uid, op) = u.pengguna(&["operator"]).await;
    let (st, _, badan) = u
        .kirim(
            Method::POST,
            "/admin/v1/log/cari",
            Some(&op),
            Some("https://jahat.example"),
            Some(json!({
                "dari": t0() - chrono::Duration::hours(1),
                "sampai": t0() + chrono::Duration::hours(1),
            })),
        )
        .await;
    let j: Value = serde_json::from_slice(&badan).unwrap_or(Value::Null);
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(j["code"], "invalid_origin");
}

#[tokio::test]
#[ignore]
async fn cari_log_tanpa_rentang_422() {
    let u = siapkan().await;
    let (_uid, op) = u.pengguna(&["operator"]).await;
    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/log/cari",
            Some(&op),
            Some(json!({"dari": t0(), "sampai": t0()})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["code"], "validation_error");
}

// ---------------------------------------------------------------------------
// AC-33: getLogEntry
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn get_log_tersamar_dan_404() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_test_writer()
        .try_init();
    let u = siapkan().await;
    let (uid, op) = u.pengguna(&["operator"]).await;
    let (kode, _, nik) = u.siapkan_log().await;

    let sebelum = u.jumlah_audit(uid, "lihat_log", "diizinkan").await;
    let (st, h, j) = u
        .json(
            Method::GET,
            &format!("/admin/v1/log/{kode}"),
            Some(&op),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert!(j["nik"].as_str().unwrap().contains("****"));
    assert!(!j.to_string().contains(&nik));
    assert_eq!(
        u.jumlah_audit(uid, "lihat_log", "diizinkan").await,
        sebelum + 1
    );

    let (st, _, _) = u
        .json(
            Method::GET,
            &format!("/admin/v1/log/{}", Uuid::now_v7()),
            Some(&op),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------------------
// AC-34: searchLogByNik
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn cari_nik_ok_dan_audit_per_panggilan() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_test_writer()
        .try_init();
    let u = siapkan().await;
    let (uid, au) = u.pengguna(&["auditor"]).await;
    let (_, _, nik) = u.siapkan_log().await;

    let sebelum = u.jumlah_audit(uid, "cari_nik", "diizinkan").await;
    for _ in 0..2 {
        let (st, h, j) = u
            .json(
                Method::POST,
                "/admin/v1/auditor/log/cari-nik",
                Some(&au),
                Some(json!({
                    "nik": nik,
                    "dari": t0() - chrono::Duration::hours(1),
                    "sampai": t0() + chrono::Duration::hours(1),
                    "alasan": "uji audit sintetis",
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
        no_store(&h);
        assert_eq!(
            j["baris"].as_array().unwrap().len(),
            2,
            "kedua baris log untuk NIK ini"
        );
        let baris = j["baris"].as_array().unwrap();
        assert_eq!(baris[0]["nik"], nik);
        assert!(!baris[0]["client_nama"].as_str().unwrap_or("").is_empty());
        assert!(
            baris.iter().all(|b| b["sumber"] == "online"),
            "tanpa restore, semua baris online"
        );
        // the console prefills the archive form from the provider of a row
        assert!(
            baris.iter().all(|b| b["provider_id"]
                .as_str()
                .is_some_and(|p| Uuid::parse_str(p).is_ok())),
            "setiap baris menyebut provider_id: {baris:?}"
        );
        // the range starts inside the online window (the real clock, whatever day the suite runs)
        assert_eq!(j["di_luar_retensi_online"], false);
    }
    assert_eq!(
        u.jumlah_audit(uid, "cari_nik", "diizinkan").await,
        sebelum + 2,
        "satu baris cari_nik per panggilan, termasuk pengulangan"
    );

    // BE-4: the audit row holds the keyed, versioned HMAC, never the bare SHA-256 of the NIK
    let (hmac, versi, filter): (String, Option<i32>, Value) = sqlx::query_as(
        "SELECT nik_hmac, kunci_hmac_versi, filter_kueri FROM audit_akses \
          WHERE pengguna_id = $1 AND aksi = 'cari_nik' ORDER BY terjadi_at LIMIT 1",
    )
    .bind(uid)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(hmac, hmac_diharapkan(&nik));
    assert_eq!(versi, Some(1));
    // S3: the pseudonym lives in its column only; filter_kueri no longer repeats it (the masked NIK and the range stay)
    assert!(
        filter.get("nik_hmac").is_none(),
        "filter_kueri tidak menyalin nik_hmac: {filter}"
    );
    assert!(filter["nik_tersamar"].is_string(), "{filter}");
    let polos: String = sqlx::query_scalar("SELECT encode(sha256(convert_to($1, 'UTF8')), 'hex')")
        .bind(&nik)
        .fetch_one(&u.su)
        .await
        .unwrap();
    assert_ne!(
        hmac, polos,
        "SHA-256 tanpa kunci adalah temuan keamanan yang dihapus BE-4"
    );
    assert!(!filter.to_string().contains(&polos));
}

#[tokio::test]
#[ignore]
async fn cari_nik_di_luar_jendela_online_menandai_retensi() {
    let u = siapkan().await;
    let (_, au) = u.pengguna(&["auditor"]).await;
    let nik = nik_sintetis();
    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/log/cari-nik",
            Some(&au),
            Some(json!({
                "nik": nik,
                "dari": Utc::now() - chrono::Duration::days(200),
                "sampai": Utc::now(),
                "alasan": "uji retensi sintetis",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        j["di_luar_retensi_online"], true,
        "200 hari lalu di luar jendela 90 hari [asumsi Q-02]"
    );
    assert!(j["baris"].as_array().unwrap().is_empty());
    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/log/cari-nik",
            Some(&au),
            Some(json!({
                "nik": nik,
                "dari": Utc::now() - chrono::Duration::days(10),
                "sampai": Utc::now(),
                "alasan": "uji retensi sintetis",
            })),
        )
        .await;
    assert_eq!(
        (st, &j["di_luar_retensi_online"]),
        (StatusCode::OK, &json!(false))
    );
}

/// BE-4: the search merges the rows of the caller's own `siap` restores, marks them `arsip`, writes one `cari_nik` row
/// per restore it consulted, and never shows another auditor's restore.
#[tokio::test]
#[ignore]
async fn cari_nik_menggabungkan_baris_restore_milik_sendiri_dengan_penanda_sumber() {
    let u = siapkan().await;
    let (uid, au) = u.pengguna(&["auditor"]).await;
    let (uid_lain, au_lain) = u.pengguna(&["auditor"]).await;
    let (_, _, nik) = u.siapkan_log().await;

    // a ready restore of this auditor holding one archived attempt of the NIK, and one of the other auditor
    let provider = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO provider (provider_id, nama, data_balikan_aktif) VALUES ($1, $2, false)",
    )
    .bind(provider)
    .bind(format!("prov-{}", provider.simple()))
    .execute(&u.su)
    .await
    .unwrap();
    let mut kode_arsip = std::collections::HashMap::new();
    for pemilik in [uid, uid_lain] {
        let rid = Uuid::now_v7();
        let aid = Uuid::now_v7();
        let kode = Uuid::now_v7();
        kode_arsip.insert(pemilik, (rid, kode));
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO audit_akses (audit_id, pengguna_id, peran, aksi, tampilan_nik, hasil, sumber_ip, sesi_id, alasan, target_restore_id, sumber, filter_kueri) \
             VALUES ($1, $2, 'auditor', 'minta_restore', 'tidak_ada', 'diizinkan', '10.0.0.9', 'sesi-uji', 'pemeriksaan sintetis restore', $3, 'online', '{}')",
        )
        .bind(aid)
        .bind(pemilik)
        .bind(rid)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO arsip_restore_permintaan (restore_id, diminta_oleh, audit_id, provider_id, rentang_mulai, rentang_selesai, alasan, status, diminta_at, mulai_at, siap_at, kedaluwarsa_at, jumlah_baris_pulih) \
             VALUES ($1, $2, $3, $4, current_date - 300, current_date - 296, 'pemeriksaan sintetis restore', 'siap', now() - interval '1 hour', now() - interval '50 minutes', now() - interval '40 minutes', now() + interval '10 days', 1)",
        )
        .bind(rid)
        .bind(pemilik)
        .bind(aid)
        .bind(provider)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO arsip_pulih.transaction_log (restore_id, kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, client_id, downstream_endpoint_id, \
                provider_config_version, endpoint_config_version, nik, requested_at, status_akses, log_mode, worker_id) \
             SELECT $1, $2, $3, 1, $4, $3, c.client_id, $3, 1, 1, $5, now() - interval '295 days', 'berhasil', 'metadata_only', 'w-uji' FROM (SELECT client_id FROM client LIMIT 1) c",
        )
        .bind(rid)
        .bind(kode)
        .bind(Uuid::now_v7())
        .bind(provider)
        .bind(&nik)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let rentang = json!({
        "nik": nik,
        "dari": Utc::now() - chrono::Duration::days(400),
        "sampai": Utc::now() + chrono::Duration::days(1),
        "alasan": "uji gabungan sintetis",
    });
    let sebelum = u.jumlah_audit(uid, "cari_nik", "diizinkan").await;
    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/log/cari-nik",
            Some(&au),
            Some(rentang.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let baris = j["baris"].as_array().unwrap();
    let dari_arsip: Vec<&Value> = baris.iter().filter(|b| b["sumber"] == "arsip").collect();
    let online: Vec<&Value> = baris.iter().filter(|b| b["sumber"] == "online").collect();
    assert_eq!(online.len(), 2, "dua baris online dari fixture");
    assert_eq!(
        dari_arsip.len(),
        1,
        "satu baris dari restore milik pemanggil"
    );
    let (rid, kode) = kode_arsip[&uid];
    assert_eq!(dari_arsip[0]["kode_transaksi"], kode.to_string());
    assert_eq!(
        dari_arsip[0]["nik"], nik,
        "auditor melihat NIK yang ia cari"
    );
    assert_eq!(
        dari_arsip[0]["provider_id"],
        provider.to_string(),
        "baris arsip menyebut provider yang dipulihkan"
    );
    assert_eq!(j["di_luar_retensi_online"], true);

    // one online cari_nik row and one archive row that names the restore it consulted (and only that one)
    assert_eq!(
        u.jumlah_audit(uid, "cari_nik", "diizinkan").await,
        sebelum + 2
    );
    let (jumlah, versi): (i32, Option<i32>) = sqlx::query_as(
        "SELECT jumlah_record, kunci_hmac_versi FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'cari_nik' AND sumber = 'arsip' AND target_restore_id = $2",
    )
    .bind(uid)
    .bind(rid)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!((jumlah, versi), (1, Some(1)));
    let lain: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_akses WHERE aksi = 'cari_nik' AND sumber = 'arsip' AND target_restore_id = $1",
    )
    .bind(kode_arsip[&uid_lain].0)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(lain, 0, "restore milik auditor lain tidak dikonsultasikan");

    // the other auditor sees the online rows and his own restore row, never the first auditor's
    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/log/cari-nik",
            Some(&au_lain),
            Some(rentang),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let kode_lain = kode_arsip[&uid_lain].1.to_string();
    let arsip: Vec<&str> = j["baris"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|b| b["sumber"] == "arsip")
        .map(|b| b["kode_transaksi"].as_str().unwrap())
        .collect();
    assert_eq!(arsip, [kode_lain.as_str()]);
}

#[tokio::test]
#[ignore]
async fn cari_nik_bukan_16_digit_atau_alasan_pendek_422() {
    let u = siapkan().await;
    let (_uid, au) = u.pengguna(&["auditor"]).await;
    let nik = nik_sintetis();

    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/log/cari-nik",
            Some(&au),
            Some(json!({"nik": "31750000", "dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "alasan": "uji audit sintetis"})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["errors"][0]["loc"], json!(["nik"]));

    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/log/cari-nik",
            Some(&au),
            Some(json!({"nik": nik, "dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "alasan": "pendek"})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["errors"][0]["loc"], json!(["alasan"]));
}

// ---------------------------------------------------------------------------
// AC-35: openPayload
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn buka_payload_satu_baris_per_pembukaan() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_test_writer()
        .try_init();
    let u = siapkan().await;
    let (uid, au) = u.pengguna(&["auditor"]).await;
    let (kode, req_id, _nik) = u.siapkan_log().await;

    let sebelum = u.jumlah_audit(uid, "lihat_payload", "diizinkan").await;
    for badan in [
        json!({"kode_transaksi": kode.to_string(), "alasan": "uji buka payload"}),
        json!({"request_id": req_id, "alasan": "uji buka payload"}),
    ] {
        let (st, _, _) = u
            .json(
                Method::POST,
                "/admin/v1/auditor/payload",
                Some(&au),
                Some(badan),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
    }
    assert_eq!(
        u.jumlah_audit(uid, "lihat_payload", "diizinkan").await,
        sebelum + 2
    );
}

#[tokio::test]
#[ignore]
async fn buka_payload_dua_atau_nol_penanda_422() {
    let u = siapkan().await;
    let (_uid, au) = u.pengguna(&["auditor"]).await;
    let (kode, req_id, _nik) = u.siapkan_log().await;

    for badan in [
        json!({"alasan": "uji buka payload"}),
        json!({"kode_transaksi": kode.to_string(), "request_id": req_id, "alasan": "uji buka payload"}),
    ] {
        let (st, _, j) = u
            .json(
                Method::POST,
                "/admin/v1/auditor/payload",
                Some(&au),
                Some(badan),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(j["code"], "validation_error");
    }
}

// ---------------------------------------------------------------------------
// AC-36: exportLogAuditor
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn ekspor_checksum_cocok_dan_header_aman() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_test_writer()
        .try_init();
    let u = siapkan().await;
    let (uid, au) = u.pengguna(&["auditor"]).await;
    let (_, _, nik) = u.siapkan_log().await;

    let sebelum = u.jumlah_audit(uid, "ekspor", "diizinkan").await;
    let (st, h, badan) = u
        .kirim(
            Method::POST,
            "/admin/v1/auditor/log/ekspor",
            Some(&au),
            Some(ASAL),
            Some(json!({
                "nik": nik,
                "dari": t0() - chrono::Duration::hours(1),
                "sampai": t0() + chrono::Duration::hours(1),
                "alasan": "uji ekspor sintetis",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(h[header::ACCEPT_RANGES], "none");
    assert_eq!(h[header::CONTENT_TYPE], "text/csv; charset=utf-8");
    assert!(
        !h[header::CONTENT_DISPOSITION]
            .to_str()
            .unwrap()
            .contains(&nik),
        "nama berkas tanpa NIK"
    );
    let digest = h["repr-digest"].to_str().unwrap().to_owned();
    let tercatat = u.checksum_ekspor_terakhir().await;
    assert_eq!(digest, format!("sha-256=:{tercatat}:"));
    // The header must describe the bytes the client actually received.
    let sebenarnya = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &badan);
    let hex: String = sebenarnya
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        hex, tercatat,
        "checksum audit = SHA-256 berkas yang diterima"
    );
    assert_eq!(
        u.jumlah_audit(uid, "ekspor", "diizinkan").await,
        sebelum + 1
    );
    // BE-4: the audit row of the export holds the keyed, versioned HMAC as well
    let (hmac, versi): (String, Option<i32>) = sqlx::query_as(
        "SELECT nik_hmac, kunci_hmac_versi FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'ekspor' AND hasil = 'diizinkan'",
    )
    .bind(uid)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!((hmac, versi), (hmac_diharapkan(&nik), Some(1)));
}

/// Without the NIK key a NIK operation answers 503: there is no fallback to an unkeyed digest.
#[tokio::test]
#[ignore]
async fn tanpa_kunci_nik_cari_nik_dan_ekspor_menjawab_503() {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL").expect("POOLROUTER_TEST_DATABASE_URL");
    let pool = PgPool::connect(&url).await.expect("database");
    let su = PgPool::connect(&std::env::var("POOLROUTER_TEST_DATABASE_URL_SU").expect("SU"))
        .await
        .expect("su");
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis_ujian()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(KEK_HEX).unwrap(),
        redis::Client::open(redis_ujian()).unwrap(),
    )
    .dengan_jam(Arc::new(t0));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    let u = Uji { app, pool, su };
    let (uid, au) = u.pengguna(&["auditor"]).await;
    let nik = nik_sintetis();
    for path in [
        "/admin/v1/auditor/log/cari-nik",
        "/admin/v1/auditor/log/ekspor",
    ] {
        let (st, _, j) = u
            .json(
                Method::POST,
                path,
                Some(&au),
                Some(json!({"nik": nik, "dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "alasan": "uji tanpa kunci sintetis"})),
            )
            .await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{path}");
        assert_eq!(j["code"], "service_unavailable");
    }
    assert_eq!(
        u.jumlah_audit(uid, "cari_nik", "diizinkan").await,
        0,
        "tidak ada baris audit tanpa kunci"
    );
    assert_eq!(u.jumlah_audit(uid, "ekspor", "diizinkan").await, 0);
}

// ---------------------------------------------------------------------------
// AC-37: searchAuditAkses
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn cari_audit_menolak_rentang_panjang_dan_tanpa_nik_hmac() {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_test_writer()
        .try_init();
    let u = siapkan().await;
    let (uid, au) = u.pengguna(&["auditor"]).await;

    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/audit-akses/cari",
            Some(&au),
            Some(json!({"dari": t0() - chrono::Duration::days(40), "sampai": t0()})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["errors"][0]["loc"], json!(["sampai"]));

    let sebelum = u.jumlah_audit(uid, "lihat_audit", "diizinkan").await;
    let (st, h, j) = u
        .json(
            Method::POST,
            "/admin/v1/auditor/audit-akses/cari",
            Some(&au),
            Some(json!({"dari": t0() - chrono::Duration::days(1), "sampai": t0() + chrono::Duration::days(1)})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert!(
        !j.to_string().contains("nik_hmac"),
        "nik_hmac tidak pernah keluar"
    );
    assert_eq!(
        u.jumlah_audit(uid, "lihat_audit", "diizinkan").await,
        sebelum + 1
    );
}

// ---------------------------------------------------------------------------
// AC-38: role separation
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore]
async fn peran_bukan_auditor_403_di_keempat_operasi() {
    let u = siapkan().await;
    let (uid, pa) = u.pengguna(&["platform_admin"]).await;
    let (kode, _, nik) = u.siapkan_log().await;

    let kasus = [
        (
            "/admin/v1/auditor/log/cari-nik",
            json!({"nik": nik, "dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "alasan": "uji audit sintetis"}),
        ),
        (
            "/admin/v1/auditor/payload",
            json!({"kode_transaksi": kode.to_string(), "alasan": "uji buka payload"}),
        ),
        (
            "/admin/v1/auditor/log/ekspor",
            json!({"nik": nik, "dari": t0() - chrono::Duration::hours(1), "sampai": t0(), "alasan": "uji ekspor sintetis"}),
        ),
        (
            "/admin/v1/auditor/audit-akses/cari",
            json!({"dari": t0() - chrono::Duration::hours(1), "sampai": t0()}),
        ),
    ];
    let sebelum = u.jumlah_audit(uid, "akses_ditolak", "ditolak").await;
    for (jalur, badan) in kasus {
        let (st, _, j) = u.json(Method::POST, jalur, Some(&pa), Some(badan)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{jalur}");
        assert_eq!(j["code"], "forbidden", "{jalur}");
    }
    assert_eq!(
        u.jumlah_audit(uid, "akses_ditolak", "ditolak").await,
        sebelum + 4,
        "satu akses_ditolak per operasi auditor"
    );
}

#[tokio::test]
#[ignore]
async fn tanpa_sesi_401_di_enam_operasi() {
    let u = siapkan().await;
    let (kode, _, _nik) = u.siapkan_log().await;
    for (method, jalur) in [
        (Method::POST, "/admin/v1/log/cari".to_owned()),
        (Method::GET, format!("/admin/v1/log/{kode}")),
        (Method::POST, "/admin/v1/auditor/log/cari-nik".to_owned()),
        (Method::POST, "/admin/v1/auditor/payload".to_owned()),
        (Method::POST, "/admin/v1/auditor/log/ekspor".to_owned()),
        (
            Method::POST,
            "/admin/v1/auditor/audit-akses/cari".to_owned(),
        ),
    ] {
        let badan = if method == Method::GET {
            None
        } else {
            Some(json!({}))
        };
        let (st, _, _) = u
            .kirim(method.clone(), &jalur, None, Some(ASAL), badan)
            .await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{method} {jalur}");
    }
}

/// Item 2 (live run D3): an operator that sends a `nik` field (or a NIK-shaped value in an unknown
/// key) gets 403 `pencarian_nik_dilarang` plus one `akses_ditolak` row (ADR-0001 7.2), not a 422 field
/// error. The role and NIK check runs before the body is validated against the schema.
#[tokio::test]
#[ignore]
async fn cari_log_dengan_field_nik_403_sebelum_validasi_body() {
    let u = siapkan().await;
    let (uid, op) = u.pengguna(&["operator"]).await;
    let dari = t0() - chrono::Duration::hours(1);
    let sebelum = u.jumlah_audit(uid, "akses_ditolak", "ditolak").await;
    for badan in [
        json!({"dari": dari, "sampai": t0(), "nik": "0000000000000001"}),
        json!({"dari": dari, "sampai": t0(), "nik": "bukan-angka"}),
        json!({"dari": dari, "sampai": t0(), "NIK": 1}),
        json!({"dari": dari, "sampai": t0(), "cari": "klien 0000000000000001"}),
    ] {
        let (st, h, j) = u
            .json(
                Method::POST,
                "/admin/v1/log/cari",
                Some(&op),
                Some(badan.clone()),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{badan}: {j}");
        no_store(&h);
        assert_eq!(j["code"], "nik_search_forbidden", "{badan}");
        assert!(
            !j.to_string().contains("0000000000000001"),
            "NIK tidak dipantulkan"
        );
    }
    assert_eq!(
        u.jumlah_audit(uid, "akses_ditolak", "ditolak").await,
        sebelum + 4,
        "satu akses_ditolak per percobaan"
    );
    // An unknown key without a NIK is still an ordinary 422 and writes no audit row.
    let (st, _, j) = u
        .json(
            Method::POST,
            "/admin/v1/log/cari",
            Some(&op),
            Some(json!({"dari": dari, "sampai": t0(), "asing": "x"})),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
    assert_eq!(j["errors"][0]["loc"], json!(["asing"]));
    assert_eq!(
        u.jumlah_audit(uid, "akses_ditolak", "ditolak").await,
        sebelum + 4
    );
}

/// UUID yang memuat enam digit berurutan, dibangun eksplisit (bagian acak UUIDv7 kena ini sekitar 1
/// dari 5): bukan NIK, jadi tidak boleh memicu `pencarian_nik_dilarang`.
const UUID_ENAM_DIGIT: &str = "0193b8a2-1234-7d10-8a3f-5e6b7c123456";
const UUID_ENAM_DIGIT_2: &str = "01a1e3c1-9876-7a05-8b14-123456789012";

/// Penyaring NIK tidak boleh menembak nilai yang bertipe UUID atau timestamp RFC 3339. Filter
/// `client_id`, `queue_id`, `kode_transaksi` (UUID) dan `dari`/`sampai` (timestamp penuh digit) memberi
/// 200, tepat satu baris `cari_log`, dan TIDAK ada baris `akses_ditolak`.
#[tokio::test]
#[ignore]
async fn cari_log_uuid_dan_timestamp_dengan_banyak_digit_bukan_nik() {
    let u = siapkan().await;
    let (uid, op) = u.pengguna(&["operator"]).await;
    let dari = "2026-11-05T08:00:00.123456789+00:00";
    let sampai = "2026-11-05T10:00:00.000000000Z";

    let kasus = [
        json!({"dari": dari, "sampai": sampai}),
        json!({"dari": dari, "sampai": sampai, "client_id": UUID_ENAM_DIGIT}),
        json!({"dari": dari, "sampai": sampai, "queue_id": UUID_ENAM_DIGIT}),
        json!({"dari": dari, "sampai": sampai, "kode_transaksi": UUID_ENAM_DIGIT}),
        json!({"dari": dari, "sampai": sampai, "kode_transaksi": UUID_ENAM_DIGIT_2,
               "client_id": UUID_ENAM_DIGIT, "queue_id": UUID_ENAM_DIGIT_2}),
    ];
    let ditolak_awal = u.jumlah_audit(uid, "akses_ditolak", "ditolak").await;
    for badan in kasus {
        let cari_awal = u.jumlah_audit(uid, "cari_log", "diizinkan").await;
        let (st, _, j) = u
            .json(
                Method::POST,
                "/admin/v1/log/cari",
                Some(&op),
                Some(badan.clone()),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{badan}: {j}");
        assert_eq!(
            u.jumlah_audit(uid, "cari_log", "diizinkan").await,
            cari_awal + 1,
            "tepat satu cari_log: {badan}"
        );
    }
    assert_eq!(
        u.jumlah_audit(uid, "akses_ditolak", "ditolak").await,
        ditolak_awal,
        "tidak ada akses_ditolak palsu"
    );
}

/// NIK sungguhan tetap diblokir: di kunci `nik`, di objek bersarang, di nilai bawah kunci apa pun,
/// dan juga ketika diselipkan ke kolom yang seharusnya UUID tetapi tidak bisa di-parse sebagai UUID
/// (jadi pengecualian UUID tidak bisa dipakai sebagai jalan pintas). Tiap percobaan: 403
/// `pencarian_nik_dilarang` plus tepat satu baris `akses_ditolak`.
#[tokio::test]
#[ignore]
async fn cari_log_nik_sungguhan_tetap_403_termasuk_di_kolom_uuid_yang_tidak_sah() {
    let u = siapkan().await;
    let (uid, op) = u.pengguna(&["operator"]).await;
    let dari = "2026-11-05T08:00:00Z";
    let sampai = "2026-11-05T10:00:00Z";
    let nik = "0000000000000001";

    let kasus = [
        json!({"dari": dari, "sampai": sampai, "nik": nik}),
        json!({"dari": dari, "sampai": sampai, "NIK": 1}),
        json!({"dari": dari, "sampai": sampai, "bersarang": {"dalam": {"nik": nik}}}),
        json!({"dari": dari, "sampai": sampai, "bersarang": [{"x": format!("klien {nik}")}]}),
        json!({"dari": dari, "sampai": sampai, "cari": format!("klien {nik}")}),
        json!({"dari": dari, "sampai": sampai, "status_akses": format!("klien {nik}")}),
        json!({"dari": dari, "sampai": sampai, "kursor": "000123"}),
        // Bentuk sebagian (enam digit berurutan) pada kolom teks bebas.
        json!({"dari": dari, "sampai": sampai, "status_akses": "diizinkan 123456"}),
        // NIK di kolom yang seharusnya UUID tetapi bukan UUID: tetap diblokir.
        json!({"dari": dari, "sampai": sampai, "client_id": nik}),
        json!({"dari": dari, "sampai": sampai, "queue_id": format!("{nik}-x")}),
        json!({"dari": dari, "sampai": sampai, "kode_transaksi": nik}),
        // UUID yang disisipi digit NIK sehingga tidak lagi UUID sah.
        json!({"dari": dari, "sampai": sampai, "client_id": "0193b8a2-1234-7d10-8a3f-5e6b7c1234567890"}),
        // `dari` yang bukan timestamp sah tetapi memuat digit NIK.
        json!({"dari": nik, "sampai": sampai}),
        json!({"dari": dari, "sampai": format!("{nik}Z")}),
    ];
    let awal = u.jumlah_audit(uid, "akses_ditolak", "ditolak").await;
    for badan in &kasus {
        let (st, _, j) = u
            .json(
                Method::POST,
                "/admin/v1/log/cari",
                Some(&op),
                Some(badan.clone()),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{badan}: {j}");
        assert_eq!(j["code"], "nik_search_forbidden", "{badan}");
        assert!(
            !j.to_string().contains(nik),
            "NIK tidak dipantulkan: {badan}"
        );
    }
    assert_eq!(
        u.jumlah_audit(uid, "akses_ditolak", "ditolak").await,
        awal + kasus.len() as i64,
        "satu akses_ditolak per percobaan"
    );
}

#[tokio::test]
#[ignore]
async fn ekspor_log_operasional_csv_rbac_filter_formula_dan_audit() {
    let u = siapkan().await;
    let (uid_op, op) = u.pengguna(&["operator"]).await;
    let (_, au) = u.pengguna(&["auditor"]).await;
    let (_, pa) = u.pengguna(&["platform_admin"]).await;
    let (_, base_req_id, nik) = u.siapkan_log().await;

    // Sisipkan request + transaction_log baru dengan referensi_client formula-injection dan status 502/provider_sementara.
    let kode = Uuid::now_v7();
    let req_gagal = Uuid::now_v7();
    {
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, \
                provider_id, upstream_pool_id, provider_config_version, endpoint_config_version, mode, prioritas, \
                prioritas_efektif, status, referensi_client, metadata, received_at, attempt_count) \
             SELECT $1, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, \
                    provider_id, upstream_pool_id, 1, 1, 'sync', 1, 1, 'in_flight', '=CMD()|calc', '{}', $2, 1 \
               FROM request WHERE request_id = $3",
        )
        .bind(req_gagal)
        .bind(t0())
        .bind(base_req_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor, terjadi_at) \
             VALUES ($1, 1, NULL, 'in_flight', 'webserver', now())",
        )
        .bind(req_gagal)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO transaction_log (kode_transaksi, request_id, attempt_no, provider_id, upstream_pool_id, \
                client_id, downstream_endpoint_id, provider_config_version, endpoint_config_version, nik, \
                requested_at, responded_at, duration_ms, status_akses, provider_http_status, error_class, log_mode, worker_id) \
             SELECT $1, $2, 1, provider_id, upstream_pool_id, client_id, downstream_endpoint_id, 1, 1, $3, \
                    $4, $4, 250, 'gagal_provider', 502, 'provider_sementara', 'metadata_only', 'worker-uji' \
               FROM request WHERE request_id = $5",
        )
        .bind(kode)
        .bind(req_gagal)
        .bind(nik.as_str())
        .bind(t0())
        .bind(base_req_id)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "UPDATE request SET status = 'failed', failure_reason = 'provider_error_permanen', completed_at = $2, final_kode_transaksi = $3 WHERE request_id = $1",
        )
        .bind(req_gagal)
        .bind(t0())
        .bind(kode)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor, terjadi_at) \
             VALUES ($1, 2, 'in_flight', 'failed', 'worker', now())",
        )
        .bind(req_gagal)
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    let dari = (t0() - chrono::Duration::hours(1)).to_rfc3339();
    let sampai = (t0() + chrono::Duration::hours(1)).to_rfc3339();

    // PA ditolak 403
    let (st_pa, _, _) = u
        .json(
            Method::POST,
            "/admin/v1/log/ekspor",
            Some(&pa),
            Some(json!({"dari": dari, "sampai": sampai})),
        )
        .await;
    assert_eq!(st_pa, StatusCode::FORBIDDEN);

    // Filter diagnostik di search_log
    let (st_cari, _, j_cari) = u
        .json(
            Method::POST,
            "/admin/v1/log/cari",
            Some(&op),
            Some(json!({
                "dari": dari,
                "sampai": sampai,
                "kode_transaksi": kode.to_string(),
                "error_class": "provider_sementara",
                "provider_http_status": 502
            })),
        )
        .await;
    assert_eq!(st_cari, StatusCode::OK, "{j_cari}");
    let baris = &j_cari["baris"][0];
    assert_eq!(baris["provider_http_status"], 502);
    assert_eq!(baris["error_class"], "provider_sementara");
    assert!(baris["upstream_pool_nama"].as_str().is_some());

    // Ekspor CSV oleh operator
    let (st, hdrs, bytes) = u
        .kirim(
            Method::POST,
            "/admin/v1/log/ekspor",
            Some(&op),
            Some(ASAL),
            Some(json!({
                "dari": dari,
                "sampai": sampai,
                "kode_transaksi": kode.to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        hdrs.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()),
        Some("text/csv; charset=utf-8")
    );
    assert_eq!(
        hdrs.get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let disp = hdrs
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap();
    assert!(disp.starts_with("attachment; filename=\"transaction-log-"));

    let csv = String::from_utf8(bytes).unwrap();
    assert!(!csv.contains('\r'), "LF line endings only");
    assert!(!csv.contains(&nik), "raw NIK must never appear");
    let lines: Vec<&str> = csv.lines().collect();
    assert_eq!(lines.len(), 2, "{csv}");
    assert_eq!(
        lines[0],
        "requested_at,responded_at,duration_ms,kode_transaksi,queue_id,attempt_no,mode,client_id,client_nama,endpoint_id,upstream_pool_id,upstream_pool_nama,nik_tersamar,status_akses,provider_http_status,provider_response_code,error_class,referensi_client"
    );
    assert!(lines[1].contains("+07:00"), "WIB timestamp: {}", lines[1]);
    assert!(
        lines[1].contains("************"),
        "masked NIK: {}",
        lines[1]
    );
    assert!(
        lines[1].contains("'=CMD()|calc"),
        "formula injection protected: {}",
        lines[1]
    );

    // Audit row `ekspor_log` tercatat
    assert_eq!(u.jumlah_audit(uid_op, "ekspor_log", "diizinkan").await, 1);

    // Auditor juga boleh mengekspor
    let (st_au, _, _) = u
        .kirim(
            Method::POST,
            "/admin/v1/log/ekspor",
            Some(&au),
            Some(ASAL),
            Some(json!({"dari": dari, "sampai": sampai, "kode_transaksi": kode.to_string()})),
        )
        .await;
    assert_eq!(st_au, StatusCode::OK);

    // Rentang > 31 hari ditolak 422
    let (st_rentang, _, j_rentang) = u
        .json(
            Method::POST,
            "/admin/v1/log/ekspor",
            Some(&op),
            Some(json!({
                "dari": (t0() - chrono::Duration::days(40)).to_rfc3339(),
                "sampai": sampai,
            })),
        )
        .await;
    assert_eq!(st_rentang, StatusCode::UNPROCESSABLE_ENTITY, "{j_rentang}");

    // NIK smuggling di error_class ditolak 403
    let (st_nik, _, j_nik) = u
        .json(
            Method::POST,
            "/admin/v1/log/ekspor",
            Some(&op),
            Some(json!({
                "dari": dari,
                "sampai": sampai,
                "error_class": nik,
            })),
        )
        .await;
    assert_eq!(st_nik, StatusCode::FORBIDDEN, "{j_nik}");
    assert_eq!(j_nik["code"], "nik_search_forbidden");
}
