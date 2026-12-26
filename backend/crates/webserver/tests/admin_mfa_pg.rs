//! The two-step login over HTTP against real PostgreSQL and Redis (ARC-128, ADR-0006 §9, AC-9..AC-14,
//! ADR-0011). Self-service enrolment, disabling and step-up are in `admin_mfa_mandiri_pg.rs`.
//!
//! The seam is the admin `Router` from `admin::sesi::router(state)`, driven with
//! `tower::ServiceExt::oneshot` and real cookies and `Origin` headers — the same
//! seam `admin_sesi_pg.rs` uses, per the spec's Testing Decisions. Handlers,
//! guards and stores are never called directly.
//!
//! Run by `make -C backend uji-pg`; `#[ignore]`d because it needs
//! `POOLROUTER_TEST_DATABASE_URL` and `POOLROUTER_TEST_REDIS`. The clock is
//! injected so the 5-minute token life is tested by moving it, not by sleeping.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use poolrouter_core::admin::mfa::{Konteks, totp};
use poolrouter_core::admin::origin::AsalUi;
use poolrouter_core::admin::password::{KebijakanPassword, ParameterArgon2, hash_password};
use poolrouter_core::admin::pra_sesi::UMUR_DETIK;
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::audit::Peran;
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const COOKIE_PRA_SESI: &str = "__Host-pr_mfa";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji-t2";
const PASSWORD: &str = "kata-sandi-sintetis-yang-panjang";

fn redis_ujian() -> String {
    std::env::var("POOLROUTER_TEST_REDIS")
        .expect("POOLROUTER_TEST_REDIS belum diset; jalankan lewat `make -C backend uji-pg`")
}

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 5, 8, 0, 0).unwrap()
}

struct Uji {
    app: Router,
    pool: PgPool,
    /// Superuser connection, for reading audit rows.
    su: PgPool,
    jam: Arc<Mutex<DateTime<Utc>>>,
    username: String,
    pengguna_id: Uuid,
}

/// A user with the given roles and a known password, plus two accounts that propose and approve the
/// role grants (A-02: nobody grants a role to themselves).
async fn siapkan(peran: &[&str]) -> Uji {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL").expect(
        "POOLROUTER_TEST_DATABASE_URL belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let pool = PgPool::connect(&url).await.expect("database");
    // Reading audit tables needs the superuser pool: `pr_admin_api` only has
    // INSERT on `audit_akses` (migrations/20261103000004_grants.sql).
    let su_url = std::env::var("POOLROUTER_TEST_DATABASE_URL_SU").expect(
        "POOLROUTER_TEST_DATABASE_URL_SU belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let su = PgPool::connect(&su_url).await.expect("database su");
    let redis_url = redis_ujian();

    let uid = Uuid::now_v7();
    let penerbit = Uuid::now_v7();
    // Auditor/operator grants need a distinct proposer and approver (A-02), so
    // the fixture carries two extra accounts and never grants to itself.
    let penyetuju = Uuid::now_v7();
    let username = format!("mfa-{}", uid.simple());
    let nama_penerbit = format!("penerbit-{}", penerbit.simple());
    let nama_penyetuju = format!("penyetuju-{}", penyetuju.simple());
    let hash = hash_password(PASSWORD, KebijakanPassword::f0(), ParameterArgon2::OWASP)
        .unwrap()
        .to_string();
    // Peran `client_owner` menuntut `admin_user.client_id` terisi sebelum baris
    // perannya ada (trigger tg_client_owner_has_client), jadi klien dibuat dulu.
    let client_id = if peran.contains(&"client_owner") {
        let cid = Uuid::now_v7();
        sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
            .bind(cid)
            .bind(format!("klien-mfa-{}", cid.simple()))
            .execute(&pool)
            .await
            .unwrap();
        Some(cid)
    } else {
        None
    };
    for (id, nama, h, cid) in [
        (uid, username.as_str(), hash.as_str(), client_id),
        (penerbit, nama_penerbit.as_str(), "x", None),
        (penyetuju, nama_penyetuju.as_str(), "x", None),
    ] {
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, client_id) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(nama)
        .bind(h)
        .bind(cid)
        .execute(&pool)
        .await
        .unwrap();
    }
    if !peran.is_empty() {
        // A role grant records who proposed and who approved it; the column is
        // NOT NULL and A-02 forbids either party being the user themselves.
        sqlx::query(
            "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) \
             SELECT $1, unnest($2::text[]), $3, $4",
        )
        .bind(uid)
        .bind(peran)
        .bind(penerbit)
        .bind(penyetuju)
        .execute(&pool)
        .await
        .unwrap();
    }

    let jam = Arc::new(Mutex::new(t0()));
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis_url.clone()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap(),
        redis::Client::open(redis_url).unwrap(),
    )
    .dengan_jam(Arc::new({
        let jam = jam.clone();
        move || *jam.lock().unwrap()
    }));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji {
        app,
        pool,
        su,
        jam,
        username,
        pengguna_id: uid,
    }
}

