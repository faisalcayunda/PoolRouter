//! Self-service MFA over HTTP against real PostgreSQL and Redis (ADR-0011): enrol, confirm, disable,
//! replace recovery codes, step-up, the fresh-verification guard on the sensitive operations, the
//! shared limiter and `POOLROUTER_ADMIN_LOGIN_PASSWORD`.
//!
//! The seam is the admin `Router` driven with `tower::ServiceExt::oneshot`, real cookies and
//! `Origin` headers, like `admin_mfa_pg.rs`. The clock is injected: the 10 minute pending-secret
//! lifetime and the 15 minute freshness window are tested by moving it, never by sleeping.
//!
//! Run by `make -C backend uji-pg`; `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL`,
//! `POOLROUTER_TEST_DATABASE_URL_SU` and `POOLROUTER_TEST_REDIS`.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use poolrouter_core::admin::TokenSesi;
use poolrouter_core::admin::mfa::totp;
use poolrouter_core::admin::origin::AsalUi;
use poolrouter_core::admin::password::{KebijakanPassword, ParameterArgon2, hash_password};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::config::LoginPassword;
use poolrouter_core::secret::Brankas;
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const COOKIE_PRA_SESI: &str = "__Host-pr_mfa";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji-mandiri";
const PASSWORD: &str = "kata-sandi-sintetis-yang-panjang";
const MULAI: &str = "/admin/v1/auth/me/mfa/daftar";
const KONFIRMASI: &str = "/admin/v1/auth/me/mfa/daftar/konfirmasi";
const NONAKTIF: &str = "/admin/v1/auth/me/mfa/nonaktifkan";
const KODE_PEMULIHAN: &str = "/admin/v1/auth/me/mfa/kode-pemulihan";
const VERIFIKASI: &str = "/admin/v1/auth/me/mfa/verifikasi";

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 11, 18, 8, 0, 0).unwrap()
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

fn brankas() -> Brankas {
    Brankas::dari_isi_kek(&"5a".repeat(32)).unwrap()
}

async fn siapkan(peran: &[&str]) -> Uji {
    siapkan_dengan(peran, LoginPassword::Semua).await
}

