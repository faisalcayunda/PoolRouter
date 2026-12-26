//! User management over HTTP against real PostgreSQL and Redis: `/admin/v1/users`, the forced
//! password change and `gantiPasswordMandiri` (docs/superpowers/specs/2026-11-18-user-management-design.md,
//! ADR-0012).
//!
//! The seam is the admin `Router` driven with `tower::ServiceExt::oneshot`, real cookies and `Origin`
//! headers, like `admin_mfa_mandiri_pg.rs`. The database is shared with the other test files, so every
//! test makes users with unique names, and no test assumes it is the only platform admin. The clock is
//! injected for the 15 minute step-up window; nothing sleeps.
//!
//! Run by `make -C backend uji-pg`; `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL`,
//! `POOLROUTER_TEST_DATABASE_URL_SU` and `POOLROUTER_TEST_REDIS`.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, Utc};
use poolrouter_core::admin::TokenSesi;
use poolrouter_core::admin::mfa::totp;
use poolrouter_core::admin::origin::AsalUi;
use poolrouter_core::admin::password::{KebijakanPassword, ParameterArgon2, hash_password};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::config::{Environment, LoginPassword};
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const IP_UJI: &str = "203.0.113.9";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji-pengguna";
const PASSWORD: &str = "kata-sandi-sintetis-yang-panjang";
const PASSWORD_BARU: &str = "kata-sandi-baru-yang-sama-panjangnya";
const ALASAN: &str = "Penugasan sintetis uji pengguna ARC-261";

struct Uji {
    app: Router,
    pool: PgPool,
    /// Superuser connection, for reading audit rows.
    su: PgPool,
    jam: Arc<Mutex<DateTime<Utc>>>,
}

struct Akun {
    id: Uuid,
    username: String,
}

struct Jawaban {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    json: Value,
}

fn hash_tetap() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| {
        hash_password(PASSWORD, KebijakanPassword::f0(), ParameterArgon2::OWASP)
            .unwrap()
            .to_string()
    })
}

async fn siapkan() -> Uji {
    siapkan_env(Environment::Dev).await
}

async fn siapkan_env(env: Environment) -> Uji {
    siapkan_penuh(env, LoginPassword::Semua).await
}

/// `POOLROUTER_ADMIN_LOGIN_PASSWORD` set to `mode`; the deployment environment stays `dev`.
async fn siapkan_login(mode: LoginPassword) -> Uji {
    siapkan_penuh(Environment::Dev, mode).await
}