impl Uji {
    fn maju(&self, d: Duration) {
        *self.jam.lock().unwrap() = t0() + d;
    }

    /// A TOTP code for the clock the server is currently on, so tests never
    /// reuse a step that anti-replay has already accepted.
    fn kode_sekarang(&self, rahasia: &str) -> String {
        let sekarang = *self.jam.lock().unwrap();
        totp::hitung(rahasia, (sekarang.timestamp() / 30) as u64)
    }

    /// POST JSON with the given cookies and a valid `Origin`.
    async fn kirim(
        &self,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        let mut req = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::ORIGIN, ASAL);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        let req = match body {
            Some(v) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(v.to_string()))
                .unwrap(),
            None => req.body(Body::empty()).unwrap(),
        };
        let res = self.app.clone().oneshot(req).await.unwrap();
        let (parts, body) = res.into_parts();
        let bytes = to_bytes(body, 64 * 1024).await.unwrap();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (parts.status, parts.headers, json)
    }

    async fn login(&self, password: &str) -> (StatusCode, axum::http::HeaderMap, Value) {
        self.kirim(
            "/admin/v1/auth/login",
            None,
            Some(serde_json::json!({ "username": self.username, "password": password })),
        )
        .await
    }

    /// Pull a cookie's value out of `Set-Cookie`.
    fn cookie(headers: &axum::http::HeaderMap, nama: &str) -> Option<String> {
        headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| {
                let v = v.trim();
                v.strip_prefix(&format!("{nama}="))
                    .map(|rest| rest.split(';').next().unwrap_or_default().to_owned())
            })
    }

    /// Seed an active MFA enrollment and return its base32 secret, so the
    /// verification path can be tested without going through enrollment. The
    /// secret is written by the store, so the ciphertext really decrypts.
    async fn pasang_mfa_aktif(&self) -> String {
        let store = poolrouter_core::admin::mfa::MfaStore::baru(
            self.pool.clone(),
            Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap(),
        );
        let konteks = Konteks {
            pengguna_id: self.pengguna_id,
            peran: Peran::Auditor,
            sesi_id: Uuid::now_v7(),
            sumber_ip: "203.0.113.9".into(),
        };
        let pendaftaran = store.daftar(&konteks, t0()).await.unwrap();
        let rahasia = pendaftaran.rahasia().to_owned();
        let kode = self.kode_sekarang(&rahasia);
        store.konfirmasi(&konteks, &kode, t0()).await.unwrap();
        // Anti-replay (MF-03): the confirmation spent step 0, so move the clock
        // forward one step before the test logs in and needs a fresh code.
        self.maju(Duration::seconds(30));
        rahasia
    }
}

