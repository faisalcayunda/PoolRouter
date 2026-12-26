//! `getSesi`, `perpanjangSesi` and `logout` over HTTP against a real
//! PostgreSQL (SHAA-196, ADR-0003 rev 5 §3.6f). Run by `make -C backend uji-pg`;
//! `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL`. The clock is
//! injected, so expiry is tested by moving it.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use poolrouter_core::admin::sesi::ABSOLUT_DETIK;
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::{AsalUi, TokenSesi};
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";

/// The key the tests give the limiter; also used to derive the expected Redis
/// key. Synthetic.
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";

fn redis_ujian() -> String {
    std::env::var("POOLROUTER_TEST_REDIS")
        .expect("POOLROUTER_TEST_REDIS belum diset; jalankan lewat `make -C backend uji-pg`")
}

fn pembatas(redis_url: &str) -> PembatasLogin {
    PembatasLogin::baru(redis::Client::open(redis_url).unwrap(), KUNCI_HMAC)
}

/// One admin app instance (its own `AdminState`) against the given Redis.
fn app_baru(pool: &PgPool, redis_url: &str, jam: Arc<Mutex<DateTime<Utc>>>) -> Router {
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        pembatas(redis_url),
        // Synthetic KEK; these endpoints never touch a secret.
        Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap(),
        redis::Client::open(redis_url).unwrap(),
    )
    .dengan_jam(Arc::new(move || *jam.lock().unwrap()));
    router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))))
}

struct Uji {
    app: Router,
    pool: PgPool,
    jam: Arc<Mutex<DateTime<Utc>>>,
    cookie: String,
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 4, 8, 0, 0).unwrap()
}

async fn siapkan() -> Uji {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL").expect(
        "POOLROUTER_TEST_DATABASE_URL belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let pool = PgPool::connect(&url).await.expect("database");
    let uid = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO admin_user (pengguna_id, username, password_hash) VALUES ($1, $2, 'x')",
    )
    .bind(uid)
    .bind(format!("sintetis-{}", uid.simple()))
    .execute(&pool)
    .await
    .unwrap();
    let store = SesiStore::baru(pool.clone());
    let token = TokenSesi::baru();
    store
        .terbitkan(uid, &token.hash(), Some("uji"), t0())
        .await
        .unwrap();
    let jam = Arc::new(Mutex::new(t0()));
    let app = app_baru(&pool, &redis_ujian(), jam.clone());
    Uji {
        app,
        pool,
        jam,
        cookie: format!("{COOKIE_SESI}={}", token.sebagai_b64()),
    }
}

impl Uji {
    fn maju(&self, d: Duration) {
        *self.jam.lock().unwrap() = t0() + d;
    }

    async fn kirim(
        &self,
        method: Method,
        path: &str,
        cookie: Option<&str>,
        origin: Option<&str>,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        let res = self
            .app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let (parts, body) = res.into_parts();
        let bytes = to_bytes(body, 64 * 1024).await.unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (parts.status, parts.headers, json)
    }

    async fn terakhir_aktif(&self) -> DateTime<Utc> {
        let tok = self.cookie.split('=').nth(1).unwrap().to_owned();
        let hash = TokenSesi::dari_b64(tok).unwrap().hash();
        sqlx::query_scalar(
            "SELECT terakhir_aktif_at FROM admin_session WHERE token_sha256 = decode($1, 'hex')",
        )
        .bind(hash.as_str())
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }
}

fn waktu(v: &Value, k: &str) -> DateTime<Utc> {
    v[k].as_str().unwrap().parse().unwrap()
}

const SESI: &str = "/admin/v1/auth/sesi";
const PERPANJANG: &str = "/admin/v1/auth/sesi/perpanjang";
const LOGOUT: &str = "/admin/v1/auth/logout";