async fn siapkan_penuh(env: Environment, login: LoginPassword) -> Uji {
    let url = std::env::var("POOLROUTER_TEST_DATABASE_URL").expect(
        "POOLROUTER_TEST_DATABASE_URL belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let pool = PgPool::connect(&url).await.expect("database");
    let su_url = std::env::var("POOLROUTER_TEST_DATABASE_URL_SU").expect(
        "POOLROUTER_TEST_DATABASE_URL_SU belum diset; jalankan lewat `make -C backend uji-pg`",
    );
    let su = PgPool::connect(&su_url).await.expect("database su");
    let redis_url = std::env::var("POOLROUTER_TEST_REDIS")
        .expect("POOLROUTER_TEST_REDIS belum diset; jalankan lewat `make -C backend uji-pg`");
    let jam = Arc::new(Mutex::new(Utc::now()));
    let state = AdminState::baru(
        pool.clone(),
        AsalUi::baru(ASAL).unwrap(),
        PembatasLogin::baru(redis::Client::open(redis_url.clone()).unwrap(), KUNCI_HMAC),
        Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap(),
        redis::Client::open(redis_url).unwrap(),
    )
    .dengan_env(env)
    .dengan_login_password(login)
    .dengan_jam(Arc::new({
        let jam = jam.clone();
        move || *jam.lock().unwrap()
    }));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji { app, pool, su, jam }
}

impl Uji {
    fn lanjut(&self, d: Duration) {
        *self.jam.lock().unwrap() += d;
    }

    fn sekarang(&self) -> DateTime<Utc> {
        *self.jam.lock().unwrap()
    }

    /// A user with a known password and the given roles. `wajib_ganti` marks the password temporary.
    async fn akun_dengan(&self, awalan: &str, peran: &[&str], wajib_ganti: bool) -> Akun {
        let id = Uuid::now_v7();
        let username = format!("{awalan}-{}", id.simple());
        let client_id = if peran.contains(&"client_owner") {
            let cid = Uuid::now_v7();
            sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
                .bind(cid)
                .bind(format!("klien-{awalan}-{}", cid.simple()))
                .execute(&self.pool)
                .await
                .unwrap();
            Some(cid)
        } else {
            None
        };
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, client_id, ganti_password_wajib) \
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id)
        .bind(&username)
        .bind(hash_tetap())
        .bind(client_id)
        .bind(wajib_ganti)
        .execute(&self.pool)
        .await
        .unwrap();
        if !peran.is_empty() {
            sqlx::query(
                "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh) \
                 SELECT $1, unnest($2::text[]), $1",
            )
            .bind(id)
            .bind(peran)
            .execute(&self.pool)
            .await
            .unwrap();
        }
        Akun { id, username }
    }

    async fn akun(&self, awalan: &str, peran: &[&str]) -> Akun {
        self.akun_dengan(awalan, peran, false).await
    }

    async fn minta(
        &self,
        metode: Method,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> Jawaban {
        self.minta_dari(metode, path, cookie, body, ASAL).await
    }

    async fn minta_dari(
        &self,
        metode: Method,
        path: &str,
        cookie: Option<&str>,
        body: Option<Value>,
        origin: &str,
    ) -> Jawaban {
        let mut req = Request::builder()
            .method(metode)
            .uri(path)
            .header(header::ORIGIN, origin);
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
        let bytes = to_bytes(body, 16 * 1024 * 1024).await.unwrap();
        Jawaban {
            status: parts.status,
            headers: parts.headers,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn get(&self, path: &str, cookie: &str) -> Jawaban {
        self.minta(Method::GET, path, Some(cookie), None).await
    }

    async fn post(&self, path: &str, cookie: &str, body: Value) -> Jawaban {
        self.minta(Method::POST, path, Some(cookie), Some(body))
            .await
    }

    fn set_cookie(headers: &axum::http::HeaderMap, nama: &str) -> Option<String> {
        headers
            .get_all(header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|v| {
                v.trim()
                    .strip_prefix(&format!("{nama}="))
                    .map(|rest| rest.split(';').next().unwrap_or_default().to_owned())
            })
    }

    async fn login_mentah(&self, username: &str, password: &str) -> Jawaban {
        self.minta(
            Method::POST,
            "/admin/v1/auth/login",
            None,
            Some(json!({ "username": username, "password": password })),
        )
        .await
    }

    /// Log in with `password` and return the session cookie header value.
    async fn masuk_dengan(&self, a: &Akun, password: &str) -> String {
        let j = self.login_mentah(&a.username, password).await;
        assert_eq!(j.status, StatusCode::NO_CONTENT, "login: {}", j.json);
        format!(
            "{COOKIE_SESI}={}",
            Self::set_cookie(&j.headers, COOKIE_SESI).unwrap()
        )
    }

    async fn masuk(&self, a: &Akun) -> String {
        self.masuk_dengan(a, PASSWORD).await
    }

    /// A second session row for the same user, as another device would hold.
    async fn sesi_lain(&self, pengguna_id: Uuid) -> String {
        let token = TokenSesi::baru();
        SesiStore::baru(self.pool.clone())
            .terbitkan(pengguna_id, &token.hash(), None, self.sekarang())
            .await
            .unwrap();
        format!("{COOKIE_SESI}={}", token.sebagai_b64())
    }

    async fn sesi_hidup(&self, cookie: &str) -> bool {
        self.get("/admin/v1/auth/sesi", cookie).await.status == StatusCode::OK
    }

    async fn jumlah_sesi(&self, id: Uuid) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM admin_session WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn id_sesi(&self, cookie: &str) -> String {
        let token = cookie.split_once('=').unwrap().1;
        let hash = TokenSesi::dari_b64(token).unwrap().hash();
        let id: Uuid = sqlx::query_scalar(
            "SELECT sesi_id FROM admin_session WHERE token_sha256 = decode($1, 'hex')",
        )
        .bind(hash.as_str())
        .fetch_one(&self.pool)
        .await
        .unwrap();
        id.to_string()
    }

    /// `audit_akses` rows of one action by `pelaku`: (hasil, sumber_ip, sesi_id, target, filter text).
    async fn audit_akses(
        &self,
        pelaku: Uuid,
        aksi: &str,
    ) -> Vec<(String, String, String, Option<Uuid>, String)> {
        sqlx::query_as(
            "SELECT hasil, sumber_ip, sesi_id, target_pengguna_id, filter_kueri::text FROM audit_akses \
             WHERE pengguna_id = $1 AND aksi = $2 ORDER BY terjadi_at, audit_id",
        )
        .bind(pelaku)
        .bind(aksi)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    /// `audit_konfigurasi` rows of the `admin_user` entity `id`: (pelaku, aksi, nilai_baru text, alasan).
    async fn audit_konfigurasi(&self, id: Uuid) -> Vec<(Uuid, String, String, String)> {
        sqlx::query_as(
            "SELECT pengguna_id, aksi, coalesce(nilai_baru::text, ''), alasan FROM audit_konfigurasi \
             WHERE entitas_jenis = 'admin_user' AND entitas_id = $1 ORDER BY terjadi_at, audit_konfigurasi_id",
        )
        .bind(id)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    async fn jumlah_audit_akses(&self, pelaku: Uuid) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM audit_akses WHERE pengguna_id = $1")
            .bind(pelaku)
            .fetch_one(&self.su)
            .await
            .unwrap()
    }

    async fn peran_aktif(&self, id: Uuid) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT peran FROM admin_user_peran WHERE pengguna_id = $1 AND dicabut_at IS NULL ORDER BY peran",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    async fn flag(&self, id: Uuid) -> bool {
        sqlx::query_scalar("SELECT ganti_password_wajib FROM admin_user WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn hash_tersimpan(&self, id: Uuid) -> String {
        sqlx::query_scalar("SELECT password_hash FROM admin_user WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn jumlah_pengguna(&self, username: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM admin_user WHERE username = $1")
            .bind(username)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn klien(&self) -> Uuid {
        let id = Uuid::now_v7();
        sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
            .bind(id)
            .bind(format!("klien-uji-{}", id.simple()))
            .execute(&self.pool)
            .await
            .unwrap();
        id
    }

    /// `audit_konfigurasi` rows on `admin_user` written by `pelaku`, whatever the target.
    async fn jumlah_konfigurasi_oleh(&self, pelaku: Uuid) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM audit_konfigurasi WHERE entitas_jenis = 'admin_user' AND pengguna_id = $1",
        )
        .bind(pelaku)
        .fetch_one(&self.su)
        .await
        .unwrap()
    }

    /// Nothing of a refused `createUser` is left: no account and no audit row of any kind.
    async fn tidak_ada_jejak(&self, admin: Uuid, username: &str) {
        assert_eq!(self.jumlah_pengguna(username).await, 0, "akun terbuat");
        assert_eq!(
            self.jumlah_konfigurasi_oleh(admin).await,
            0,
            "audit_konfigurasi tersisa"
        );
        assert!(
            self.audit_akses(admin, "ubah_peran").await.is_empty(),
            "audit_akses tersisa"
        );
    }

    async fn tautkan_sso(&self, id: Uuid) {
        sqlx::query(
            "INSERT INTO admin_user_sso (pengguna_id, issuer, subjek, ditautkan_oleh) \
             VALUES ($1, 'https://sso.example.test/', $2, $1)",
        )
        .bind(id)
        .bind(format!("sub-{}", Uuid::now_v7().simple()))
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn sso_tertaut(&self, id: Uuid) -> bool {
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM admin_user_sso WHERE pengguna_id = $1)")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    async fn aktif(&self, id: Uuid) -> bool {
        sqlx::query_scalar("SELECT aktif FROM admin_user WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// Enrol TOTP through the real endpoints on `cookie`; returns the base32 secret.
    async fn aktifkan_totp(&self, cookie: &str) -> String {
        let j = self
            .post(
                "/admin/v1/auth/me/mfa/daftar",
                cookie,
                json!({ "password": PASSWORD }),
            )
            .await;
        assert_eq!(j.status, StatusCode::OK, "mulai: {}", j.json);
        let rahasia = j.json["rahasia_base32"].as_str().unwrap().to_owned();
        let kode = self.kode(&rahasia);
        let j = self
            .post(
                "/admin/v1/auth/me/mfa/daftar/konfirmasi",
                cookie,
                json!({ "kode_totp": kode }),
            )
            .await;
        assert_eq!(j.status, StatusCode::OK, "konfirmasi: {}", j.json);
        rahasia
    }

    fn kode(&self, rahasia: &str) -> String {
        totp::hitung(rahasia, (self.sekarang().timestamp() / 30) as u64)
    }

    /// The next code: anti-replay refuses a step that was already accepted, so the clock moves first.
    fn kode_berikut(&self, rahasia: &str) -> String {
        self.lanjut(Duration::seconds(30));
        self.kode(rahasia)
    }
}

fn kode(j: &Jawaban) -> &str {
    j.json["code"].as_str().unwrap_or("")
}

fn alasan_body() -> Value {
    json!({ "alasan": ALASAN })
}

fn sumber(rows: &[(String, String, String, Option<Uuid>, String)]) -> Vec<&str> {
    rows.iter().map(|r| r.1.as_str()).collect()
}

fn peran_nama(pengguna: &Value) -> Vec<String> {
    pengguna["peran"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["peran"].as_str().unwrap().to_owned())
        .collect()
}

// -------------------------------------------------------------------------------------------------
// Authorization
// -------------------------------------------------------------------------------------------------

/// Only a platform admin may use the user operations. Every other role gets 403 `akses_ditolak` and
/// exactly one `akses_ditolak` row per refused request; no cookie is 401; the platform admin passes.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn hanya_platform_admin_boleh_dan_penolakan_menulis_satu_baris() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let target = u.akun("tgt", &[]).await;
    let acak = Uuid::now_v7();
    let c_admin = u.masuk(&admin).await;

    // The operations a non-admin might try, with a well-formed body for each.
    let operasi: Vec<(Method, String, Option<Value>)> = vec![
        (Method::GET, "/admin/v1/users".into(), None),
        (Method::GET, format!("/admin/v1/users/{acak}"), None),
        (
            Method::POST,
            "/admin/v1/users".into(),
            Some(json!({ "username": "tidak-akan-dibuat", "alasan": ALASAN })),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{}/password/reset", target.id),
            Some(alasan_body()),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{}/peran", target.id),
            Some(json!({ "peran": "operator", "alasan": ALASAN })),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{}/peran/operator/cabut", target.id),
            Some(alasan_body()),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{}/nonaktifkan", target.id),
            Some(alasan_body()),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{}/aktifkan", target.id),
            Some(alasan_body()),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{}/mfa/reset", target.id),
            Some(alasan_body()),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{}/sso/lepas", target.id),
            Some(alasan_body()),
        ),
    ];

    for peran in ["auditor", "operator", "client_owner"] {
        let pelaku = u.akun("non", &[peran]).await;
        let cookie = u.masuk(&pelaku).await;
        for (i, (metode, path, body)) in operasi.iter().enumerate() {
            let j = u
                .minta(metode.clone(), path, Some(&cookie), body.clone())
                .await;
            assert_eq!(j.status, StatusCode::FORBIDDEN, "{peran} {metode} {path}");
            assert_eq!(kode(&j), "forbidden", "{peran} {metode} {path}");
            let baris = u.audit_akses(pelaku.id, "akses_ditolak").await;
            assert_eq!(
                baris.len(),
                i + 1,
                "{peran}: satu baris per permintaan ditolak"
            );
            assert_eq!(baris[i].0, "ditolak");
            assert_eq!(baris[i].1, IP_UJI);
        }
        assert!(
            u.peran_aktif(target.id).await.is_empty(),
            "penolakan tidak mengubah apa pun"
        );
    }

    // No cookie at all: 401, not 403.
    for (metode, path, body) in &operasi {
        let j = u.minta(metode.clone(), path, None, body.clone()).await;
        assert_eq!(j.status, StatusCode::UNAUTHORIZED, "{metode} {path}");
    }

    // The platform admin gets past the gate.
    let j = u.get("/admin/v1/users", &c_admin).await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert!(
        j.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
}

/// A foreign `Origin` on a write is refused before the session is read: 403 and no row. A bad body from
/// a caller with the wrong role still loses to the gate: 403 and the `akses_ditolak` row.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn origin_asing_tanpa_baris_dan_body_salah_kalah_dari_gerbang() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let j = u
        .minta_dari(
            Method::POST,
            "/admin/v1/users",
            Some(&c_admin),
            Some(json!({ "username": "tidak-akan-dibuat", "alasan": ALASAN })),
            "https://jahat.example.test",
        )
        .await;
    assert_eq!(j.status, StatusCode::FORBIDDEN);
    assert_eq!(kode(&j), "invalid_origin");
    assert_eq!(
        u.jumlah_audit_akses(admin.id).await,
        0,
        "origin asing tidak menulis baris"
    );

    let operator = u.akun("opr", &["operator"]).await;
    let c_op = u.masuk(&operator).await;
    let j = u
        .minta(
            Method::POST,
            "/admin/v1/users",
            Some(&c_op),
            Some(json!({ "ngawur": true })),
        )
        .await;
    assert_eq!(
        j.status,
        StatusCode::FORBIDDEN,
        "peran salah menang atas body salah"
    );
    assert_eq!(kode(&j), "forbidden");
    assert_eq!(u.audit_akses(operator.id, "akses_ditolak").await.len(), 1);

    // The admin with a bad body gets the 4xx for the body, after the gate.
    let j = u
        .minta(
            Method::POST,
            "/admin/v1/users",
            Some(&c_admin),
            Some(json!({ "username": "x-yy", "alasan": ALASAN, "password": "tidak-diterima-di-sini" })),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", j.json);
    assert_eq!(j.json["errors"][0]["loc"], json!(["password"]));
    assert_eq!(j.json["errors"][0]["type"], "extra_forbidden");
}

// -------------------------------------------------------------------------------------------------
// createUser, the forced change, gantiPasswordMandiri
// -------------------------------------------------------------------------------------------------

/// createUser: 201 with the account and a one-time temporary password; the hash is stored, the
/// password is nowhere; the user logs in with it, is gated until the change, changes it (without any
/// role) and is free afterwards. Rows carry the real IP and session.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn buat_pengguna_sampai_ganti_password_pertama() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let sesi_admin = u.id_sesi(&c_admin).await;
    let nama = format!("baru-{}", Uuid::now_v7().simple());

    let j = u
        .post(
            "/admin/v1/users",
            &c_admin,
            json!({ "username": nama, "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::CREATED, "{}", j.json);
    let sementara = j.json["password_sementara"].as_str().unwrap().to_owned();
    assert_eq!(sementara.len(), 20);
    assert!(
        sementara
            .chars()
            .all(|c| c.is_ascii_uppercase() || ('2'..='7').contains(&c))
    );
    let pengguna = &j.json["pengguna"];
    assert_eq!(pengguna["username"], nama.as_str());
    assert_eq!(pengguna["aktif"], true);
    assert_eq!(pengguna["ganti_password_wajib"], true);
    assert_eq!(pengguna["peran"], json!([]));
    assert_eq!(pengguna["client_id"], Value::Null);
    assert_eq!(pengguna["mfa"]["status"], "tidak_ada");
    assert_eq!(pengguna["sso"]["tertaut"], false);
    let id: Uuid = pengguna["pengguna_id"].as_str().unwrap().parse().unwrap();
    let kunci: std::collections::BTreeSet<&str> = pengguna
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        kunci,
        [
            "pengguna_id",
            "username",
            "aktif",
            "client_id",
            "client_nama",
            "peran",
            "mfa",
            "sso",
            "ganti_password_wajib",
            "dibuat_at"
        ]
        .into_iter()
        .collect(),
        "kontrak tertutup: tanpa hash dan tanpa subjek"
    );

    // Stored as a hash, never in clear; one konfigurasi row without the password.
    let hash: String =
        sqlx::query_scalar("SELECT password_hash FROM admin_user WHERE pengguna_id = $1")
            .bind(id)
            .fetch_one(&u.pool)
            .await
            .unwrap();
    assert!(hash.starts_with("$argon2id$") && !hash.contains(&sementara));
    let konfigurasi = u.audit_konfigurasi(id).await;
    assert_eq!(konfigurasi.len(), 1);
    assert_eq!(konfigurasi[0].0, admin.id);
    assert_eq!(konfigurasi[0].1, "buat");
    assert!(!konfigurasi[0].2.contains(&sementara) && !konfigurasi[0].2.contains("argon2"));
    assert_eq!(konfigurasi[0].3, ALASAN);

    // Taken, malformed and unknown inputs are 422 with the field named, and create nothing.
    for (body, field, kode_diharap) in [
        (
            json!({ "username": nama, "alasan": ALASAN }),
            "username",
            "already_exists",
        ),
        (
            json!({ "username": "Besar-Kecil", "alasan": ALASAN }),
            "username",
            "string_pattern_mismatch",
        ),
        (
            json!({ "username": "ab", "alasan": ALASAN }),
            "username",
            "string_pattern_mismatch",
        ),
        (
            json!({ "username": format!("x-{}", Uuid::now_v7().simple()), "client_id": Uuid::now_v7(), "alasan": ALASAN }),
            "client_id",
            "not_found",
        ),
        (
            json!({ "username": format!("y-{}", Uuid::now_v7().simple()), "alasan": "pendek" }),
            "alasan",
            "out_of_range",
        ),
    ] {
        let j = u.post("/admin/v1/users", &c_admin, body).await;
        assert_eq!(
            j.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}: {}",
            j.json
        );
        assert_eq!(jalur(&j.json["errors"][0]), field);
        assert_eq!(j.json["errors"][0]["type"], kode_diharap);
    }

    // The audit rows of the create carry no `audit_akses` row (it is a konfigurasi event); the session
    // of the admin is untouched.
    assert!(u.sesi_hidup(&c_admin).await);
    assert!(!sesi_admin.is_empty());

    // The new user logs in with the temporary password and is gated until it is changed.
    let akun = Akun {
        id,
        username: nama.clone(),
    };
    let c_baru = u.masuk_dengan(&akun, &sementara).await;
    let me = u.get("/admin/v1/auth/me", &c_baru).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(me.json["ganti_password_wajib"], true);
    assert_eq!(me.json["peran"], json!([]));
    let j = u.get("/admin/v1/users", &c_baru).await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::FORBIDDEN, "password_change_required")
    );

    // The user has no role at all and can still change the password.
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c_baru,
            json!({ "password_lama": sementara, "password_baru": PASSWORD_BARU }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    assert!(!u.flag(id).await);
    let me = u.get("/admin/v1/auth/me", &c_baru).await;
    assert_eq!(me.json["ganti_password_wajib"], false);
    assert_eq!(
        u.login_mentah(&nama, &sementara).await.status,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        u.login_mentah(&nama, PASSWORD_BARU).await.status,
        StatusCode::NO_CONTENT
    );
    let konfigurasi = u.audit_konfigurasi(id).await;
    assert_eq!(konfigurasi.len(), 2);
    assert_eq!((konfigurasi[1].0, konfigurasi[1].1.as_str()), (id, "ubah"));
    assert!(konfigurasi[1].2.contains("diganti"));
    assert!(!konfigurasi[1].2.contains(PASSWORD_BARU) && !konfigurasi[1].2.contains("argon2"));
}

/// `createUser` with `peran`: the account and every grant land in one transaction, and the audit
/// trail is the one the two-step flow (create, then `grantUserRole` per role) leaves behind.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn buat_pengguna_dengan_dua_peran_meninggalkan_jejak_yang_sama_dengan_dua_langkah() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let sesi_admin = u.id_sesi(&c).await;
    let klien = u.klien().await;
    let sampai = u.sekarang() + Duration::days(30);
    let satu = format!("satu-{}", Uuid::now_v7().simple());
    let dua = format!("dua-{}", Uuid::now_v7().simple());

    let j = u
        .post(
            "/admin/v1/users",
            &c,
            json!({
                "username": satu, "client_id": klien, "alasan": ALASAN,
                "peran": [
                    { "peran": "client_owner" },
                    { "peran": "auditor", "berlaku_sampai": sampai },
                ],
            }),
        )
        .await;
    assert_eq!(j.status, StatusCode::CREATED, "{}", j.json);
    assert_eq!(
        peran_nama(&j.json["pengguna"]),
        vec!["auditor", "client_owner"]
    );
    let satu_id: Uuid = j.json["pengguna"]["pengguna_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let auditor = j.json["pengguna"]["peran"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["peran"] == "auditor")
        .unwrap();
    assert!(auditor["berlaku_sampai"].is_string());
    assert_eq!(
        u.peran_aktif(satu_id).await,
        vec!["auditor", "client_owner"]
    );
    let diajukan: Vec<Uuid> =
        sqlx::query_scalar("SELECT diajukan_oleh FROM admin_user_peran WHERE pengguna_id = $1")
            .bind(satu_id)
            .fetch_all(&u.pool)
            .await
            .unwrap();
    assert_eq!(diajukan, vec![admin.id; 2]);

    // The two-step flow for a second user.
    let j = u
        .post(
            "/admin/v1/users",
            &c,
            json!({ "username": dua, "client_id": klien, "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::CREATED, "{}", j.json);
    let dua_id: Uuid = j.json["pengguna"]["pengguna_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    for body in [
        json!({ "peran": "client_owner", "alasan": ALASAN }),
        json!({ "peran": "auditor", "berlaku_sampai": sampai, "alasan": ALASAN }),
    ] {
        let j = u
            .post(&format!("/admin/v1/users/{dua_id}/peran"), &c, body)
            .await;
        assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    }

    // Same konfigurasi rows (buat, ubah, ubah), same reason, same actor.
    let normal =
        |t: &str, id: Uuid, nama: &str| t.replace(&id.to_string(), "<id>").replace(nama, "<nama>");
    let rangkum = |baris: Vec<(Uuid, String, String, String)>, id: Uuid, nama: &str| {
        baris
            .into_iter()
            .map(|(pelaku, aksi, nilai, alasan)| (pelaku, aksi, normal(&nilai, id, nama), alasan))
            .collect::<Vec<_>>()
    };
    let k_satu = rangkum(u.audit_konfigurasi(satu_id).await, satu_id, &satu);
    let k_dua = rangkum(u.audit_konfigurasi(dua_id).await, dua_id, &dua);
    assert_eq!(
        k_satu.iter().map(|k| k.1.as_str()).collect::<Vec<_>>(),
        vec!["buat", "ubah", "ubah"]
    );
    assert_eq!(k_satu, k_dua);

    // `ubah_peran` rows: one per role per user, the real IP and session, and the same filter.
    let akses = u.audit_akses(admin.id, "ubah_peran").await;
    assert_eq!(akses.len(), 4, "dua per pengguna");
    let (a_satu, a_dua): (Vec<_>, Vec<_>) = akses
        .into_iter()
        .partition(|a| a.4.contains(&satu_id.to_string()));
    assert_eq!((a_satu.len(), a_dua.len()), (2, 2));
    for a in a_satu.iter().chain(&a_dua) {
        assert_eq!(
            (a.0.as_str(), a.1.as_str(), a.2.as_str()),
            ("diizinkan", IP_UJI, sesi_admin.as_str())
        );
    }
    let f = |v: &[(String, String, String, Option<Uuid>, String)], id: Uuid, nama: &str| {
        v.iter().map(|a| normal(&a.4, id, nama)).collect::<Vec<_>>()
    };
    assert_eq!(f(&a_satu, satu_id, &satu), f(&a_dua, dua_id, &dua));
    assert!(a_satu[0].4.contains("\"perubahan\": \"beri\""));
}

/// Each invalid `peran` item is the 422 `grantUserRole` would give for it, with the field pointing at
/// the item (`peran/{i}/peran`, `peran/{i}/berlaku_sampai`, the slash form `metadata_fields/{i}/...`
/// uses). Nothing is created: no account, no role and no audit row, even when the earlier items were
/// valid and already written inside the transaction.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn buat_pengguna_dengan_peran_tidak_sah_menolak_semuanya() {
    let u = siapkan_env(Environment::Poc).await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let sampai = u.sekarang() + Duration::days(30);
    let lampau = u.sekarang() - Duration::days(1);
    let klien = u.klien().await;

    // (body without username and alasan, client_id, expected field, expected kode)
    let kasus: Vec<(Value, Option<Uuid>, &str, &str)> = vec![
        // client_owner on an account without a client
        (
            json!([{ "peran": "operator" }, { "peran": "client_owner" }]),
            None,
            "peran/1/peran",
            "client_required",
        ),
        // auditor in PoC needs an expiry
        (
            json!([{ "peran": "operator" }, { "peran": "auditor" }]),
            None,
            "peran/1/berlaku_sampai",
            "missing",
        ),
        // expiry in the past
        (
            json!([{ "peran": "operator", "berlaku_sampai": lampau }]),
            None,
            "peran/0/berlaku_sampai",
            "expired",
        ),
        // platform_admin never expires
        (
            json!([{ "peran": "operator" }, { "peran": "platform_admin", "berlaku_sampai": sampai }]),
            None,
            "peran/1/berlaku_sampai",
            "not_allowed",
        ),
        // the same role twice: the second one is refused
        (
            json!([{ "peran": "operator" }, { "peran": "auditor", "berlaku_sampai": sampai }, { "peran": "operator" }]),
            Some(klien),
            "peran/2/peran",
            "already_exists",
        ),
    ];
    for (peran, client_id, field, kode_diharap) in kasus {
        let nama = format!("tolak-{}", Uuid::now_v7().simple());
        let mut body = json!({ "username": nama, "alasan": ALASAN, "peran": peran });
        if let Some(cid) = client_id {
            body["client_id"] = json!(cid);
        }
        let j = u.post("/admin/v1/users", &c, body).await;
        assert_eq!(
            j.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}: {}",
            j.json
        );
        assert_eq!(j.json["errors"].as_array().unwrap().len(), 1, "{}", j.json);
        assert_eq!(jalur(&j.json["errors"][0]), field, "{}", j.json);
        assert_eq!(j.json["errors"][0]["type"], kode_diharap, "{}", j.json);
        u.tidak_ada_jejak(admin.id, &nama).await;
    }

    // An unknown role name is refused at the body, also without a trace.
    let nama = format!("tolak-{}", Uuid::now_v7().simple());
    let j = u
        .post(
            "/admin/v1/users",
            &c,
            json!({ "username": nama, "alasan": ALASAN, "peran": [{ "peran": "dewa" }] }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", j.json);
    u.tidak_ada_jejak(admin.id, &nama).await;
}

/// An omitted `peran` and an empty one are the old `createUser`: an account with no role and the one
/// `buat` row, no `ubah_peran` row.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn buat_pengguna_tanpa_peran_atau_dengan_daftar_kosong_tidak_berubah() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    for peran in [None, Some(json!([]))] {
        let nama = format!("kosong-{}", Uuid::now_v7().simple());
        let mut body = json!({ "username": nama, "alasan": ALASAN });
        if let Some(p) = peran {
            body["peran"] = p;
        }
        let j = u.post("/admin/v1/users", &c, body).await;
        assert_eq!(j.status, StatusCode::CREATED, "{}", j.json);
        assert_eq!(j.json["pengguna"]["peran"], json!([]));
        let id: Uuid = j.json["pengguna"]["pengguna_id"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!(u.peran_aktif(id).await.is_empty());
        let k = u.audit_konfigurasi(id).await;
        assert_eq!(
            k.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
            vec!["buat"]
        );
    }
    assert!(u.audit_akses(admin.id, "ubah_peran").await.is_empty());
}

/// A session whose password is temporary may call exactly: the change, `getMe`, `getSesi`,
/// `perpanjangSesi`, `updatePreferensi`, `getMetodeAuth` (public) and `logout`. Everything else is
/// 403 `ganti_password_diperlukan`, before the role check, with no audit row. A platform admin is
/// gated too (the gate comes before the role).
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn sesi_dengan_password_sementara_hanya_boleh_operasi_yang_diizinkan() {
    let u = siapkan().await;
    let a = u.akun_dengan("sem", &["platform_admin"], true).await;
    let c = u.masuk(&a).await;
    let baris_sebelum = u.jumlah_audit_akses(a.id).await;

    // Allowed.
    assert_eq!(u.get("/admin/v1/auth/me", &c).await.status, StatusCode::OK);
    assert_eq!(
        u.get("/admin/v1/auth/sesi", &c).await.status,
        StatusCode::OK
    );
    assert_eq!(
        u.post("/admin/v1/auth/sesi/perpanjang", &c, json!({}))
            .await
            .status,
        StatusCode::OK
    );
    let j = u
        .minta(
            Method::PATCH,
            "/admin/v1/auth/me/preferensi",
            Some(&c),
            Some(json!({ "bahasa_ui": "en" })),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert_eq!(
        u.minta(Method::GET, "/admin/v1/auth/metode", None, None)
            .await
            .status,
        StatusCode::OK
    );

    // Refused with the forced-change code, whatever the role: reads, writes, the self-service MFA calls.
    let acak = Uuid::now_v7();
    let ditolak: Vec<(Method, String, Option<Value>)> = vec![
        (Method::GET, "/admin/v1/users".into(), None),
        (Method::GET, "/admin/v1/clients".into(), None),
        (Method::GET, "/admin/v1/secrets".into(), None),
        (
            Method::POST,
            "/admin/v1/users".into(),
            Some(json!({ "username": "tidak-akan-dibuat", "alasan": ALASAN })),
        ),
        (
            Method::POST,
            format!("/admin/v1/users/{acak}/nonaktifkan"),
            Some(alasan_body()),
        ),
        (
            Method::POST,
            "/admin/v1/auth/me/mfa/daftar".into(),
            Some(json!({ "password": PASSWORD })),
        ),
        (
            Method::POST,
            "/admin/v1/auth/me/sso/tautkan".into(),
            Some(json!({ "password": PASSWORD })),
        ),
    ];
    for (metode, path, body) in ditolak {
        let j = u.minta(metode.clone(), &path, Some(&c), body).await;
        assert_eq!(j.status, StatusCode::FORBIDDEN, "{metode} {path}");
        assert_eq!(kode(&j), "password_change_required", "{metode} {path}");
    }
    assert_eq!(
        u.jumlah_audit_akses(a.id).await,
        baris_sebelum,
        "tidak ada baris audit untuk penolakan karena kata sandi sementara"
    );

    // After the change everything opens again; the session survives the change.
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": PASSWORD, "password_baru": PASSWORD_BARU }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    assert_eq!(u.get("/admin/v1/users", &c).await.status, StatusCode::OK);

    // Logout works on a gated session too.
    let b = u.akun_dengan("sem", &["operator"], true).await;
    let cb = u.masuk(&b).await;
    let j = u.post("/admin/v1/auth/logout", &cb, json!({})).await;
    assert_eq!(j.status, StatusCode::NO_CONTENT);
}

/// gantiPasswordMandiri: a wrong current password is 403 `reautentikasi_gagal` (never 401) with one
/// `ditolak` row and takes a limiter slot; five wrong ones lock the bucket (429) before any password
/// work; a policy failure and an unchanged password are 422 and take no slot; success ends the other
/// sessions, keeps this one, clears the bucket and writes one konfigurasi row.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn ganti_password_mandiri_aturan_dan_pembatas() {
    let u = siapkan().await;
    let a = u.akun("gpw", &["operator"]).await;
    let c = u.masuk(&a).await;
    let lain = u.sesi_lain(a.id).await;
    assert!(u.sesi_hidup(&lain).await);

    // 422s take no slot: six of them and the bucket is still free for the real attempts below.
    for _ in 0..6 {
        let j = u
            .post(
                "/admin/v1/auth/me/password",
                &c,
                json!({ "password_lama": PASSWORD, "password_baru": "pendek" }),
            )
            .await;
        assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", j.json);
        assert_eq!(j.json["errors"][0]["loc"], json!(["password_baru"]));
        assert_eq!(j.json["errors"][0]["type"], "out_of_range");
    }
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": PASSWORD, "password_baru": PASSWORD }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j.json["errors"][0]["type"], "same_as_current");
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": PASSWORD, "password_baru": "aaaaaaaaaaaaaaaaaaaa" }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j.json["errors"][0]["type"], "too_common");
    // Unknown field and missing field: 422, the field named, no value echoed.
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": PASSWORD }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j.json["errors"][0]["loc"], json!(["password_baru"]));

    // Four wrong current passwords: 403 each, one denial row each, and nothing changed.
    for i in 1..=4 {
        let j = u
            .post(
                "/admin/v1/auth/me/password",
                &c,
                json!({ "password_lama": "bukan-kata-sandi-yang-benar", "password_baru": PASSWORD_BARU }),
            )
            .await;
        assert_eq!(j.status, StatusCode::FORBIDDEN, "percobaan {i}");
        assert_eq!(kode(&j), "reauthentication_failed");
        assert_eq!(u.audit_akses(a.id, "akses_ditolak").await.len(), i);
    }
    let ditolak = u.audit_akses(a.id, "akses_ditolak").await;
    assert!(ditolak.iter().all(|r| r.0 == "ditolak" && r.1 == IP_UJI));
    assert!(ditolak[0].4.contains("gantiPasswordMandiri"));
    assert!(u.sesi_hidup(&lain).await, "kegagalan tidak mencabut sesi");

    // The correct one still passes (slot 5) and clears the bucket.
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": PASSWORD, "password_baru": PASSWORD_BARU }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    assert!(u.sesi_hidup(&c).await, "sesi ini tetap");
    assert!(!u.sesi_hidup(&lain).await, "sesi lain dihapus");
    assert_eq!(u.jumlah_sesi(a.id).await, 1);
    assert_eq!(
        u.login_mentah(&a.username, PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );

    // Five wrong ones lock the bucket: the sixth call is 429 with Retry-After, whatever its content.
    // (The failed login just above took one slot, so the bucket holds 1; four more wrong ones fill it.)
    let mut terkunci = None;
    for _ in 0..8 {
        let j = u
            .post(
                "/admin/v1/auth/me/password",
                &c,
                json!({ "password_lama": "salah-terus-menerus-ya", "password_baru": "kata-sandi-lain-lagi-panjang" }),
            )
            .await;
        if j.status == StatusCode::TOO_MANY_REQUESTS {
            terkunci = Some(j);
            break;
        }
        assert_eq!(j.status, StatusCode::FORBIDDEN);
    }
    let j = terkunci.expect("pembatas harus mengunci setelah kegagalan beruntun");
    assert_eq!(kode(&j), "login_rate_limited");
    assert!(j.headers.contains_key(header::RETRY_AFTER));
    // Locked: even the right password is refused with 429 and does no password work.
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": PASSWORD_BARU, "password_baru": "kata-sandi-ketiga-yang-panjang" }),
        )
        .await;
    assert_eq!(j.status, StatusCode::TOO_MANY_REQUESTS);

    let konfigurasi = u.audit_konfigurasi(a.id).await;
    assert_eq!(konfigurasi.len(), 1, "satu perubahan berhasil, satu baris");
    assert_eq!(
        (konfigurasi[0].0, konfigurasi[0].1.as_str()),
        (a.id, "ubah")
    );
}

/// resetUserPassword: a new temporary password is returned once; the target's sessions are all gone,
/// the flag is set, the target is gated at the next login; rows carry no secret. An admin cannot
/// reset their own password here; an unknown id is 404.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn reset_password_oleh_admin() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let target = u.akun("tgt", &["operator"]).await;
    let c_t1 = u.masuk(&target).await;
    let c_t2 = u.sesi_lain(target.id).await;

    let j = u
        .post(
            &format!("/admin/v1/users/{}/password/reset", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    let sementara = j.json["password_sementara"].as_str().unwrap().to_owned();
    assert_eq!(sementara.len(), 20);
    assert_eq!(j.json.as_object().unwrap().len(), 1);
    assert!(u.flag(target.id).await);
    assert_eq!(u.jumlah_sesi(target.id).await, 0);
    assert!(!u.sesi_hidup(&c_t1).await && !u.sesi_hidup(&c_t2).await);
    assert!(u.sesi_hidup(&c_admin).await);
    assert_eq!(
        u.login_mentah(&target.username, PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    let c_baru = u.masuk_dengan(&target, &sementara).await;
    let j = u.get("/admin/v1/users", &c_baru).await;
    assert_eq!(kode(&j), "password_change_required");

    let konfigurasi = u.audit_konfigurasi(target.id).await;
    assert_eq!(konfigurasi.len(), 1);
    assert_eq!(
        (konfigurasi[0].0, konfigurasi[0].1.as_str()),
        (admin.id, "ubah")
    );
    assert!(
        konfigurasi[0].2.contains("direset") && konfigurasi[0].2.contains("ganti_password_wajib")
    );
    assert!(!konfigurasi[0].2.contains(&sementara) && !konfigurasi[0].2.contains("argon2"));

    // Own account: refused, nothing changes.
    let j = u
        .post(
            &format!("/admin/v1/users/{}/password/reset", admin.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "self_action_forbidden")
    );
    assert!(!u.flag(admin.id).await);
    assert!(u.audit_konfigurasi(admin.id).await.is_empty());

    let j = u
        .post(
            &format!("/admin/v1/users/{}/password/reset", Uuid::now_v7()),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::NOT_FOUND);
}

/// The old password is checked against a hash read BEFORE the row lock. An admin reset that lands
/// between that read and the write must not be overwritten (and must keep `ganti_password_wajib`):
/// the write is conditional on the hash that was verified, and a miss is 409 `password_berubah`.
/// The race is made deterministic by holding the row lock from the test: the handler stops at its own
/// `FOR NO KEY UPDATE` after it has verified the old password, the "reset" commits, the handler goes on.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn ganti_password_mandiri_tidak_menimpa_reset_admin_yang_menyelip() {
    let u = siapkan().await;
    let a = u.akun_dengan("gpw-balap", &["operator"], true).await;
    let c = u.masuk(&a).await;
    let lain = u.sesi_lain(a.id).await;
    let hash_admin = hash_password(
        "kata-sandi-sementara-dari-admin",
        KebijakanPassword::f0(),
        ParameterArgon2::OWASP,
    )
    .unwrap()
    .to_string();

    let mut kunci = u.su.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM admin_user WHERE pengguna_id = $1 FOR UPDATE")
        .bind(a.id)
        .fetch_one(&mut *kunci)
        .await
        .unwrap();
    let (j, ()) = tokio::join!(
        u.post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": PASSWORD, "password_baru": PASSWORD_BARU }),
        ),
        async {
            let mut menunggu = false;
            for _ in 0..400 {
                menunggu = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                     WHERE wait_event_type = 'Lock' AND query ILIKE '%FROM admin_user%FOR NO KEY UPDATE%')",
                )
                .fetch_one(&u.su)
                .await
                .unwrap();
                if menunggu {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
            assert!(menunggu, "handler tidak pernah menunggu kunci baris");
            sqlx::query(
                "UPDATE admin_user SET password_hash = $2, ganti_password_wajib = true WHERE pengguna_id = $1",
            )
            .bind(a.id)
            .bind(&hash_admin)
            .execute(&mut *kunci)
            .await
            .unwrap();
            kunci.commit().await.unwrap();
        }
    );

    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "user_state_conflict"),
        "{}",
        j.json
    );
    assert_eq!(j.json["errors"][0]["type"], "password_changed");
    assert_eq!(
        u.hash_tersimpan(a.id).await,
        hash_admin,
        "reset admin tidak ditimpa"
    );
    assert!(u.flag(a.id).await, "flag ganti wajib tidak diturunkan");
    assert!(
        u.sesi_hidup(&lain).await,
        "tidak ada sesi yang dicabut oleh penggantian yang gagal"
    );
    assert!(u.audit_konfigurasi(a.id).await.is_empty());
}

/// A wrong current password from a user who holds no role still leaves one `akses_ditolak` row, with
/// the same fallback role `masuk` records for a caller with no active role.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn password_lama_salah_dari_pengguna_tanpa_peran_meninggalkan_satu_baris_audit() {
    let u = siapkan().await;
    let a = u.akun_dengan("rl", &[], true).await;
    let c = u.masuk(&a).await;
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c,
            json!({ "password_lama": "bukan-kata-sandi-yang-benar", "password_baru": PASSWORD_BARU }),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::FORBIDDEN, "reauthentication_failed")
    );
    let baris = u.audit_akses(a.id, "akses_ditolak").await;
    assert_eq!(baris.len(), 1, "{baris:?}");
    assert_eq!(
        (baris[0].0.as_str(), baris[0].1.as_str()),
        ("ditolak", IP_UJI)
    );
    assert!(baris[0].4.contains("gantiPasswordMandiri"));
}

/// With password login switched off for the target, a temporary password is unusable: `createUser`,
/// `resetUserPassword` and `unlinkUserSso` (it would leave no way in) answer 409 `kata_sandi_dimatikan`
/// and change nothing. `mati` refuses every target; `platform_admin` refuses a target without that role.
/// A creation is always refused in both modes, whatever `peran` holds (the refusal comes before the
/// roles are looked at). An unknown id is still 404.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kata_sandi_dimatikan_menolak_buat_reset_dan_lepas_sso() {
    for mode in [LoginPassword::Mati, LoginPassword::PlatformAdmin] {
        let u = siapkan_login(mode).await;
        let admin = u.akun("adm", &["platform_admin"]).await;
        // Password login may be off: the admin's session is issued directly.
        let c_admin = u.sesi_lain(admin.id).await;
        let target = u.akun("tgt", &["operator"]).await;
        let c_target = u.sesi_lain(target.id).await;
        let diharap = (StatusCode::CONFLICT, "user_state_conflict");

        let nama = format!("baru-{}", Uuid::now_v7().simple());
        let j = u
            .post(
                "/admin/v1/users",
                &c_admin,
                json!({ "username": nama, "alasan": ALASAN }),
            )
            .await;
        assert_eq!((j.status, kode(&j)), diharap, "{mode:?} buat: {}", j.json);
        assert_eq!(j.json["errors"][0]["type"], "password_login_disabled");
        assert!(
            !j.json.to_string().contains("password_sementara"),
            "tidak ada kata sandi di jawaban"
        );
        assert_eq!(
            u.jumlah_pengguna(&nama).await,
            0,
            "{mode:?}: tidak ada akun"
        );

        let hash_sebelum = u.hash_tersimpan(target.id).await;
        let j = u
            .post(
                &format!("/admin/v1/users/{}/password/reset", target.id),
                &c_admin,
                alasan_body(),
            )
            .await;
        assert_eq!((j.status, kode(&j)), diharap, "{mode:?} reset: {}", j.json);
        assert_eq!(j.json["errors"][0]["type"], "password_login_disabled");
        assert_eq!(u.hash_tersimpan(target.id).await, hash_sebelum);
        assert!(!u.flag(target.id).await);
        assert!(u.sesi_hidup(&c_target).await, "sesi target tidak dicabut");
        assert!(u.audit_konfigurasi(target.id).await.is_empty());

        u.tautkan_sso(target.id).await;
        let j = u
            .post(
                &format!("/admin/v1/users/{}/sso/lepas", target.id),
                &c_admin,
                alasan_body(),
            )
            .await;
        assert_eq!((j.status, kode(&j)), diharap, "{mode:?} lepas: {}", j.json);
        assert_eq!(j.json["errors"][0]["type"], "password_login_disabled");
        assert!(u.sso_tertaut(target.id).await, "tautan utuh");
        assert!(u.sesi_hidup(&c_target).await);
        assert!(u.audit_akses(admin.id, "lepas_sso").await.is_empty());

        for jalur in ["password/reset", "sso/lepas"] {
            let j = u
                .post(
                    &format!("/admin/v1/users/{}/{jalur}", Uuid::now_v7()),
                    &c_admin,
                    alasan_body(),
                )
                .await;
            assert_eq!(j.status, StatusCode::NOT_FOUND, "{mode:?} {jalur}");
        }

        if mode == LoginPassword::PlatformAdmin {
            // A target that is a platform admin may still use the password: both calls go through.
            let admin2 = u.akun("adm2", &["platform_admin"]).await;
            u.tautkan_sso(admin2.id).await;
            let j = u
                .post(
                    &format!("/admin/v1/users/{}/password/reset", admin2.id),
                    &c_admin,
                    alasan_body(),
                )
                .await;
            assert_eq!(j.status, StatusCode::OK, "{}", j.json);
            let j = u
                .post(
                    &format!("/admin/v1/users/{}/sso/lepas", admin2.id),
                    &c_admin,
                    alasan_body(),
                )
                .await;
            assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
        }
    }
}