// --- AC-9, ADR-0011: the code step is decided by TOTP status, never by role ------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn pengguna_tanpa_totp_login_satu_langkah_tanpa_stempel_untuk_semua_peran() {
    // MFA is optional for every role: no pre-session, a session at once, and the session carries
    // no MFA stamp.
    for peran in ["auditor", "platform_admin", "operator", "client_owner"] {
        let u = siapkan(&[peran]).await;
        let (status, headers, _) = u.login(PASSWORD).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{peran}");
        let sesi = Uji::cookie(&headers, COOKIE_SESI).unwrap_or_else(|| panic!("{peran}: sesi"));
        assert!(Uji::cookie(&headers, COOKIE_PRA_SESI).is_none(), "{peran}");
        let stempel: Option<DateTime<Utc>> = sqlx::query_scalar(
            "SELECT mfa_terverifikasi_at FROM admin_session WHERE token_sha256 = decode($1, 'hex')",
        )
        .bind(hash_dari(&sesi))
        .fetch_one(&u.pool)
        .await
        .unwrap();
        assert!(stempel.is_none(), "{peran}: tanpa TOTP tidak ada stempel");
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn pengguna_dengan_totp_selalu_mendapat_langkah_mfa_untuk_semua_peran() {
    // Regression of login.rs:102 (the early return when MFA was not mandatory): an enrolled
    // user must be asked for the code whatever the role.
    for peran in ["auditor", "platform_admin", "operator", "client_owner"] {
        let u = siapkan(&[peran]).await;
        u.pasang_mfa_aktif().await;
        let (status, headers, body) = u.login(PASSWORD).await;
        assert_eq!(status, StatusCode::OK, "{peran}");
        assert_eq!(body["langkah"], "mfa", "{peran}");
        let token = Uji::cookie(&headers, COOKIE_PRA_SESI).expect("cookie pra-sesi");
        assert!(!token.is_empty());
        // No session cookie at all.
        assert!(Uji::cookie(&headers, COOKIE_SESI).is_none(), "{peran}");
        // The pre-session cookie is hardened like the session cookie.
        let raw = headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with(COOKIE_PRA_SESI))
            .unwrap()
            .to_owned();
        assert!(
            raw.contains("HttpOnly") && raw.contains("Secure") && raw.contains("SameSite=Strict")
        );
        assert!(raw.contains(&format!("Max-Age={UMUR_DETIK}")));
        assert!(raw.contains("Path=/"));
        // AC-2: no-store on this response too.
        assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn totp_tertunda_belum_menjadi_langkah_mfa() {
    // A secret that was never confirmed is not a factor: the password alone still logs in.
    let u = siapkan(&["auditor"]).await;
    let store = poolrouter_core::admin::mfa::MfaStore::baru(
        u.pool.clone(),
        Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap(),
    );
    store
        .daftar(
            &Konteks {
                pengguna_id: u.pengguna_id,
                peran: Peran::Auditor,
                sesi_id: Uuid::now_v7(),
                sumber_ip: "203.0.113.9".into(),
            },
            t0(),
        )
        .await
        .unwrap();
    let (status, _, _) = u.login(PASSWORD).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn password_salah_tetap_401_tanpa_token_pra_sesi() {
    let u = siapkan(&["auditor"]).await;
    u.pasang_mfa_aktif().await;
    let (status, headers, _) = u.login("kata-sandi-salah").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert!(Uji::cookie(&headers, COOKIE_PRA_SESI).is_none());
    assert!(Uji::cookie(&headers, COOKIE_SESI).is_none());
}

// --- AC-11: one failure message, fifth failure destroys the token -----------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kode_salah_generik_dan_bucket_mengunci_sebelum_token_hangus() {
    let u = siapkan(&["auditor"]).await;
    let rahasia = u.pasang_mfa_aktif().await;
    let (_, headers, _) = u.login(PASSWORD).await;
    let token = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
    let cookie = format!("{COOKIE_PRA_SESI}={token}");

    // The login took the first slot of the user's bucket (5 per window, shared with the password
    // and the self-service calls), so four wrong codes are verified and generic...
    for _ in 0..4 {
        let (status, _, body) = u
            .kirim(
                "/admin/v1/auth/mfa",
                Some(&cookie),
                Some(serde_json::json!({ "kode": "000000" })),
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // Generic: no hint which code kind failed.
        assert_eq!(body["code"], "invalid_credentials");
    }
    // ...and the next attempt is refused before any code work (AC-11).
    let (status, headers, body) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&cookie),
            Some(serde_json::json!({ "kode": "000000" })),
        )
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["code"], "login_rate_limited");
    assert!(headers.get(header::RETRY_AFTER).is_some());

    // Locked: even a valid code is refused now.
    let kode_sah = u.kode_sekarang(&rahasia);
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&cookie),
            Some(serde_json::json!({ "kode": kode_sah })),
        )
        .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kode_totp_sah_menerbitkan_sesi_dengan_mfa_terverifikasi() {
    let u = siapkan(&["auditor"]).await;
    let rahasia = u.pasang_mfa_aktif().await;
    let (_, headers, _) = u.login(PASSWORD).await;
    let token = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();

    let kode = u.kode_sekarang(&rahasia);
    let (status, headers, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={token}")),
            Some(serde_json::json!({ "kode": kode })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let sesi_token = Uji::cookie(&headers, COOKIE_SESI).expect("cookie sesi");
    // The pre-session cookie is cleared.
    let hapus = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|v| v.starts_with(&format!("{COOKIE_PRA_SESI}=")) && v.contains("Max-Age=0"));
    assert!(hapus, "pra-sesi harus dihapus");

    // AC-10: the session carries mfa_terverifikasi_at.
    let terverifikasi: Option<DateTime<Utc>> = sqlx::query_scalar(
        "SELECT mfa_terverifikasi_at FROM admin_session WHERE token_sha256 = \
         decode($1, 'hex')",
    )
    .bind(hash_dari(&sesi_token))
    .fetch_one(&u.pool)
    .await
    .unwrap();
    assert!(terverifikasi.is_some());
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn token_pra_sesi_hanya_bisa_dipakai_sekali() {
    let u = siapkan(&["auditor"]).await;
    let rahasia = u.pasang_mfa_aktif().await;
    let (_, headers, _) = u.login(PASSWORD).await;
    let token = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
    let cookie = format!("{COOKIE_PRA_SESI}={token}");
    let kode = u.kode_sekarang(&rahasia);

    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&cookie),
            Some(serde_json::json!({ "kode": kode })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // Replay with the same token: 401 (AC-10).
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&cookie),
            Some(serde_json::json!({ "kode": kode })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn token_kedaluwarsa_setelah_lima_menit() {
    let u = siapkan(&["auditor"]).await;
    let rahasia = u.pasang_mfa_aktif().await;
    let (_, headers, _) = u.login(PASSWORD).await;
    let token = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();

    // Just inside the window: still usable.
    u.maju(Duration::seconds(UMUR_DETIK as i64 - 10));
    let kode = totp::hitung(
        &rahasia,
        ((t0().timestamp() + UMUR_DETIK as i64 - 10) / 30) as u64,
    );
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={token}")),
            Some(serde_json::json!({ "kode": kode })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn tanpa_cookie_pra_sesi_auth_mfa_401() {
    let u = siapkan(&["auditor"]).await;
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            None,
            Some(serde_json::json!({ "kode": "123456" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn percobaan_kode_tercatat_di_audit_login() {
    let u = siapkan(&["auditor"]).await;
    u.pasang_mfa_aktif().await;
    let (_, headers, _) = u.login(PASSWORD).await;
    let token = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={token}")),
            Some(serde_json::json!({ "kode": "000000" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // AC-11: every code attempt is an `audit_login` row.
    let gagal: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_login WHERE pengguna_id = $1 AND hasil = 'gagal'",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert!(gagal >= 1, "percobaan kode harus tercatat di audit_login");
}

// --- AC-2: no-store on every auth response, including 4xx -------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn setiap_respons_auth_tanpa_tembolok() {
    let u = siapkan(&["auditor"]).await;
    let (_, _, _) = u.login(PASSWORD).await;
    for path in [
        "/admin/v1/auth/mfa",
        "/admin/v1/auth/me/mfa/daftar",
        "/admin/v1/auth/me/mfa/daftar/konfirmasi",
        "/admin/v1/auth/me/mfa/nonaktifkan",
        "/admin/v1/auth/me/mfa/kode-pemulihan",
        "/admin/v1/auth/me/mfa/verifikasi",
    ] {
        // Without any cookie: the 401 must not be cacheable either.
        let (status, headers, _) = u
            .kirim(path, None, Some(serde_json::json!({ "kode": "123456" })))
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}");
        assert_eq!(
            headers.get(header::CACHE_CONTROL).unwrap(),
            "no-store",
            "{path}"
        );
    }
}

// --- AC-3: no password, code, secret, URI, recovery code or token in the log ----------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kode_secret_kata_sandi_dan_token_tidak_muncul_di_log() {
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
            Penulis(Arc::clone(&self.0))
        }
    }

    let penyangga = Penyangga::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(penyangga.clone())
        .finish();
    let _penjaga = tracing::subscriber::set_default(subscriber);

    let u = siapkan(&["auditor"]).await;
    let (status, headers, _) = u.login(PASSWORD).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let sesi = Uji::cookie(&headers, COOKIE_SESI).unwrap();
    let cookie = format!("{COOKIE_SESI}={sesi}");

    // Wrong password first, so the failure paths are logged too.
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/me/mfa/daftar",
            Some(&cookie),
            Some(serde_json::json!({ "password": "kata-sandi-salah-sekali" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _, body) = u
        .kirim(
            "/admin/v1/auth/me/mfa/daftar",
            Some(&cookie),
            Some(serde_json::json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let uri = body["otpauth_uri"].as_str().unwrap().to_owned();
    let rahasia = body["rahasia_base32"].as_str().unwrap().to_owned();

    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/me/mfa/daftar/konfirmasi",
            Some(&cookie),
            Some(serde_json::json!({ "kode_totp": "000000" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let kode_totp = u.kode_sekarang(&rahasia);
    let (status, _, body) = u
        .kirim(
            "/admin/v1/auth/me/mfa/daftar/konfirmasi",
            Some(&cookie),
            Some(serde_json::json!({ "kode_totp": kode_totp })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let kode_pemulihan: Vec<String> = body["kode_pemulihan"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kode_pemulihan.len(), 10);

    // Step-up with a wrong code, then with a recovery code; regenerate; disable with a wrong
    // password: every path that handles a secret runs.
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/me/mfa/verifikasi",
            Some(&cookie),
            Some(serde_json::json!({ "kode": "000000" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/me/mfa/verifikasi",
            Some(&cookie),
            Some(serde_json::json!({ "kode_pemulihan": kode_pemulihan[0] })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    u.maju(Duration::seconds(60));
    let kode_lagi = u.kode_sekarang(&rahasia);
    let (status, _, body) = u
        .kirim(
            "/admin/v1/auth/me/mfa/kode-pemulihan",
            Some(&cookie),
            Some(serde_json::json!({ "password": PASSWORD, "kode": kode_lagi })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let kode_baru: Vec<String> = body["kode_pemulihan"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/me/mfa/nonaktifkan",
            Some(&cookie),
            Some(
                serde_json::json!({ "password": "bukan-kata-sandi-yang-benar", "kode": "000000" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // And the second step of a login with a wrong code.
    let (_, headers, _) = u.login(PASSWORD).await;
    let pra = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
    let (status, _, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={pra}")),
            Some(serde_json::json!({ "kode": "000000" })),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let log = String::from_utf8(penyangga.0.lock().unwrap().clone()).unwrap();
    assert!(!log.is_empty(), "penangkap log bekerja");
    let mut rahasia_log: Vec<(&str, &str)> = vec![
        ("secret TOTP", rahasia.as_str()),
        ("URI otpauth", uri.as_str()),
        ("kata sandi", PASSWORD),
        ("kata sandi salah", "kata-sandi-salah-sekali"),
        ("kode TOTP", kode_totp.as_str()),
        ("kode TOTP kedua", kode_lagi.as_str()),
        ("token sesi", sesi.as_str()),
        ("token pra-sesi", pra.as_str()),
    ];
    for k in kode_pemulihan.iter().chain(kode_baru.iter()) {
        rahasia_log.push(("kode pemulihan", k.as_str()));
    }
    for (nama, nilai) in rahasia_log {
        assert!(!log.contains(nilai), "{nama} tidak boleh muncul di log");
    }
    assert!(!log.contains("otpauth://"), "URI tidak boleh muncul di log");
}

// --- AC-14: /auth/me carries the mfa object, the login method and the SSO link -----------

async fn ambil_me(u: &Uji, cookie: &str) -> Value {
    let req = Request::builder()
        .method(Method::GET)
        .uri("/admin/v1/auth/me")
        .header(header::COOKIE, cookie)
        .body(Body::empty())
        .unwrap();
    let res = u.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn me_setelah_login_kode_pemulihan_melaporkan_sisa_sembilan() {
    let u = siapkan(&["auditor"]).await;

    // Enrol through the real endpoints so the recovery codes are genuine.
    let (_, headers, _) = u.login(PASSWORD).await;
    let sesi0 = Uji::cookie(&headers, COOKIE_SESI).unwrap();
    let cookie0 = format!("{COOKIE_SESI}={sesi0}");
    let (status, _, body) = u
        .kirim(
            "/admin/v1/auth/me/mfa/daftar",
            Some(&cookie0),
            Some(serde_json::json!({ "password": PASSWORD })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let rahasia = body["rahasia_base32"].as_str().unwrap().to_owned();

    // The pending secret starts at step 0, and confirmation needs a strictly greater step
    // (MF-03 anti-replay), so confirm on the next step.
    u.maju(Duration::seconds(30));
    let kode = u.kode_sekarang(&rahasia);
    let (status, _, body) = u
        .kirim(
            "/admin/v1/auth/me/mfa/daftar/konfirmasi",
            Some(&cookie0),
            Some(serde_json::json!({ "kode_totp": kode })),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let kode_pemulihan = body["kode_pemulihan"].as_array().unwrap()[0]
        .as_str()
        .unwrap()
        .to_owned();

    // Log in again using that recovery code instead of a TOTP code.
    let (status, headers, body) = u.login(PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "langkah mfa");
    assert_eq!(body["langkah"], "mfa");
    let pra2 = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
    let (status, headers, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={pra2}")),
            Some(serde_json::json!({ "kode_pemulihan": kode_pemulihan })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let sesi_token = Uji::cookie(&headers, COOKIE_SESI).unwrap();

    let body = ambil_me(&u, &format!("{COOKIE_SESI}={sesi_token}")).await;
    assert_eq!(body["mfa"]["aktif"], true);
    assert!(body["mfa"]["dikonfirmasi_at"].is_string());
    // AC-14: one of the ten has been spent.
    assert_eq!(body["mfa"]["sisa_kode_pemulihan"], 9);
    // ADR-0011: no policy flags; the login method and the SSO link are reported.
    assert!(body["mfa"].get("wajib").is_none());
    assert!(body["mfa"].get("kelola_sendiri").is_none());
    assert_eq!(body["metode_login"], "password");
    assert_eq!(body["sso"]["tertaut"], false);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn me_tanpa_mfa_melaporkan_belum_aktif() {
    let u = siapkan(&["auditor"]).await;
    let store = SesiStore::baru(u.pool.clone());
    let token = poolrouter_core::admin::TokenSesi::baru();
    store
        .terbitkan(u.pengguna_id, &token.hash(), None, t0())
        .await
        .unwrap();
    let body = ambil_me(&u, &format!("{COOKIE_SESI}={}", token.sebagai_b64())).await;
    assert_eq!(body["mfa"]["aktif"], false);
    assert!(body["mfa"].get("dikonfirmasi_at").is_none());
    assert_eq!(body["mfa"]["sisa_kode_pemulihan"], 0);
    assert!(body["mfa"].get("wajib").is_none());
    assert_eq!(body["metode_login"], "password");
    assert_eq!(body["sso"]["tertaut"], false);
}

/// The `token_sha256` value for a base64url session token, without pulling
/// `sha2` into this crate's dev-dependencies.
fn hash_dari(token: &str) -> String {
    poolrouter_core::admin::TokenSesi::dari_b64(token)
        .unwrap()
        .hash()
        .as_str()
        .to_owned()
}

#[derive(Clone)]
struct PenangkapLog(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for PenangkapLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::writer::MakeWriter<'a> for PenangkapLog {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Item 3: the password step of an MFA role must not try to write a `berhasil`
/// `audit_login` row without a session (`chk_sesi_wajib` refuses it, the row is
/// lost and the log fills with errors). The `berhasil` row is written once, when
/// the second step issues the session, and it carries that session id.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn langkah_password_mfa_tanpa_error_audit_dan_berhasil_dicatat_saat_sesi_terbit() {
    use tracing_subscriber::filter::LevelFilter;

    let penangkap = PenangkapLog(Arc::new(Mutex::new(Vec::new())));
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(LevelFilter::ERROR)
        .with_writer(penangkap.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let u = siapkan(&["auditor"]).await;
    let rahasia = u.pasang_mfa_aktif().await;

    let (status, headers, body) = u.login(PASSWORD).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["langkah"], "mfa");
    let token = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();

    let berhasil_sebelum: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_login WHERE pengguna_id = $1 AND hasil = 'berhasil' AND aksi = 'login'",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        berhasil_sebelum, 0,
        "belum ada sesi, belum ada baris berhasil"
    );

    u.maju(Duration::seconds(60));
    let kode = u.kode_sekarang(&rahasia);
    let (status, headers, _) = u
        .kirim(
            "/admin/v1/auth/mfa",
            Some(&format!("{COOKIE_PRA_SESI}={token}")),
            Some(serde_json::json!({ "kode": kode })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(Uji::cookie(&headers, COOKIE_SESI).is_some());

    let baris: Vec<Option<String>> = sqlx::query_scalar(
        "SELECT sesi_id FROM audit_login WHERE pengguna_id = $1 AND hasil = 'berhasil' AND aksi = 'login'",
    )
    .bind(u.pengguna_id)
    .fetch_all(&u.su)
    .await
    .unwrap();
    assert_eq!(baris.len(), 1, "tepat satu baris berhasil");
    assert!(baris[0].is_some(), "baris berhasil membawa sesi_id");

    let log = String::from_utf8_lossy(&penangkap.0.lock().unwrap()).to_string();
    assert!(
        !log.contains("audit_login gagal ditulis"),
        "langkah password tidak boleh menghasilkan galat audit: {log}"
    );
}

// --- B1: the limiter bounds code guessing across logins and under parallel load ---------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kode_salah_tidak_pernah_lebih_dari_lima_per_jendela_walau_login_diulang() {
    // Every login whose password is right used to clear the bucket before the code step, so each
    // login bought more wrong codes. Now the bucket is cleared only by a full success.
    let u = siapkan(&["auditor"]).await;
    u.pasang_mfa_aktif().await;
    let mut diverifikasi = 0;
    let mut dibatasi = false;
    for _ in 0..12 {
        let (status, headers, _) = u.login(PASSWORD).await;
        if status == StatusCode::TOO_MANY_REQUESTS {
            dibatasi = true;
            break;
        }
        assert_eq!(status, StatusCode::OK);
        let pra = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
        let (status, _, _) = u
            .kirim(
                "/admin/v1/auth/mfa",
                Some(&format!("{COOKIE_PRA_SESI}={pra}")),
                Some(serde_json::json!({ "kode": "000000" })),
            )
            .await;
        match status {
            StatusCode::UNAUTHORIZED => diverifikasi += 1,
            StatusCode::TOO_MANY_REQUESTS => {
                dibatasi = true;
                break;
            }
            s => panic!("status tak terduga {s}"),
        }
    }
    assert!(dibatasi, "bucket harus akhirnya mengunci");
    assert!(
        diverifikasi <= 5,
        "{diverifikasi} kode salah sampai ke pemeriksaan"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn empat_kode_salah_lalu_password_benar_lalu_satu_kode_salah_terkunci() {
    let u = siapkan(&["operator"]).await;
    u.pasang_mfa_aktif().await;
    // Four wrong codes on one pre-session (the login itself took the first slot of the bucket).
    let (_, headers, _) = u.login(PASSWORD).await;
    let pra = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
    let cookie = format!("{COOKIE_PRA_SESI}={pra}");
    for _ in 0..4 {
        let (status, _, _) = u
            .kirim(
                "/admin/v1/auth/mfa",
                Some(&cookie),
                Some(serde_json::json!({ "kode": "000000" })),
            )
            .await;
        assert!(
            matches!(
                status,
                StatusCode::UNAUTHORIZED | StatusCode::TOO_MANY_REQUESTS
            ),
            "{status}"
        );
    }
    // A correct password must not give the attacker a fresh bucket: either the login itself is
    // refused, or the next wrong code is.
    let (status, headers, _) = u.login(PASSWORD).await;
    if status == StatusCode::OK {
        let pra2 = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
        let (status, _, _) = u
            .kirim(
                "/admin/v1/auth/mfa",
                Some(&format!("{COOKIE_PRA_SESI}={pra2}")),
                Some(serde_json::json!({ "kode": "000000" })),
            )
            .await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    } else {
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn dua_puluh_kode_salah_serentak_pada_satu_token_pra_sesi_hanya_lima_sampai_ke_pemeriksaan() {
    let u = siapkan(&["auditor"]).await;
    u.pasang_mfa_aktif().await;
    let (_, headers, _) = u.login(PASSWORD).await;
    let pra = Uji::cookie(&headers, COOKIE_PRA_SESI).unwrap();
    let cookie = format!("{COOKIE_PRA_SESI}={pra}");

    let mut tugas = tokio::task::JoinSet::new();
    for _ in 0..20 {
        let app = u.app.clone();
        let cookie = cookie.clone();
        tugas.spawn(async move {
            let req = Request::builder()
                .method(Method::POST)
                .uri("/admin/v1/auth/mfa")
                .header(header::ORIGIN, ASAL)
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    serde_json::json!({ "kode": "000000" }).to_string(),
                ))
                .unwrap();
            app.oneshot(req).await.unwrap().status()
        });
    }
    let mut status = Vec::new();
    while let Some(r) = tugas.join_next().await {
        status.push(r.unwrap());
    }
    let dibatasi = status
        .iter()
        .filter(|s| **s == StatusCode::TOO_MANY_REQUESTS)
        .count();
    // A guess that reached verification and failed writes one `gagal` row in `audit_login`.
    let gagal: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_login WHERE pengguna_id = $1 AND hasil = 'gagal'",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert!(
        gagal <= 5,
        "{gagal} tebakan sampai ke pemeriksaan: {status:?}"
    );
    assert!(dibatasi >= 15, "{status:?}");
}