#[tokio::test]
#[ignore]
async fn get_sesi_berulang_tidak_menunda_dan_respons_hanya_tiga_field() {
    let u = siapkan().await;
    for m in [5, 10, 20] {
        u.maju(Duration::minutes(m));
        let (st, h, j) = u.kirim(Method::GET, SESI, Some(&u.cookie), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(h[header::CACHE_CONTROL], "no-store");
        assert!(h.get(header::SET_COOKIE).is_none());
        let kunci: Vec<_> = j.as_object().unwrap().keys().cloned().collect();
        assert_eq!(
            {
                let mut k = kunci;
                k.sort();
                k
            },
            [
                "absolut_berakhir_pada",
                "idle_berakhir_pada",
                "waktu_server"
            ]
        );
        assert_eq!(
            waktu(&j, "idle_berakhir_pada"),
            t0() + Duration::minutes(30)
        );
    }
    assert_eq!(u.terakhir_aktif().await, t0());
    u.maju(Duration::minutes(30));
    let (st, _, j) = u.kirim(Method::GET, SESI, Some(&u.cookie), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(j["code"], "unauthenticated");
}

#[tokio::test]
#[ignore]
async fn perpanjang_menggeser_idle_tanpa_set_cookie_dan_absolut_tetap() {
    let u = siapkan().await;
    u.maju(Duration::minutes(20));
    let (st, h, j) = u
        .kirim(Method::POST, PERPANJANG, Some(&u.cookie), Some(ASAL))
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(h.get(header::SET_COOKIE).is_none());
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        waktu(&j, "idle_berakhir_pada"),
        t0() + Duration::minutes(50)
    );
    assert_eq!(
        waktu(&j, "absolut_berakhir_pada"),
        t0() + Duration::seconds(ABSOLUT_DETIK)
    );
}

#[tokio::test]
#[ignore]
async fn perpanjang_origin_asing_403_dan_terakhir_aktif_tidak_berubah() {
    let u = siapkan().await;
    u.maju(Duration::minutes(20));
    for origin in [Some("https://jahat.example"), Some("null"), None] {
        let (st, _, j) = u
            .kirim(Method::POST, PERPANJANG, Some(&u.cookie), origin)
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "origin {origin:?}");
        assert_eq!(j["code"], "invalid_origin");
    }
    assert_eq!(u.terakhir_aktif().await, t0());
}