/// In `platform_admin` password mode `createUser` is refused the same way with or without `peran`,
/// also when `peran` grants `platform_admin`: 409 `kata_sandi_dimatikan`, no account, no audit row.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn buat_pengguna_dengan_peran_tetap_ditolak_pada_mode_platform_admin() {
    let u = siapkan_login(LoginPassword::PlatformAdmin).await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.sesi_lain(admin.id).await;
    for peran in [None, Some(json!([{ "peran": "platform_admin" }]))] {
        let nama = format!("baru-{}", Uuid::now_v7().simple());
        let mut body = json!({ "username": nama, "alasan": ALASAN });
        if let Some(p) = peran {
            body["peran"] = p;
        }
        let j = u.post("/admin/v1/users", &c, body).await;
        assert_eq!(
            (j.status, kode(&j)),
            (StatusCode::CONFLICT, "user_state_conflict"),
            "{}",
            j.json
        );
        assert_eq!(j.json["errors"][0]["type"], "password_login_disabled");
        assert!(!j.json.to_string().contains("password_sementara"));
        u.tidak_ada_jejak(admin.id, &nama).await;
    }
}

/// An account created with `platform_admin` holds it and counts as an admin: once its temporary
/// password gate is lifted it can deactivate the creator, which the last-admin guard allows only
/// because the new account is an active, non-expiring platform admin.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn buat_pengguna_dengan_platform_admin_menjadi_admin_yang_dihitung() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let nama = format!("pa-{}", Uuid::now_v7().simple());
    let j = u
        .post(
            "/admin/v1/users",
            &c,
            json!({ "username": nama, "alasan": ALASAN, "peran": [{ "peran": "platform_admin" }] }),
        )
        .await;
    assert_eq!(j.status, StatusCode::CREATED, "{}", j.json);
    assert_eq!(j.json["pengguna"]["peran"][0]["peran"], "platform_admin");
    let id: Uuid = j.json["pengguna"]["pengguna_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(u.peran_aktif(id).await, vec!["platform_admin"]);

    // Lift the temporary-password gate, then the new admin deactivates the creator (the last-admin
    // guard passes because the new account counts).
    sqlx::query("UPDATE admin_user SET ganti_password_wajib = false WHERE pengguna_id = $1")
        .bind(id)
        .execute(&u.su)
        .await
        .unwrap();
    let c_baru = u.sesi_lain(id).await;
    let j = u
        .post(
            &format!("/admin/v1/users/{}/nonaktifkan", admin.id),
            &c_baru,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert!(!u.aktif(admin.id).await);
}

/// `createUser` takes only `[a-z0-9._-]{3,100}`: anything else (a space, an uppercase letter, a
/// look-alike letter, a control character) is 422 `username` `format` and creates nothing.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn username_hanya_huruf_kecil_angka_titik_garis_bawah_dan_strip() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    for salah in [
        "ada spasi".to_owned(),
        "Besar".to_owned(),
        "k\u{0430}t".to_owned(), // Cyrillic "а" inside "kat"
        "kon\u{0007}trol".to_owned(),
        "baris\nbaru".to_owned(),
        "surel@contoh.test".to_owned(),
        "tilde~".to_owned(),
        "zero\u{200b}width".to_owned(),
        "a".repeat(101),
    ] {
        let j = u
            .post(
                "/admin/v1/users",
                &c,
                json!({ "username": salah, "alasan": ALASAN }),
            )
            .await;
        assert_eq!(
            (
                j.status,
                Some(jalur(&j.json["errors"][0]).as_str()),
                j.json["errors"][0]["type"].as_str()
            ),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Some("username"),
                Some("string_pattern_mismatch")
            ),
            "{salah:?}: {}",
            j.json
        );
        assert_eq!(u.jumlah_pengguna(&salah).await, 0, "{salah:?}");
    }
    let sufiks = Uuid::now_v7().simple().to_string();
    for sah in [format!("ops.admin-1.{sufiks}"), format!("a_b.c-{sufiks}")] {
        let j = u
            .post(
                "/admin/v1/users",
                &c,
                json!({ "username": sah, "alasan": ALASAN }),
            )
            .await;
        assert_eq!(j.status, StatusCode::CREATED, "{sah}: {}", j.json);
    }
}

