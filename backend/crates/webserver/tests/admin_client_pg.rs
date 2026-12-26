//! Client, credential, webhook and allowlist over HTTP against a real
//! PostgreSQL (f0-admin-api AC-19–AC-24). Run by `make -C backend uji-pg`;
//! `#[ignore]`d because it needs `POOLROUTER_TEST_DATABASE_URL`.
//!
//! Reading the envelope columns goes through `POOLROUTER_TEST_DATABASE_URL_SU`
//! because `pr_admin_api` is denied SELECT on them (AC-22). Every value here is
//! synthetic.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, TimeZone, Utc};
use poolrouter_core::admin::sesi_store::SesiStore;
use poolrouter_core::admin::{AsalUi, TokenSesi};
use poolrouter_core::kredensial::{cocok_secret, cocok_secret_klien, urai_api_key};
use poolrouter_core::secret::{Amplop, Brankas};
use poolrouter_webserver::admin::pembatas::PembatasLogin;
use poolrouter_webserver::admin::sesi::{AdminState, COOKIE_SESI, router};
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;
use uuid::Uuid;

const ASAL: &str = "https://ui.example.test";
const KEK_HEX: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
const KUNCI_HMAC: &[u8] = b"kunci-hmac-sintetis-untuk-uji";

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
    ) -> (StatusCode, HeaderMap, Value) {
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
        let st = res.status();
        let h = res.headers().clone();
        let b = to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec();
        let j: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
        (st, h, j)
    }

    /// A user with `peran` and a fresh session cookie. `client_owner` needs the
    /// `client_id` column set before its role row exists (trigger), so pass it.
    async fn pengguna(&self, peran: &[&str], client_id: Option<Uuid>) -> (Uuid, String) {
        let uid = Uuid::now_v7();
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
        for p in peran {
            sqlx::query(
                "INSERT INTO admin_user_peran (pengguna_id, peran, diajukan_oleh, disetujui_oleh) \
                 VALUES ($1, $2, $1, $1)",
            )
            .bind(uid)
            .bind(p)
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

    async fn klien(&self, nama: &str) -> Uuid {
        let cid = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO client (client_id, nama, limiter_penolakan_burst, \
                    limiter_penolakan_isi_ulang_per_detik) VALUES ($1, $2, 20, 1.0)",
        )
        .bind(cid)
        .bind(nama)
        .execute(&self.pool)
        .await
        .unwrap();
        cid
    }

    async fn allowlist(&self, domain: &str, oleh: Uuid) {
        sqlx::query(
            "INSERT INTO webhook_domain_allowlist (domain, aktif, diubah_oleh) VALUES ($1, true, $2)",
        )
        .bind(domain)
        .bind(oleh)
        .execute(&self.pool)
        .await
        .unwrap();
    }

    async fn audit_terakhir(&self, entitas: &str) -> Option<Value> {
        sqlx::query_scalar(
            "SELECT jsonb_build_object('aksi', aksi, 'nilai_baru', nilai_baru, 'alasan', alasan) \
               FROM audit_konfigurasi WHERE entitas_jenis = $1 ORDER BY terjadi_at DESC LIMIT 1",
        )
        .bind(entitas)
        .fetch_optional(&self.pool)
        .await
        .unwrap()
    }
}

async fn siapkan() -> Uji {
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::ERROR)
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .try_init();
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
    .dengan_jam(Arc::new(t0));
    let app = router(state).layer(MockConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    Uji { app, pool, su }
}

fn unik(dasar: &str) -> String {
    format!("{dasar}-{}", &Uuid::now_v7().simple().to_string()[..10])
}

fn no_store(h: &HeaderMap) {
    assert_eq!(
        h[header::CACHE_CONTROL],
        "no-store",
        "Cache-Control no-store"
    );
}