#[tokio::test]
#[ignore]
async fn mendekati_batas_absolut_idle_sama_dengan_absolut_dan_sesudahnya_401() {
    let u = siapkan().await;
    let mut m = 25;
    while m < ABSOLUT_DETIK / 60 - 10 {
        u.maju(Duration::minutes(m));
        let (st, ..) = u
            .kirim(Method::POST, PERPANJANG, Some(&u.cookie), Some(ASAL))
            .await;
        assert_eq!(st, StatusCode::OK);
        m += 25;
    }
    u.maju(Duration::seconds(ABSOLUT_DETIK) - Duration::minutes(10));
    let (_, _, j) = u
        .kirim(Method::POST, PERPANJANG, Some(&u.cookie), Some(ASAL))
        .await;
    assert_eq!(j["idle_berakhir_pada"], j["absolut_berakhir_pada"]);

    u.maju(Duration::seconds(ABSOLUT_DETIK));
    let (st, ..) = u
        .kirim(Method::POST, PERPANJANG, Some(&u.cookie), Some(ASAL))
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[ignore]
async fn tanpa_cookie_atau_cookie_salah_401() {
    let u = siapkan().await;
    let (st, ..) = u.kirim(Method::GET, SESI, None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let asing = format!("{COOKIE_SESI}={}", TokenSesi::baru().sebagai_b64());
    let (st, ..) = u.kirim(Method::GET, SESI, Some(&asing), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, ..) = u
        .kirim(
            Method::GET,
            SESI,
            Some(&format!("{COOKIE_SESI}=pendek")),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[ignore]
async fn logout_menghapus_sesi_dan_mengakhiri_cookie() {
    let u = siapkan().await;
    let (st, ..) = u
        .kirim(
            Method::POST,
            LOGOUT,
            Some(&u.cookie),
            Some("https://jahat.example"),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    let (st, h, _) = u
        .kirim(Method::POST, LOGOUT, Some(&u.cookie), Some(ASAL))
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let sc = h[header::SET_COOKIE].to_str().unwrap();
    assert!(sc.starts_with("__Host-pr_session=;") && sc.contains("Max-Age=0"));
    assert!(sc.contains("HttpOnly") && sc.contains("Secure") && sc.contains("SameSite=Strict"));

    let (st, ..) = u.kirim(Method::GET, SESI, Some(&u.cookie), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

// ---------------------------------------------------------------- login

use poolrouter_core::admin::password::{KebijakanPassword, ParameterArgon2, hash_password};

const PASSWORD: &str = "kata-sandi-sintetis-15+";
const LOGIN: &str = "/admin/v1/auth/login";

async fn pool_super() -> PgPool {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL_SU").expect(
        "POOLROUTER_TEST_DATABASE_URL_SU belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    PgPool::connect(&url).await.expect("database (superuser)")
}

async fn pengguna_login(pool: &PgPool, aktif: bool) -> (Uuid, String) {
    let uid = Uuid::now_v7();
    let nama = format!("sintetis-{}", uid.simple());
    let hash = hash_password(PASSWORD, KebijakanPassword::f0(), ParameterArgon2::OWASP).unwrap();
    sqlx::query("INSERT INTO admin_user (pengguna_id, username, password_hash, aktif) VALUES ($1, $2, $3, $4)")
        .bind(uid)
        .bind(&nama)
        .bind(hash.as_str())
        .bind(aktif)
        .execute(pool)
        .await
        .unwrap();
    (uid, nama)
}

impl Uji {
    async fn login(
        &self,
        username: &str,
        password: &str,
        origin: Option<&str>,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let body = serde_json::json!({"username": username, "password": password}).to_string();
        self.login_mentah(body, origin).await
    }

    async fn login_mentah(
        &self,
        body: String,
        origin: Option<&str>,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(LOGIN)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        let res = self
            .app
            .clone()
            .oneshot(req.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        let (parts, body) = res.into_parts();
        let bytes = to_bytes(body, 64 * 1024).await.unwrap();
        (
            parts.status,
            parts.headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }
}

async fn jumlah_audit(su: &PgPool, uid: Option<Uuid>, hasil: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM audit_login WHERE pengguna_id IS NOT DISTINCT FROM $1 AND hasil = $2",
    )
    .bind(uid)
    .bind(hasil)
    .fetch_one(su)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore]
async fn login_berhasil_menerbitkan_cookie_yang_berlaku_dan_tercatat() {
    let u = siapkan().await;
    let su = pool_super().await;
    let (uid, nama) = pengguna_login(&u.pool, true).await;

    let (st, h, _) = u.login(&nama, PASSWORD, Some(ASAL)).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    let sc = h[header::SET_COOKIE].to_str().unwrap().to_owned();
    assert!(sc.starts_with("__Host-pr_session="));
    for bagian in ["Path=/", "HttpOnly", "Secure", "SameSite=Strict"] {
        assert!(sc.contains(bagian), "{sc}");
    }
    assert!(!sc.contains("Domain"));
    let cookie = sc.split(';').next().unwrap().to_owned();
    let (st, ..) = u.kirim(Method::GET, SESI, Some(&cookie), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(jumlah_audit(&su, Some(uid), "berhasil").await, 1);
}

#[tokio::test]
#[ignore]
async fn login_gagal_tidak_membedakan_pengguna_salah_dan_password_salah() {
    let u = siapkan().await;
    let su = pool_super().await;
    let (uid, nama) = pengguna_login(&u.pool, true).await;
    let (inaktif, nama_inaktif) = pengguna_login(&u.pool, false).await;

    let (s1, h1, j1) = u.login(&nama, "password-salah-sekali-ya", Some(ASAL)).await;
    let (s2, _, j2) = u.login("tidak-ada-orang-ini", PASSWORD, Some(ASAL)).await;
    let (s3, _, j3) = u.login(&nama_inaktif, PASSWORD, Some(ASAL)).await;
    for (st, j) in [(s1, &j1), (s2, &j2), (s3, &j3)] {
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert_eq!(j["code"], "invalid_credentials");
    }
    assert_eq!(j1, j2);
    assert!(h1.get(header::SET_COOKIE).is_none());
    assert_eq!(jumlah_audit(&su, Some(uid), "gagal").await, 1);
    assert_eq!(jumlah_audit(&su, Some(inaktif), "gagal").await, 1);
}

async fn login_pada(
    app: &Router,
    username: &str,
    password: &str,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let body = serde_json::json!({"username": username, "password": password}).to_string();
    let req = Request::builder()
        .method(Method::POST)
        .uri(LOGIN)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, ASAL)
        .body(Body::from(body))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    let bytes = to_bytes(body, 64 * 1024).await.unwrap();
    (
        parts.status,
        parts.headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn retry_after(h: &axum::http::HeaderMap) -> u64 {
    h[header::RETRY_AFTER].to_str().unwrap().parse().unwrap()
}

async fn redis_koneksi() -> redis::aio::MultiplexedConnection {
    redis::Client::open(redis_ujian())
        .unwrap()
        .get_multiplexed_async_connection()
        .await
        .unwrap()
}

#[tokio::test]
#[ignore]
async fn lima_kegagalan_mengunci_username_dan_pulih_setelah_jendela() {
    let u = siapkan().await;
    let (_, nama) = pengguna_login(&u.pool, true).await;
    for i in 0..5 {
        let (st, ..) = u.login(&nama, "password-salah-sekali-ya", Some(ASAL)).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "percobaan {i}");
    }
    // Locked: even the right password is refused, with Retry-After from PTTL.
    // The refusal is audited as `terkunci` without a user id: the limiter runs
    // before any lookup, so a known and an unknown name look the same.
    let su = pool_super().await;
    let sebelum = jumlah_audit(&su, None, "terkunci").await;
    let (st, h, j) = u.login(&nama, PASSWORD, Some(ASAL)).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(j["code"], "login_rate_limited");
    assert!((1..=900).contains(&retry_after(&h)), "{h:?}");
    assert_eq!(jumlah_audit(&su, None, "terkunci").await, sebelum + 1);
    // The window ends: the counter is gone (what Redis does when the 15 minutes pass), and login works again. The key is
    // removed directly instead of expiring it after a millisecond and sleeping: that waited on the wall clock of Redis.
    let kunci = pembatas(&redis_ujian()).kunci_redis(&nama);
    let mut c = redis_koneksi().await;
    let dihapus: i64 = redis::cmd("DEL")
        .arg(&kunci)
        .query_async(&mut c)
        .await
        .unwrap();
    assert_eq!(
        dihapus, 1,
        "kunci pembatas harus ada sebelum jendela berakhir"
    );
    let (st, ..) = u.login(&nama, PASSWORD, Some(ASAL)).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    // A success clears the count.
    let ada: i64 = redis::cmd("EXISTS")
        .arg(&kunci)
        .query_async(&mut c)
        .await
        .unwrap();
    assert_eq!(ada, 0);
}

#[tokio::test]
#[ignore]
async fn dua_instance_berbagi_redis_dan_batasnya_gabungan() {
    let a = siapkan().await;
    let b = app_baru(&a.pool, &redis_ujian(), a.jam.clone());
    let (_, nama) = pengguna_login(&a.pool, true).await;
    for i in 0..5 {
        let app = if i % 2 == 0 { &a.app } else { &b };
        let (st, ..) = login_pada(app, &nama, "password-salah-sekali-ya").await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }
    for app in [&a.app, &b] {
        let (st, _, j) = login_pada(app, &nama, PASSWORD).await;
        assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(j["code"], "login_rate_limited");
    }
}

#[tokio::test]
#[ignore]
async fn username_tak_dikenal_terkunci_dengan_respons_identik() {
    let u = siapkan().await;
    let (_, dikenal) = pengguna_login(&u.pool, true).await;
    let tak_dikenal = format!("tidak-ada-{}", Uuid::now_v7().simple());
    for nama in [&dikenal, &tak_dikenal] {
        for _ in 0..5 {
            let (st, ..) = u.login(nama, "password-salah-sekali-ya", Some(ASAL)).await;
            assert_eq!(st, StatusCode::UNAUTHORIZED);
        }
    }
    // Redis PTTL runs on Redis's own clock, not the injected one. Pin both counters to the
    // same TTL so Retry-After is exact (ceil of 600_000 ms minus a few ms is 600) instead of
    // tolerating wall-clock drift between the two lockouts.
    let mut c = redis_koneksi().await;
    let pembatas = pembatas(&redis_ujian());
    for nama in [&dikenal, &tak_dikenal] {
        let ok: i64 = redis::cmd("PEXPIRE")
            .arg(pembatas.kunci_redis(nama))
            .arg(600_000)
            .query_async(&mut c)
            .await
            .unwrap();
        assert_eq!(ok, 1, "kunci pembatas harus ada untuk {nama}");
    }
    let (s1, h1, j1) = u.login(&dikenal, PASSWORD, Some(ASAL)).await;
    let (s2, h2, j2) = u.login(&tak_dikenal, PASSWORD, Some(ASAL)).await;
    assert_eq!(
        (s1, s2),
        (StatusCode::TOO_MANY_REQUESTS, StatusCode::TOO_MANY_REQUESTS)
    );
    assert_eq!(j1, j2);
    assert_eq!((retry_after(&h1), retry_after(&h2)), (600, 600));
}

#[tokio::test]
#[ignore]
async fn redis_mati_login_503_tanpa_sesi_dan_tanpa_verifikasi() {
    let u = siapkan().await;
    let mati = app_baru(&u.pool, "redis://127.0.0.1:1/", u.jam.clone());
    let (uid, nama) = pengguna_login(&u.pool, true).await;
    let (st, h, j) = login_pada(&mati, &nama, PASSWORD).await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(j["code"], "service_unavailable");
    assert!(h.get(header::SET_COOKIE).is_none());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_session WHERE pengguna_id = $1")
        .bind(uid)
        .fetch_one(&u.pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
    // The same user logs in fine on a working instance: the 503 was Redis, not the user.
    let (st, ..) = login_pada(&u.app, &nama, PASSWORD).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
}

#[tokio::test]
#[ignore]
async fn redis_tidak_menyimpan_username_mentah() {
    let u = siapkan().await;
    let nama = format!("rahasia-{}", Uuid::now_v7().simple());
    u.login(&nama, "password-salah-sekali-ya", Some(ASAL)).await;
    let mut c = redis_koneksi().await;
    let mut kursor = 0u64;
    let mut ditemukan = Vec::new();
    loop {
        let (next, kunci): (u64, Vec<String>) = redis::cmd("SCAN")
            .arg(kursor)
            .arg("COUNT")
            .arg(1000)
            .query_async(&mut c)
            .await
            .unwrap();
        ditemukan.extend(kunci);
        if next == 0 {
            break;
        }
        kursor = next;
    }
    assert!(!ditemukan.is_empty());
    assert!(
        ditemukan.iter().all(|k| !k.contains("rahasia")),
        "{ditemukan:?}"
    );
    let ada = ditemukan.contains(&pembatas(&redis_ujian()).kunci_redis(&nama));
    assert!(ada, "kunci HMAC username harus ada");
}

#[tokio::test]
#[ignore]
async fn login_origin_asing_403_dan_body_salah_422_tanpa_sesi() {
    let u = siapkan().await;
    let (uid, nama) = pengguna_login(&u.pool, true).await;
    for origin in [Some("https://jahat.example"), None] {
        let (st, _, j) = u.login(&nama, PASSWORD, origin).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(j["code"], "invalid_origin");
    }
    let (st, _, j) = u.login_mentah("{\"username\": 5}".into(), Some(ASAL)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["code"], "validation_error");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_session WHERE pengguna_id = $1")
        .bind(uid)
        .fetch_one(&u.pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

// ---------------------------------------------------------------- me / preferensi

const ME: &str = "/admin/v1/auth/me";
const PREFERENSI: &str = "/admin/v1/auth/me/preferensi";

impl Uji {
    async fn pengguna_id(&self) -> Uuid {
        let tok = self.cookie.split('=').nth(1).unwrap().to_owned();
        let hash = TokenSesi::dari_b64(tok).unwrap().hash();
        sqlx::query_scalar(
            "SELECT pengguna_id FROM admin_session WHERE token_sha256 = decode($1, 'hex')",
        )
        .bind(hash.as_str())
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    async fn patch(
        &self,
        cookie: Option<&str>,
        origin: Option<&str>,
        body: &str,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let mut req = Request::builder()
            .method(Method::PATCH)
            .uri(PREFERENSI)
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        let res = self
            .app
            .clone()
            .oneshot(req.body(Body::from(body.to_owned())).unwrap())
            .await
            .unwrap();
        let (parts, body) = res.into_parts();
        let bytes = to_bytes(body, 64 * 1024).await.unwrap();
        (
            parts.status,
            parts.headers,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn bahasa(&self, uid: Uuid) -> Option<String> {
        sqlx::query_scalar("SELECT bahasa_ui FROM admin_user WHERE pengguna_id = $1")
            .bind(uid)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }
}

#[tokio::test]
#[ignore]
async fn get_me_memuat_identitas_peran_dan_bahasa_ui() {
    let u = siapkan().await;
    let uid = u.pengguna_id().await;
    let (st, _, j) = u.kirim(Method::GET, ME, Some(&u.cookie), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["pengguna_id"], uid.to_string());
    assert_eq!(j["peran"], serde_json::json!([]));
    assert!(
        j.get("bahasa_ui").is_none(),
        "belum diatur: field tidak ada"
    );
    assert!(j.get("client_id").is_none());

    sqlx::query(
        "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) VALUES ($1, 'platform_admin', $1)",
    )
    .bind(uid)
    .execute(&u.pool)
    .await
    .unwrap();
    u.patch(Some(&u.cookie), Some(ASAL), r#"{"bahasa_ui":"en"}"#)
        .await;
    let (_, _, j) = u.kirim(Method::GET, ME, Some(&u.cookie), None).await;
    assert_eq!(j["peran"], serde_json::json!(["platform_admin"]));
    assert_eq!(j["bahasa_ui"], "en");

    let (st, ..) = u.kirim(Method::GET, ME, None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[ignore]
async fn patch_preferensi_sukses_tanpa_menyentuh_sesi_dan_tanpa_audit_akses() {
    let u = siapkan().await;
    let su = pool_super().await;
    let uid = u.pengguna_id().await;
    u.maju(Duration::minutes(10));

    let (st, h, j) = u
        .patch(Some(&u.cookie), Some(ASAL), r#"{"bahasa_ui":"en"}"#)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(h[header::CACHE_CONTROL], "no-store");
    assert!(h.get(header::SET_COOKIE).is_none());
    assert_eq!(j, serde_json::json!({"bahasa_ui": "en"}));
    assert_eq!(u.bahasa(uid).await.as_deref(), Some("en"));
    // The session was not touched: idle still counts from login.
    assert_eq!(u.terakhir_aktif().await, t0());
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE pengguna_id = $1")
        .bind(uid)
        .fetch_one(&su)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
#[ignore]
async fn patch_preferensi_ditolak_tanpa_sesi_origin_asing_dan_nilai_salah() {
    let u = siapkan().await;
    let uid = u.pengguna_id().await;

    let (st, ..) = u.patch(None, Some(ASAL), r#"{"bahasa_ui":"en"}"#).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    for origin in [Some("https://jahat.example"), None] {
        let (st, _, j) = u
            .patch(Some(&u.cookie), origin, r#"{"bahasa_ui":"en"}"#)
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(j["code"], "invalid_origin");
    }
    // Well-formed JSON that fails validation is 422; a syntax error is 400 (RFC 9110).
    for badan in [r#"{"bahasa_ui":"fr"}"#, r#"{}"#] {
        let (st, _, j) = u.patch(Some(&u.cookie), Some(ASAL), badan).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{badan}");
        assert_eq!(j["code"], "validation_error");
    }
    let (st, _, j) = u.patch(Some(&u.cookie), Some(ASAL), "bukan json").await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "sintaks rusak");
    assert_eq!(j["code"], "validation_error");
    assert_eq!(u.bahasa(uid).await, None);
}

#[tokio::test]
#[ignore]
async fn patch_preferensi_tidak_bisa_mengubah_pengguna_lain() {
    let u = siapkan().await;
    let (lain, _) = pengguna_login(&u.pool, true).await;
    // Any attempt to name another user is an unknown field, hence 422.
    let badan = format!(r#"{{"bahasa_ui":"en","pengguna_id":"{lain}"}}"#);
    let (st, ..) = u.patch(Some(&u.cookie), Some(ASAL), &badan).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(u.bahasa(lain).await, None);
    // And a valid call changes only the caller.
    u.patch(Some(&u.cookie), Some(ASAL), r#"{"bahasa_ui":"en"}"#)
        .await;
    assert_eq!(u.bahasa(lain).await, None);
}

/// Item 2: on `POST /admin/v1/auth/login` (valid Origin, no session) a JSON syntax error is 400, a
/// body that is not `application/json` is 415, well-formed JSON of the wrong shape is 422 naming the
/// field, and every answer is problem+json with no echoed input.
#[tokio::test]
#[ignore]
async fn login_status_penolakan_body_sesuai_rfc_9110() {
    let u = siapkan().await;

    async fn kirim(u: &Uji, ctype: Option<&str>, body: &str) -> (StatusCode, String, Value) {
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(LOGIN)
            .header(header::ORIGIN, ASAL);
        if let Some(c) = ctype {
            req = req.header(header::CONTENT_TYPE, c);
        }
        let res = u
            .app
            .clone()
            .oneshot(req.body(Body::from(body.to_owned())).unwrap())
            .await
            .unwrap();
        let (parts, b) = res.into_parts();
        let bytes = to_bytes(b, 64 * 1024).await.unwrap();
        let ct = parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        (
            parts.status,
            ct,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    // `{bad` is a syntax error.
    let (st, ct, j) = kirim(&u, Some("application/json"), "{bad").await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{j}");
    assert_eq!(ct, "application/problem+json");
    assert_eq!(j["code"], "validation_error");
    assert_eq!(j["title"], "Bad Request");

    // Wrong media type.
    let (st, ct, j) = kirim(&u, Some("text/plain"), r#"{"username":"a","password":"b"}"#).await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{j}");
    assert_eq!(ct, "application/problem+json");
    assert_eq!(j["title"], "Unsupported Media Type");

    // No Content-Type at all is the same wrong media type.
    let (st, _, _) = kirim(&u, None, r#"{"username":"a","password":"b"}"#).await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // Well-formed JSON of the wrong shape: 422 naming the field, never the value.
    let (st, _, j) = kirim(
        &u,
        Some("application/json"),
        r#"{"username":"a","extra":"RAHASIA-9"}"#,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
    assert!(!j.to_string().contains("RAHASIA-9"));
    assert_eq!(j["code"], "validation_error");
}