// -------------------------------------------------------------------------------------------------
// Roles
// -------------------------------------------------------------------------------------------------

/// grantUserRole and revokeUserRole: the audit rows carry the real IP and the actor's session id, the
/// target's sessions end, the answer is the user after the change, errors are the closed set.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn beri_dan_cabut_peran_dengan_audit_dan_pencabutan_sesi() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let sesi_admin = u.id_sesi(&c_admin).await;
    let target = u.akun("tgt", &[]).await;
    let c_target = u.masuk(&target).await;

    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c_admin,
            json!({ "peran": "auditor", "berlaku_sampai": u.sekarang() + Duration::days(30), "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert_eq!(peran_nama(&j.json), vec!["auditor"]);
    assert!(j.json["peran"][0]["berlaku_sampai"].is_string());
    assert!(j.json["peran"][0]["diberikan_at"].is_string());
    assert!(!u.sesi_hidup(&c_target).await, "sesi target dicabut");
    assert!(u.sesi_hidup(&c_admin).await);

    let akses = u.audit_akses(admin.id, "ubah_peran").await;
    assert_eq!(akses.len(), 1);
    assert_eq!(akses[0].0, "diizinkan");
    assert_eq!(akses[0].1, IP_UJI, "IP asli, bukan penanda CLI");
    assert_eq!(akses[0].2, sesi_admin, "sesi asli, bukan penanda CLI");
    assert!(
        akses[0].4.contains("\"perubahan\": \"beri\"") && akses[0].4.contains("\"cara\": \"api\"")
    );
    let konfigurasi = u.audit_konfigurasi(target.id).await;
    assert_eq!(konfigurasi.len(), 1);
    assert_eq!(
        (konfigurasi[0].0, konfigurasi[0].1.as_str()),
        (admin.id, "ubah")
    );
    assert_eq!(konfigurasi[0].3, ALASAN);

    // Already held, client_owner without a client, an unknown role, an expiry in the past: closed errors.
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c_admin,
            json!({ "peran": "auditor", "berlaku_sampai": u.sekarang() + Duration::days(30), "alasan": ALASAN }),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "user_state_conflict")
    );
    assert_eq!(j.json["errors"][0]["type"], "role_already_held");
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c_admin,
            json!({ "peran": "client_owner", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j.json["errors"][0]["type"], "client_required");
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c_admin,
            json!({ "peran": "dewa", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c_admin,
            json!({ "peran": "operator", "berlaku_sampai": u.sekarang() - Duration::days(1), "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j.json["errors"][0]["type"], "expired");
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", Uuid::now_v7()),
            &c_admin,
            json!({ "peran": "operator", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NOT_FOUND);
    assert_eq!(
        u.audit_akses(admin.id, "ubah_peran").await.len(),
        1,
        "penolakan tidak menulis audit"
    );

    // Operator on top, then revoke the auditor: the answer shows what is left.
    let c_target = u.masuk(&target).await;
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c_admin,
            json!({ "peran": "operator", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert_eq!(peran_nama(&j.json), vec!["auditor", "operator"]);
    assert!(!u.sesi_hidup(&c_target).await);
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran/auditor/cabut", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert_eq!(peran_nama(&j.json), vec!["operator"]);
    assert_eq!(u.peran_aktif(target.id).await, vec!["operator"]);
    let akses = u.audit_akses(admin.id, "ubah_peran").await;
    assert_eq!(akses.len(), 3);
    assert!(akses.iter().all(|r| r.1 == IP_UJI && r.2 == sesi_admin));
    assert!(akses[2].4.contains("\"perubahan\": \"cabut\""));
    assert_eq!(sumber(&akses).len(), 3);

    // Not held / unknown role in the path.
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran/auditor/cabut", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "user_state_conflict")
    );
    assert_eq!(j.json["errors"][0]["type"], "role_not_held");
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran/dewa/cabut", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j.json["errors"][0]["loc"], json!(["peran"]));
}

/// A platform admin may grant any role to themselves (ADR-0012) and keeps their own session; `getMe`
/// lists `platform_admin` first whatever else they hold; the role they just got works at once.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn admin_memberi_dirinya_peran_tanpa_keluar_dan_peran_shell_platform_admin_dulu() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let c_lain = u.sesi_lain(admin.id).await;

    for peran in ["operator", "auditor"] {
        let j = u
            .post(
                &format!("/admin/v1/users/{}/peran", admin.id),
                &c,
                json!({ "peran": peran, "berlaku_sampai": u.sekarang() + Duration::days(30), "alasan": ALASAN }),
            )
            .await;
        assert_eq!(j.status, StatusCode::OK, "{peran}: {}", j.json);
    }
    assert!(u.sesi_hidup(&c).await, "sesi sendiri dipertahankan");
    assert!(
        !u.sesi_hidup(&c_lain).await,
        "sesi lain milik pelaku ikut dicabut"
    );

    let me = u.get("/admin/v1/auth/me", &c).await;
    assert_eq!(me.status, StatusCode::OK);
    assert_eq!(
        me.json["peran"],
        json!(["platform_admin", "auditor", "operator"]),
        "platform_admin pertama, lalu urutan kontrak"
    );
    // The role takes effect now: an auditor-only operation no longer answers `akses_ditolak`.
    let j = u
        .post(
            "/admin/v1/auditor/audit-akses/cari",
            &c,
            json!({ "dari": u.sekarang() - Duration::days(1), "sampai": u.sekarang() }),
        )
        .await;
    assert_ne!(kode(&j), "forbidden", "{}", j.json);
}

/// Self-lockout: an admin cannot deactivate themselves or revoke their own `platform_admin`, even
/// with other admins around; the answer is 409 `aksi_diri_sendiri_dilarang` and nothing changes.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn admin_tidak_bisa_menonaktifkan_atau_menurunkan_dirinya() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let _lain = u.akun("adm2", &["platform_admin"]).await;

    let j = u
        .post(
            &format!("/admin/v1/users/{}/nonaktifkan", admin.id),
            &c,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "self_action_forbidden")
    );
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran/platform_admin/cabut", admin.id),
            &c,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "self_action_forbidden")
    );
    // Revoking any other of one's own roles is allowed (only platform_admin is protected).
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", admin.id),
            &c,
            json!({ "peran": "operator", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK);
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran/operator/cabut", admin.id),
            &c,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert!(u.aktif(admin.id).await);
    assert_eq!(u.peran_aktif(admin.id).await, vec!["platform_admin"]);
    assert!(u.sesi_hidup(&c).await);
    assert!(
        u.audit_akses(admin.id, "ubah_peran").await.len() == 2,
        "hanya dua perubahan sah yang tercatat"
    );
}

/// Two admins revoke each other's `platform_admin` at the same moment. The service serialises them
/// (`kunci_admin_aktif`): exactly one revocation lands, the other caller is no longer an admin when its
/// turn comes (401 or 403), and one platform admin of the pair remains. 409 `admin_terakhir` is the guard
/// behind this for the one case the other guards leave open (the CLI revoking its own actor), covered
/// in `cli_pg.rs`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn dua_pencabutan_silang_bersamaan_menyisakan_satu_admin() {
    let u = siapkan().await;
    for putaran in 0..4 {
        let a = u.akun("pa-a", &["platform_admin"]).await;
        let b = u.akun("pa-b", &["platform_admin"]).await;
        let (ca, cb) = (u.masuk(&a).await, u.masuk(&b).await);
        let (urla, urlb) = (
            format!("/admin/v1/users/{}/peran/platform_admin/cabut", a.id),
            format!("/admin/v1/users/{}/peran/platform_admin/cabut", b.id),
        );
        // A revokes B and B revokes A. Whichever lands first ends the other's sessions and role.
        let (ra, rb) = tokio::join!(
            u.post(&urlb, &ca, alasan_body()),
            u.post(&urla, &cb, alasan_body()),
        );
        let (menang, kalah) = if ra.status == StatusCode::OK {
            (&ra, &rb)
        } else {
            (&rb, &ra)
        };
        assert_eq!(
            menang.status,
            StatusCode::OK,
            "putaran {putaran}: {} / {}",
            ra.json,
            rb.json
        );
        // The loser was refused at the gateway (session gone: 401) or by the service once it held the lock
        // (no longer an admin: 403), never 200 and never a lock-out.
        assert!(
            matches!(
                (kalah.status, kode(kalah)),
                (StatusCode::UNAUTHORIZED, "unauthenticated")
                    | (StatusCode::FORBIDDEN, "forbidden")
            ),
            "putaran {putaran}: {} {}",
            kalah.status,
            kalah.json
        );
        let tersisa = u.peran_aktif(a.id).await.len() + u.peran_aktif(b.id).await.len();
        assert_eq!(
            tersisa, 1,
            "putaran {putaran}: tepat satu platform_admin tetap"
        );
    }
}

/// `grantUserRole` in `poc`: an auditor grant without `berlaku_sampai` is 422 (R-12); other roles do not need it.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn peran_auditor_di_poc_wajib_berlaku_sampai() {
    let u = siapkan_env(Environment::Poc).await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let target = u.akun("tgt", &[]).await;
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c,
            json!({ "peran": "auditor", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j.json["errors"][0]["loc"], json!(["berlaku_sampai"]));
    assert_eq!(j.json["errors"][0]["type"], "missing");
    let j = u
        .post(
            &format!("/admin/v1/users/{}/peran", target.id),
            &c,
            json!({ "peran": "operator", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
}

/// `platform_admin` is never granted with an expiry (the last-admin guard counts only grants that do
/// not expire): 422 `berlaku_sampai` `tidak_diizinkan`, nothing written. Other roles keep theirs.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn platform_admin_tidak_boleh_diberi_berlaku_sampai() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let target = u.akun("tgt", &[]).await;
    let url = format!("/admin/v1/users/{}/peran", target.id);
    let j = u
        .post(
            &url,
            &c,
            json!({ "peran": "platform_admin", "berlaku_sampai": u.sekarang() + Duration::days(30), "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", j.json);
    assert_eq!(j.json["errors"][0]["loc"], json!(["berlaku_sampai"]));
    assert_eq!(j.json["errors"][0]["type"], "not_allowed");
    assert!(u.peran_aktif(target.id).await.is_empty());
    assert!(u.audit_konfigurasi(target.id).await.is_empty());
    // Without an expiry it goes through, and so does an expiring operator grant.
    let j = u
        .post(
            &url,
            &c,
            json!({ "peran": "platform_admin", "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    let j = u
        .post(
            &url,
            &c,
            json!({ "peran": "operator", "berlaku_sampai": u.sekarang() + Duration::days(30), "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
}

// -------------------------------------------------------------------------------------------------
// Active flag, MFA, SSO
// -------------------------------------------------------------------------------------------------

/// nonaktifkanUser / aktifkanUser: sessions end at once, the login is refused, a repeat is 409.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn nonaktifkan_dan_aktifkan_pengguna() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let sesi_admin = u.id_sesi(&c_admin).await;
    let target = u.akun("tgt", &["operator"]).await;
    let c_target = u.masuk(&target).await;

    let j = u
        .post(
            &format!("/admin/v1/users/{}/nonaktifkan", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert_eq!(j.json["aktif"], false);
    assert!(!u.sesi_hidup(&c_target).await);
    assert_eq!(u.jumlah_sesi(target.id).await, 0);
    assert_eq!(
        u.login_mentah(&target.username, PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );

    let j = u
        .post(
            &format!("/admin/v1/users/{}/nonaktifkan", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "user_state_conflict")
    );
    assert_eq!(j.json["errors"][0]["type"], "already_inactive");

    let j = u
        .post(
            &format!("/admin/v1/users/{}/aktifkan", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    assert_eq!(j.json["aktif"], true);
    assert_eq!(
        u.login_mentah(&target.username, PASSWORD).await.status,
        StatusCode::NO_CONTENT
    );
    let j = u
        .post(
            &format!("/admin/v1/users/{}/aktifkan", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "user_state_conflict")
    );
    assert_eq!(j.json["errors"][0]["type"], "already_active");

    let akses = u.audit_akses(admin.id, "ubah_peran").await;
    assert_eq!(
        akses.len(),
        2,
        "nonaktifkan dan aktifkan; penolakan tidak menulis"
    );
    assert!(akses.iter().all(|r| r.1 == IP_UJI && r.2 == sesi_admin));
    let konfigurasi = u.audit_konfigurasi(target.id).await;
    assert_eq!(
        konfigurasi.iter().map(|r| r.1.as_str()).collect::<Vec<_>>(),
        vec!["nonaktifkan", "aktifkan"]
    );
}

/// resetUserMfa: the TOTP row (here a pending one and an active one), the recovery codes and every
/// session of the target go; `reset_mfa` is audited with the target, the real IP and the actor's
/// session. Nothing to reset is 409; the own account is 409 `aksi_diri_sendiri_dilarang`.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn reset_mfa_pengguna() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let sesi_admin = u.id_sesi(&c_admin).await;
    let target = u.akun("tgt", &["operator"]).await;
    let c_target = u.masuk(&target).await;
    sqlx::query(
        "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status, dikonfirmasi_at) \
         VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-uji', 'aktif', now())",
    )
    .bind(target.id)
    .execute(&u.su)
    .await
    .unwrap();

    let j = u
        .get(&format!("/admin/v1/users/{}", target.id), &c_admin)
        .await;
    assert_eq!(j.json["mfa"]["status"], "aktif");

    let j = u
        .post(
            &format!("/admin/v1/users/{}/mfa/reset", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    assert!(!u.sesi_hidup(&c_target).await);
    let j = u
        .get(&format!("/admin/v1/users/{}", target.id), &c_admin)
        .await;
    assert_eq!(j.json["mfa"]["status"], "tidak_ada");
    let akses = u.audit_akses(admin.id, "reset_mfa").await;
    assert_eq!(akses.len(), 1);
    assert_eq!(akses[0].0, "diizinkan");
    assert_eq!(
        (akses[0].1.as_str(), akses[0].2.as_str()),
        (IP_UJI, sesi_admin.as_str())
    );
    assert_eq!(akses[0].3, Some(target.id));

    let j = u
        .post(
            &format!("/admin/v1/users/{}/mfa/reset", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "user_state_conflict")
    );
    assert_eq!(j.json["errors"][0]["type"], "no_mfa");
    let j = u
        .post(
            &format!("/admin/v1/users/{}/mfa/reset", admin.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "self_action_forbidden")
    );
    assert_eq!(u.audit_akses(admin.id, "reset_mfa").await.len(), 1);
}

/// unlinkUserSso: the link goes, `lepas_sso` is audited with the target and the real IP and session
/// (never the subject), the target's sessions stay; no link is 409; the own account is 409.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn lepas_sso_pengguna() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let sesi_admin = u.id_sesi(&c_admin).await;
    let target = u.akun("tgt", &["operator"]).await;
    let c_target = u.masuk(&target).await;
    let c_target_2 = u.sesi_lain(target.id).await;
    let subjek = format!("sub-rahasia-{}", Uuid::now_v7().simple());
    sqlx::query(
        "INSERT INTO admin_user_sso (pengguna_id, issuer, subjek, ditautkan_oleh) VALUES ($1, 'https://sso.example.test/', $2, $1)",
    )
    .bind(target.id)
    .bind(&subjek)
    .execute(&u.pool)
    .await
    .unwrap();

    let j = u.get("/admin/v1/users", &c_admin).await;
    let baris = j
        .json
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pengguna_id"] == target.id.to_string())
        .unwrap();
    assert_eq!(baris["sso"]["tertaut"], true);
    assert!(baris["sso"]["ditautkan_at"].is_string());
    assert!(
        !j.json.to_string().contains(&subjek),
        "subjek tidak pernah keluar"
    );

    let j = u
        .post(
            &format!("/admin/v1/users/{}/sso/lepas", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    // Unlinking answers a compromised IdP identity: every session of the target ends with it.
    assert!(
        !u.sesi_hidup(&c_target).await && !u.sesi_hidup(&c_target_2).await,
        "semua sesi target dicabut"
    );
    assert_eq!(u.jumlah_sesi(target.id).await, 0);
    assert!(u.sesi_hidup(&c_admin).await, "sesi admin tetap");
    let akses = u.audit_akses(admin.id, "lepas_sso").await;
    assert_eq!(akses.len(), 1);
    assert!(akses[0].4.contains("\"sesi_dicabut\": 2"), "{}", akses[0].4);
    assert_eq!(
        (akses[0].1.as_str(), akses[0].2.as_str()),
        (IP_UJI, sesi_admin.as_str())
    );
    assert_eq!(akses[0].3, Some(target.id));
    assert!(!akses[0].4.contains(&subjek));

    let j = u
        .post(
            &format!("/admin/v1/users/{}/sso/lepas", target.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "user_state_conflict")
    );
    assert_eq!(j.json["errors"][0]["type"], "no_sso_link");
    let j = u
        .post(
            &format!("/admin/v1/users/{}/sso/lepas", admin.id),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(
        (j.status, kode(&j)),
        (StatusCode::CONFLICT, "self_action_forbidden")
    );
}

// -------------------------------------------------------------------------------------------------
// Step-up, reads, logs
// -------------------------------------------------------------------------------------------------

/// Every write of the user management needs a TOTP verification no older than 15 minutes from an admin
/// who has TOTP (403 `mfa_diperlukan`, checked before the body and before the target is looked up);
/// the reads do not; a user without TOTP is not asked (the other tests).
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn semua_tulis_butuh_mfa_segar_bagi_admin_ber_totp() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let rahasia = u.aktifkan_totp(&c).await; // the enrolling session is stamped
    let acak = Uuid::now_v7();
    let tulis: Vec<(String, Value)> = vec![
        (
            "/admin/v1/users".into(),
            json!({ "username": "tidak-akan-dibuat", "alasan": ALASAN }),
        ),
        (
            format!("/admin/v1/users/{acak}/password/reset"),
            alasan_body(),
        ),
        (
            format!("/admin/v1/users/{acak}/peran"),
            json!({ "peran": "operator", "alasan": ALASAN }),
        ),
        (
            format!("/admin/v1/users/{acak}/peran/operator/cabut"),
            alasan_body(),
        ),
        (format!("/admin/v1/users/{acak}/nonaktifkan"), alasan_body()),
        (format!("/admin/v1/users/{acak}/aktifkan"), alasan_body()),
        (format!("/admin/v1/users/{acak}/mfa/reset"), alasan_body()),
        (format!("/admin/v1/users/{acak}/sso/lepas"), alasan_body()),
    ];

    // A session without the stamp (another device): reads pass, every write is `mfa_diperlukan`, even
    // with a body that would be a 422 (the step-up comes first).
    let tanpa_stempel = u.sesi_lain(admin.id).await;
    assert_eq!(
        u.get("/admin/v1/users", &tanpa_stempel).await.status,
        StatusCode::OK
    );
    for (path, body) in &tulis {
        let j = u.post(path, &tanpa_stempel, body.clone()).await;
        assert_eq!(
            (j.status, kode(&j)),
            (StatusCode::FORBIDDEN, "mfa_required"),
            "{path}"
        );
        let j = u.post(path, &tanpa_stempel, json!({ "ngawur": 1 })).await;
        assert_eq!(
            kode(&j),
            "mfa_required",
            "{path}: body salah kalah dari step-up"
        );
    }

    // The stamped session passes the step-up (the target is unknown, so the answer is 404 or 422, not 403).
    let j = u
        .post(
            &format!("/admin/v1/users/{acak}/nonaktifkan"),
            &c,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::NOT_FOUND);

    // Sixteen minutes later the stamp is stale: every write asks again.
    u.lanjut(Duration::minutes(16));
    for (path, body) in &tulis {
        let j = u.post(path, &c, body.clone()).await;
        assert_eq!(kode(&j), "mfa_required", "{path}: stempel lama");
    }
    assert_eq!(
        u.get("/admin/v1/users", &c).await.status,
        StatusCode::OK,
        "baca tidak butuh step-up"
    );

    // Verify, then the write goes through.
    let j = u
        .post(
            "/admin/v1/auth/me/mfa/verifikasi",
            &c,
            json!({ "kode": u.kode_berikut(&rahasia) }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    let nama = format!("stepup-{}", Uuid::now_v7().simple());
    let j = u
        .post(
            "/admin/v1/users",
            &c,
            json!({ "username": nama, "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::CREATED, "{}", j.json);
}

/// listUsers is ordered by username and carries roles in force, the client name, MFA and SSO state;
/// getUser answers one user, 404 for an unknown id and 400 for a path that is not a UUID.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn daftar_dan_detail_pengguna() {
    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c = u.masuk(&admin).await;
    let pemilik = u.akun("zzz-pemilik", &["client_owner"]).await;
    let kedaluwarsa = u.akun("zzz-lama", &[]).await;
    // A role that has expired is not in force: the list must not show it.
    sqlx::query(
        "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, berlaku_sampai) VALUES ($1, 'auditor', $1, now() - interval '1 day')",
    )
    .bind(kedaluwarsa.id)
    .execute(&u.pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO pengguna_mfa (pengguna_id, secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id, status) \
         VALUES ($1, '\\xaa', '\\xbb', '\\xcc', 'kek-uji', 'menunggu_konfirmasi')",
    )
    .bind(pemilik.id)
    .execute(&u.su)
    .await
    .unwrap();

    let j = u.get("/admin/v1/users", &c).await;
    assert_eq!(j.status, StatusCode::OK);
    let daftar = j.json.as_array().unwrap();
    let nama: Vec<&str> = daftar
        .iter()
        .map(|p| p["username"].as_str().unwrap())
        .collect();
    let mut urut = nama.clone();
    urut.sort_unstable();
    assert_eq!(nama, urut, "urut username");
    let cari = |id: Uuid| {
        daftar
            .iter()
            .find(|p| p["pengguna_id"] == id.to_string())
            .unwrap()
    };
    let p = cari(pemilik.id);
    assert_eq!(peran_nama(p), vec!["client_owner"]);
    assert!(
        p["client_id"].is_string()
            && p["client_nama"]
                .as_str()
                .unwrap()
                .starts_with("klien-zzz-pemilik")
    );
    assert_eq!(p["mfa"]["status"], "tertunda");
    assert_eq!(p["sso"], json!({ "tertaut": false, "ditautkan_at": null }));
    assert_eq!(
        cari(kedaluwarsa.id)["peran"],
        json!([]),
        "peran lewat waktu tidak berlaku"
    );
    assert_eq!(peran_nama(cari(admin.id)), vec!["platform_admin"]);
    let teks = j.json.to_string();
    assert!(!teks.contains("password_hash") && !teks.contains("argon2"));

    let j = u.get(&format!("/admin/v1/users/{}", pemilik.id), &c).await;
    assert_eq!(j.status, StatusCode::OK);
    assert_eq!(j.json["username"], pemilik.username.as_str());
    let j = u
        .get(&format!("/admin/v1/users/{}", Uuid::now_v7()), &c)
        .await;
    assert_eq!((j.status, kode(&j)), (StatusCode::NOT_FOUND, "not_found"));
    let j = u.get("/admin/v1/users/bukan-uuid", &c).await;
    assert_eq!(j.status, StatusCode::BAD_REQUEST);
}

/// No password (typed, temporary or new) and no hash reaches a log line, an audit row or a response other
/// than the one-time bodies, on the success and the failure paths.
#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kata_sandi_tidak_muncul_di_log_maupun_audit() {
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

    let u = siapkan().await;
    let admin = u.akun("adm", &["platform_admin"]).await;
    let c_admin = u.masuk(&admin).await;
    let nama = format!("log-{}", Uuid::now_v7().simple());
    let j = u
        .post(
            "/admin/v1/users",
            &c_admin,
            json!({ "username": nama, "alasan": ALASAN }),
        )
        .await;
    assert_eq!(j.status, StatusCode::CREATED);
    let sementara = j.json["password_sementara"].as_str().unwrap().to_owned();
    let id: Uuid = j.json["pengguna"]["pengguna_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let akun = Akun {
        id,
        username: nama.clone(),
    };
    let c_baru = u.masuk_dengan(&akun, &sementara).await;
    // Failure path (wrong current password), then the success path.
    let salah = "salah-sekali-kata-sandi-ini";
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c_baru,
            json!({ "password_lama": salah, "password_baru": PASSWORD_BARU }),
        )
        .await;
    assert_eq!(j.status, StatusCode::FORBIDDEN);
    let j = u
        .post(
            "/admin/v1/auth/me/password",
            &c_baru,
            json!({ "password_lama": sementara, "password_baru": PASSWORD_BARU }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT);
    let j = u
        .post(
            &format!("/admin/v1/users/{id}/password/reset"),
            &c_admin,
            alasan_body(),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK);
    let reset = j.json["password_sementara"].as_str().unwrap().to_owned();

    let log = String::from_utf8_lossy(&penyangga.0.lock().unwrap()).into_owned();
    let audit: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(to_jsonb(k)::text, ' '), '') FROM audit_konfigurasi k WHERE k.entitas_id = $1 OR k.pengguna_id = $1 OR k.pengguna_id = $2",
    )
    .bind(id)
    .bind(admin.id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    let akses: String = sqlx::query_scalar(
        "SELECT coalesce(string_agg(to_jsonb(a)::text, ' '), '') FROM audit_akses a WHERE a.pengguna_id = $1 OR a.pengguna_id = $2",
    )
    .bind(id)
    .bind(admin.id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    for rahasia in [
        sementara.as_str(),
        reset.as_str(),
        PASSWORD_BARU,
        salah,
        PASSWORD,
    ] {
        assert!(!log.contains(rahasia), "log memuat kata sandi");
        assert!(
            !audit.contains(rahasia),
            "audit_konfigurasi memuat kata sandi"
        );
        assert!(!akses.contains(rahasia), "audit_akses memuat kata sandi");
    }
    assert!(!log.contains("$argon2") && !audit.contains("$argon2") && !akses.contains("$argon2"));
}

/// `loc` of an error item joined with `/` (`["peran", 0, "berlaku_sampai"]` is
/// `peran/0/berlaku_sampai`).
fn jalur(e: &Value) -> String {
    e["loc"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}