/// A user with the given roles and a known password, plus the two accounts that propose and
/// approve the role grants (A-02: nobody grants a role to themselves).
async fn siapkan_dengan(peran: &[&str], mode: LoginPassword) -> Uji {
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

    let uid = Uuid::now_v7();
    let penerbit = Uuid::now_v7();
    let penyetuju = Uuid::now_v7();
    let username = format!("mnd-{}", uid.simple());
    let hash = hash_password(PASSWORD, KebijakanPassword::f0(), ParameterArgon2::OWASP)
        .unwrap()
        .to_string();
    let client_id = if peran.contains(&"client_owner") {
        let cid = Uuid::now_v7();
        sqlx::query("INSERT INTO client (client_id, nama) VALUES ($1, $2)")
            .bind(cid)
            .bind(format!("klien-mnd-{}", cid.simple()))
            .execute(&pool)
            .await
            .unwrap();
        Some(cid)
    } else {
        None
    };
    for (id, nama, h, cid) in [
        (uid, username.clone(), hash.clone(), client_id),
        (
            penerbit,
            format!("penerbit-{}", penerbit.simple()),
            "x".to_owned(),
            None,
        ),
        (
            penyetuju,
            format!("penyetuju-{}", penyetuju.simple()),
            "x".to_owned(),
            None,
        ),
    ] {
        sqlx::query(
            "INSERT INTO admin_user (pengguna_id, username, password_hash, client_id) VALUES ($1, $2, $3, $4)",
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
        brankas(),
        redis::Client::open(redis_url).unwrap(),
    )
    .dengan_login_password(mode)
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

struct Jawaban {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    json: Value,
}

impl Uji {
    /// Move the injected clock forward from wherever it is now.
    fn lanjut(&self, d: Duration) {
        let mut j = self.jam.lock().unwrap();
        *j += d;
    }

    fn sekarang(&self) -> DateTime<Utc> {
        *self.jam.lock().unwrap()
    }

    /// A TOTP code for the clock the server is on now.
    fn kode(&self, rahasia: &str) -> String {
        totp::hitung(rahasia, (self.sekarang().timestamp() / 30) as u64)
    }

    /// The next code: anti-replay (MF-03) refuses a step that was already accepted, so the clock
    /// moves one step first.
    fn kode_berikut(&self, rahasia: &str) -> String {
        self.lanjut(Duration::seconds(30));
        self.kode(rahasia)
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
        let bytes = to_bytes(body, 64 * 1024).await.unwrap();
        Jawaban {
            status: parts.status,
            headers: parts.headers,
            json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    async fn post(&self, path: &str, cookie: &str, body: Value) -> Jawaban {
        self.minta(Method::POST, path, Some(cookie), Some(body))
            .await
    }

    async fn login_dengan(&self, password: &str) -> Jawaban {
        self.minta(
            Method::POST,
            "/admin/v1/auth/login",
            None,
            Some(json!({ "username": self.username, "password": password })),
        )
        .await
    }

    fn cookie(headers: &axum::http::HeaderMap, nama: &str) -> Option<String> {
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

    /// Log in with the password of a user who has no TOTP; returns the session cookie header value.
    async fn sesi(&self) -> String {
        let j = self.login_dengan(PASSWORD).await;
        assert_eq!(
            j.status,
            StatusCode::NO_CONTENT,
            "login tanpa TOTP: {}",
            j.json
        );
        format!(
            "{COOKIE_SESI}={}",
            Self::cookie(&j.headers, COOKIE_SESI).unwrap()
        )
    }

    /// Enrol through the real endpoints on `cookie`: returns the base32 secret and the recovery codes.
    async fn aktifkan(&self, cookie: &str) -> (String, Vec<String>) {
        let j = self
            .post(MULAI, cookie, json!({ "password": PASSWORD }))
            .await;
        assert_eq!(j.status, StatusCode::OK, "mulai: {}", j.json);
        let rahasia = j.json["rahasia_base32"].as_str().unwrap().to_owned();
        let kode = self.kode(&rahasia);
        let j = self
            .post(KONFIRMASI, cookie, json!({ "kode_totp": kode }))
            .await;
        assert_eq!(j.status, StatusCode::OK, "konfirmasi: {}", j.json);
        let pemulihan = j.json["kode_pemulihan"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        (rahasia, pemulihan)
    }

    /// Log in a user who has TOTP, through the code step; returns the session cookie header value.
    async fn sesi_dengan_totp(&self, rahasia: &str) -> String {
        let j = self.login_dengan(PASSWORD).await;
        assert_eq!(j.status, StatusCode::OK, "{}", j.json);
        let pra = Self::cookie(&j.headers, COOKIE_PRA_SESI).unwrap();
        let kode = self.kode_berikut(rahasia);
        let j = self
            .minta(
                Method::POST,
                "/admin/v1/auth/mfa",
                Some(&format!("{COOKIE_PRA_SESI}={pra}")),
                Some(json!({ "kode": kode })),
            )
            .await;
        assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
        format!(
            "{COOKIE_SESI}={}",
            Self::cookie(&j.headers, COOKIE_SESI).unwrap()
        )
    }

    /// A second session row for the same user, as another device would hold.
    async fn sesi_lain(&self, dengan_stempel: bool) -> String {
        let token = TokenSesi::baru();
        let store = SesiStore::baru(self.pool.clone());
        if dengan_stempel {
            store
                .terbitkan_terverifikasi_mfa(self.pengguna_id, &token.hash(), None, self.sekarang())
                .await
                .unwrap();
        } else {
            store
                .terbitkan(self.pengguna_id, &token.hash(), None, self.sekarang())
                .await
                .unwrap();
        }
        format!("{COOKIE_SESI}={}", token.sebagai_b64())
    }

    async fn sesi_hidup(&self, cookie: &str) -> bool {
        self.minta(Method::GET, "/admin/v1/auth/sesi", Some(cookie), None)
            .await
            .status
            == StatusCode::OK
    }

    async fn status_mfa(&self) -> Option<String> {
        sqlx::query_scalar("SELECT status FROM pengguna_mfa WHERE pengguna_id = $1")
            .bind(self.pengguna_id)
            .fetch_optional(&self.pool)
            .await
            .unwrap()
    }

    async fn jumlah_kode_pemulihan(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM kode_pemulihan_mfa WHERE pengguna_id = $1")
            .bind(self.pengguna_id)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// The stamp of the session behind `cookie`.
    async fn stempel(&self, cookie: &str) -> Option<DateTime<Utc>> {
        let token = cookie.split_once('=').unwrap().1;
        let hash = TokenSesi::dari_b64(token).unwrap().hash();
        sqlx::query_scalar(
            "SELECT mfa_terverifikasi_at FROM admin_session WHERE token_sha256 = decode($1, 'hex')",
        )
        .bind(hash.as_str())
        .fetch_one(&self.pool)
        .await
        .unwrap()
    }

    /// The same, only the rows whose `filter_kueri.tahap` is `tahap`.
    async fn audit_tahap(
        &self,
        aksi: &str,
        tahap: &str,
    ) -> Vec<(String, Option<Uuid>, String, String)> {
        sqlx::query_as(
            "SELECT hasil, target_pengguna_id, sesi_id, peran FROM audit_akses \
             WHERE pengguna_id = $1 AND aksi = $2 AND filter_kueri ->> 'tahap' = $3 \
             ORDER BY terjadi_at, audit_id",
        )
        .bind(self.pengguna_id)
        .bind(aksi)
        .bind(tahap)
        .fetch_all(&self.su)
        .await
        .unwrap()
    }

    /// `audit_akses` rows of one action for this user: (hasil, target, sesi_id, peran).
    async fn audit(&self, aksi: &str) -> Vec<(String, Option<Uuid>, String, String)> {
        sqlx::query_as(
            "SELECT hasil, target_pengguna_id, sesi_id, peran FROM audit_akses \
             WHERE pengguna_id = $1 AND aksi = $2 ORDER BY terjadi_at, audit_id",
        )
        .bind(self.pengguna_id)
        .bind(aksi)
        .fetch_all(&self.su)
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
}

fn kode_masalah(j: &Jawaban) -> Option<&str> {
    j.json["code"].as_str()
}

// --- enrol and confirm -----------------------------------------------------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn pendaftaran_mandiri_berjalan_untuk_semua_peran() {
    for peran in ["auditor", "platform_admin", "operator", "client_owner"] {
        let u = siapkan(&[peran]).await;
        let cookie = u.sesi().await;
        let sesi_id = u.id_sesi(&cookie).await;

        let mulai = u
            .post(MULAI, &cookie, json!({ "password": PASSWORD }))
            .await;
        assert_eq!(mulai.status, StatusCode::OK, "{peran}: {}", mulai.json);
        assert_eq!(
            mulai.headers.get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        let uri = mulai.json["otpauth_uri"].as_str().unwrap();
        assert!(uri.starts_with("otpauth://totp/PoolRouter:"), "{uri}");
        let rahasia = mulai.json["rahasia_base32"].as_str().unwrap().to_owned();
        assert!(uri.contains(&rahasia));
        // The pending secret expires 10 minutes after the start, by the injected clock.
        let kedaluwarsa: DateTime<Utc> = mulai.json["kedaluwarsa_at"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(kedaluwarsa, t0() + Duration::minutes(10));
        assert_eq!(u.status_mfa().await.as_deref(), Some("menunggu_konfirmasi"));
        assert_eq!(
            u.stempel(&cookie).await,
            None,
            "belum ada stempel sebelum konfirmasi"
        );

        let konfirmasi = u
            .post(
                KONFIRMASI,
                &cookie,
                json!({ "kode_totp": u.kode(&rahasia) }),
            )
            .await;
        assert_eq!(
            konfirmasi.status,
            StatusCode::OK,
            "{peran}: {}",
            konfirmasi.json
        );
        let kode = konfirmasi.json["kode_pemulihan"].as_array().unwrap();
        assert_eq!(kode.len(), 10);
        assert!(kode.iter().all(|k| k.as_str().unwrap().len() == 10));

        assert_eq!(u.status_mfa().await.as_deref(), Some("aktif"));
        assert_eq!(u.jumlah_kode_pemulihan().await, 10);
        // Only argon2id hashes are stored, never the codes.
        let hashes: Vec<String> =
            sqlx::query_scalar("SELECT kode_hash FROM kode_pemulihan_mfa WHERE pengguna_id = $1")
                .bind(u.pengguna_id)
                .fetch_all(&u.pool)
                .await
                .unwrap();
        assert!(hashes.iter().all(|h| h.starts_with("$argon2id$")));
        for k in kode {
            assert!(!hashes.iter().any(|h| h.contains(k.as_str().unwrap())));
        }
        // This session is stamped, and the enrolment is on record against it.
        assert_eq!(u.stempel(&cookie).await, Some(t0()));
        // A secret was issued (start) and then activated (confirmation): two rows, told apart by `tahap`.
        let mulai_audit = u.audit_tahap("daftar_mfa", "mulai").await;
        assert_eq!(
            mulai_audit.len(),
            1,
            "{peran}: baris saat rahasia diterbitkan"
        );
        assert_eq!(mulai_audit[0].0, "diizinkan");
        assert_eq!(mulai_audit[0].1, Some(u.pengguna_id));
        let audit = u.audit_tahap("daftar_mfa", "konfirmasi").await;
        assert_eq!(audit.len(), 1, "{peran}");
        assert_eq!(audit[0].0, "diizinkan");
        assert_eq!(audit[0].1, Some(u.pengguna_id), "target = pelaku");
        assert_eq!(audit[0].2, sesi_id);
        assert_eq!(
            audit[0].3, peran,
            "baris audit memuat peran sesungguhnya, bukan peran tetap"
        );
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn mulai_dengan_kata_sandi_salah_403_tanpa_rahasia_dan_tercatat() {
    let u = siapkan(&["operator"]).await;
    let cookie = u.sesi().await;
    let j = u
        .post(
            MULAI,
            &cookie,
            json!({ "password": "bukan-kata-sandi-benar-sama-sekali" }),
        )
        .await;
    // Never 401 inside a session: the client would take it as the end of the session.
    assert_eq!(j.status, StatusCode::FORBIDDEN);
    assert_eq!(kode_masalah(&j), Some("reauthentication_failed"));
    assert!(j.json.get("rahasia_base32").is_none());
    assert_eq!(u.status_mfa().await, None, "tidak ada rahasia tertunda");
    assert!(u.sesi_hidup(&cookie).await, "sesi tetap hidup");
    let audit = u.audit("daftar_mfa").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(audit[0].0, "ditolak");
    assert_eq!(audit[0].1, Some(u.pengguna_id));
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn mulai_saat_mfa_sudah_aktif_409_dan_rahasia_lama_utuh() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    let j = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(j.status, StatusCode::CONFLICT);
    assert_eq!(kode_masalah(&j), Some("mfa_state_conflict"));
    assert_eq!(u.status_mfa().await.as_deref(), Some("aktif"));
    // The old secret still verifies: nothing was replaced.
    let kode = u.kode_berikut(&rahasia);
    let j = u.post(VERIFIKASI, &cookie, json!({ "kode": kode })).await;
    assert_eq!(j.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn mulai_ulang_mengganti_rahasia_tertunda() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let a = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    let lama = a.json["rahasia_base32"].as_str().unwrap().to_owned();
    let b = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    let baru = b.json["rahasia_base32"].as_str().unwrap().to_owned();
    assert_ne!(lama, baru);
    // A code of the replaced secret no longer confirms.
    let j = u
        .post(KONFIRMASI, &cookie, json!({ "kode_totp": u.kode(&lama) }))
        .await;
    assert_eq!(j.status, StatusCode::FORBIDDEN);
    let j = u
        .post(KONFIRMASI, &cookie, json!({ "kode_totp": u.kode(&baru) }))
        .await;
    assert_eq!(j.status, StatusCode::OK);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn konfirmasi_dengan_kode_salah_403_dan_tetap_tertunda() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let mulai = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    let rahasia = mulai.json["rahasia_base32"].as_str().unwrap().to_owned();
    let salah = if u.kode(&rahasia) == "000000" {
        "111111"
    } else {
        "000000"
    };
    let j = u
        .post(KONFIRMASI, &cookie, json!({ "kode_totp": salah }))
        .await;
    assert_eq!(j.status, StatusCode::FORBIDDEN);
    assert_eq!(kode_masalah(&j), Some("reauthentication_failed"));
    assert_eq!(u.status_mfa().await.as_deref(), Some("menunggu_konfirmasi"));
    assert_eq!(u.jumlah_kode_pemulihan().await, 0);
    let ditolak: Vec<_> = u
        .audit("daftar_mfa")
        .await
        .into_iter()
        .filter(|a| a.0 == "ditolak")
        .collect();
    assert_eq!(ditolak.len(), 1);
    assert!(u.audit_tahap("daftar_mfa", "konfirmasi").await.is_empty());
    // The right code still works afterwards.
    let j = u
        .post(
            KONFIRMASI,
            &cookie,
            json!({ "kode_totp": u.kode(&rahasia) }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn konfirmasi_tanpa_pendaftaran_tertunda_409() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let j = u
        .post(KONFIRMASI, &cookie, json!({ "kode_totp": "123456" }))
        .await;
    assert_eq!(j.status, StatusCode::CONFLICT);
    assert_eq!(kode_masalah(&j), Some("mfa_state_conflict"));
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn konfirmasi_menolak_secret_tertunda_lebih_dari_sepuluh_menit() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let mulai = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    let rahasia = mulai.json["rahasia_base32"].as_str().unwrap().to_owned();
    // 10 minutes and 1 second later the pending secret is refused, even with a correct code.
    u.lanjut(Duration::minutes(10) + Duration::seconds(1));
    let j = u
        .post(
            KONFIRMASI,
            &cookie,
            json!({ "kode_totp": u.kode(&rahasia) }),
        )
        .await;
    assert_eq!(j.status, StatusCode::CONFLICT);
    assert_eq!(kode_masalah(&j), Some("mfa_state_conflict"));
    assert_eq!(
        u.status_mfa().await.as_deref(),
        Some("menunggu_konfirmasi"),
        "tidak menjadi aktif"
    );
    // Starting again gives a fresh 10 minutes.
    let mulai = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(mulai.status, StatusCode::OK);
    let baru = mulai.json["rahasia_base32"].as_str().unwrap().to_owned();
    let j = u
        .post(KONFIRMASI, &cookie, json!({ "kode_totp": u.kode(&baru) }))
        .await;
    assert_eq!(j.status, StatusCode::OK);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn konfirmasi_tepat_sepuluh_menit_masih_diterima() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let mulai = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    let rahasia = mulai.json["rahasia_base32"].as_str().unwrap().to_owned();
    u.lanjut(Duration::minutes(10));
    let j = u
        .post(
            KONFIRMASI,
            &cookie,
            json!({ "kode_totp": u.kode(&rahasia) }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn konfirmasi_ulang_setelah_aktif_409() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    let kode = u.kode_berikut(&rahasia);
    let j = u
        .post(KONFIRMASI, &cookie, json!({ "kode_totp": kode }))
        .await;
    assert_eq!(j.status, StatusCode::CONFLICT);
    assert_eq!(kode_masalah(&j), Some("mfa_state_conflict"));
    assert_eq!(
        u.audit_tahap("daftar_mfa", "konfirmasi").await.len(),
        1,
        "tidak ada baris konfirmasi kedua"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kode_totp_yang_sudah_dipakai_tidak_bisa_diulang() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    // The confirmation spent this step; the same code at step-up is a replay.
    let j = u
        .post(VERIFIKASI, &cookie, json!({ "kode": u.kode(&rahasia) }))
        .await;
    assert_eq!(j.status, StatusCode::FORBIDDEN);
    assert_eq!(kode_masalah(&j), Some("reauthentication_failed"));
    let kode = u.kode_berikut(&rahasia);
    assert_eq!(
        u.post(VERIFIKASI, &cookie, json!({ "kode": kode }))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    // And the replay of that one.
    assert_eq!(
        u.post(VERIFIKASI, &cookie, json!({ "kode": kode }))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn pendaftaran_mencabut_sesi_lain_dan_mempertahankan_sesi_ini() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let lain1 = u.sesi_lain(false).await;
    let lain2 = u.sesi_lain(false).await;
    assert!(u.sesi_hidup(&lain1).await && u.sesi_hidup(&lain2).await);
    let (dibuat, kedaluwarsa): (DateTime<Utc>, DateTime<Utc>) = {
        let token = cookie.split_once('=').unwrap().1;
        let hash = TokenSesi::dari_b64(token).unwrap().hash();
        sqlx::query_as("SELECT dibuat_at, kedaluwarsa_at FROM admin_session WHERE token_sha256 = decode($1, 'hex')")
            .bind(hash.as_str())
            .fetch_one(&u.pool)
            .await
            .unwrap()
    };

    u.aktifkan(&cookie).await;

    assert!(
        !u.sesi_hidup(&lain1).await && !u.sesi_hidup(&lain2).await,
        "sesi lain dihapus"
    );
    assert!(u.sesi_hidup(&cookie).await, "sesi ini dipertahankan");
    let sesi: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_session WHERE pengguna_id = $1")
        .bind(u.pengguna_id)
        .fetch_one(&u.pool)
        .await
        .unwrap();
    assert_eq!(sesi, 1);
    // Keeping the row keeps its 8 hour absolute limit: a new session would have reset it.
    let token = cookie.split_once('=').unwrap().1;
    let hash = TokenSesi::dari_b64(token).unwrap().hash();
    let (dibuat2, kedaluwarsa2): (DateTime<Utc>, DateTime<Utc>) =
        sqlx::query_as("SELECT dibuat_at, kedaluwarsa_at FROM admin_session WHERE token_sha256 = decode($1, 'hex')")
            .bind(hash.as_str())
            .fetch_one(&u.pool)
            .await
            .unwrap();
    assert_eq!((dibuat2, kedaluwarsa2), (dibuat, kedaluwarsa));
}

// --- disable ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn nonaktifkan_dengan_totp_menghapus_mfa_kode_dan_sesi_lain() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    let lain = u.sesi_lain(true).await;
    assert!(u.sesi_hidup(&lain).await);
    let kode = u.kode_berikut(&rahasia);

    let j = u
        .post(
            NONAKTIF,
            &cookie,
            json!({ "password": PASSWORD, "kode": kode }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);

    assert_eq!(u.status_mfa().await, None);
    assert_eq!(u.jumlah_kode_pemulihan().await, 0);
    assert!(!u.sesi_hidup(&lain).await, "sesi lain dihapus");
    assert!(u.sesi_hidup(&cookie).await, "sesi ini dipertahankan");
    assert_eq!(
        u.stempel(&cookie).await,
        None,
        "stempel sesi ini dibersihkan"
    );
    let audit = u.audit("nonaktifkan_mfa").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (audit[0].0.as_str(), audit[0].1),
        ("diizinkan", Some(u.pengguna_id))
    );
    // The next login is one step again.
    assert_eq!(
        u.login_dengan(PASSWORD).await.status,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn nonaktifkan_dengan_kode_pemulihan_memakainya_dan_mencatat_keduanya() {
    let u = siapkan(&["operator"]).await;
    let cookie = u.sesi().await;
    let (_, pemulihan) = u.aktifkan(&cookie).await;
    let j = u
        .post(
            NONAKTIF,
            &cookie,
            json!({ "password": PASSWORD, "kode_pemulihan": pemulihan[3] }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT, "{}", j.json);
    assert_eq!(u.status_mfa().await, None);
    assert_eq!(u.audit("pakai_kode_pemulihan").await.len(), 1);
    assert_eq!(u.audit("nonaktifkan_mfa").await.len(), 1);
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn nonaktifkan_dengan_kata_sandi_atau_kode_salah_403_dan_mfa_tetap() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    let kode = u.kode_berikut(&rahasia);

    let j = u
        .post(
            NONAKTIF,
            &cookie,
            json!({ "password": "bukan-kata-sandi-yang-benar", "kode": kode }),
        )
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );
    let j = u
        .post(
            NONAKTIF,
            &cookie,
            json!({ "password": PASSWORD, "kode": "000000" }),
        )
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );
    let j = u
        .post(
            NONAKTIF,
            &cookie,
            json!({ "password": PASSWORD, "kode_pemulihan": "SALAHSALAH" }),
        )
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );

    assert_eq!(u.status_mfa().await.as_deref(), Some("aktif"));
    assert_eq!(u.jumlah_kode_pemulihan().await, 10);
    assert!(u.sesi_hidup(&cookie).await);
    let ditolak: Vec<_> = u.audit("nonaktifkan_mfa").await;
    assert_eq!(ditolak.len(), 3);
    assert!(
        ditolak
            .iter()
            .all(|a| a.0 == "ditolak" && a.1 == Some(u.pengguna_id))
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn nonaktifkan_tanpa_mfa_aktif_409_dan_badan_ganda_422() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let j = u
        .post(
            NONAKTIF,
            &cookie,
            json!({ "password": PASSWORD, "kode": "123456" }),
        )
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::CONFLICT, Some("mfa_state_conflict"))
    );
    // Neither or both code kinds is a client error, not a guess.
    let j = u
        .post(NONAKTIF, &cookie, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    let j = u
        .post(
            NONAKTIF,
            &cookie,
            json!({ "password": PASSWORD, "kode": "123456", "kode_pemulihan": "ABCDEFGHIJ" }),
        )
        .await;
    assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
}

// --- recovery codes --------------------------------------------------------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn ganti_kode_pemulihan_membuat_sepuluh_baru_dan_mematikan_yang_lama() {
    let u = siapkan(&["platform_admin"]).await;
    let cookie = u.sesi().await;
    let (rahasia, lama) = u.aktifkan(&cookie).await;
    let lain = u.sesi_lain(true).await;
    let kode = u.kode_berikut(&rahasia);

    let j = u
        .post(
            KODE_PEMULIHAN,
            &cookie,
            json!({ "password": PASSWORD, "kode": kode }),
        )
        .await;
    assert_eq!(j.status, StatusCode::OK, "{}", j.json);
    let baru: Vec<String> = j.json["kode_pemulihan"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(baru.len(), 10);
    assert!(baru.iter().all(|k| !lama.contains(k)));
    assert_eq!(
        u.jumlah_kode_pemulihan().await,
        10,
        "kode lama dihapus, bukan ditumpuk"
    );
    assert!(
        u.sesi_hidup(&lain).await,
        "mengganti kode tidak mencabut sesi lain"
    );
    let audit = u.audit("ganti_kode_pemulihan").await;
    assert_eq!(audit.len(), 1);
    assert_eq!(
        (audit[0].0.as_str(), audit[0].1),
        ("diizinkan", Some(u.pengguna_id))
    );

    // An old code is refused at the code step of a login; a new one is accepted.
    for (kode, harapan) in [
        (&lama[0], StatusCode::UNAUTHORIZED),
        (&baru[0], StatusCode::NO_CONTENT),
    ] {
        let l = u.login_dengan(PASSWORD).await;
        let pra = Uji::cookie(&l.headers, COOKIE_PRA_SESI).unwrap();
        let j = u
            .minta(
                Method::POST,
                "/admin/v1/auth/mfa",
                Some(&format!("{COOKIE_PRA_SESI}={pra}")),
                Some(json!({ "kode_pemulihan": kode })),
            )
            .await;
        assert_eq!(j.status, harapan);
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn ganti_kode_pemulihan_dengan_kata_sandi_atau_kode_salah_403_dan_kode_lama_utuh() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    let kode = u.kode_berikut(&rahasia);
    let j = u
        .post(
            KODE_PEMULIHAN,
            &cookie,
            json!({ "password": "bukan-kata-sandi-yang-benar", "kode": kode }),
        )
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );
    let j = u
        .post(
            KODE_PEMULIHAN,
            &cookie,
            json!({ "password": PASSWORD, "kode": "000000" }),
        )
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );
    assert_eq!(u.jumlah_kode_pemulihan().await, 10);
    assert_eq!(
        u.audit("ganti_kode_pemulihan")
            .await
            .iter()
            .filter(|a| a.0 == "ditolak")
            .count(),
        2
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn ganti_kode_pemulihan_tanpa_mfa_409() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let j = u
        .post(
            KODE_PEMULIHAN,
            &cookie,
            json!({ "password": PASSWORD, "kode": "123456" }),
        )
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::CONFLICT, Some("mfa_state_conflict"))
    );
}

// --- step-up and the fresh guard -------------------------------------------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn verifikasi_menyetempel_sesi_dan_mencatat_berhasil_dan_gagal() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, pemulihan) = u.aktifkan(&cookie).await;
    u.lanjut(Duration::minutes(20));

    let j = u
        .post(VERIFIKASI, &cookie, json!({ "kode": "000000" }))
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::FORBIDDEN, Some("reauthentication_failed"))
    );
    assert_eq!(
        u.stempel(&cookie).await,
        Some(t0()),
        "kode salah tidak menyetempel"
    );

    let kode = u.kode_berikut(&rahasia);
    let j = u.post(VERIFIKASI, &cookie, json!({ "kode": kode })).await;
    assert_eq!(j.status, StatusCode::NO_CONTENT);
    assert_eq!(u.stempel(&cookie).await, Some(u.sekarang()));

    // A recovery code works as proof too, and is consumed.
    u.lanjut(Duration::minutes(1));
    let j = u
        .post(
            VERIFIKASI,
            &cookie,
            json!({ "kode_pemulihan": pemulihan[0] }),
        )
        .await;
    assert_eq!(j.status, StatusCode::NO_CONTENT);
    assert_eq!(u.jumlah_kode_pemulihan().await, 10);
    let sisa: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM kode_pemulihan_mfa WHERE pengguna_id = $1 AND dipakai_at IS NULL",
    )
    .bind(u.pengguna_id)
    .fetch_one(&u.pool)
    .await
    .unwrap();
    assert_eq!(sisa, 9);

    let audit = u.audit("verifikasi_mfa").await;
    let hasil: Vec<&str> = audit.iter().map(|a| a.0.as_str()).collect();
    assert_eq!(hasil, ["ditolak", "diizinkan", "diizinkan"]);
    assert!(
        audit.iter().all(|a| a.1.is_none()),
        "verifikasi_mfa tanpa target"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn verifikasi_tanpa_mfa_aktif_409() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let j = u
        .post(VERIFIKASI, &cookie, json!({ "kode": "123456" }))
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::CONFLICT, Some("mfa_state_conflict"))
    );
}

/// The sensitive operations of the guard that are reachable by an auditor or platform admin in this file (ADR-0011
/// item 6 plus the ones that can ship a secret or a NIK elsewhere or re-enable a credential) as (method, path).
fn operasi_sensitif() -> Vec<(Method, String)> {
    let klien = Uuid::now_v7();
    let id = Uuid::now_v7();
    vec![
        (Method::POST, "/admin/v1/providers".into()),
        (Method::PUT, format!("/admin/v1/providers/{id}")),
        (Method::POST, "/admin/v1/endpoints".into()),
        (Method::PUT, format!("/admin/v1/endpoints/{id}")),
        (Method::PUT, format!("/admin/v1/clients/{klien}/endpoints")),
        (Method::POST, format!("/admin/v1/credentials/{id}/aktifkan")),
        (Method::POST, "/admin/v1/auditor/log/cari-nik".into()),
        (Method::POST, "/admin/v1/auditor/payload".into()),
        (Method::POST, "/admin/v1/auditor/log/ekspor".into()),
        // BE-4: only creating a restore is a step-up operation; listing one's own requests is not (see operasi_biasa)
        (Method::POST, "/admin/v1/auditor/arsip/restore".into()),
        (
            Method::POST,
            format!("/admin/v1/clients/{klien}/credentials"),
        ),
        (Method::PUT, "/admin/v1/secrets/nama-uji-mfa".into()),
        (Method::DELETE, "/admin/v1/secrets/nama-uji-mfa".into()),
        (
            Method::POST,
            format!("/admin/v1/clients/{klien}/webhook/rotasi-secret"),
        ),
        // the body decides where the signed delivery (with NIK) is sent, so saving the config is a step-up operation too
        (Method::PUT, format!("/admin/v1/clients/{klien}/webhook")),
        (
            Method::PUT,
            "/admin/v1/webhook-allowlist/uji-mfa.example.test".into(),
        ),
        (
            Method::DELETE,
            "/admin/v1/webhook-allowlist/uji-mfa.example.test".into(),
        ),
    ]
}

/// Operations that were guarded by the removed mandatory rule or are close to the sensitive ones,
/// but are NOT in the fifteen: they never ask for a fresh code.
fn operasi_biasa() -> Vec<(Method, String)> {
    vec![
        (Method::GET, "/admin/v1/clients".into()),
        (Method::GET, "/admin/v1/secrets".into()),
        (Method::POST, "/admin/v1/log/cari".into()),
        (Method::POST, "/admin/v1/auditor/audit-akses/cari".into()),
        (Method::GET, "/admin/v1/dashboard".into()),
        // BE-4 (S0): reading one's own restore requests and the provider list never ask for the code
        (Method::GET, "/admin/v1/auditor/arsip/restore".into()),
        (Method::GET, "/admin/v1/auditor/providers".into()),
    ]
}

async fn panggil(u: &Uji, metode: &Method, path: &str, cookie: &str) -> Jawaban {
    u.minta(metode.clone(), path, Some(cookie), Some(json!({})))
        .await
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn lima_belas_operasi_sensitif_butuh_kode_segar_bila_pengguna_punya_totp() {
    // Both roles, so every one of the fifteen is within the caller's role column.
    let u = siapkan(&["auditor", "platform_admin"]).await;
    let (rahasia, _) = {
        let cookie = u.sesi().await;
        u.aktifkan(&cookie).await
    };
    let segar = u.sesi_dengan_totp(&rahasia).await;
    let stempel = u.stempel(&segar).await.unwrap();
    assert_eq!(stempel, u.sekarang());

    for (metode, path) in operasi_sensitif() {
        // Inside the window the guard lets the call through (it then fails on its own business).
        let j = panggil(&u, &metode, &path, &segar).await;
        assert_ne!(
            kode_masalah(&j),
            Some("mfa_required"),
            "{metode} {path} segar: {}",
            j.json
        );
    }
    // Exactly 15 minutes after the stamp is still fresh; one second more is not.
    u.lanjut(Duration::minutes(15));
    for (metode, path) in operasi_sensitif() {
        let j = panggil(&u, &metode, &path, &segar).await;
        assert_ne!(
            kode_masalah(&j),
            Some("mfa_required"),
            "{metode} {path} tepat 15 menit"
        );
    }
    u.lanjut(Duration::seconds(1));
    for (metode, path) in operasi_sensitif() {
        let j = panggil(&u, &metode, &path, &segar).await;
        assert_eq!(j.status, StatusCode::FORBIDDEN, "{metode} {path}");
        assert_eq!(kode_masalah(&j), Some("mfa_required"), "{metode} {path}");
        assert_eq!(j.headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
    }
    // The operations outside the fifteen never ask.
    for (metode, path) in operasi_biasa() {
        let j = panggil(&u, &metode, &path, &segar).await;
        assert_ne!(
            kode_masalah(&j),
            Some("mfa_required"),
            "{metode} {path} bukan operasi sensitif"
        );
    }
    // A session that never passed the code step is stale too.
    let tanpa_stempel = u.sesi_lain(false).await;
    for (metode, path) in operasi_sensitif() {
        let j = panggil(&u, &metode, &path, &tanpa_stempel).await;
        assert_eq!(
            kode_masalah(&j),
            Some("mfa_required"),
            "{metode} {path} tanpa stempel"
        );
    }
    // Step-up makes it fresh again.
    let kode = u.kode_berikut(&rahasia);
    assert_eq!(
        u.post(VERIFIKASI, &segar, json!({ "kode": kode }))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    for (metode, path) in operasi_sensitif() {
        let j = panggil(&u, &metode, &path, &segar).await;
        assert_ne!(
            kode_masalah(&j),
            Some("mfa_required"),
            "{metode} {path} sesudah verifikasi"
        );
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn pengguna_tanpa_totp_tidak_pernah_ditanya_kode_segar() {
    let u = siapkan(&["auditor", "platform_admin"]).await;
    let cookie = u.sesi().await;
    // A long-lived session that is kept busy (30 minute idle limit, 8 hour absolute limit).
    for _ in 0..6 {
        u.lanjut(Duration::minutes(25));
        let j = u
            .minta(Method::GET, "/admin/v1/clients", Some(&cookie), None)
            .await;
        assert_ne!(j.status, StatusCode::UNAUTHORIZED, "sesi harus tetap hidup");
    }
    for (metode, path) in operasi_sensitif().into_iter().chain(operasi_biasa()) {
        let j = panggil(&u, &metode, &path, &cookie).await;
        assert_ne!(
            j.status,
            StatusCode::UNAUTHORIZED,
            "{metode} {path}: sesi harus hidup"
        );
        assert_ne!(
            kode_masalah(&j),
            Some("mfa_required"),
            "{metode} {path} tanpa TOTP"
        );
    }
    // A pending (unconfirmed) secret is not a factor either.
    let j = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(j.status, StatusCode::OK);
    for (metode, path) in operasi_sensitif() {
        let j = panggil(&u, &metode, &path, &cookie).await;
        assert_ne!(
            kode_masalah(&j),
            Some("mfa_required"),
            "{metode} {path} dengan rahasia tertunda"
        );
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn auditor_dengan_totp_tidak_ditolak_403_di_operasi_biasa_tanpa_stempel() {
    // ADR-0011 removed the guard that refused an unstamped auditor or platform admin everywhere.
    let u = siapkan(&["auditor", "platform_admin"]).await;
    let cookie = u.sesi().await;
    u.aktifkan(&cookie).await;
    let tanpa_stempel = u.sesi_lain(false).await;
    for (metode, path) in operasi_biasa() {
        let j = panggil(&u, &metode, &path, &tanpa_stempel).await;
        assert_ne!(
            j.status,
            StatusCode::FORBIDDEN,
            "{metode} {path}: {}",
            j.json
        );
    }
}

// --- the shared limiter ----------------------------------------------------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn login_dan_mfa_mandiri_berbagi_satu_bucket_limiter() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    // 3 failed logins and 2 failed re-authentications fill the one bucket of this username.
    for _ in 0..3 {
        assert_eq!(
            u.login_dengan("kata-sandi-salah-lagi").await.status,
            StatusCode::UNAUTHORIZED
        );
    }
    for _ in 0..2 {
        let j = u
            .post(
                MULAI,
                &cookie,
                json!({ "password": "kata-sandi-salah-lagi" }),
            )
            .await;
        assert_eq!(j.status, StatusCode::FORBIDDEN);
    }
    // Now even the right password is refused, on both paths, before any password work.
    let j = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::TOO_MANY_REQUESTS, Some("login_rate_limited"))
    );
    assert!(j.headers.get(header::RETRY_AFTER).is_some());
    assert_eq!(
        u.status_mfa().await,
        None,
        "tidak ada rahasia dibuat saat terkunci"
    );
    assert_eq!(
        u.login_dengan(PASSWORD).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    // The body is parsed first (a malformed one is 422 and takes no slot), so each path gets a
    // well-formed body of its own.
    for (path, badan) in [
        (KONFIRMASI, json!({ "kode_totp": "123456" })),
        (NONAKTIF, json!({ "password": PASSWORD, "kode": "123456" })),
        (
            KODE_PEMULIHAN,
            json!({ "password": PASSWORD, "kode": "123456" }),
        ),
        (VERIFIKASI, json!({ "kode": "123456" })),
    ] {
        let j = u.post(path, &cookie, badan).await;
        assert_eq!(j.status, StatusCode::TOO_MANY_REQUESTS, "{path}");
    }
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn kegagalan_kode_mandiri_dan_kode_login_berbagi_bucket() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    // Five wrong step-up codes lock the bucket; the login of the same user is locked as well.
    for _ in 0..5 {
        let j = u
            .post(VERIFIKASI, &cookie, json!({ "kode": "000000" }))
            .await;
        assert_eq!(j.status, StatusCode::FORBIDDEN);
    }
    let kode = u.kode_berikut(&rahasia);
    let j = u.post(VERIFIKASI, &cookie, json!({ "kode": kode })).await;
    assert_eq!(
        j.status,
        StatusCode::TOO_MANY_REQUESTS,
        "kode yang benar pun ditolak saat terkunci"
    );
    assert_eq!(
        u.login_dengan(PASSWORD).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

// --- session, origin and the public method endpoint ------------------------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn tanpa_sesi_401_dan_origin_asing_403_tanpa_menyentuh_sesi() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    for path in [MULAI, KONFIRMASI, NONAKTIF, KODE_PEMULIHAN, VERIFIKASI] {
        let badan = json!({ "password": PASSWORD, "kode": "123456", "kode_totp": "123456" });
        let j = u.minta(Method::POST, path, None, Some(badan.clone())).await;
        assert_eq!(j.status, StatusCode::UNAUTHORIZED, "{path}");
        let j = u
            .minta_dari(
                Method::POST,
                path,
                Some(&cookie),
                Some(badan),
                "https://jahat.example.test",
            )
            .await;
        assert_eq!(
            (j.status, kode_masalah(&j)),
            (StatusCode::FORBIDDEN, Some("invalid_origin")),
            "{path}"
        );
    }
    assert_eq!(u.status_mfa().await, None);
    assert!(
        u.audit("daftar_mfa").await.is_empty(),
        "Origin asing tidak menulis audit"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn badan_tidak_sah_ditolak_setelah_sesi_dan_tidak_menghitung_sebagai_tebakan() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    // Unknown field and missing field: 422, no secret, no limiter count.
    for _ in 0..6 {
        let j = u
            .post(
                MULAI,
                &cookie,
                json!({ "password": PASSWORD, "tambahan": 1 }),
            )
            .await;
        assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
        let j = u.post(KONFIRMASI, &cookie, json!({})).await;
        assert_eq!(j.status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let j = u
        .post(MULAI, &cookie, json!({ "password": PASSWORD }))
        .await;
    assert_eq!(
        j.status,
        StatusCode::OK,
        "bucket tidak terisi oleh badan yang salah bentuk"
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn metode_auth_publik_menjawab_tanpa_sesi() {
    let u = siapkan(&[]).await;
    let j = u
        .minta(Method::GET, "/admin/v1/auth/metode", None, None)
        .await;
    assert_eq!(j.status, StatusCode::OK);
    assert_eq!(j.json, json!({ "sso": false, "password": "semua" }));
    assert_eq!(j.headers.get(header::CACHE_CONTROL).unwrap(), "no-store");
}

// --- POOLROUTER_ADMIN_LOGIN_PASSWORD ---------------------------------------------------

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn login_password_platform_admin_menolak_selain_platform_admin_dengan_401_yang_sama() {
    let admin = siapkan_dengan(&["platform_admin"], LoginPassword::PlatformAdmin).await;
    let j = admin.login_dengan(PASSWORD).await;
    assert_eq!(
        j.status,
        StatusCode::NO_CONTENT,
        "platform admin tetap masuk (jalur darurat)"
    );
    let j = admin
        .minta(Method::GET, "/admin/v1/auth/metode", None, None)
        .await;
    assert_eq!(
        j.json,
        json!({ "sso": false, "password": "platform_admin" })
    );

    let operator = siapkan_dengan(&["operator"], LoginPassword::PlatformAdmin).await;
    let benar = operator.login_dengan(PASSWORD).await;
    let salah = operator.login_dengan("kata-sandi-salah-lagi").await;
    // The refused (right) password and a wrong password are indistinguishable.
    assert_eq!(benar.status, StatusCode::UNAUTHORIZED);
    assert_eq!(kode_masalah(&benar), Some("invalid_credentials"));
    assert_eq!((benar.status, &benar.json), (salah.status, &salah.json));
    assert!(Uji::cookie(&benar.headers, COOKIE_SESI).is_none());
    assert!(Uji::cookie(&benar.headers, COOKIE_PRA_SESI).is_none());
    // Both attempts are failed `audit_login` rows with the method recorded; no success row exists.
    let gagal: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_login WHERE pengguna_id = $1 AND hasil = 'gagal' AND metode = 'password'")
        .bind(operator.pengguna_id)
        .fetch_one(&operator.su)
        .await
        .unwrap();
    assert_eq!(gagal, 2);
    let berhasil: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_login WHERE pengguna_id = $1 AND hasil = 'berhasil'",
    )
    .bind(operator.pengguna_id)
    .fetch_one(&operator.su)
    .await
    .unwrap();
    assert_eq!(berhasil, 0);
    // A refused login counts against the limiter like a wrong one.
    for _ in 0..3 {
        operator.login_dengan(PASSWORD).await;
    }
    assert_eq!(
        operator.login_dengan(PASSWORD).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn login_password_mati_menolak_semua_dan_login_biasa_mencatat_metode_password() {
    // Startup refuses `mati` until an issuer can be configured, but the handler itself must still
    // fail closed if it were ever given that mode.
    let u = siapkan_dengan(&["platform_admin"], LoginPassword::Mati).await;
    let j = u.login_dengan(PASSWORD).await;
    assert_eq!(
        (j.status, kode_masalah(&j)),
        (StatusCode::UNAUTHORIZED, Some("invalid_credentials"))
    );
    let j = u
        .minta(Method::GET, "/admin/v1/auth/metode", None, None)
        .await;
    assert_eq!(j.json, json!({ "sso": false, "password": "mati" }));

    let biasa = siapkan(&["operator"]).await;
    assert_eq!(
        biasa.login_dengan(PASSWORD).await.status,
        StatusCode::NO_CONTENT
    );
    let metode: String = sqlx::query_scalar(
        "SELECT metode FROM audit_login WHERE pengguna_id = $1 AND hasil = 'berhasil'",
    )
    .bind(biasa.pengguna_id)
    .fetch_one(&biasa.su)
    .await
    .unwrap();
    assert_eq!(metode, "password");
}

/// Fire `n` requests at once at one app; returns the statuses.
async fn serentak(u: &Uji, n: usize, path: &str, cookie: &str, body: Value) -> Vec<StatusCode> {
    let mut tugas = tokio::task::JoinSet::new();
    for _ in 0..n {
        let app = u.app.clone();
        let (path, cookie, body) = (path.to_owned(), cookie.to_owned(), body.clone());
        tugas.spawn(async move {
            let req = Request::builder()
                .method(Method::POST)
                .uri(path)
                .header(header::ORIGIN, ASAL)
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            app.oneshot(req).await.unwrap().status()
        });
    }
    let mut hasil = Vec::new();
    while let Some(r) = tugas.join_next().await {
        hasil.push(r.unwrap());
    }
    hasil
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "butuh PostgreSQL dan Redis; jalankan lewat make -C backend uji-pg"]
async fn dua_puluh_tebakan_serentak_di_verifikasi_sesi_hanya_lima_yang_sampai_ke_pemeriksaan() {
    let u = siapkan(&["auditor"]).await;
    let cookie = u.sesi().await;
    let (rahasia, _) = u.aktifkan(&cookie).await;
    let sesi = u.sesi_dengan_totp(&rahasia).await;

    let status = serentak(&u, 20, VERIFIKASI, &sesi, json!({ "kode": "000000" })).await;
    let ditolak = status
        .iter()
        .filter(|s| **s == StatusCode::FORBIDDEN)
        .count();
    let dibatasi = status
        .iter()
        .filter(|s| **s == StatusCode::TOO_MANY_REQUESTS)
        .count();
    assert_eq!(ditolak + dibatasi, 20, "{status:?}");
    // Every guess that reached verification leaves a refused row: at most the bucket's 5.
    let baris = u
        .audit("verifikasi_mfa")
        .await
        .iter()
        .filter(|a| a.0 == "ditolak")
        .count();
    assert!(baris <= 5, "{baris} tebakan sampai ke pemeriksaan");
    assert!(dibatasi >= 15, "{status:?}");
}