/// AC-19 (+AC-2, AC-3): client CRUD, limiter ranges, reason required on limiter
/// change, CO only its own client.
#[tokio::test]
#[ignore]
async fn klien_crud_dan_batas_limiter() {
    let u = siapkan().await;
    let (pa_id, pa) = u.pengguna(&["platform_admin"], None).await;

    // AC-3: no session → 401 and no-store.
    let (st, h, j) = u
        .kirim(Method::GET, "/admin/v1/clients", None, None, None)
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(j["code"], "unauthenticated");
    no_store(&h);

    let nama = unik("Klien");
    let (st, h, j) = u
        .kirim(
            Method::POST,
            "/admin/v1/clients",
            Some(&pa),
            Some(ASAL),
            Some(json!({ "nama": nama, "limiter_penolakan_burst": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["errors"][0]["loc"], json!(["limiter_penolakan_burst"]));
    no_store(&h);

    let (st, _, j) = u
        .kirim(
            Method::POST,
            "/admin/v1/clients",
            Some(&pa),
            Some(ASAL),
            Some(json!({ "nama": nama, "limiter_penolakan_isi_ulang_per_detik": 0.05 })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        j["errors"][0]["loc"],
        json!(["limiter_penolakan_isi_ulang_per_detik"])
    );

    let (st, h, dibuat) = u
        .kirim(
            Method::POST,
            "/admin/v1/clients",
            Some(&pa),
            Some(ASAL),
            Some(json!({
                "nama": nama,
                "limiter_penolakan_burst": 500,
                "limiter_penolakan_isi_ulang_per_detik": 50.0
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    no_store(&h);
    let cid = Uuid::parse_str(dibuat["client_id"].as_str().unwrap()).unwrap();
    assert_eq!(dibuat["limiter_penolakan_burst"], 500);

    // PA sees it.
    let (st, _, daftar) = u
        .kirim(
            Method::GET,
            "/admin/v1/clients",
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        daftar
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["client_id"] == *cid.to_string().as_str())
    );

    // A CO with its own client sees only that one, even if others exist.
    let lain = u.klien(&unik("KlienLain")).await;
    let (_, co) = u.pengguna(&["client_owner"], Some(cid)).await;
    let (st, _, daftar) = u
        .kirim(
            Method::GET,
            "/admin/v1/clients",
            Some(&co),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let arr = daftar.as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["client_id"], *cid.to_string().as_str());
    assert!(
        !arr.iter()
            .any(|c| c["client_id"] == *lain.to_string().as_str())
    );
    // getClient on somebody else's client → 404, not 403.
    let (st, _, _) = u
        .kirim(
            Method::GET,
            &format!("/admin/v1/clients/{lain}"),
            Some(&co),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    // CO cannot write.
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &format!("/admin/v1/clients/{cid}"),
            Some(&co),
            Some(ASAL),
            Some(json!({ "nama": "NamaLain" })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Changing the limiter without a reason → 422 alasan.
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &format!("/admin/v1/clients/{cid}"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "nama": nama, "limiter_penolakan_burst": 100 })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["errors"][0]["loc"], json!(["alasan"]));

    // With a reason → 200 and one audit row carrying the reason.
    let (st, h, diubah) = u
        .kirim(
            Method::PUT,
            &format!("/admin/v1/clients/{cid}"),
            Some(&pa),
            Some(ASAL),
            Some(json!({
                "nama": nama,
                "limiter_penolakan_burst": 100,
                "alasan": "Beban naik setelah uji sintetis."
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(diubah["limiter_penolakan_burst"], 100);
    let audit = u.audit_terakhir("client").await.expect("audit client");
    assert_eq!(audit["aksi"], "ubah");
    assert_eq!(audit["alasan"], "Beban naik setelah uji sintetis.");
    assert_eq!(audit["nilai_baru"]["limiter_penolakan_burst"], 100);
    let _ = pa_id;
}

/// AC-20: secret returned once, only the hash stored, third active credential
/// → 409, expiry over 365 days → 422, list without hash.
#[tokio::test]
#[ignore]
async fn kredensial_sekali_dan_batas_aktif() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienKred")).await;

    let (st, h, pertama) = u
        .kirim(
            Method::POST,
            &format!("/admin/v1/clients/{cid}/credentials"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "jenis": "api_key" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    no_store(&h);
    let kunci = pertama["secret"].as_str().unwrap();
    let terurai = urai_api_key(kunci).expect("format pr_<id>_<secret>");
    // The id in the wire format is the credential id.
    assert_eq!(
        terurai.credential_id.to_string(),
        pertama["credential_id"].as_str().unwrap()
    );
    // Stored hash opens with the secret part only.
    let hash: Vec<u8> =
        sqlx::query_scalar("SELECT kunci_hash FROM client_kredensial WHERE credential_id = $1")
            .bind(Uuid::parse_str(pertama["credential_id"].as_str().unwrap()).unwrap())
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert!(cocok_secret(terurai.secret, &hash), "hash API key cocok");
    assert!(!kunci.contains("kunci_hash"));

    // oauth2 → base64url 256-bit secret, argon2id hash.
    let (st, _, kedua) = u
        .kirim(
            Method::POST,
            &format!("/admin/v1/clients/{cid}/credentials"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "jenis": "oauth2" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let rahasia = kedua["secret"].as_str().unwrap();
    assert_eq!(rahasia.len(), 43, "base64url 256 bit tanpa padding");
    let phc: Vec<u8> =
        sqlx::query_scalar("SELECT kunci_hash FROM client_kredensial WHERE credential_id = $1")
            .bind(Uuid::parse_str(kedua["credential_id"].as_str().unwrap()).unwrap())
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert!(cocok_secret_klien(rahasia, &phc), "argon2id cocok");
    assert!(String::from_utf8_lossy(&phc).starts_with("$argon2id$"));

    // Third active → 409 batas_kredensial (trigger).
    let (st, _, j) = u
        .kirim(
            Method::POST,
            &format!("/admin/v1/clients/{cid}/credentials"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "jenis": "api_key" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(j["code"], "credential_limit_reached");

    // Expiry beyond 365 days → 422.
    let jauh = (t0() + Duration::days(366)).to_rfc3339();
    let cid2 = u.klien(&unik("KlienKred2")).await;
    let (st, _, j) = u
        .kirim(
            Method::POST,
            &format!("/admin/v1/clients/{cid2}/credentials"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "jenis": "api_key", "kedaluwarsa_at": jauh })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["errors"][0]["loc"], json!(["kedaluwarsa_at"]));

    // List has no hash field.
    let (st, h, daftar) = u
        .kirim(
            Method::GET,
            &format!("/admin/v1/clients/{cid}/credentials"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    let arr = daftar.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    for baris in arr {
        assert!(baris.get("kunci_hash").is_none());
        assert!(baris.get("secret").is_none());
        assert_eq!(baris["status"], "aktif");
    }
}

/// Connection pool for the token endpoint path. It is the same database account as every other pool (ADR-0001 §7.2,
/// amendment of 2026-11-19), kept separate only so each test reads like the production wiring.
async fn api_pool(su: &PgPool) -> PgPool {
    let opsi = su.connect_options().as_ref().clone();
    PgPoolOptions::new()
        .max_connections(4)
        .connect_with(opsi)
        .await
        .expect("database account")
}

/// AC-20: the secret `createCredential` hands back once is what the token
/// endpoint actually accepts — the stored hash is the value `client_secret`
/// verifies, not just something that hashes the same way.
#[tokio::test]
#[ignore]
async fn kredensial_dipakai_token_endpoint() {
    use poolrouter_webserver::downstream::auth::Authenticator;
    use poolrouter_webserver::downstream::credential::PgCredentialStore;
    use poolrouter_webserver::downstream::jwt::JwtKeys;

    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienToken")).await;

    let (st, _, dibuat) = u
        .kirim(
            Method::POST,
            &format!("/admin/v1/clients/{cid}/credentials"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "jenis": "oauth2" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let rahasia = dibuat["secret"].as_str().unwrap().to_owned();

    // The real store and verifier the `POST /v1/oauth/token` path uses.
    let kunci = Arc::new({
        use aws_lc_rs::rand::SystemRandom;
        use aws_lc_rs::signature::Ed25519KeyPair;
        let doc = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let b = poolrouter_core::kredensial::base64url_encode(doc.as_ref())
            .replace('-', "+")
            .replace('_', "/");
        let pem = format!("-----BEGIN PRIVATE KEY-----\n{b}\n-----END PRIVATE KEY-----\n");
        JwtKeys::from_pem("https://poolrouter.test", &pem, None).expect("kunci uji")
    });
    let pengesah = Authenticator::new(
        Arc::new(PgCredentialStore::new(api_pool(&u.su).await)),
        kunci,
    );

    let (token_client, _credential) = pengesah
        .client_secret(&cid.to_string(), &rahasia)
        .await
        .expect("secret dari createCredential diterima token endpoint");
    assert_eq!(token_client, cid);

    // A wrong secret for the same client is refused.
    assert!(
        pengesah
            .client_secret(&cid.to_string(), "salah-sekali")
            .await
            .is_err(),
        "secret salah ditolak"
    );
}

/// AC-21 (+AC-22): webhook config only https, host must be allowlisted, 404
/// before it is configured; rotate returns the secret once, versi 1 then 2, and
/// `pr_admin_api` cannot read the envelope.
#[tokio::test]
#[ignore]
async fn webhook_konfigurasi_rotate_dan_amplop() {
    let u = siapkan().await;
    let (pa_id, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienHook")).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook");

    // AC-21: not configured yet → 404.
    let (st, h, _) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    no_store(&h);

    // Rubbish scheme (no valid http/https) → 422 webhook_not_https (owner decision 2026-11-24: http is now allowed).
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": "ftp://contoh.test/hook", "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["code"], "webhook_not_https");

    // Host not allowlisted → 422 webhook_domain_tidak_diizinkan.
    let domain = unik("hook").replace('-', "x");
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": format!("https://{domain}.test/hook"), "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(j["code"], "webhook_domain_not_allowed");

    u.allowlist(&format!("{domain}.test"), pa_id).await;

    let (st, h, simpan) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": format!("https://{domain}.test/hook"), "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(simpan["webhook_url"], format!("https://{domain}.test/hook"));
    assert_eq!(simpan["secret_versi"], Value::Null, "belum ada secret");

    // AC-22: first rotation → versi 1, whsec_ + base64 32 byte.
    let (st, h, rot1) = u
        .kirim(
            Method::POST,
            &format!("{jalur}/rotasi-secret"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(rot1["secret_versi"], 1);
    let secret1 = rot1["secret"].as_str().unwrap();
    assert!(secret1.starts_with("whsec_"));
    let isi = secret1.trim_start_matches("whsec_");
    let byte = poolrouter_core::kredensial::base64url_decode(isi)
        .or_else(|| base64_standard_decode(isi))
        .expect("base64 sah");
    assert_eq!(byte.len(), 32);

    // The envelope opens with the shared KEK and equals the response.
    let (ciphertext, dek_terbungkus, nonce, kek_id): (Vec<u8>, Vec<u8>, Vec<u8>, String) =
        sqlx::query_as(
            "SELECT secret_ciphertext, secret_dek_terbungkus, secret_nonce, kek_id \
               FROM client_webhook WHERE client_id = $1",
        )
        .bind(cid)
        .fetch_one(&u.su)
        .await
        .unwrap();
    let brankas = Brankas::dari_isi_kek(KEK_HEX).unwrap();
    let mut n = [0u8; 12];
    n.copy_from_slice(&nonce);
    let amplop = Amplop {
        nama: format!("client_webhook {cid} v1"),
        ciphertext,
        dek_terbungkus,
        nonce: n,
        kek_id,
    };
    let buka = brankas.dekripsi(&amplop).unwrap();
    assert_eq!(buka.expose().as_str(), secret1);

    // Second rotation → versi 2 and a different secret.
    let (st, _, rot2) = u
        .kirim(
            Method::POST,
            &format!("{jalur}/rotasi-secret"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rot2["secret_versi"], 2);
    assert_ne!(rot1["secret"], rot2["secret"]);

    // getWebhookConfig now carries the secret version, never the secret.
    let (st, _, lihat) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(lihat["secret_versi"], 2);
    assert!(lihat.get("secret").is_none());
}

/// Owner decision 2026-11-24 (B): rotate-first. rotateWebhookSecret works before any config row exists,
/// creating it (no address, inactive) and returning versi 1; putWebhookConfig then fills the address, and
/// GET on a rotate-first-only row is well-formed (webhook_url omitted, aktif false, secret_versi 1).
#[tokio::test]
#[ignore]
async fn webhook_rotasi_duluan_tanpa_baris_konfigurasi() {
    let u = siapkan().await;
    let (pa_id, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienRotasiDulu")).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook");

    // No row yet → 404 on GET.
    let (st, _, _) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Rotate-first creates the row and returns versi 1.
    let (st, h, rot) = u
        .kirim(
            Method::POST,
            &format!("{jalur}/rotasi-secret"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(rot["secret_versi"], 1);
    assert!(rot["secret"].as_str().unwrap().starts_with("whsec_"));

    // GET is well-formed: the address is not set (omitted), inactive, secret versi 1.
    let (st, _, lihat) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(lihat.get("webhook_url").is_none(), "{lihat}");
    assert_eq!(lihat["aktif"], false);
    assert_eq!(lihat["secret_versi"], 1);

    // putWebhookConfig then fills the address on the same row via ON CONFLICT, keeping the secret versi.
    let domain = unik("rd").replace('-', "x");
    u.allowlist(&format!("{domain}.test"), pa_id).await;
    let (st, _, simpan) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": format!("http://{domain}.test/hook"), "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{simpan}");
    assert_eq!(simpan["webhook_url"], format!("http://{domain}.test/hook"));
    assert_eq!(
        simpan["secret_versi"], 1,
        "secret dari rotasi-duluan dipertahankan"
    );

    // A second rotation now bumps the existing version.
    let (st, _, rot2) = u
        .kirim(
            Method::POST,
            &format!("{jalur}/rotasi-secret"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rot2["secret_versi"], 2);
}

fn base64_standard_decode(text: &str) -> Option<Vec<u8>> {
    // The generator uses standard base64 (with `+`, `/`, `=`), so try that
    // alphabet after the base64url helper has failed.
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bit = 0u32;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        buf = (buf << 6) | v as u32;
        bit += 6;
        if bit >= 8 {
            bit -= 8;
            out.push((buf >> bit) as u8);
        }
    }
    Some(out)
}

/// AC-23: webhook log is empty before any delivery; CO reads only its own
/// client, a foreign client is 404.
#[tokio::test]
#[ignore]
async fn log_webhook_kosong_dan_batas_klien() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienLog")).await;
    let (_, co) = u.pengguna(&["client_owner"], Some(cid)).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook/log");

    let (st, h, log) = u
        .kirim(Method::GET, &jalur, Some(&co), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert!(log.as_array().unwrap().is_empty());

    let (st, _, log) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(log.as_array().unwrap().is_empty());

    // CO asking for another client's log → 404.
    let lain = u.klien(&unik("KlienLog2")).await;
    let (st, _, _) = u
        .kirim(
            Method::GET,
            &format!("/admin/v1/clients/{lain}/webhook/log"),
            Some(&co),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

/// AC-24: allowlist list/put, delete idempotent (204 even when gone), PA only.
#[tokio::test]
#[ignore]
async fn allowlist_put_dan_hapus_idempoten() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let domain = unik("izin").replace('-', "y");

    // PUT creates, 200 with the entry.
    let (st, h, entri) = u
        .kirim(
            Method::PUT,
            &format!("/admin/v1/webhook-allowlist/{domain}.test"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    no_store(&h);
    assert_eq!(entri["domain"], format!("{domain}.test"));
    assert_eq!(entri["aktif"], true);

    // List contains it.
    let (st, _, daftar) = u
        .kirim(
            Method::GET,
            "/admin/v1/webhook-allowlist",
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        daftar
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["domain"] == *format!("{domain}.test").as_str())
    );

    // DELETE removes, 204; a second DELETE is still 204.
    let (st, h, _) = u
        .kirim(
            Method::DELETE,
            &format!("/admin/v1/webhook-allowlist/{domain}.test"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    no_store(&h);
    let (st, _, _) = u
        .kirim(
            Method::DELETE,
            &format!("/admin/v1/webhook-allowlist/{domain}.test"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    // CO is not allowed to touch the global list.
    let cid = u.klien(&unik("KlienIzin")).await;
    let (_, co) = u.pengguna(&["client_owner"], Some(cid)).await;
    let (st, _, _) = u
        .kirim(
            Method::GET,
            "/admin/v1/webhook-allowlist",
            Some(&co),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}

/// Item 9a: `kedaluwarsa_at` in the past is a 422 on the field, not a credential
/// that is born expired.
#[tokio::test]
#[ignore]
async fn kredensial_kedaluwarsa_di_masa_lalu_ditolak_422() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienLalu")).await;
    let jalur = format!("/admin/v1/clients/{cid}/credentials");
    for lalu in [t0() - Duration::days(1), t0()] {
        let (st, _, j) = u
            .kirim(
                Method::POST,
                &jalur,
                Some(&pa),
                Some(ASAL),
                Some(json!({ "jenis": "api_key", "kedaluwarsa_at": lalu.to_rfc3339() })),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
        assert_eq!(j["code"], "validation_error");
        assert_eq!(j["errors"][0]["loc"], json!(["kedaluwarsa_at"]));
        assert_eq!(j["errors"][0]["type"], "out_of_range");
    }
    let jumlah: i64 =
        sqlx::query_scalar("SELECT count(*) FROM client_kredensial WHERE client_id = $1")
            .bind(cid)
            .fetch_one(&u.su)
            .await
            .unwrap();
    assert_eq!(jumlah, 0, "tidak ada kredensial yang tersimpan");
    // A future expiry still works.
    let (st, _, _) = u
        .kirim(
            Method::POST,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "jenis": "api_key", "kedaluwarsa_at": (t0() + Duration::days(30)).to_rfc3339() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
}

/// Item 5: revoking an already revoked credential is 409 `kredensial_dicabut`
/// (the SQL raises `kredensial_dicabut_terminal` as a check_violation), not 503.
#[tokio::test]
#[ignore]
async fn cabut_kredensial_yang_sudah_dicabut_409() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienCabut")).await;
    let (st, _, k) = u
        .kirim(
            Method::POST,
            &format!("/admin/v1/clients/{cid}/credentials"),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "jenis": "api_key" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let kid = k["credential_id"].as_str().unwrap().to_owned();
    let cabut = format!("/admin/v1/credentials/{kid}/cabut");
    let alasan = json!({ "alasan": "Dicabut untuk uji kredensial terminal" });

    let (st, _, j) = u
        .kirim(
            Method::POST,
            &cabut,
            Some(&pa),
            Some(ASAL),
            Some(alasan.clone()),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{j}");
    assert_eq!(j["status"], "dicabut");

    let (st, h, j) = u
        .kirim(Method::POST, &cabut, Some(&pa), Some(ASAL), Some(alasan))
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{j}");
    assert_eq!(j["code"], "credential_revoked");
    assert!(j.get("type").is_none(), "{j}");
    no_store(&h);
}

/// Turning a webhook off never needs the allowlist: a domain removed by the
/// platform admin after the client saved it must not lock the owner in. The
/// owner saves `aktif: false` for that now non-allowlisted domain and the row
/// is stored inactive; the sender skips inactive configs before its own check.
#[tokio::test]
#[ignore]
async fn webhook_nonaktif_boleh_disimpan_untuk_domain_di_luar_allowlist() {
    let u = siapkan().await;
    let (pa_id, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienMatiin")).await;
    let (_, co) = u.pengguna(&["client_owner"], Some(cid)).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook");
    let domain = format!("{}.test", unik("mati").replace('-', "x"));
    let url = format!("https://{domain}/hook");
    u.allowlist(&domain, pa_id).await;

    // Saved while the domain is allowlisted.
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&co),
            Some(ASAL),
            Some(json!({ "webhook_url": url, "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{j}");

    // The platform admin removes the domain; the client still uses it.
    let (st, _, _) = u
        .kirim(
            Method::DELETE,
            &format!("/admin/v1/webhook-allowlist/{domain}"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    // Still active: staying on (or turning on) a non-allowlisted domain is refused.
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&co),
            Some(ASAL),
            Some(json!({ "webhook_url": url, "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
    assert_eq!(j["code"], "webhook_domain_not_allowed");

    // Turning it off works and is stored.
    let (st, h, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&co),
            Some(ASAL),
            Some(json!({ "webhook_url": url, "aktif": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{j}");
    no_store(&h);
    assert_eq!(j["webhook_url"], url);
    assert_eq!(j["aktif"], false);
    let (simpan_url, aktif): (String, bool) =
        sqlx::query_as("SELECT webhook_url, aktif FROM client_webhook WHERE client_id = $1")
            .bind(cid)
            .fetch_one(&u.pool)
            .await
            .unwrap();
    assert_eq!(simpan_url, url);
    assert!(!aktif, "tersimpan nonaktif");
}

/// A host that was never allowlisted: `aktif: false` is saved, `aktif: true` is
/// still 422 `webhook_domain_tidak_diizinkan`.
#[tokio::test]
#[ignore]
async fn webhook_nonaktif_domain_tak_pernah_diizinkan_lolos_tapi_aktif_tetap_422() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienBelum")).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook");
    let url = format!("https://{}.test/hook", unik("belum").replace('-', "x"));

    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": url, "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
    assert_eq!(j["code"], "webhook_domain_not_allowed");
    let (st, _, _) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "penolakan tidak menyimpan apa pun"
    );

    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": url, "aktif": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{j}");
    assert_eq!(j["aktif"], false);
    let aktif: bool = sqlx::query_scalar("SELECT aktif FROM client_webhook WHERE client_id = $1")
        .bind(cid)
        .fetch_one(&u.pool)
        .await
        .unwrap();
    assert!(!aktif);
}

/// `aktif: false` only skips the allowlist: scheme, userinfo and host checks
/// still apply, and a rejected save stores nothing.
#[tokio::test]
#[ignore]
async fn webhook_nonaktif_tetap_menjalankan_validasi_url() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienNonUrl")).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook");
    let domain = format!("{}.test", unik("nonurl").replace('-', "x"));

    // http is now accepted (owner decision 2026-11-24): aktif: false saves without an allowlist entry.
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": format!("http://{domain}/hook"), "aktif": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{j}");
    assert_eq!(j["aktif"], false);

    // No URL scheme at all → 422 webhook_tidak_https.
    let (st, _, j) = u
        .kirim(
            Method::PUT,
            &jalur,
            Some(&pa),
            Some(ASAL),
            Some(json!({ "webhook_url": "bukan url", "aktif": false })),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
    assert_eq!(j["code"], "webhook_not_https");

    // userinfo → 422 validasi_gagal on webhook_url.
    for url in [
        format!("https://pengguna:sandi@{domain}/hook"),
        format!("https://pengguna@{domain}/hook"),
    ] {
        let (st, _, j) = u
            .kirim(
                Method::PUT,
                &jalur,
                Some(&pa),
                Some(ASAL),
                Some(json!({ "webhook_url": url, "aktif": false })),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
        assert_eq!(j["code"], "validation_error");
        assert_eq!(j["errors"][0]["loc"], json!(["webhook_url"]));
        assert_eq!(j["errors"][0]["type"], "string_pattern_mismatch");
    }

    // The http save persisted; the userinfo saves were rejected and never overwrote it.
    let (st, _, j) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(j["webhook_url"], format!("http://{domain}/hook"));
}

/// Item 9b: a webhook URL with userinfo is a 422 and is never stored.
#[tokio::test]
#[ignore]
async fn webhook_url_dengan_userinfo_ditolak_422() {
    let u = siapkan().await;
    let (pa_id, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienUserinfo")).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook");
    let domain = format!("{}.test", unik("ui").replace('-', "x"));
    u.allowlist(&domain, pa_id).await;

    for url in [
        format!("https://pengguna:sandi@{domain}/hook"),
        format!("https://pengguna@{domain}/hook"),
    ] {
        let (st, _, j) = u
            .kirim(
                Method::PUT,
                &jalur,
                Some(&pa),
                Some(ASAL),
                Some(json!({ "webhook_url": url, "aktif": true })),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
        assert_eq!(j["code"], "validation_error");
        assert_eq!(j["errors"][0]["loc"], json!(["webhook_url"]));
        assert_eq!(j["errors"][0]["type"], "string_pattern_mismatch");
        assert!(
            !j.to_string().contains("sandi"),
            "nilai input tidak dikembalikan"
        );
    }
    let (st, _, _) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "tidak ada yang tersimpan");
}

/// Item 9c: an IP literal can never pass the delivery allowlist check, so the
/// allowlist refuses to hold one.
#[tokio::test]
#[ignore]
async fn allowlist_menolak_ip_literal_422() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    for domain in ["127.0.0.1", "10.0.0.1", "203.0.113.9", "1.2.3.4"] {
        let (st, _, j) = u
            .kirim(
                Method::PUT,
                &format!("/admin/v1/webhook-allowlist/{domain}"),
                Some(&pa),
                Some(ASAL),
                Some(json!({ "aktif": true })),
            )
            .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{domain}: {j}");
        assert_eq!(j["errors"][0]["loc"], json!(["domain"]));
        assert_eq!(j["errors"][0]["type"], "string_pattern_mismatch");
    }
    let ada: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM webhook_domain_allowlist WHERE domain IN ('127.0.0.1','10.0.0.1','203.0.113.9','1.2.3.4')",
    )
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(ada, 0);
    // A normal hostname is still accepted.
    let (st, _, _) = u
        .kirim(
            Method::PUT,
            &format!(
                "/admin/v1/webhook-allowlist/{}.test",
                unik("ok").replace('-', "x")
            ),
            Some(&pa),
            Some(ASAL),
            Some(json!({ "aktif": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
}

/// Item 6: `listWebhookLog` without a `hasil` filter returns every delivery;
/// `terkirim` and `gagal` still filter.
#[tokio::test]
#[ignore]
async fn log_webhook_tanpa_filter_mengembalikan_semua_dan_filter_tetap_bekerja() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienLogIsi")).await;
    let jalur = format!("/admin/v1/clients/{cid}/webhook/log");

    // Minimal self-contained chain: provider, pools, endpoint, credential, request.
    let provider = Uuid::now_v7();
    let up = Uuid::now_v7();
    let dp = Uuid::now_v7();
    let ep = Uuid::now_v7();
    let kred = Uuid::now_v7();
    sqlx::query("INSERT INTO provider (provider_id, nama, data_balikan_aktif, config_versi_aktif) VALUES ($1, $2, false, 1)")
        .bind(provider).bind(unik("prov")).execute(&u.su).await.unwrap();
    sqlx::query("INSERT INTO provider_config_versi (provider_id, versi, config_schema_version, log_mode, dokumen, dibuat_oleh) VALUES ($1, 1, 1, 'metadata_only', $2, (SELECT pengguna_id FROM admin_user LIMIT 1))")
        .bind(provider)
        .bind(serde_json::json!({"metode":"POST","base_url":"https://prov.example.test","body_template":"{}","parameters":[],"respons_skema":{},"tls_trust":"system","log_mode":"metadata_only"}))
        .execute(&u.su).await.unwrap();
    sqlx::query("INSERT INTO upstream_pool (upstream_pool_id, provider_id, nama, kuota_harian) VALUES ($1, $2, $3, 1000)")
        .bind(up).bind(provider).bind(unik("up")).execute(&u.su).await.unwrap();
    sqlx::query(
        "INSERT INTO downstream_pool (downstream_pool_id, nama, prioritas) VALUES ($1, $2, 1)",
    )
    .bind(dp)
    .bind(unik("dp"))
    .execute(&u.su)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO downstream_pool_rute (downstream_pool_id, upstream_pool_id) VALUES ($1, $2)",
    )
    .bind(dp)
    .bind(up)
    .execute(&u.su)
    .await
    .unwrap();
    sqlx::query("INSERT INTO downstream_endpoint (downstream_endpoint_id, nama, provider_id, downstream_pool_id) VALUES ($1, $2, $3, $4)")
        .bind(ep).bind(unik("ep")).bind(provider).bind(dp).execute(&u.su).await.unwrap();
    sqlx::query("INSERT INTO client_kredensial (credential_id, client_id, jenis, kunci_hash, dibuat_oleh) VALUES ($1, $2, 'api_key', '\\x01', (SELECT pengguna_id FROM admin_user LIMIT 1))")
        .bind(kred).bind(cid).execute(&u.su).await.unwrap();

    let mut ids = Vec::new();
    for (i, (hasil, kelas, http)) in [
        ("terkirim", None, Some(200)),
        ("gagal_http", Some("http_bukan_2xx"), Some(503)),
        ("ditolak_allowlist", Some("ip_terlarang"), None),
    ]
    .into_iter()
    .enumerate()
    {
        let rid = Uuid::now_v7();
        // `request` and its first `request_status_history` row are checked together at commit.
        let mut tx = u.su.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO request (request_id, client_id, credential_id, downstream_endpoint_id, downstream_pool_id, \
                provider_id, upstream_pool_id, provider_config_version, endpoint_config_version, mode, prioritas, \
                prioritas_efektif, status, metadata, received_at, ttl_expires_at, attempt_count) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 1, 'async', 1, 1, 'queued', '{}', $8, $8 + interval '1 day', 0)",
        )
        .bind(rid).bind(cid).bind(kred).bind(ep).bind(dp).bind(provider).bind(up).bind(t0())
        .execute(&mut *tx).await.unwrap();
        sqlx::query(
            "INSERT INTO request_status_history (request_id, seq, status_dari, status_ke, aktor, terjadi_at) \
             VALUES ($1, 1, NULL, 'queued', 'webserver', now())",
        )
        .bind(rid)
        .execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        sqlx::query(
            "INSERT INTO webhook_log (webhook_delivery_id, request_id, client_id, attempt_no, status_api, sent_at, \
                http_status, hasil, error_class, secret_versi) \
             VALUES ($1, $2, $3, 1, 'queued', $4, $5, $6, $7, $8)",
        )
        .bind(Uuid::now_v7()).bind(rid).bind(cid)
        .bind(t0() + Duration::seconds(i as i64))
        .bind(http).bind(hasil).bind(kelas)
        .bind(if hasil == "ditolak_allowlist" { None } else { Some(1) })
        .execute(&u.su).await.unwrap();
        ids.push(rid);
    }

    let (st, _, semua) = u
        .kirim(Method::GET, &jalur, Some(&pa), Some(ASAL), None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        semua.as_array().unwrap().len(),
        3,
        "tanpa filter: semua pengiriman: {semua}"
    ); // The old query (`hasil = 'terkirim' AND hasil <> 'terkirim'`) returned nothing, so it
    // cannot satisfy this: the unfiltered list must hold a delivered row and a failed row.
    let hasil_semua: Vec<&str> = semua
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["hasil"].as_str())
        .collect();
    assert!(hasil_semua.contains(&"terkirim"), "{hasil_semua:?}");
    assert!(
        hasil_semua.iter().any(|h| *h != "terkirim"),
        "{hasil_semua:?}"
    );

    let (_, _, ok) = u
        .kirim(
            Method::GET,
            &format!("{jalur}?hasil=terkirim"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(ok.as_array().unwrap().len(), 1);
    assert_eq!(ok[0]["hasil"], "terkirim");

    let (_, _, gagal) = u
        .kirim(
            Method::GET,
            &format!("{jalur}?hasil=gagal"),
            Some(&pa),
            Some(ASAL),
            None,
        )
        .await;
    assert_eq!(gagal.as_array().unwrap().len(), 2);
    assert!(
        gagal
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["hasil"] != "terkirim")
    );

    // Item 7: each recorded failure class is reported as itself.
    let kelas: Vec<&str> = semua
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["error_class"].as_str())
        .collect();
    assert!(kelas.contains(&"ip_terlarang"), "{kelas:?}");
    assert!(kelas.contains(&"http_bukan_2xx"), "{kelas:?}");
    assert!(!kelas.contains(&"provider_sementara"), "{kelas:?}");
}

/// Item 8: every axum rejection on the real admin router is problem+json, never plain
/// text, and no input value is echoed.
#[tokio::test]
#[ignore]
async fn penolakan_axum_di_router_admin_adalah_problem_json() {
    let u = siapkan().await;
    let (_, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienTolak")).await;
    let jalur = format!("/admin/v1/clients/{cid}");

    async fn kirim_mentah(
        u: &Uji,
        metode: Method,
        path: &str,
        cookie: &str,
        ctype: Option<&str>,
        body: &str,
    ) -> (StatusCode, String, Value, String) {
        let mut req = Request::builder()
            .method(metode)
            .uri(path)
            .header(header::COOKIE, cookie)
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
        let st = res.status();
        let ct = res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let b = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let teks = String::from_utf8_lossy(&b).into_owned();
        (
            st,
            ct,
            serde_json::from_slice(&b).unwrap_or(Value::Null),
            teks,
        )
    }

    // 1. unknown field -> 422 with errors[]
    let (st, ct, j, teks) = kirim_mentah(
        &u,
        Method::PUT,
        &jalur,
        &pa,
        Some("application/json"),
        r#"{"nama":"Nama Baru","rahasia_asing":"NILAI-RAHASIA"}"#,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{teks}");
    assert_eq!(ct, "application/problem+json");
    assert!(j.get("type").is_none(), "{j}");
    assert_eq!(j["code"], "validation_error");
    assert_eq!(j["errors"][0]["loc"], json!(["rahasia_asing"]));
    assert!(!teks.contains("NILAI-RAHASIA"));

    // 2. malformed JSON -> 400
    let (st, ct, j, teks) = kirim_mentah(
        &u,
        Method::PUT,
        &jalur,
        &pa,
        Some("application/json"),
        "{bukan json",
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{teks}");
    assert_eq!(ct, "application/problem+json");
    assert_eq!(j["title"], "Bad Request");

    // 3. wrong content type -> 415
    let (st, ct, j, teks) = kirim_mentah(
        &u,
        Method::PUT,
        &jalur,
        &pa,
        Some("text/plain"),
        r#"{"nama":"x"}"#,
    )
    .await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{teks}");
    assert_eq!(ct, "application/problem+json");
    assert_eq!(j["title"], "Unsupported Media Type");

    // 4. bad UUID in the path -> 400
    let (st, ct, j, teks) = kirim_mentah(
        &u,
        Method::GET,
        "/admin/v1/clients/bukan-uuid",
        &pa,
        None,
        "",
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{teks}");
    assert_eq!(ct, "application/problem+json");
    assert_eq!(j["code"], "validation_error");

    // 5. K-20 call without `alasan` -> 422 naming the field
    let (st, ct, j, teks) = kirim_mentah(
        &u,
        Method::POST,
        &format!("{jalur}/nonaktifkan"),
        &pa,
        Some("application/json"),
        "{}",
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{teks}");
    assert_eq!(ct, "application/problem+json");
    assert_eq!(j["errors"][0]["loc"], json!(["alasan"]));
    assert_eq!(j["errors"][0]["type"], "missing");
}

/// Item 3: authentication, Origin and role are decided before the body is read. A wrong role with a
/// malformed body, a body of the wrong media type, or an unknown field gets 403 `akses_ditolak` (and an
/// `akses_ditolak` audit row), never 400/415/422; no session gets 401.
#[tokio::test]
#[ignore]
async fn gerbang_peran_didahulukan_sebelum_body_di_semua_handler_tulis() {
    let u = siapkan().await;
    let (pa_id, pa) = u.pengguna(&["platform_admin"], None).await;
    let cid = u.klien(&unik("KlienGerbang")).await;
    let (co_id, co) = u.pengguna(&["client_owner"], Some(cid)).await;
    let _ = pa_id;
    let nol = Uuid::nil();

    // (method, path): operations whose accepted roles do not include client_owner.
    let sasaran: Vec<(Method, String)> = vec![
        (Method::POST, "/admin/v1/providers".to_owned()),
        (Method::PUT, format!("/admin/v1/providers/{nol}")),
        (Method::POST, "/admin/v1/clients".to_owned()),
        (Method::PUT, format!("/admin/v1/clients/{cid}")),
        (Method::POST, format!("/admin/v1/clients/{cid}/nonaktifkan")),
        (
            Method::PUT,
            "/admin/v1/webhook-allowlist/gerbang.example.test".to_owned(),
        ),
        (
            Method::POST,
            format!("/admin/v1/endpoints/{nol}/nonaktifkan"),
        ),
        (
            Method::POST,
            format!("/admin/v1/downstream-pools/{nol}/nonaktifkan"),
        ),
        (
            Method::POST,
            format!("/admin/v1/upstream-pools/{nol}/nonaktifkan"),
        ),
        (
            Method::POST,
            format!("/admin/v1/providers/{nol}/nonaktifkan"),
        ),
    ];
    let badan: [(Option<&str>, &str); 3] = [
        (Some("application/json"), "{bad"),
        (Some("text/plain"), "{}"),
        (Some("application/json"), r#"{"asing":"RAHASIA-77"}"#),
    ];

    async fn kirim(
        u: &Uji,
        metode: &Method,
        path: &str,
        cookie: Option<&str>,
        ctype: Option<&str>,
        isi: &str,
    ) -> (StatusCode, Value) {
        let mut req = Request::builder()
            .method(metode.clone())
            .uri(path)
            .header(header::ORIGIN, ASAL);
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if let Some(c) = ctype {
            req = req.header(header::CONTENT_TYPE, c);
        }
        let res = u
            .app
            .clone()
            .oneshot(req.body(Body::from(isi.to_owned())).unwrap())
            .await
            .unwrap();
        let st = res.status();
        let b = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        (st, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    let ditolak_sebelum: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'akses_ditolak'",
    )
    .bind(co_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    let mut percobaan = 0;
    for (metode, path) in &sasaran {
        for (ctype, isi) in badan {
            let (st, j) = kirim(&u, metode, path, Some(&co), ctype, isi).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{metode} {path} {isi}: {j}");
            assert_eq!(j["code"], "forbidden", "{metode} {path}");
            assert!(!j.to_string().contains("RAHASIA-77"));
            percobaan += 1;
            // No session at all: 401 before any body handling.
            let (st, j) = kirim(&u, metode, path, None, ctype, isi).await;
            assert_eq!(st, StatusCode::UNAUTHORIZED, "{metode} {path} {isi}: {j}");
        }
    }
    let ditolak_sesudah: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_akses WHERE pengguna_id = $1 AND aksi = 'akses_ditolak'",
    )
    .bind(co_id)
    .fetch_one(&u.su)
    .await
    .unwrap();
    assert_eq!(
        ditolak_sesudah - ditolak_sebelum,
        percobaan,
        "satu akses_ditolak per penolakan peran"
    );

    // The right role still gets the body-level answers (the gate did not swallow them).
    let (st, j) = kirim(
        &u,
        &Method::POST,
        "/admin/v1/clients",
        Some(&pa),
        Some("application/json"),
        "{bad",
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{j}");
    let (st, j) = kirim(
        &u,
        &Method::POST,
        "/admin/v1/clients",
        Some(&pa),
        Some("text/plain"),
        "{}",
    )
    .await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE, "{j}");
    let (st, j) = kirim(
        &u,
        &Method::POST,
        "/admin/v1/clients",
        Some(&pa),
        Some("application/json"),
        r#"{"asing":1}"#,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{j}");
}
